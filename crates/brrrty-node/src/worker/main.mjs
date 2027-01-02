// Brrrty's JavaScript data worker: the protocol, the loader and the reads
// it records. Runs as `node --input-type=module --eval <encode.mjs + this>`
// with the project folder as its working directory.
//
// Requests are JSON lines on stdin, one at a time. Replies go as frames,
// "\x1eBRRRTY <byte length>\n<json>", to their own descriptor, which Brrrty
// names in BRRRTY_FRAMES_FD: a pipe of their own on Unix, where stdout joins stderr so a
// child process writing to fd 1 is only noise. Where the frames share
// stdout, nothing else may reach it, so before any site code loads, the
// worker keeps its own writer for the frames and points
// `process.stdout.write` (and so `console.log`) at stderr.
//
// The import logic is ported from Eleventy 3.1.8 (src/Util/Require.js and
// src/Data/TemplateData.js), MIT licensed, copyright Zach Leatherman and
// contributors; see NOTICE.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import util from "node:util";
import nodeModule, { createRequire } from "node:module";
import childProcess, { spawnSync } from "node:child_process";
import threads from "node:worker_threads";
import v8 from "node:v8";
import vm from "node:vm";
import inspector from "node:inspector";
import { AsyncLocalStorage, AsyncResource } from "node:async_hooks";
import nodeCrypto from "node:crypto";
import { fileURLToPath, pathToFileURL } from "node:url";

// Brrrty's own flag (`YOUNG_HEAP` in client.rs). A fork of the site's would get it too.
if (process.execArgv[0] === "--min-semi-space-size=8") process.execArgv.shift();

// Node keeps what it compiles in Brrrty's folder (see `start_waiting` in client.rs), which it was
// told by the environment: the site's code, and the processes it starts, are to see none of that.
// The order check's Nodes load the same files next. Node would write what it compiled only when it
// exits, so with a check (`keep`) it is written once the config has loaded, and they needn't compile
// it again.
let keepCompiled = null;
if (process.env.BRRRTY_COMPILE_CACHE) {
  keepCompiled = nodeModule.flushCompileCache ?? null;
  delete process.env.NODE_COMPILE_CACHE;
  delete process.env.BRRRTY_COMPILE_CACHE;
}

// Where what parsing the config's files found is kept for the next build, and the Brrrty and Node
// it is of (see `found`). Out of the environment before any of the site's code runs.
const memoFile = process.env.BRRRTY_PARSE_MEMO;
const memoStamp = process.env.BRRRTY_PARSE_MEMO_STAMP;
delete process.env.BRRRTY_PARSE_MEMO;
delete process.env.BRRRTY_PARSE_MEMO_STAMP;

// What one request keeps while it runs. A request that suspends at an `await` leaves the next
// one to start (see `handleLine`), so what each reads and writes is its own: the base state
// serves every request that runs alone, and the worker's own code outside any.
let turns = 0;
function freshState() {
  return {
    // Tells the calls Brrrty makes apart, where the state object doesn't: requests that run alone
    // share the base one, and each gets a number of its own (see `beginRequest`).
    turn: ++turns,
    mentionedMade: false,
    // A collection's callback may keep what it is given, so it wasn't tried (see `keepsNothing`).
    unproven: false,
    // What the request did in the syntax highlighting plugin's Prism (see `highlighted`).
    highlighted: null,
    stateFree: false,
    // The request is a posthtml pass that runs eleventy-img's transform and nothing else.
    imagePass: false,
    // It ended, and needs no replay if `imagesHeld`.
    imageOnly: false,
    // The files an `imagePass` was told aren't there, until it ends (see `fileMisses`).
    imageMisses: null,
    // Where a large reply is kept, to name it when it comes again (see `frame`).
    slot: undefined,
    wrote: false,
    // What it wrote to, `null` for something that isn't known (see `wroteTo`).
    writes: new Set(),
    // The lists the call that is running reordered, each with its elements in the order before,
    // or null when a reorder is a write like any other (see `listReorder`).
    reordered: null,
    // Each `Date` the data handed out, with its time when first handed out (a map: a filter
    // may read the same few thousand dates on every page).
    touchedDates: new Map(),
    // The Maps of the data the call was handed, where that is looked at (see `noteMap`).
    touchedMaps: new Set(),
    // A function of the site's runs that isn't a template (see `mapWritten`).
    inFunction: false,
    liveRoot: null,
    liveOwn: null,
    // What the running call sets on collection items (see `itemDrops`).
    drops: null,
    // The `page` object behind the running call's `this.page`, and which page's it is (see
    // `keptOnPages`).
    thisPage: null,
    thisPageName: "",
    // For a computed function that reads the collections, whether it waited.
    computed: null,
    // The keys of the data that are the running computed function's page's alone (see `followOwn`).
    mine: null,
    // The computed key the running function sets (see `noteGivenToPage`).
    sets: null,
    callClock: [],
    clockFeed: null,
    // The time this call's clock is stopped at (`req.now`), or null.
    stoppedNow: null,
    refusedInCall: null,
    // The items the running collection callback was given, and what it wrote (see `noteLost`).
    lost: null,
    // The data of the page whose computed function that reads the collections runs, or for a filter
    // in a computed text the values Brrrty sent, and what that wrote (see `wroteOnto`).
    onto: null,
    itemReadIds: new Set(),
    itemTrapIds: new Set(),
    // Each read of content that wasn't there, in order: the item's id, and what messages call the
    // site's function that gave a value all the same, if one did (see `noteCaught`).
    contentTraps: [],
    // One of Brrrty's runners ran: what it does without content follows from the template it was given.
    runner: false,
    // The items whose content this request doesn't get, though it is there: Brrrty asks what the
    // function does without it.
    gone: null,
    // The function a refusal is about, where its message lacks the place (see `refuserNamed`).
    refuser: null,
    // For a render that may change its page's data (`liquidRunner`): looks whether it has, now.
    noteChanges: null,
    // What such a render wrote to objects in that data (see `objectWrites`).
    objectWrites: null,
    // The keys of the lists and objects the request read from collection items' data.
    itemKeys: new Set(),
    // The keys of the template's variables (`this.ctx`) that were read, or "\0every".
    varKeys: new Set(),
    // The page the request is for (its `inputPath`), and the data it was given, as far as it has read
    // it, where tags may write to that (see `noteKept`).
    pageOwner: null,
    reached: new WeakSet(),
    // The values it was handed, once a change was refused (see `sentMayBeOld`).
    handed: new WeakSet(),
    // A tag's render is running whose writes aren't followed yet (see `noteUnfollowed`).
    unfollowed: false,
    closed: false,
  };
}
// Read before the worker deletes it from its environment.
const REPLAY_ROLE = process.env.BRRRTY_ROLE === "replay";
const baseState = freshState();
const requestContext = new AsyncLocalStorage();
function S() {
  const ctx = requestContext.getStore();
  return ctx === undefined ? baseState : ctx.s;
}
// Where a write to data goes: the running request's, or the base state's when the request is
// over (a timer or promise it left running), so the next request finds it (see `lateWrite`).
function W() {
  const st = S();
  return st.closed ? baseState : st;
}

// --- Frames, written before anything else can touch stdout. ---

const writeFd = fs.writeSync;
const framesFd = closeOnExec(Number(process.env.BRRRTY_FRAMES_FD) || 1);
delete process.env.BRRRTY_FRAMES_FD;
// Brrrty's answers to the worker's own questions (a filter a JavaScript
// template calls on `this`) come on a pipe of their own, read blocking.
const answersFd = process.env.BRRRTY_ANSWERS_FD ? closeOnExec(Number(process.env.BRRRTY_ANSWERS_FD), fs.constants.O_RDONLY) : null;
delete process.env.BRRRTY_ANSWERS_FD;
const sleepCell = new Int32Array(new SharedArrayBuffer(4));

// The replies' pipe comes in without close-on-exec (it had to survive
// Node's own exec), so every process Node starts would inherit it, and one
// left running would hold it open. Open it again, as Node opens every file,
// with close-on-exec, and close the inherited descriptor.
function closeOnExec(fd, flags = fs.constants.O_WRONLY) {
  if (fd <= 2) return fd;
  for (const dir of ["/proc/self/fd", "/dev/fd"]) {
    let again;
    try {
      again = fs.openSync(`${dir}/${fd}`, flags);
    } catch {
      continue;
    }
    fs.closeSync(fd);
    return again;
  }
  return fd;
}

// Replies wait here while more requests of the same read are still to
// run, and go out in one write: Brrrty sends the requests of a page
// together and reads their replies together.
let held = [];
let heldSince = 0;
let heldTimer = null;
// Brrrty times a replay's calls by when their replies come (`BRRRTY_JS_TRACE`), so there each
// goes out at once: held ones would all count for the first of them.
const HOLDS = !(REPLAY_ROLE && process.env.BRRRTY_JS_TRACE);
// The clock and timers as they are before the worker stands in for them.
const realNow = Date.now.bind(Date);
const realSetTimeout = setTimeout;
const realClearTimeout = clearTimeout;
const realNextTick = process.nextTick.bind(process);
// A call that doesn't wait is running (`quickCall`): the next line starts right after it, or
// arms the timer itself, so its reply needs none.
let quick = false;

// Sends what is held when nothing else has for a while.
function armHeld() {
  if (held.length === 0 || heldTimer !== null) return;
  heldTimer = realSetTimeout(() => {
    heldTimer = null;
    if (held.length) out("");
  }, 50);
}

// `body`: bytes that follow `text`.
function out(text, hold = false, body = null) {
  // Not for long: Brrrty takes a slow reply for a stuck worker. A timer
  // sends what is held when the request after it waits on something (a
  // fetch): the next reply may be a while.
  if (hold && (held.length === 0 || realNow() - heldSince < 50)) {
    if (held.length === 0) heldSince = realNow();
    held.push(text);
    if (body !== null) held.push(body);
    if (!quick) armHeld();
    return;
  }
  if (heldTimer !== null) {
    realClearTimeout(heldTimer);
    heldTimer = null;
  }
  if (held.length === 0) {
    writeOut(Buffer.from(text, "utf8"));
  } else {
    let texts = "";
    for (const part of held) {
      if (typeof part === "string") {
        texts += part;
        continue;
      }
      writeOut(Buffer.from(texts, "utf8"));
      texts = "";
      writeOut(part);
    }
    held = [];
    writeOut(Buffer.from(texts + text, "utf8"));
  }
  if (body !== null) writeOut(body);
}

function writeOut(bytes) {
  let done = 0;
  while (done < bytes.length) {
    try {
      done += writeFd(framesFd, bytes, done, bytes.length - done);
    } catch (e) {
      if (e && e.code === "EAGAIN") {
        Atomics.wait(sleepCell, 0, 0, 1);
        continue;
      }
      throw e;
    }
  }
}

// From how many characters on a reply is large.
const LARGE_REPLY = 4096;
// The last large reply of each slot: a computed function's is its handle, a custom string's its
// own (`stringSlot`).
const lastLarge = new Map();

// A reply whose `ok` is the text `raw`, which goes after the rest of it as it is (`<rest>&<raw>`
// bytes): a page's text takes long to write as JSON, and to read again. Only where Brrrty asked for
// it (`raw`), as no replay compares what isn't JSON.
let rawReplies = 0;
function frameRaw(kind, id, rest, clock, raw) {
  rawReplies++;
  const body = Buffer.from(raw, "utf8");
  const clockText = clock && clock.length ? JSON.stringify(clock) : "";
  out(`\x1eBRRRTY ${kind} ${id} ${Buffer.byteLength(clockText, "utf8")} ${Buffer.byteLength(rest, "utf8")}&${body.length}\n${clockText}${rest}`, HOLDS && queued > 0, body);
}

// One frame: `kind` is "r" for a reply, "f" for a reply that mentions a
// function a call made, "s" for a reply of a call that provably neither
// read nor changed state other calls share (see `touchesNoState`), "i"
// for a page's pass of eleventy-img's transform (see `imagesHeld`), "q"
// for a question of the worker's own. The
// header carries what differs between two runs of the same request (its
// id, and the clock and random values it read); the body is the rest, so
// the replay check compares bodies as text.
function frame(kind, id, obj, clock, slot) {
  if (obj.rawText !== undefined) {
    const { rawText, ...rest } = obj;
    if (rawText.length >= LARGE_REPLY) {
      frameRaw(kind, id, JSON.stringify(rest), clock, rawText);
      return;
    }
    obj = { ...rest, okText: JSON.stringify(rawText) };
  }
  // A value already encoded as JSON text goes in as it is.
  const { okText = "", ...rest } = obj;
  const head = JSON.stringify(rest);
  const clockText = clock && clock.length ? JSON.stringify(clock) : "";
  // A large reply is kept, and named (`=slot`) where it comes again: a computed function that
  // describes the whole site (a graph, a file tree) gives the same on every page, and so does a
  // stylesheet each page prints with `renderFile`. Its parts are compared, not put together for it.
  const large = head.length + okText.length >= LARGE_REPLY;
  const last = slot !== undefined && large ? lastLarge.get(slot) : undefined;
  let json = "";
  let size = null;
  let body = null;
  if (last !== undefined && last.okText === okText && last.head === head) {
    size = `=${slot}`;
  } else {
    if (okText === "") json = head;
    else json = head === "{}" ? `{"ok":${okText}}` : `${head.slice(0, -1)},"ok":${okText}}`;
    // The length in bytes takes as long to find as the bytes do to make: those are made once.
    if (large) body = Buffer.from(json, "utf8");
    if (slot !== undefined && large) {
      lastLarge.set(slot, { head, okText });
      size = `${body.length}+${slot}`;
    }
  }
  // A question goes at once: the worker waits for its answer.
  out(
    `\x1eBRRRTY ${kind} ${id === null ? 0 : id} ${Buffer.byteLength(clockText, "utf8")} ${size ?? body?.length ?? Buffer.byteLength(json, "utf8")}\n${clockText}${body === null ? json : ""}`,
    HOLDS && kind !== "q" && queued > 0,
    body,
  );
}

process.stdout.write = process.stderr.write.bind(process.stderr);

// --- What the site's code reads. ---

const root = process.cwd();

// The replay check loads the site's files and runs the build's calls again after (or while) the
// build wrote its output. Code that looks for a file there (eleventy-img reuses an image it finds,
// and then reports the size without its `transform`) must find what the build found. So the
// build's worker counts, for each file under the project folder, how often the site's code was told
// it isn't there; the replay's workers are handed the counts (`hideFiles`) of the files that are
// there by then, and answer "not there" as often, before they answer from the disk. The loads and
// the calls after them each have counts of their own (`missedFiles`).
// Only the answers count, never a file's time: it doesn't say who wrote the file, or whether the
// build had seen it (a handler's tool may leave a file it made before as it is).
// `wrote`: the site's code changed a file, or ran a program that may have.
// `images`: the counts of the passes that are replayed only if eleventy-img's are (`imagesHeld`).
// A pass left out repeats no lookup, so its count would hide the image from whoever asks next.
const fileMisses = { counts: new Map(), images: new Map(), hide: new Map(), paused: false, wrote: false };
const countMiss = (map, p, n = 1) => map.set(p, (map.get(p) ?? 0) + n);
// The replays run the layouts' calls and the transforms while the build's own transforms run, and
// may come to one before the build does (`leaveFiles`). Meanwhile they change no file: a write that
// would change nothing is left out, and any other throws. What the replay gave is then not used
// (`why`). `beside`: something of the site's runs where this can't see what it writes. The build's
// worker only notes both, so that no replay is begun for nothing.
const leaving = { on: false, why: null, beside: null };
// Once the site's code has run to its end, `exit` listeners and all, only Node's own end is left. The
// system takes tens of milliseconds to take its memory back, which no one needs to wait for. So the
// last thing the worker does is to say it is done (`due`: Brrrty asked it to end), and Brrrty kills
// it. Not where something may be left to do that this can't see (`owed`): an addon or a thread of the
// site's, or what Node was asked for (a profile, a report).
const lastWords = {
  due: false,
  owed:
    process.platform === "win32" ||
    REPLAY_ROLE ||
    process.execArgv.length > 0 ||
    !/^(\s*--max[\w-]+=\d+)*\s*$/.test(process.env.NODE_OPTIONS ?? "") ||
    Boolean(process.env.NODE_V8_COVERAGE),
};
{
  const { reallyExit } = process;
  // Node writes what it compiled as it ends: here, before that.
  const { flushCompileCache, getCompileCacheDir } = nodeModule;
  const say = () => {
    // sharp's work may be left even so: `settled` waits only so long, and an `exit` listener may
    // start some.
    if (!lastWords.due || lastWords.owed || encoding.now > 0 || encoding.unknown) return;
    try {
      if (getCompileCacheDir?.() !== undefined) {
        if (flushCompileCache === undefined) return;
        flushCompileCache();
      }
      const words = Buffer.from("\x1eBRRRTY done\n");
      for (let sent = 0; sent < words.length; ) {
        try {
          sent += writeFd(2, words, sent);
        } catch (e) {
          if (e?.code !== "EAGAIN") throw e;
          Atomics.wait(sleepCell, 0, 0, 1);
        }
      }
    } catch {
      // Brrrty waits for the end.
    }
  };
  // `process.exit` calls it once the listeners have run. Packages put their own in its place, which
  // call this one last.
  const standIn = {
    reallyExit(...args) {
      say();
      return Reflect.apply(reallyExit, this, args);
    },
  }.reallyExit;
  if (typeof reallyExit === "function") process.reallyExit = standIn;
}
// For Brrrty's own thread: the site's are noted in `leaving`.
const Thread = threads.Worker;
// The changes to files the site's code started that haven't ended, whether it waits for them or not.
const filesChanging = new Set();
// How long one is waited for. (The tests can't wait as long.)
const FILES_WAIT = Number(process.env.BRRRTY_JS_FILES_WAIT_MS) || 15000;
// Until there are none. A write empties its file first, so before that a file may be read empty.
// Bounded, as `settled` is: one may write what never ends. What was given up on is forgotten, so
// that the next wait doesn't wait for it again.
async function filesWritten() {
  const before = [...filesChanging];
  const until = rawNow() + FILES_WAIT;
  while (filesChanging.size > 0 && rawNow() < until) await new Promise((r) => realSetTimeout(r, 1));
  if (filesChanging.size > 0) for (const change of before) filesChanging.delete(change);
}
// Until the file work that the site's code started, and what it goes on to, has ended: none is left
// for a few turns. 11ty has work of its own between loading the config and its first event, in which
// a plugin's reads end; Brrrty has next to none. Bounded, as 11ty doesn't wait for them either.
// (`CloseReq`: a promise's read closes its file last.)
const FILE_WORK = new Set(["FSReqPromise", "FSReqCallback", "CloseReq"]);
async function filesQuiet() {
  const until = rawNow() + 1000;
  for (let turns = 0; turns < 3 && rawNow() < until; turns++) {
    await new Promise((r) => realSetImmediate(r));
    if (process.getActiveResourcesInfo().some((r) => FILE_WORK.has(r))) turns = -1;
  }
}
// What the site's code did with files that may be an index it makes, for the record of the order
// check: one that each build writes whole before anything can have read it follows from the site's
// other files, whatever is in it.
const INDEX = /\.(?:json|ya?ml|toml|csv|txt)$/i;
const indexes = {
  // Written whole first (`made`), and what each file was right after this Node's last write.
  made: new Set(),
  stamps: new Map(),
  // Looked at in any way; and the files and folders something else was done with.
  touched: new Set(),
  trees: new Set(),
  // Something that isn't followed here may have read any file: another program, a thread, an addon.
  blind: false,
  // Node's own code is running for a write: the `open` it calls isn't the site's.
  writing: false,
};
const lstatRaw = fs.lstatSync.bind(fs);
const statFollowed = fs.statSync.bind(fs);
const realpathRaw = fs.realpathSync.bind(fs);
const within = (p, dir) => p === dir || p.startsWith(dir.endsWith(path.sep) ? dir : dir + path.sep);
// The whole path of what a call of `fs` was given; `null` for a descriptor, or what is no path.
function pathGiven(p) {
  try {
    if (p instanceof URL) return p.protocol === "file:" ? fileURLToPath(p) : null;
    if (Buffer.isBuffer(p)) p = p.toString("utf8");
    if (typeof p !== "string") return null;
    return p.startsWith("file:") ? fileURLToPath(p) : path.resolve(root, p);
  } catch {
    return null;
  }
}
// These ask git's own files, not the site's.
const ASKS_GIT = /^\s*git\s+(?:rev-parse|rev-list|log|describe|show|branch|config)\b(?!.*--(?:dirty|broken|no-index))[^|&;<>$`()\n\r]*$/;
function programStarts([file, args]) {
  const line = Array.isArray(args) ? [file, ...args].join(" ") : String(file);
  if (!ASKS_GIT.test(line)) indexes.blind = true;
}
// A `writeFile` starts. What to call once it has ended, with whether it went well; `null` for a file
// that isn't followed.
function indexWritten(p, options) {
  const file = pathGiven(p);
  if (file === null || !INDEX.test(file)) return null;
  const flag = typeof options === "object" && options !== null ? options.flag : undefined;
  if ((flag ?? "w") !== "w") {
    indexes.trees.add(file);
    return null;
  }
  const unread = () => !indexes.blind && !indexes.touched.has(file) && ![...indexes.trees].some((t) => within(file, t));
  const first = unread();
  return (well) => {
    if (!well) return void indexes.touched.add(file);
    if (first && unread()) indexes.made.add(file);
    try {
      const now = lstatRaw(file, { bigint: true });
      indexes.stamps.set(file, [String(now.mtimeNs), String(now.size)]);
    } catch {
      indexes.stamps.delete(file);
    }
  };
}
// Those written first that nothing read by another name either (a link to the file or its folder).
function indexesMade() {
  const made = new Set(indexes.made);
  if (made.size === 0) return [];
  const same = new Map();
  for (const file of made) {
    try {
      const { dev, ino } = lstatRaw(file);
      same.set(`${dev}:${ino}`, file);
    } catch {
      made.delete(file);
    }
  }
  for (const p of indexes.touched) {
    try {
      const at = statFollowed(p, { throwIfNoEntry: false });
      const file = at && same.get(`${at.dev}:${at.ino}`);
      if (file !== undefined && file !== p) made.delete(file);
    } catch {
      // Nothing is read there.
    }
  }
  for (const t of indexes.trees) {
    try {
      const real = realpathRaw(t);
      for (const file of made) if (!within(file, t) && within(file, real)) made.delete(file);
    } catch {
      // It is gone.
    }
  }
  return [...made];
}
const FILE_CHANGES = ["writeFile", "appendFile", "rename", "unlink", "rm", "rmdir", "copyFile", "cp", "truncate", "symlink", "link"];
{
  const replay = process.env.BRRRTY_ROLE === "replay";
  const lstat = fs.lstatSync.bind(fs);
  const there = (p) => lstat(p, { throwIfNoEntry: false });
  // The file's path, when it is one whose answers count.
  const counted = (p) => {
    let abs;
    try {
      abs = path.resolve(typeof p === "string" ? p : p instanceof URL ? fileURLToPath(p) : Buffer.isBuffer(p) ? p.toString() : "");
    } catch {
      return null;
    }
    if (!abs.startsWith(root + path.sep)) return null;
    // A cache a library keeps (eleventy-fetch's `.cache`) is state the replay needs as it is.
    return path.relative(root, abs).split(path.sep).includes(".cache") ? null : abs;
  };
  const missed = (p) => {
    if (replay || fileMisses.paused) return;
    const abs = counted(p);
    if (abs === null) return;
    const pass = S().imageMisses;
    if (pass !== null) pass.push(abs);
    else countMiss(fileMisses.counts, abs);
  };
  // A call that failed for a file that is there (one it may not read) found it.
  const failed = (p) => {
    try {
      if (there(p) === undefined) missed(p);
    } catch {
      // Not a path.
    }
  };
  const hidden = (p) => {
    if (fileMisses.hide.size === 0) return false;
    const abs = counted(p);
    const left = abs === null ? 0 : (fileMisses.hide.get(abs) ?? 0);
    if (left > 0) fileMisses.hide.set(abs, left - 1);
    return left > 0;
  };
  // An `open` that creates or truncates is a write, which finds nothing out.
  const writes = (name, flags) =>
    name.startsWith("open") && (typeof flags === "string" ? /^[wa]/.test(flags) : typeof flags === "number" && (flags & fs.constants.O_CREAT) !== 0);
  const gone = (p, call) =>
    Object.assign(new Error(`ENOENT: no such file or directory, ${call} '${p}'`), { code: "ENOENT", errno: -2, syscall: call, path: String(p) });
  const promised = Symbol.for("nodejs.util.promisify.custom");
  // Some functions (`exec`, `execFile`, `fs.exists`) have a form of their own for
  // `util.promisify`, with other arguments and answers than its general one. That form is wrapped
  // too, never made up here: by `make`, or by `makePromised` where its answers need reading.
  const wrap = (real, make, makePromised) => {
    const made = make(real);
    const own = Object.getOwnPropertyDescriptors(real);
    // `util.promisify` makes the form it returns its own form, so a function something else
    // promisified first (a preloaded module) has a form that names itself.
    if (own[promised]) own[promised].value = real[promised] === real ? made : wrap(real[promised], makePromised);
    return Object.defineProperties(made, own);
  };
  const replace = (obj, name, make, makePromised = make) => {
    obj[name] = wrap(obj[name], make, makePromised);
  };
  let changes = (what) => {
    leaving.why ??= what;
  };
  for (const n of FILE_CHANGES) {
    replace(fs, n, (real) => function (...args) {
      const cb = args[args.length - 1];
      // The call itself says what is wrong.
      if (typeof cb !== "function") return real.apply(this, args);
      const change = {};
      args[args.length - 1] = function (...got) {
        filesChanging.delete(change);
        return cb.apply(this, got);
      };
      filesChanging.add(change);
      let started = false;
      try {
        const result = real.apply(this, args);
        started = true;
        return result;
      } finally {
        if (!started) filesChanging.delete(change);
      }
    });
    // The promise given is the one that fails, so a failure nobody handles is still seen.
    replace(fs.promises, n, (real) => function (...args) {
      const change = {};
      filesChanging.add(change);
      return real.apply(this, args).finally(() => filesChanging.delete(change));
    });
  }
  // A replay runs the `eleventy.before` handlers again while the build's pages read what they
  // wrote. Writing a file empties it first, so one that would only get what it holds already is
  // left as it is: a page never reads it half written.
  if (replay) {
    const read = fs.readFileSync.bind(fs);
    const same = (p, bytes) => {
      const now = there(p);
      return !!now && now.isFile() && now.size === bytes.length && read(p).equals(bytes);
    };
    const holds = (p, data, options) => {
      const { encoding, flag } = typeof options === "string" ? { encoding: options } : (options ?? {});
      if ((flag ?? "w") !== "w" || counted(p) === null) return false;
      try {
        const bytes = typeof data === "string" ? Buffer.from(data, encoding ?? "utf8")
          : ArrayBuffer.isView(data) ? Buffer.from(data.buffer, data.byteOffset, data.byteLength) : null;
        return bytes !== null && same(p, bytes);
      } catch {
        // The write itself says what is wrong.
        return false;
      }
    };
    const copied = (from, to, mode) => {
      if ((mode ?? 0) !== 0 || counted(to) === null) return false;
      try {
        return same(to, read(from));
      } catch {
        return false;
      }
    };
    changes = (what) => {
      if (!leaving.on) return;
      leaving.why ??= what;
      throw new Error(`Brrrty's order check leaves the files alone here (${what})`);
    };
    // `skip`: whether the call would change nothing. `args` are the call's, without a callback.
    const guard = (obj, name, skip) => {
      if (typeof obj[name] !== "function") return;
      const sync = name.endsWith("Sync");
      const promises = obj === fs.promises;
      const make = (promised) => (real) => function (...args) {
        const cb = !sync && !promised && typeof args[args.length - 1] === "function" ? args[args.length - 1] : null;
        if (skip?.(...(cb ? args.slice(0, -1) : args))) {
          if (cb) return void process.nextTick(cb, null);
          return sync ? undefined : Promise.resolve();
        }
        if (promised) {
          try {
            changes(name);
          } catch (e) {
            return Promise.reject(e);
          }
        } else {
          changes(name);
        }
        return real.apply(this, args);
      };
      replace(obj, name, make(promises), make(true));
    };
    // Of the forms of one function.
    const all = (name, skip) => {
      guard(fs, name, skip);
      guard(fs, `${name}Sync`, skip);
      guard(fs.promises, name, skip);
    };
    all("writeFile", holds);
    all("copyFile", copied);
    for (const n of ["appendFile", "rename", "unlink", "rm", "rmdir", "cp", "truncate", "ftruncate", "symlink", "link", "mkdtemp",
      "chmod", "lchmod", "fchmod", "chown", "lchown", "fchown", "utimes", "lutimes", "futimes", "write", "writev"]) all(n);
    guard(fs, "createWriteStream");
    // Making a folder that is there changes nothing, but what it gives, or that it fails, stays.
    const makes = (real, promised) => function (p, ...rest) {
      let is = false;
      try {
        is = !!there(p)?.isDirectory();
      } catch {
        // The call itself says what is wrong.
      }
      if (!is) {
        try {
          changes("mkdir");
        } catch (e) {
          if (promised) return Promise.reject(e);
          throw e;
        }
      }
      return real.call(this, p, ...rest);
    };
    for (const n of ["mkdir", "mkdirSync"]) replace(fs, n, (real) => makes(real, false), (real) => makes(real, true));
    replace(fs.promises, "mkdir", (real) => makes(real, true));
    const { O_WRONLY, O_RDWR, O_CREAT } = fs.constants;
    const opens = (real, promised) => function (p, flags, ...rest) {
      if (typeof flags === "string" ? /[wa+]/.test(flags) : typeof flags === "number" && (flags & (O_WRONLY | O_RDWR | O_CREAT)) !== 0) {
        try {
          changes("open");
        } catch (e) {
          if (promised) return Promise.reject(e);
          throw e;
        }
      }
      return real.call(this, p, flags, ...rest);
    };
    for (const n of ["open", "openSync"]) replace(fs, n, (real) => opens(real, false), (real) => opens(real, true));
    replace(fs.promises, "open", (real) => opens(real, true));
    for (const n of ["spawnSync", "execSync", "execFileSync"]) guard(childProcess, n);
  }
  // One of these may still run when the replay is told to leave the files alone.
  for (const n of ["spawn", "exec", "execFile", "fork"]) {
    const runs = (real) => function (...args) {
      leaving.beside ??= n;
      changes(n);
      return real.apply(this, args);
    };
    replace(childProcess, n, runs);
  }
  threads.Worker = class Worker extends threads.Worker {
    constructor(...args) {
      lastWords.owed = true;
      leaving.beside ??= "a worker thread";
      indexes.blind = true;
      changes("a worker thread");
      super(...args);
    }
  };
  // sharp writes files itself; an addon Brrrty doesn't know may.
  const dlopen = process.dlopen;
  process.dlopen = function (module, file, ...rest) {
    const out = dlopen.call(this, module, file, ...rest);
    if (!VOUCHED_ADDONS.some((a) => a.test(String(file)))) {
      lastWords.owed = true;
      leaving.beside ??= "a native addon";
      indexes.blind = true;
    } else if (typeof module.exports?.pipeline === "function") {
      watchEncoder(module.exports, String(file), (what) => changes(what));
    }
    return out;
  };
  if (!replay) {
    const wrote = (real) => function (...args) {
      fileMisses.wrote = true;
      changes("write");
      return real.apply(this, args);
    };
    for (const n of FILE_CHANGES) {
      for (const [obj, name] of [[fs, n], [fs, `${n}Sync`], [fs.promises, n]]) {
        if (typeof obj[name] === "function") replace(obj, name, wrote);
      }
    }
    replace(fs, "createWriteStream", wrote);
    const opens = (real) => function (p, flags, ...rest) {
      const { O_WRONLY, O_RDWR, O_CREAT } = fs.constants;
      if (typeof flags === "string" ? /[wa+]/.test(flags) : typeof flags === "number" && (flags & (O_WRONLY | O_RDWR | O_CREAT)) !== 0) {
        fileMisses.wrote = true;
        changes("open");
      }
      return real.call(this, p, flags, ...rest);
    };
    for (const [obj, name] of [[fs, "open"], [fs, "openSync"], [fs.promises, "open"]]) replace(obj, name, opens);
    for (const n of ["spawn", "spawnSync", "exec", "execSync", "execFile", "execFileSync", "fork"]) replace(childProcess, n, wrote);
  }
  // Outside the wrappers above, which may not run the call at all.
  for (const n of ["spawn", "spawnSync", "exec", "execSync", "execFile", "execFileSync", "fork"]) {
    replace(childProcess, n, (real) => function (...args) {
      programStarts(args);
      return real.apply(this, args);
    });
  }
  for (const n of [...FILE_CHANGES.filter((n) => n !== "writeFile"), "createWriteStream", "openAsBlob"]) {
    const touches = (real) => function (...args) {
      for (const p of args.slice(0, 2)) {
        const file = pathGiven(p);
        if (file !== null) indexes.trees.add(file);
      }
      return real.apply(this, args);
    };
    for (const [obj, name] of [[fs, n], [fs, `${n}Sync`], [fs.promises, n]]) {
      if (typeof obj[name] === "function") replace(obj, name, touches);
    }
  }
  const starts = (real, self, args) => {
    const before = indexes.writing;
    indexes.writing = true;
    try {
      return real.apply(self, args);
    } finally {
      indexes.writing = before;
    }
  };
  replace(fs, "writeFileSync", (real) => function (...args) {
    const ended = indexWritten(args[0], args[2]);
    if (ended === null) return real.apply(this, args);
    let well = false;
    try {
      const got = starts(real, this, args);
      well = true;
      return got;
    } finally {
      ended(well);
    }
  });
  replace(fs, "writeFile", (real) => function (...args) {
    const cb = args[args.length - 1];
    const ended = typeof cb === "function" ? indexWritten(args[0], args[2]) : null;
    if (ended === null) return real.apply(this, args);
    args[args.length - 1] = function (...got) {
      ended(!got[0]);
      return cb.apply(this, got);
    };
    return starts(real, this, args);
  });
  replace(fs.promises, "writeFile", (real) => function (...args) {
    const ended = indexWritten(args[0], args[2]);
    if (ended === null) return real.apply(this, args);
    // The promise given is the one that fails, so a failure nobody handles is still seen.
    return starts(real, this, args).then((got) => {
      ended(true);
      return got;
    }, (e) => {
      ended(false);
      return Promise.reject(e);
    });
  });
  replace(fs, "existsSync", (real) => function (p) {
    if (hidden(p)) return false;
    const found = real.call(this, p);
    if (!found) missed(p);
    return found;
  });
  for (const n of ["accessSync", "readFileSync", "openSync", "statSync", "lstatSync"]) {
    replace(fs, n, (real) => function (p, ...rest) {
      if (writes(n, rest[0])) return real.call(this, p, ...rest);
      if (hidden(p)) {
        if (n.endsWith("statSync") && rest[0]?.throwIfNoEntry === false) return undefined;
        throw gone(p, n === "readFileSync" ? "open" : n.replace(/Sync$/, ""));
      }
      // Not a `catch`: throwing again would be one more exception for the watcher to stop at.
      let done = false;
      try {
        const found = real.call(this, p, ...rest);
        done = true;
        if (found === undefined && n.endsWith("statSync")) missed(p);
        return found;
      } finally {
        if (!done) failed(p);
      }
    });
  }
  for (const n of ["access", "stat", "lstat", "readFile", "open"]) {
    replace(fs, n, (real) => function (p, ...rest) {
      const cb = rest[rest.length - 1];
      if (typeof cb !== "function" || writes(n, rest[0])) return real.call(this, p, ...rest);
      if (hidden(p)) return void process.nextTick(cb, gone(p, n === "readFile" ? "open" : n));
      rest[rest.length - 1] = function (e, ...got) {
        if (e) failed(p);
        return cb.call(this, e, ...got);
      };
      return real.call(this, p, ...rest);
    });
    replace(fs.promises, n, (real) => function (p, ...rest) {
      if (writes(n, rest[0])) return real.call(this, p, ...rest);
      if (hidden(p)) return Promise.reject(gone(p, n === "readFile" ? "open" : n));
      // The promise given is the one that fails, so a failure nobody handles is still seen.
      return real.call(this, p, ...rest).then(undefined, (e) => {
        failed(p);
        return Promise.reject(e);
      });
    });
  }
  replace(fs, "exists", (real) => function (p, cb) {
    if (typeof cb !== "function") return real.call(this, p, cb);
    if (hidden(p)) return void process.nextTick(cb, false);
    return real.call(this, p, (found) => {
      if (!found) missed(p);
      cb(found);
    });
  }, (real) => async function (p) {
    if (hidden(p)) return false;
    const found = await real.call(this, p);
    if (!found) missed(p);
    return found;
  });
}
const reads = new Set();

// `process.argv` as `npx @11ty/eleventy` (with `--serve` under `brrrty
// serve`) gives it: data files written for older 11ty check it for
// `--serve`. 11ty's other flags aren't known here.
process.argv = [
  process.execPath,
  path.join(root, "node_modules", ".bin", "eleventy"),
  ...(process.env.ELEVENTY_RUN_MODE === "serve" ? ["--serve"] : []),
];

function note(p) {
  const file = pathGiven(p);
  noteAsked(file);
  if (file === null) return;
  reads.add(file);
  if (!indexes.writing) indexes.touched.add(file);
}

const loadHooks = typeof nodeModule.registerHooks === "function";
// The files loaded as modules, for the record of the order check: a change to one of them is a change
// to the site's code, whatever its extension. This script is Brrrty's own, in the folder for
// temporary files, which may be emptied between builds: however a file gets here, that one doesn't.
const ownScript = fileURLToPath(import.meta.url);
class SiteFiles extends Set {
  add(file) {
    return file === ownScript ? this : super.add(file);
  }
}
const loadedModules = new SiteFiles();
const readFileRaw = fs.readFileSync;
const statRaw = fs.statSync;

function wrap(obj, name) {
  const original = obj[name];
  if (typeof original !== "function") return;
  // `require` reads JSON with this one, and the site may take it out of the cache again. Without the
  // load hooks that can't be told from a read of the site's own, so each counts as loaded.
  const loads = name === "readFileSync" && obj === fs && !loadHooks;
  const wrapped = function (p, ...rest) {
    note(p);
    if (loads && typeof p === "string" && p.endsWith(".json")) loadedModules.add(path.resolve(root, p));
    return original.call(this, p, ...rest);
  };
  Object.defineProperty(wrapped, "name", { value: original.name });
  readsNoted.add(wrapped);
  obj[name] = wrapped;
}

for (const name of ["readFileSync", "readFile", "readdirSync", "readdir", "existsSync", "statSync", "stat", "lstatSync", "lstat", "opendir", "opendirSync", "createReadStream", "accessSync", "access"]) {
  wrap(fs, name);
}
for (const name of ["open", "openSync", "glob", "globSync"]) {
  wrap(fs, name);
}
for (const name of ["readFile", "readdir", "stat", "lstat", "opendir", "access", "open", "glob"]) {
  wrap(fs.promises, name);
}
nodeModule.syncBuiltinESMExports();

const requireHere = createRequire(path.join(root, "brrrty-worker.js"));

// --- Whether every function that can run is in strict mode. ---
//
// The worker can freeze the data files' values instead of walking them
// after every call (see "Freezing"), but only where a write to a frozen
// object can't pass in silence: in strict code it throws, in sloppy code
// it does nothing. So the worker follows every way code gets in: an ES
// module is strict; a CommonJS file is strict when it starts with "use
// strict"; `eval`, `new Function`, `vm`, a native addon, a preload, the
// module hooks and the inspector are each taken as code the worker can't
// vouch for. `unprovable` is why, once there is a reason: the worker then
// walks (and a build that already froze runs again, walking).
let unprovable = null;
// Why the build must run again with the walk: set once frozen.
let again = null;
// "walk": the data files' values are walked after each call. "frozen":
// they are frozen, and a failed write is what the worker looks for.
let exportsMode = "walk";

// The build that runs again is to give every render of a custom engine the same lists (see
// `RenderScope`).
let againShared = false;
// It is to refuse every property a call sets on a collection item (see `itemDrops`).
let againNoDrops = false;
// It is to look after each call for a change to what a page was given (see `changedGiven`).
let againEach = false;

function cantVouch(why) {
  if (unprovable === null) unprovable = why;
  if (exportsMode === "frozen" && again === null) again = why;
}

// The build has to run again with every file as it was written, and the
// walk: strict mode may have changed what a file loaded as strict did.
// A tag wrote where only a build that follows its writes can show what 11ty does.
let followNeeded = false;

function redo(why) {
  if (again === null) again = why;
}

function askAgain() {
  // What this build was already asked for holds for the next too.
  return { again, ...(followNeeded ? { followWrites: true } : {}), ...(againShared || sharedLists ? { shared: true } : {}), ...(againNoDrops || !followsDrops ? { noDrops: true } : {}), ...(againEach || eachCall ? { eachCall: true } : {}) };
}

// Set once something may tell strict code from sloppy: no file is loaded
// as strict after that unless it was written so.
let noStrictify = false;

// The site's code does something that can tell strict code from sloppy
// (a stack trace's own objects, a function's `caller`), or runs code the
// worker never saw (`eval`, `vm`). The worker can't vouch for it, loads
// nothing more as strict, and a build that already loaded a file so runs
// again with every file as it was written.
function sawStrict(why) {
  cantVouch(why);
  noStrictify = true;
  if (strictified.size > 0) redo(why);
}

// The config has work to run before the build (an `eleventy.before` handler, a plugin's `write`
// wrapper). It may do anything, and must happen once: a build sent back after it started would do
// it twice. So how files run is settled here, before it starts. Nothing more loads as strict and
// nothing will be frozen; where a file already ran as strict, the config loads again in a worker
// that walks.
//
// A handler added once the pages' calls have begun (`@11ty/eleventy-img` 6 adds one from its first
// image) never runs in this build, as in 11ty, which has emitted the event by then: it has no work
// to protect.
let beforeWork = false;
function hasBeforeWork(what) {
  if (clockPhase === "calls") return;
  beforeWork = true;
  sawStrict(`${what} must run once, so nothing it does may send the build back`);
}

// What `this` as a value is in a file loaded as strict (see `strictEdits`):
// itself where it is an object, and an error the watcher sees where sloppy
// mode would have made it one. It asks nothing a Proxy could notice.
const BEFORE_THIS = '(typeof this!="object"&&typeof this!="function"||!this?null[""]:';
const CHECKED_THIS = `${BEFORE_THIS}this)`;
// Whether a loaded file has one.
let thisChecked = false;

// The worker's own stand-ins for built-in functions print as the
// functions they stand in for (and a function with a checked `this` as it
// was written).
const disguises = new WeakMap();
function disguise(standIn, original) {
  if (typeof standIn === "function" && typeof original === "function") disguises.set(standIn, original);
  return standIn;
}
{
  const original = Function.prototype.toString;
  const standIn = {
    toString() {
      let f = this;
      while (disguises.has(f)) f = disguises.get(f);
      const text = original.call(f);
      return thisChecked ? text.replaceAll(CHECKED_THIS, "this") : text;
    },
  }.toString;
  disguise(standIn, original);
  Object.defineProperty(Function.prototype, "toString", { value: standIn, writable: true, configurable: true, enumerable: false });
}

// Brrrty asked for the walk (this folder's last build asked to run
// again, or `BRRRTY_JS_EXPORTS=walk`): nothing is frozen, and no file is
// loaded as strict that wasn't written so.
const walkOnly = process.env.BRRRTY_JS_EXPORTS === "walk";
// Why, when Brrrty asked: what it found of an earlier build, or of the config's text.
if (walkOnly) cantVouch(process.env.BRRRTY_JS_WALK_WHY || "BRRRTY_JS_EXPORTS=walk");
delete process.env.BRRRTY_JS_EXPORTS;
const sharedLists = process.env.BRRRTY_JS_LISTS === "shared";
delete process.env.BRRRTY_JS_LISTS;
const followsDrops = process.env.BRRRTY_JS_ITEM_WRITES !== "refuse";
delete process.env.BRRRTY_JS_ITEM_WRITES;
delete process.env.BRRRTY_JS_WALK_WHY;
if (!loadHooks) cantVouch("this Node has no module load hooks (before 22.15), so the worker can't see every file that loads");
if (/(^|\s)(-r|--require|--import|--loader|--experimental-loader|--experimental-(default-)?config-file|--inspect[\w-]*)([=\s]|$)/.test(`${process.execArgv.join(" ")} ${process.env.NODE_OPTIONS || ""}`)) {
  cantVouch("Node was started with a preload, a loader or the inspector");
}

// Whether CommonJS source text (or a function body) is strict as a whole:
// its directive prologue has "use strict". The common spellings are read
// from the text: nothing before the first statement but white space and
// comments, then plain strings each closed by `;`, or by the end of the line
// where the next one starts with a word or a string, which can't go on with an
// expression (but for `in` and `instanceof`). Anything else that starts with a
// string is decided by the parser, since whether a string is a directive depends
// on what follows it (`"use strict"\n,0;` is an expression).
const NEXT_STATEMENT = /(?!in(?:stanceof)?(?![\w$]))[A-Za-z_$'"]/y;
function isStrictSource(text) {
  const quick = strictByText(text);
  return quick === null ? strictByTree(text) : quick;
}

function skipBlank(text, i) {
  const n = text.length;
  for (;;) {
    const c = text.charCodeAt(i);
    if (c === 32 || c === 9 || c === 10 || c === 13 || c === 11 || c === 12 || c === 0xa0 || c === 0x2028 || c === 0x2029 || c === 0xfeff) {
      i++;
    } else if (c === 47 && text.charCodeAt(i + 1) === 47) {
      const nl = text.indexOf("\n", i);
      i = nl === -1 ? n : nl + 1;
    } else if (c === 47 && text.charCodeAt(i + 1) === 42) {
      const end = text.indexOf("*/", i + 2);
      if (end === -1) return -1;
      i = end + 2;
    } else {
      return i;
    }
  }
}

// True or false where the text alone says, null where it doesn't.
function strictByText(text) {
  let i = 0;
  if (text.charCodeAt(0) === 0xfeff) i = 1;
  if (text.startsWith("#!", i)) {
    const nl = text.indexOf("\n", i);
    i = nl === -1 ? text.length : nl + 1;
  }
  for (let first = true; ; first = false) {
    i = skipBlank(text, i);
    if (i === -1) return null;
    const quote = text.charCodeAt(i);
    // The prologue is over at the first statement that isn't a string.
    if (quote !== 34 && quote !== 39) return first ? false : null;
    let end = i + 1;
    for (; end < text.length; end++) {
      const c = text.charCodeAt(end);
      if (c === quote) break;
      if (c === 92 || c === 10 || c === 13 || c === 0x2028 || c === 0x2029) return null;
    }
    if (end >= text.length) return null;
    const after = skipBlank(text, end + 1);
    if (after === -1) return null;
    const closed = text.charCodeAt(after) === 59;
    if (!closed) {
      NEXT_STATEMENT.lastIndex = after;
      if (!/[\n\r\u2028\u2029]/.test(text.slice(end + 1, after)) || !NEXT_STATEMENT.test(text)) return null;
    }
    if (text.slice(i + 1, end) === "use strict") return true;
    i = closed ? after + 1 : after;
  }
}

function strictByTree(text) {
  const acorn = acornParser();
  if (acorn === null) return false;
  let tree;
  try {
    tree = acorn.parse(text, { ecmaVersion: "latest", sourceType: "script", allowReturnOutsideFunction: true, allowHashBang: true });
  } catch {
    return false;
  }
  for (const node of tree.body) {
    if (node.type !== "ExpressionStatement" || typeof node.directive !== "string") return false;
    if (node.directive === "use strict") return true;
  }
  return false;
}

// --- Sloppy CommonJS, run as strict where that changes nothing. ---
//
// Most CommonJS data files have no "use strict", and the worker can't
// freeze under sloppy code (a write to a frozen object does nothing,
// silently). But strict mode only changes what a file means in a few
// ways (ECMAScript's Annex C), and the worker can tell, from the file's
// syntax tree, a file where every one of them is loud:
// - the constructs strict mode forbids don't compile, so the file is
//   compiled both ways and left sloppy if strict fails;
// - a write that sloppy mode drops, an assignment to a name nothing
//   declares, `caller` and `callee`, a property read on a `this` that
//   sloppy mode would have made the global object: each throws a
//   TypeError or ReferenceError, which the watcher thread sees, caught or
//   not, and the build runs again with every file as it was written;
// - `this` used as a value in a function is made loud: it would be
//   `undefined` or a primitive, not the global object or a wrapper, so it
//   gets a check that throws for those (`CHECKED_THIS`);
// - what strict mode changes without a sound is refused up front: the
//   `arguments` object (it stops tracking the parameters; its `length`
//   never did), `eval` (its variables stop leaking), and a function
//   declared inside a block (its name stops leaking out).
// A file that passes is loaded with "use strict" before its first
// character, on the same line, so every line number stays.
const rawBinding = typeof process.binding === "function" ? process.binding.bind(process) : null;
const VmScript = vm.Script;
// The worker's own calls: the functions on the modules are watched for the site's use.
const { createContext, runInContext, runInNewContext } = vm;
const { setFlagsFromString } = v8;
const InspectorSession = inspector.Session;
// Taken before the site can put its own in its place.
const inspectValue = util.inspect;
const RawFunction = Function;
let acornModule;

// Node's own copy of the acorn parser.
let parsedCount = 0;
function acornParser() {
  if (acornModule !== undefined) return acornModule;
  acornModule = null;
  if (process.env.BRRRTY_JS_TRACE) process.stderr.write("note: the parser was loaded\n");
  try {
    const source = rawBinding && rawBinding("natives")["internal/deps/acorn/acorn/dist/acorn"];
    if (typeof source === "string") {
      const m = { exports: {} };
      new RawFunction("exports", "module", source)(m.exports, m);
      if (typeof m.exports.parse === "function") {
        const parse = m.exports.parse;
        // Counted for `BRRRTY_JS_TRACE`: parsing is most of what looking ahead costs.
        acornModule = {
          parse(text, options) {
            parsedCount++;
            return parse(text, options);
          },
        };
      }
    }
  } catch {
    acornModule = null;
  }
  return acornModule;
}

// The clock, for `BRRRTY_JS_TRACE`: not the one the site's code reads, whose reads are recorded.
const rawNow = globalThis.performance.now.bind(globalThis.performance);

const FUNCTIONS = new Set(["FunctionDeclaration", "FunctionExpression"]);

// Where each `this` that needs a check is in a sloppy script, in order, or
// null when it has something else that strict mode changes in silence.
function strictEdits(ast) {
  const edits = [];
  // Where statements that are an expression start: a `(` there could make
  // a call of the line above.
  const statements = new Set();
  // (node, the node holding it, the key it is held under, whether inside
  // a function that has its own `this`)
  const stack = [[ast, null, "", false]];
  while (stack.length) {
    const [node, parent, key, inFunction] = stack.pop();
    let inside = inFunction;
    switch (node.type) {
      case "ClassDeclaration":
      case "ClassExpression":
        // Strict already, all of it.
        continue;
      case "WithStatement":
        return null;
      case "Identifier":
        if (node.name === "arguments" || node.name === "eval") {
          if (node.name === "arguments" && inFunction && parent.type === "MemberExpression" && key === "object" && !parent.computed && parent.property.name === "length") continue;
          const named =
            parent &&
            !parent.computed &&
            ((parent.type === "MemberExpression" && key === "property") ||
              ((parent.type === "Property" || parent.type === "MethodDefinition" || parent.type === "PropertyDefinition") && key === "key"));
          if (!named) return null;
        }
        continue;
      case "ThisExpression":
        if (inFunction && !(parent.type === "MemberExpression" && key === "object" && !parent.optional)) {
          if (statements.has(node.start)) return null;
          edits.push(node.start);
        }
        continue;
      case "ExpressionStatement":
        statements.add(node.start);
        break;
      case "FunctionDeclaration":
        // Only at the top of a script or of a function's body.
        if (!(parent && (parent.type === "Program" || parent.functionBody === true))) return null;
        inside = true;
        break;
      case "FunctionExpression":
        inside = true;
        break;
      default:
        break;
    }
    if (FUNCTIONS.has(node.type) || node.type === "ArrowFunctionExpression") {
      const body = node.body;
      if (body && body.type === "BlockStatement") {
        // Strict already: nothing in it changes.
        const first = body.body[0];
        if (first && first.type === "ExpressionStatement" && first.directive === "use strict") continue;
        body.functionBody = true;
      }
    }
    for (const k of Object.keys(node)) {
      const child = node[k];
      if (child === null || typeof child !== "object") continue;
      if (Array.isArray(child)) {
        for (let i = child.length - 1; i >= 0; i--) {
          const c = child[i];
          if (c !== null && typeof c === "object" && typeof c.type === "string") stack.push([c, node, k, inside]);
        }
      } else if (typeof child.type === "string") {
        stack.push([child, node, k, inside]);
      }
    }
  }
  return edits.sort((a, b) => a - b);
}

const USE_STRICT = '"use strict";';

// Where "use strict" goes in `source`: at its start, or after a hashbang
// line. The offset, and the line (from 0).
function useStrictAt(source) {
  let at = source.charCodeAt(0) === 0xfeff ? 1 : 0;
  let line = 0;
  if (source.startsWith("#!", at)) {
    const nl = source.indexOf("\n", at);
    at = nl === -1 ? source.length : nl + 1;
    line = 1;
  }
  return [at, line];
}

// `source` with "use strict" ahead of it and a check around each `this`
// at `edits`.
function withUseStrict(source, edits) {
  const [at] = useStrictAt(source);
  let out = `${source.slice(0, at)}${USE_STRICT}`;
  let from = at;
  for (const start of edits) {
    out += `${source.slice(from, start)}${CHECKED_THIS}`;
    from = start + "this".length;
  }
  return out + source.slice(from);
}

// Where each line of `text` begins, as V8 counts lines.
function lineStarts(text) {
  const starts = [0];
  for (const m of text.matchAll(/\r\n|[\n\r\u2028\u2029]/g)) starts.push(m.index + m[0].length);
  return starts;
}

// The files loaded as strict that were written sloppy, each with what was
// put in: by line (from 0), in order, the column it went in at (from 0, as
// the file is written) and its length. Nothing put in has a line end, so
// lines stay as they are.
const strictLines = new Map();

// What `withUseStrict` puts in, for `strictLines`.
function insertions(source, edits) {
  const lines = new Map([[useStrictAt(source)[1], [[0, USE_STRICT.length]]]]);
  const starts = lineStarts(source);
  let line = 0;
  const add = (offset, length) => {
    while (line + 1 < starts.length && starts[line + 1] <= offset) line++;
    if (!lines.has(line)) lines.set(line, []);
    lines.get(line).push([offset - starts[line], length]);
  };
  for (const start of edits) {
    add(start, BEFORE_THIS.length);
    add(start + "this".length, 1);
  }
  return lines;
}

// The column (from 0) the file has where its strict text has `column`, on
// `line` (from 0). A place inside what was put in is where it went in.
function writtenColumn(file, line, column) {
  const put = strictLines.get(file)?.get(line);
  if (put === undefined) return column;
  let shift = 0;
  for (const [at, length] of put) {
    if (column < at + shift) break;
    if (column < at + shift + length) return at;
    shift += length;
  }
  return column - shift;
}

// The files loaded as strict that were written sloppy, by the hash of
// their path (see `pathHash`), each with its strict text until the places
// in it are asked for (see `placesOf`), then with those: where strict mode
// throws an error sloppy mode wouldn't. An error the watcher saw at one of
// them may be strict mode's doing.
const strictified = new Map();

// The places of a file in `strictified`, worked out when the first error in it is seen: that takes
// a parse, and most builds see none. Undefined for another file, null where they can't be told.
function placesOf(hash) {
  let places = strictified.get(hash);
  if (typeof places !== "string") return places;
  try {
    places = strictPlaces(acornParser().parse(places, SCRIPT), places);
  } catch {
    places = null;
  }
  strictified.set(hash, places);
  return places;
}

// Where, in a file loaded as strict, an error may be one only strict mode
// throws:
// - `this`: wherever a property of `this` is read, set or called. In a
//   plain call `this` is `undefined` in strict mode, and the global object
//   as written. And the check around a `this` used as a value.
// - `assign`: wherever a plain `=` (or a `for...in`, `for...of`) assigns to
//   a name. A name nothing declares makes a global as written, and a
//   ReferenceError in strict mode. (`+=`, `++` and the like read the name
//   first, which throws either way.)
// Each place is the whole expression around it, so it errs toward
// counting. `starts` has where each line begins, for the inspector's
// lines and columns.
function strictPlaces(tree, text) {
  const places = { this: [], assign: [], starts: lineStarts(text) };
  const named = (pattern) => {
    switch (pattern && pattern.type) {
      case "Identifier":
        return true;
      case "ArrayPattern":
        return pattern.elements.some(named);
      case "ObjectPattern":
        return pattern.properties.some((q) => named(q.type === "RestElement" ? q.argument : q.value));
      case "AssignmentPattern":
        return named(pattern.left);
      case "RestElement":
        return named(pattern.argument);
      default:
        return false;
    }
  };
  const stack = [[tree, null]];
  while (stack.length) {
    const [node, parent] = stack.pop();
    if (node.type === "MemberExpression" && node.object && node.object.type === "ThisExpression") {
      const around = parent || node;
      places.this.push(around.start, around.end);
    } else if (node.type === "ConditionalExpression" && text.startsWith(CHECKED_THIS, node.start - 1)) {
      places.this.push(node.start, node.end);
    } else if (node.type === "AssignmentExpression" && node.operator === "=" && named(node.left)) {
      places.assign.push(node.start, node.end);
    } else if ((node.type === "ForInStatement" || node.type === "ForOfStatement") && named(node.left)) {
      places.assign.push(node.start, node.body ? node.body.start : node.end);
    }
    for (const k of Object.keys(node)) {
      const child = node[k];
      if (child === null || typeof child !== "object") continue;
      if (Array.isArray(child)) {
        for (const c of child) if (c !== null && typeof c === "object" && typeof c.type === "string") stack.push([c, node]);
      } else if (typeof child.type === "string") {
        stack.push([child, node]);
      }
    }
  }
  return places;
}

// Whether the inspector's (line, column) is in one of `ranges` (starts
// and ends, flat).
function inPlaces(places, ranges, line, column) {
  if (line < 0 || line >= places.starts.length) return true;
  const at = places.starts[line] + column;
  for (let i = 0; i < ranges.length; i += 2) {
    if (at >= ranges[i] && at <= ranges[i + 1]) return true;
  }
  return false;
}
// Whether the watcher is there to see what strict mode makes loud: set
// before the first file loads.
let canStrictify = false;

function pathHash(file) {
  let h = 0x811c9dc5;
  for (let i = 0; i < file.length; i++) {
    h ^= file.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h | 0;
}

// Only for the functions the config gave as it loaded, before there was a page. One made later may
// hold what an earlier call was given, such as a list in an order that isn't kept: its constants are
// then the same in every call of it, but it isn't the function the build should have.
luxonPrint = luxonText;
outerHelpers = (fn, names, top, inside) => (handleOf.get(top) < configHandles ? helpersAround(fn, names, inside) : null);
isGlobalTo = meansGlobal;
nunjucksSafeString = siteSafeString;
outerKept = (fn, top) => (handleOf.get(top) < configHandles ? keptAround(fn) : null);
outputFolder = () => resolvedConfig("directories").output;

const SCRIPT = { ecmaVersion: "latest", sourceType: "script", allowReturnOutsideFunction: true, allowHashBang: true };

// --- What parsing a file found, kept from one build to the next. ---
//
// Parsing the config's files is a good part of loading a config with plugins, and they seldom
// change. Each entry is by the hash of the file's whole text, and has what has been asked of it:
// - `e`: `strictEdits`, and `c`: whether V8 then compiles it;
// - `r`: `sureLoads`, and `f`: `sureFunction`.
const memoFs = {
  read: fs.readFileSync,
  write: fs.writeFileSync,
  rename: fs.renameSync,
  mkdir: fs.mkdirSync,
};
let keptFound = null;
const usedFound = new Map();
let foundNew = false;

// The entry of a file with this text, parsed as a module or a script.
function found(source, module = false) {
  const key = (module ? "m" : "s") + nodeCrypto.createHash("sha1").update(source).digest("base64");
  let entry = usedFound.get(key);
  if (entry !== undefined) return entry;
  if (keptFound === null) {
    keptFound = {};
    try {
      const kept = JSON.parse(memoFs.read(memoFile, "utf8"));
      if (kept?.stamp === memoStamp && isObject(kept.files)) keptFound = kept.files;
    } catch {
      // None yet, or not one that can be read.
    }
  }
  entry = Object.hasOwn(keptFound, key) && fits(keptFound[key], source) ? keptFound[key] : {};
  usedFound.set(key, entry);
  return entry;
}

// Whether a kept entry can be of `source`: every place it says has a `this` is one.
function fits(entry, source) {
  if (!isObject(entry)) return false;
  const { e, r } = entry;
  if (r !== undefined && !(Array.isArray(r) && r.every((name) => typeof name === "string"))) return false;
  return e === undefined || e === null || (Array.isArray(e) && e.every((at) => Number.isInteger(at) && source.startsWith("this", at)));
}

// Keep the entries of the files this build looked at, if one has something new.
function keepFound() {
  if (!foundNew || memoFile === undefined) return;
  foundNew = false;
  try {
    memoFs.mkdir(path.dirname(memoFile), { recursive: true });
    const partial = `${memoFile}.${process.pid}`;
    memoFs.write(partial, JSON.stringify({ stamp: memoStamp, files: Object.fromEntries(usedFound) }));
    memoFs.rename(partial, memoFile);
  } catch {
    // The next build parses again.
  }
}

// `entry[field]`, made the first time.
function keptOr(entry, field, make) {
  if (entry[field] === undefined) {
    entry[field] = make();
    foundNew = true;
  }
  return entry[field];
}

// Sloppy CommonJS source as strict, from its syntax tree (`parse` gives it): the text and what was
// put in, or null when it must stay as written. Throws when it doesn't parse.
function strictText(source, parse) {
  const entry = found(source);
  if (entry.c === false) return null;
  const edits = keptOr(entry, "e", () => strictEdits(parse()));
  if (edits === null) return null;
  try {
    const strict = withUseStrict(source, edits);
    // It must still be a program to V8, as Node wraps it. Acorn isn't asked too: that parses
    // the whole file again.
    keptOr(entry, "c", () => {
      const at = strict.indexOf('"use strict";');
      new VmScript(`${strict.slice(0, at)}(function (exports, require, module, __filename, __dirname) {${strict.slice(at)}\n})`);
      return true;
    });
    return { strict, edits };
  } catch {
    keptOr(entry, "c", () => false);
    return null;
  }
}

// What `lookAhead` found of the files it parsed, by path, for `asStrict`:
// each is parsed once.
const lookedAt = new Map();

// Sloppy CommonJS source as strict, when that changes nothing in silence
// (see above); null when it must stay as written.
function asStrict(source, file) {
  if (!canStrictify || noStrictify || tooLarge(source, file)) return null;
  const acorn = acornParser();
  if (acorn === null) return null;
  try {
    const known = lookedAt.get(file);
    lookedAt.delete(file);
    const made = known !== undefined && known.source === source ? known.made : strictText(source, () => acorn.parse(source, SCRIPT));
    if (made === null) return null;
    const { strict, edits } = made;
    if (typeof file === "string") {
      strictified.set(pathHash(file), strict);
      strictLines.set(file, insertions(source, edits));
    } else if (edits.length > 0) {
      // Nothing to look its errors up by.
      return null;
    }
    if (edits.length > 0) thisChecked = true;
    return strict;
  } catch {
    return null;
  }
}

// --- What the config is sure to load, looked at before it loads. ---
//
// One file that can't run as strict makes the build walk. Files that
// loaded as strict before it gain nothing then, but an error only strict
// mode throws, in one of them, still sends the build back: after pages
// were rendered, if it comes in one of their calls. So the files the
// config always loads are looked at first, following each `require` and
// `import` that runs whenever its file does. Where one of them rules out
// freezing, nothing loads as strict, and the watcher isn't needed.
// Only time depends on this: what it misses (a `require` with a computed
// name, a data file) is seen as it loads.
const MOST_LOOKED_AT = 2000;

// Ask `see` about each node of a syntax tree that runs whenever its file does (not one in a
// function, a branch or a loop). Where it says true, nothing inside the node is asked about.
function eachSure(tree, see) {
  const visit = (node) => {
    if (node === null || typeof node !== "object") return;
    if (Array.isArray(node)) {
      for (const n of node) visit(n);
      return;
    }
    if (typeof node.type !== "string" || see(node)) return;
    switch (node.type) {
      case "FunctionDeclaration":
      case "FunctionExpression":
      case "ArrowFunctionExpression":
      case "ClassDeclaration":
      case "ClassExpression":
      case "ForStatement":
      case "ForInStatement":
      case "ForOfStatement":
      case "WhileStatement":
      case "DoWhileStatement":
      case "SwitchStatement":
      case "LabeledStatement":
      case "AssignmentPattern":
      case "ChainExpression":
        return;
      case "IfStatement":
      case "ConditionalExpression":
        visit(node.test);
        return;
      case "LogicalExpression":
        visit(node.left);
        return;
      case "TryStatement":
        visit(node.block);
        return;
      default:
        break;
    }
    for (const k of Object.keys(node)) visit(node[k]);
  };
  visit(tree.body);
}

// The files a syntax tree is sure to load, in order: each `import` and `export ... from`, and
// each `require("...")` that always runs.
function sureLoads(tree) {
  const found = [];
  eachSure(tree, (node) => {
    switch (node.type) {
      case "ImportDeclaration":
      case "ExportAllDeclaration":
        found.push(node.source.value);
        return true;
      case "ExportNamedDeclaration":
        if (!node.source) return false;
        found.push(node.source.value);
        return true;
      case "CallExpression": {
        const [arg] = node.arguments;
        if (node.callee.type !== "Identifier" || node.callee.name !== "require" || !arg || arg.type !== "Literal" || typeof arg.value !== "string") return false;
        found.push(arg.value);
        return true;
      }
      default:
        return false;
    }
  });
  return found;
}

// Text that may make a function from text.
const MAKES_FUNCTION = /\bFunction\s*\(/;

// Whether a syntax tree is sure to make a function from text that the worker can't vouch for (see
// `harmlessBody`): it has parameters, or a body that says neither.
function sureFunction(tree) {
  let found = false;
  eachSure(tree, (node) => {
    if ((node.type === "NewExpression" || node.type === "CallExpression") && node.callee.type === "Identifier" && node.callee.name === "Function") {
      const args = node.arguments;
      if (args.some((a) => a.type === "SpreadElement")) return found;
      if (args.length > 1 || (args.length === 1 && typeof args[0].value === "string" && !harmlessBody(args[0].value))) found = true;
    }
    return found;
  });
  return found;
}

// The same read off the text, for the files that are strict as written and
// so aren't parsed otherwise. It may take a comment for code: `isSure` asks
// the parser before anything is decided by it.
const IMPORTS = /(?:^|;)[ \t]*(?:import|export)\b(?:[^'"`;()]*?\bfrom)?\s*(['"])([^'"\n]+)\1/gm;
const REQUIRES = /(?:^|;)(?:(?:const|let|var)\s[^=\n;]*=\s*)?(?:[\w$.]+\()?require\(\s*(['"])([^'"\n]+)\1\s*\)/gm;

function isSure(step) {
  for (let s = step; s.from !== null; s = s.from) {
    const { source, module, parsed } = s.from;
    if (parsed) continue;
    try {
      const loads = keptOr(found(source, module), "r", () => sureLoads(acornParser().parse(source, module ? { ...SCRIPT, sourceType: "module" } : SCRIPT)));
      if (!loads.includes(s.name)) return false;
    } catch {
      return false;
    }
  }
  return true;
}

// Whether a folder's `.js` files are ES modules, by the nearest package.json.
const moduleFolders = new Map();
function moduleFolder(dir) {
  let is = moduleFolders.get(dir);
  if (is !== undefined) return is;
  const up = path.dirname(dir);
  let text = null;
  try {
    const file = path.join(dir, "package.json");
    if (statRaw(file, { throwIfNoEntry: false }) !== undefined) text = readFileRaw(file, "utf8");
  } catch {
    // Not a file that can be read.
  }
  if (text !== null) {
    try {
      is = JSON.parse(text).type === "module";
    } catch {
      is = false;
    }
  } else {
    is = up !== dir && path.basename(dir) !== "node_modules" && moduleFolder(up);
  }
  moduleFolders.set(dir, is);
  return is;
}

// What strict mode may change in silence and the text can show. Looser than `strictEdits`, which
// has the last word: a comment may have one of them. A function in a block isn't seen here.
const MAY_DIFFER = /\b(?:arguments|eval)\b|\bwith\s*\(/;
// A package's file this large isn't parsed where the text says it may differ: that takes longer
// than most builds, and nearly always finds that it does. (Not the site's own files: one may be
// data, which is worth freezing.) To walk is always right.
const LARGE = 1 << 20;
const PACKAGE_FILE = /[\\/]node_modules[\\/]/;
function tooLarge(source, file) {
  return source.length > LARGE && typeof file === "string" && PACKAGE_FILE.test(file) && MAY_DIFFER.test(source);
}
// `REQUIRES` for a file that isn't strict: these often load several files in one `var`. The calls are
// found first, then what is before each on its line: one pattern for both takes twenty times as long.
const CALLS_REQUIRE = /require\(\s*(['"])([^'"\n]+)\1\s*\)/g;
const BEFORE_REQUIRE = /(?:^|[\n;,])[ \t]*(?:(?:const|let|var)\s+)?(?:[^=\n;,(]*=\s*)?(?:[\w$.]+\()?$/;
function sloppyRequires(source) {
  const names = [];
  for (const m of source.matchAll(CALLS_REQUIRE)) {
    if (BEFORE_REQUIRE.test(source.slice(Math.max(0, m.index - 200), m.index))) names.push(m[2]);
  }
  return names;
}

let lookedAhead = false;
function lookAhead(config) {
  if (walkOnly || noStrictify || unprovable !== null || launched === null || acornParser() === null) return;
  const texts = new Map();
  const trees = new Map();
  const textOf = (file) => {
    let text = texts.get(file);
    if (text === undefined) texts.set(file, (text = readFileRaw(file, "utf8")));
    return text;
  };
  const treeOf = (file, source, module = false) => {
    let tree = trees.get(file);
    if (tree === undefined) trees.set(file, (tree = acornParser().parse(source, module ? { ...SCRIPT, sourceType: "module" } : SCRIPT)));
    return tree;
  };
  const rulesOut = (step, why = "has code that strict mode changes") => {
    if (isSure(step)) cantVouch(`${relFile(step.file)} is not in strict mode, and ${why}`);
    return [];
  };
  // First by the text alone, which takes a small part of the time parsing does. Most sites that walk
  // have a file whose text shows why, and then nothing the other files hold matters.
  const makers = [];
  const noteMaker = (step, source) => {
    if (MAKES_FUNCTION.test(source) && !(source.length > LARGE && PACKAGE_FILE.test(step.file))) makers.push(step);
  };
  const loadsOf = (file, source) => keptOr(found(source), "r", () => sureLoads(treeOf(file, source)));
  followLoads(config, textOf, (step, source) => {
    const names = sloppyRequires(source);
    if (!MAY_DIFFER.test(source)) return names;
    if (tooLarge(source, step.file)) return rulesOut(step, "is too large to look through for code that strict mode changes");
    if (keptOr(found(source), "e", () => strictEdits(treeOf(step.file, source))) === null) return rulesOut(step);
    step.parsed = true;
    return loadsOf(step.file, source);
  }, noteMaker);
  // A file that makes a function from text makes the build walk too, and only one whose text has
  // `Function(` can: those are parsed before the rest.
  for (const step of makers) {
    if (unprovable !== null) break;
    try {
      const makes = keptOr(found(step.source, step.module), "f", () => sureFunction(treeOf(step.file, step.source, step.module)));
      if (makes && isSure(step)) cantVouch(FUNCTION_FROM_TEXT);
    } catch {
      // It doesn't parse.
    }
  }
  if (unprovable === null) {
    followLoads(config, textOf, (step, source) => {
      if (tooLarge(source, step.file)) return [];
      const made = strictText(source, () => treeOf(step.file, source));
      if (made === null) return rulesOut(step);
      lookedAt.set(step.file, { source, made });
      step.parsed = true;
      return loadsOf(step.file, source);
    });
  }
  if (unprovable === null) return;
  lookedAt.clear();
  if (watcher !== null) stopWatcher();
}

// What `resolveFrom` needs to find the file of an `import`, which may be another than a `require`
// finds. Undefined on older Nodes, which can't be asked.
function importConditions() {
  if (!String(nodeModule._resolveFilename).includes("conditions")) return undefined;
  return { conditions: new Set(["node", "import", "module-sync", "node-addons"]) };
}

// The file that `name` is in `file`. Throws when there is none.
function resolveFrom(file, name, conditions) {
  // Asked directly: `require.resolve` drops the conditions once hooks are registered.
  const parent = { id: file, filename: file, paths: nodeModule._nodeModulePaths(path.dirname(file)) };
  return nodeModule._resolveFilename(name, parent, false, conditions);
}

// The same for an `import` of a package on a Node whose `require.resolve` takes no conditions: what
// its `exports` names for the path as written. Throws for a pattern (`./*`) only `import` may use.
function resolveImport(file, name) {
  const [, pkg, rest] = /^((?:@[^/]+\/)?[^/]+)(.*)$/.exec(name) ?? [];
  const folder = (nodeModule._nodeModulePaths(path.dirname(file)) ?? [])
    .map((at) => path.join(at, pkg ?? ""))
    .find((at) => fs.existsSync(path.join(at, "package.json")));
  if (pkg !== undefined && folder !== undefined) {
    const { exports } = JSON.parse(readFileRaw(path.join(folder, "package.json"), "utf8"));
    const paths = isObject(exports) && !Array.isArray(exports) && Object.keys(exports).some((k) => k.startsWith("."));
    const pick = (to) => {
      if (!isObject(to) || Array.isArray(to)) return to;
      for (const [condition, then] of Object.entries(to)) {
        if (!["node", "import", "node-addons", "default"].includes(condition)) continue;
        const found = pick(then);
        if (found !== undefined) return found;
      }
      return undefined;
    };
    const found = pick(paths ? exports[`.${rest}`] : rest === "" ? exports : undefined);
    if (typeof found === "string") return path.join(folder, found);
  }
  return resolveFrom(file, name, undefined);
}

// Go through the files the config is sure to load, in the order they load, until one rules out
// freezing. `sloppy` is asked about each that isn't strict as written: what it loads. `each`, where
// given, is told of every file first.
function followLoads(config, textOf, sloppy, each) {
  const importing = importConditions();
  const seen = new Set();
  // Next to look at is the last one, so files come in the order they load.
  let left;
  try {
    left = [{ file: fs.realpathSync(config), name: null, from: null }];
  } catch {
    return;
  }
  while (left.length > 0 && seen.size < MOST_LOOKED_AT && unprovable === null) {
    const step = left.pop();
    const { file } = step;
    if (seen.has(file)) continue;
    seen.add(file);
    let names;
    try {
      if (UNSEEN_BUILTINS.has(file)) {
        if (isSure(step)) sawStrict(`the site's code loads ${file}`);
        continue;
      }
      const ext = path.extname(file);
      if (ext !== ".js" && ext !== ".cjs" && ext !== ".mjs") continue;
      const source = textOf(file);
      step.source = source;
      step.module = ext === ".mjs" || (ext === ".js" && moduleFolder(path.dirname(file)));
      step.parsed = false;
      each?.(step, source);
      if (step.module) {
        names = Array.from(source.matchAll(IMPORTS), (m) => m[2]);
      } else if (isStrictSource(source)) {
        names = Array.from(source.matchAll(REQUIRES), (m) => m[2]);
      } else {
        // An ES module that doesn't say so doesn't parse here, and is left alone.
        names = sloppy(step, source);
      }
    } catch {
      continue;
    }
    for (const name of names.reverse()) {
      const builtin = name.startsWith("node:") ? name : `node:${name}`;
      if (UNSEEN_BUILTINS.has(builtin)) {
        left.push({ file: builtin, name, from: step });
        continue;
      }
      if (nodeModule.isBuiltin(name) || (step.module && importing === undefined && !name.startsWith("."))) continue;
      try {
        left.push({ file: resolveFrom(file, name, step.module ? importing : undefined), name, from: step });
      } catch {
        // Not there: the config's own load says so, if it gets to it.
      }
    }
  }
}

// The worker's stand-in for `Module.prototype._compile`, when it has one:
// its frame is left out of the stack traces the site's code reads.
let compileStandIn = null;

// Builtin modules that run code the worker can't see, or change how
// JavaScript runs, and whose functions aren't watched: loading one counts.
// `node:vm`, `node:v8` and `node:inspector` do nothing until one of their
// functions is used, and each of those is watched (below), so loading them,
// as 11ty's core does, doesn't count.
const UNSEEN_BUILTINS = new Set(["node:inspector/promises", "node:repl", "node:wasi"]);
const STRICT_FORMATS = new Set(["module", "json", "builtin", "wasm", "module-typescript"]);

// nanoid (3.1 to 5) cuts its ids from a pool of random bytes that it fills for 128 of them at a
// time, so which bytes an id gets depends on the ids made before it: to the order check a function
// that keeps state, though no build gives the same id twice. Here each id draws bytes of its own,
// in a buffer of its own, as nanoid 6 does. That is told by the text, which keeps its length, so
// that places in stack traces stay.
const NANOID_FILE = /[\\/]node_modules[\\/]nanoid[\\/]index\.c?js$/;
const NANOID_POOL = [
  ["POOL_SIZE_MULTIPLIER = 128\n", "POOL_SIZE_MULTIPLIER = 1  \n"],
  ["if (!pool || pool.length < bytes) {", "if (true  || pool.length < bytes) {"],
];
function withoutPool(file, source) {
  if (typeof file !== "string" || typeof source !== "string" || !NANOID_FILE.test(file)) return source;
  const once = (text) => source.split(text).length === 2;
  if (!once("pool = Buffer.allocUnsafe(bytes * POOL_SIZE_MULTIPLIER)\n") || !NANOID_POOL.every(([written]) => once(written))) return source;
  return NANOID_POOL.reduce((text, [written, ours]) => text.replace(written, ours), source);
}

{
  // Every CommonJS file is compiled here: one that is imported, source compiled by hand
  // (`module._compile`), and what a require hook gives.
  // Under the walk every file runs as written, and nothing stands in.
  const compile = nodeModule.prototype._compile;
  if (typeof compile === "function" && !walkOnly && loadHooks) {
    compileStandIn = function (content, ...rest) {
      const written = content;
      // Node compiles an ES module that is required here too, and says so: it is strict.
      if (unprovable === null && typeof content === "string" && rest[1] !== "module" && !isStrictSource(content)) {
        const strict = asStrict(content, typeof rest[0] === "string" ? rest[0] : null);
        if (strict !== null) {
          content = strict;
        } else {
          cantVouch(`${typeof rest[0] === "string" ? relFile(rest[0]) : "a script"} is not in strict mode, and has code that strict mode changes`);
        }
      }
      navigationText(rest[0], written, content);
      imageText(rest[0], written, content);
      const result = compile.call(this, withoutPool(rest[0], content), ...rest);
      navigationCompiled(this, rest[0], content);
      imageCompiled(this, rest[0]);
      windowsCompiled(this, rest[0]);
      webcCompiled(this, rest[0]);
      return result;
    };
    Object.defineProperty(compileStandIn, "name", { value: compile.name, configurable: true });
    Object.defineProperty(compileStandIn, "length", { value: compile.length, configurable: true });
    nodeModule.prototype._compile = disguise(compileStandIn, compile);
  } else if (typeof compile === "function") {
    // Under the walk, and on a Node without load hooks, nothing else is changed: the worker only learns
    // which files ran.
    compileStandIn = function (content, ...rest) {
      navigationText(rest[0], content, content);
      imageText(rest[0], content, content);
      const result = compile.call(this, withoutPool(rest[0], content), ...rest);
      navigationCompiled(this, rest[0], content);
      imageCompiled(this, rest[0]);
      windowsCompiled(this, rest[0]);
      webcCompiled(this, rest[0]);
      return result;
    };
    Object.defineProperty(compileStandIn, "name", { value: compile.name, configurable: true });
    Object.defineProperty(compileStandIn, "length", { value: compile.length, configurable: true });
    nodeModule.prototype._compile = disguise(compileStandIn, compile);
  }
}
if (loadHooks) {
  nodeModule.registerHooks({
    resolve(specifier, context, nextResolve) {
      const r = nextResolve(specifier, context);
      if (r && typeof r.url === "string" && UNSEEN_BUILTINS.has(r.url)) {
        sawStrict(`the site's code loads ${r.url}`);
      }
      return r;
    },
    load(url, context, nextLoad) {
      if (url.startsWith("file:")) {
        note(url.split("?")[0]);
        loadedModules.add(fileURLToPath(url.split("?")[0]));
      }
      let r = watchImageModule(url, nextLoad(url, context));
      if (r && r.format === "module" && r.source && url.startsWith("file:") && NANOID_FILE.test(url)) {
        r = { ...r, source: withoutPool(url, typeof r.source === "string" ? r.source : Buffer.from(r.source).toString("utf8")) };
      }
      // Once there is a reason not to freeze, the data's values are walked, and rewriting
      // more files as strict would only make them slow to load.
      if (!walkOnly && unprovable === null) {
        try {
          const format = r && r.format;
          if (!STRICT_FORMATS.has(format)) {
            let source = r && r.source;
            if (source === null || source === undefined) {
              source = url.startsWith("file:") ? readFileRaw(fileURLToPath(url.split("?")[0]), "utf8") : null;
            } else if (typeof source !== "string") {
              source = Buffer.from(source.buffer ? new Uint8Array(source.buffer, source.byteOffset, source.byteLength) : source).toString("utf8");
            }
            if (typeof source !== "string" || !isStrictSource(source)) {
              const file = url.startsWith("file:") ? fileURLToPath(url.split("?")[0]) : null;
              const strict = typeof source === "string" && file !== null ? asStrict(source, file) : null;
              if (strict !== null) {
                navigationText(file, source, strict);
                imageText(file, source, strict);
                return { ...r, source: strict };
              }
              cantVouch(`${file !== null ? relFile(file) : url} is not in strict mode, and has code that strict mode changes`);
            }
          }
        } catch {
          cantVouch(`${url} can't be read to see whether it is in strict mode`);
        }
      }
      return r;
    },
  });
  // Hooks the site's code adds itself may hand Node source the worker
  // never sees.
  for (const name of ["registerHooks", "register"]) {
    const original = nodeModule[name];
    if (typeof original !== "function") continue;
    nodeModule[name] = disguise(function (...args) {
      sawStrict("the site's code adds module hooks of its own");
      return original.apply(this, args);
    }, original);
  }
  // The same modules reached without a `require` or an `import`.
  if (typeof process.getBuiltinModule === "function") {
    const original = process.getBuiltinModule;
    const names = new Set([...UNSEEN_BUILTINS].flatMap((u) => [u, u.slice("node:".length)]));
    if (!walkOnly) {
      const standIn = {
        getBuiltinModule(id) {
          if (typeof id === "string" && names.has(id)) sawStrict(`the site's code loads ${id.startsWith("node:") ? id : `node:${id}`}`);
          return original.apply(this, arguments);
        },
      }.getBuiltinModule;
      process.getBuiltinModule = disguise(standIn, original);
      // However the site's code came by one of them, using it is seen.
      // (`repl` and `wasi` warn when they load, so they are left to their
      // names.)
      for (const id of ["node:vm", "node:v8", "node:inspector"]) {
        let mod;
        try {
          mod = original.call(process, id);
        } catch {
          continue;
        }
        if (mod === null || typeof mod !== "object") continue;
        for (const k of Object.keys(mod)) {
          const d = ownDescriptor(mod, k);
          if (!d || typeof d.value !== "function" || (!d.writable && !d.configurable)) continue;
          const use = () => sawStrict(`the site's code uses ${id} (\`${k}\`)`);
          const standIn = new Proxy(d.value, {
            // Asking for `vm.Script`'s parent is a way to the class it extends.
            ...(id === "node:vm" && k === "Script"
              ? {
                  getPrototypeOf(t) {
                    use();
                    return Reflect.getPrototypeOf(t);
                  },
                }
              : {}),
            apply(t, self, args) {
              use();
              return Reflect.apply(t, self, args);
            },
            construct(t, args, newTarget) {
              use();
              return Reflect.construct(t, args, newTarget === standIn ? t : newTarget);
            },
          });
          try {
            // `vm.Script` extends a class of Node's own that compiles too: reaching
            // for it counts.
            const parent = Object.getPrototypeOf(d.value);
            if (id === "node:vm" && k === "Script" && parent !== Function.prototype) {
              defineProperty(parent.prototype, "constructor", {
                configurable: true,
                enumerable: false,
                get() {
                  use();
                  return parent;
                },
              });
            }
            // A class is also reached through its own instances' `constructor`.
            const proto = d.value.prototype;
            if (proto && ownDescriptor(proto, "constructor")?.value === d.value) {
              defineProperty(proto, "constructor", { ...ownDescriptor(proto, "constructor"), value: standIn });
            }
            defineProperty(mod, k, { ...d, value: disguise(standIn, d.value) });
          } catch {
            // Left as it is.
          }
        }
      }
    }
  }
  nodeModule.syncBuiltinESMExports();
}

// `new Function(...args)` in the site's code: without the `with` of an ejs template where it can go
// (see `with_locals.mjs`).
const makeWithoutWith = withLocalsCompiler(
  acornParser,
  RawFunction,
  (data) => data === S().liveRoot?.view || (!utilTypes.isProxy(data) && Object.getPrototypeOf(data) === null),
  () => {
    if (process.env.BRRRTY_JS_TRACE) process.stderr.write("note: a template function runs without its `with`\n");
  },
);
function functionFromText(args) {
  const real = Reflect.construct(RawFunction, args);
  const made = makeWithoutWith(args, real);
  if (made === null) return real;
  for (const k of ["name", "length"]) defineProperty(made, k, ownDescriptor(real, k));
  return disguise(made, real);
}

// Why, when a function made from text makes the build walk.
const FUNCTION_FROM_TEXT = "the site's code makes a function from text (`new Function`)";

// Whether a function's body, made from text with no parameters, is one the worker vouches for.
function harmlessBody(body) {
  return /^\s*return this;?\s*$/.test(body) || isStrictSource(body);
}

// `eval` and the function constructors make code from text. Under the
// walk only `new Function` has a stand-in.
if (!walkOnly) {
  const realEval = globalThis.eval;
  defineProperty(globalThis, "eval", {
    get() {
      cantVouch("the site's code uses `eval`");
      return realEval;
    },
    set(v) {
      defineProperty(globalThis, "eval", { value: v, writable: true, configurable: true, enumerable: false });
    },
    configurable: true,
    enumerable: false,
  });
  // `Function("return this")()` is how old libraries find the global
  // object: it writes nothing. A body that starts with "use strict" is
  // strict. Either only when the body is all there is: parameters are
  // code too (`Function("a = sloppy()", "return this")`). The body is
  // made text once, here, so what is checked is what is compiled.
  const harmless = (args) => args.length === 0 || (args.length === 1 && harmlessBody(args[0]));
  const asText = (args) => (args.length === 1 ? [`${args[0]}`] : args);
  const guard = (ctor) => {
    const standIn = new Proxy(ctor, {
      apply(t, self, args) {
        args = asText(args);
        if (!harmless(args)) cantVouch(FUNCTION_FROM_TEXT);
        return Reflect.apply(t, self, args);
      },
      construct(t, args, newTarget) {
        args = asText(args);
        if (!harmless(args)) cantVouch(FUNCTION_FROM_TEXT);
        return t === RawFunction && newTarget === standIn ? functionFromText(args) : Reflect.construct(t, args, newTarget);
      },
    });
    return disguise(standIn, ctor);
  };
  const guardedFunction = guard(Function);
  for (const sample of [function () {}, async function () {}, function* () {}, async function* () {}]) {
    const proto = Object.getPrototypeOf(sample);
    const ctor = proto.constructor;
    const d = ownDescriptor(proto, "constructor");
    defineProperty(proto, "constructor", { ...d, value: ctor === Function ? guardedFunction : guard(ctor) });
  }
  globalThis.Function = guardedFunction;
  for (const name of ["dlopen", "binding", "_linkedBinding"]) {
    const original = process[name];
    if (typeof original !== "function") continue;
    process[name] = disguise(function (...args) {
      // The addons of sharp (eleventy-img loads it on its first image) and lightningcss (Sass
      // and CSS plugins load it with the config) only compute on the buffers and options they
      // are handed, so the worker can vouch for them; any other addon, or another path to
      // Node's internals, still makes the build run again.
      if (name === "dlopen" && typeof args[1] === "string" && VOUCHED_ADDONS.some((a) => a.test(args[1]))) {
        return original.apply(this, args);
      }
      indexes.blind = true;
      sawStrict(name === "dlopen" ? "the site's code loads a native addon" : "the site's code reaches into Node's internals");
      return original.apply(this, args);
    }, original);
  }
} else {
  // Only for `functionFromText`. A function, not a proxy, so `instanceof Function` stays fast.
  const standIn = function (...args) {
    if (new.target === undefined) return Reflect.apply(RawFunction, undefined, args);
    return new.target === standIn ? functionFromText(args) : Reflect.construct(RawFunction, args, new.target);
  };
  defineProperty(standIn, "name", ownDescriptor(RawFunction, "name"));
  defineProperty(standIn, "length", ownDescriptor(RawFunction, "length"));
  defineProperty(standIn, "prototype", { value: RawFunction.prototype, writable: false });
  defineProperty(RawFunction.prototype, "constructor", { ...ownDescriptor(RawFunction.prototype, "constructor"), value: disguise(standIn, RawFunction) });
  globalThis.Function = standIn;
}

const VOUCHED_ADDONS = [
  /[\\/]node_modules[\\/](?:@img[\\/]sharp-(?!libvips)[^\\/]+|sharp)[\\/](?:.*[\\/])?[^\\/]*\.node$/,
  /[\\/]node_modules[\\/]lightningcss(?:-[^\\/]+)?[\\/](?:.*[\\/])?lightningcss\.[^\\/]*\.node$/,
];

function allLoaded() {
  if (!loadHooks && !scriptsLoaded()) return null;
  return [...new Set([...loadedModules, ...Object.keys(requireHere.cache)])].filter((f) => path.isAbsolute(f)).sort();
}

// Before Node 22.15 no hook sees a module load, but V8 knows every script it still holds, and Node
// keeps each module: the inspector lists them when asked, so nothing runs slower for it. JSON is no
// script: it is in the `require` cache, or `wrap` noted it. False where this Node has no inspector
// to ask.
function scriptsLoaded() {
  const started = rawNow();
  let session;
  try {
    session = new InspectorSession();
    session.connect();
    session.on("Debugger.scriptParsed", ({ params: { url } }) => {
      if (url.startsWith("file:")) loadedModules.add(fileURLToPath(url.split("?")[0]));
      else if (path.isAbsolute(url)) loadedModules.add(url);
    });
    let failed = null;
    session.post("Debugger.enable", (e) => (failed = e));
    session.post("Debugger.disable");
    if (process.env.BRRRTY_JS_TRACE) process.stderr.write(`note: the inspector listed the loaded scripts in ${Math.round(rawNow() - started)} ms\n`);
    return failed === null;
  } catch {
    return false;
  } finally {
    session?.disconnect();
  }
}

function allReads() {
  for (const key of Object.keys(requireHere.cache)) note(key);
  return [...reads].sort();
}

// --- Decoding values Brrrty sends (see `wire.rs`). ---

const handles = [];
const handleOf = new Map();
// How many functions the data files' values gave: one numbered from here
// on was made by a call.
let loadHandles = Infinity;
// Set when a reply mentions a function a call made.


// The lists and objects Brrrty defined (`def`), by id: the data pages
// share. A request refers to them (`{"$R": id}`), so each is one object
// however many pages hold it.
let objects = [];
let nextObject = 0;
// The id of each list and object among them, so a reply gives one back by
// id (see `refHook`). `objects` keeps them all, so these needn't be weak, which would cost several
// times as much for every object in a large value.
let idOf = new Map();
refHook = (v) => {
  const id = idOf.get(v);
  if (id === undefined || objects[id] === undefined) return -1;
  // The site may have changed one of its own since Brrrty got its copy.
  const copy = sitesOwn.get(v);
  return copy === undefined || copies(copy, v, new Map()) ? id : -1;
};
let defProblem = null;

// An object Brrrty can't answer every question about: `collections` when
// the site's config may add collections (`missing`: a name it doesn't have
// is a trap) or when 11ty's order of its names isn't known (`list`: listing
// them is a trap). Reads give watched values, writes are noted, as the
// membrane does.
//
// With `decoyed`, the proxy's own target is a decoy, not the object: `util.inspect` looks past a
// proxy's traps at its target, and would show the object without the missing name. It reads the target's
// `Symbol.toStringTag` first, whatever its options, and nothing else reaches the decoy's.
const guardTarget = new WeakMap();
const guardedAs = new WeakMap();

function guarded(o, c, decoyed = false, see = watch, read = null) {
  const absent = (k) => typeof k === "string" && c.missing && !Object.prototype.hasOwnProperty.call(o, k) && !(k in Object.prototype);
  const refuseAbsent = (k) => {
    if (absent(k)) throw refuse(String(c.missing).replaceAll("{key}", k));
  };
  const decoy = Object.create(Object.getPrototypeOf(o), {
    [Symbol.toStringTag]: {
      get() {
        throw refuse(String(c.list || c.missing));
      },
      configurable: true,
    },
  });
  const p = new Proxy(decoyed ? decoy : o, {
    get(_t, k, r) {
      refuseAbsent(k);
      read?.(k);
      return see(Reflect.get(o, k, r));
    },
    has(_t, k) {
      refuseAbsent(k);
      return Reflect.has(o, k);
    },
    ownKeys() {
      if (c.list) throw refuse(String(c.list));
      return Reflect.ownKeys(o);
    },
    // `Object.hasOwn`, `hasOwnProperty` and `propertyIsEnumerable` ask here.
    getOwnPropertyDescriptor(_t, k) {
      refuseAbsent(k);
      const d = reflectOwnDescriptor(o, k);
      read?.(k);
      if (d && "value" in d && d.configurable) d.value = see(d.value);
      return d;
    },
    set(_t, k, v) {
      noteWrite();
      return Reflect.set(o, k, unwrapProxy(v));
    },
    defineProperty(_t, k, d) {
      noteWrite();
      return Reflect.defineProperty(o, k, d);
    },
    deleteProperty(_t, k) {
      noteWrite();
      return Reflect.deleteProperty(o, k);
    },
    preventExtensions(t) {
      noteWrite();
      return t === o && Reflect.preventExtensions(o);
    },
  });
  guardTarget.set(p, o);
  guardedAs.set(p, { c, decoyed });
  return p;
}

// Before setting the dotted `key` of a page's data: an object on the way
// that pages share is replaced, in this page's data, by a copy of it, as
// 11ty's merge gives every page its own copy of a plain object.
function ownPath(data, key) {
  const path = key.split(".");
  let o = data;
  for (let i = 0; i < path.length - 1; i++) {
    if (o === null || typeof o !== "object") return;
    const next = o[path[i]];
    if (next !== null && typeof next === "object" && !Array.isArray(next) && idOf.has(next)) {
      const copy = Object.create(Object.getPrototypeOf(next));
      Object.defineProperties(copy, ownDescriptors(next));
      o[path[i]] = copy;
      o = copy;
    } else {
      o = next;
    }
  }
}

// --- What a call writes. ---
//
// Data handed to a function is wrapped in a membrane: reads give wrapped
// plain objects and lists, and any write through it is noted, so a call
// that changes its data is caught without walking the data before and
// after.


const membraneOf = new WeakMap();
const targetOf = new WeakMap();


function unwrapProxy(v) {
  const t = v !== null && typeof v === "object" ? targetOf.get(v) : undefined;
  if (t === undefined) return v;
  return ownLists.has(t) ? listOf(t) : t;
}
// What a call gives is read here past its wrapper.
unwrapHook = (v) => {
  const o = unwrapProxy(v);
  if (sentMayBeOld) noteOldRead(o);
  return o;
};

// The writes of the collection callback that is running, or just ran. `endRequest` sends them with
// its reply, whatever that is: where the call fails, here or in Brrrty, Brrrty takes none of them, and
// refuses what reads a key they changed.
//
// Called before the write is made. Both logs hold the same entries:
// - `target`, `key`: what is written to. No key where a list is reordered or a date set.
// - `before`: where an item's `data` may be replaced, the one it had, or `null` (see `lostWrites`).
//   `undefined` for any other write.
// - `followed`: a computed function's write that Brrrty follows (see `pageWrites`).
function noteLost(target, key, followed = false) {
  const { lost, onto } = S();
  if (lost === null && onto === null) return;
  const before = key === "data" && !utilTypes.isProxy(target) && isItem(target) ? dataNow(target) : undefined;
  const entry = { target, key, before, followed };
  lost?.log.push(entry);
  onto?.log.push(entry);
}

// The keys of pages' data that a computed function wrote, or tried to, as `[inputPath, url,
// outputPath, in data, key]`. 11ty keeps all of it. Where that call or a later one is refused,
// Brrrty takes none, and refuses what reads one of these.
function wroteOnto({ own, sent, log }) {
  if (own === null) {
    const objects = sent.filter((o) => isObject(o) && !Array.isArray(o));
    const items = objects.filter(isItem);
    // The filter may be handed the data alone, which has the same `page` as its item.
    const known = new Set(items.map((o) => unwrapProxy(ownDescriptor(o, "data")?.value)));
    for (const data of objects) {
      const page = unwrapProxy(ownDescriptor(data, "page")?.value);
      if (known.has(data) || isItem(data) || !isObject(page) || utilTypes.isProxy(page) || !hasOwn.call(page, "inputPath")) continue;
      items.push({ inputPath: page.inputPath, url: page.url, page, data });
    }
    return lostWrites({ items, log }, false).map(([i, inData, key]) => [...pageNames(items[i]), inData, key]);
  }
  const { items, byPage, told } = collectionPages(own);
  const me = dataKeyOf(own);
  const self = me === null ? undefined : byPage.get(me);
  const out = new Map();
  const add = (item, inData, key) => {
    const names = pageNames(item);
    out.set(JSON.stringify([names, inData, key]), [...names, inData, toWellFormed(key)]);
  };
  const inside = [];
  for (const entry of log) {
    const { target, key, followed } = entry;
    const data = target === own ? self : target;
    if (data !== undefined && items.has(data) && typeof key === "string") {
      // Once is enough: Brrrty keeps them all, and every page may write onto every page.
      let keys = told.get(data);
      if (keys === undefined) told.set(data, (keys = new Set()));
      if (keys.has(key)) continue;
      keys.add(key);
      add(items.get(data), true, key);
    }
    // One that is followed is in a value written onto a page before, which was told then.
    else if (!followed && data !== undefined) inside.push({ ...entry, target: data });
  }
  if (inside.length !== 0) {
    const all = [...items.values()];
    for (const [i, inData, key] of lostWrites({ items: all, log: inside }, false)) add(all[i], inData, key);
  }
  return [...out.values()];
}

// The object an item holds as `data`, or `null`.
function dataNow(item) {
  const d = reflectOwnDescriptor(item, "data");
  const data = d && "value" in d ? unwrapProxy(d.value) : null;
  return data !== null && typeof data === "object" ? data : null;
}

// Whether all that `data` gives is in its own keys. Not so for a `Proxy` of the site's own, whose
// traps give what they like, and are the site's code: they must not run here.
function isAllItsOwn(data) {
  return data !== null && !utilTypes.isProxy(data) && isPlainObject11ty(data);
}

// The keys that two such objects don't hold the same value under.
function keysThatDiffer(a, b) {
  return [...new Set([...Reflect.ownKeys(a), ...Reflect.ownKeys(b)])].filter((k) => {
    const [x, y] = [a, b].map((o) => reflectOwnDescriptor(o, k));
    if (typeof k !== "string") return false;
    if (x === undefined || y === undefined || !("value" in x) || !("value" in y)) return x?.get !== y?.get || x?.value !== y?.value;
    return !Object.is(unwrapProxy(x.value), unwrapProxy(y.value));
  });
}

// `[index, in data, key]` for each key of the items that the writes of a failed callback changed:
// of the item or its `data`, or the key there whose value holds what was written to. Not the latter
// when the call `succeeded`: a write inside a value that Brrrty can't follow is refused here.
//
// The item's own key `data` stands for all of its data: what is there now can't be told by its keys.
//
// For a key of `data` whose value is as it was but for new keys inside it, a fourth: the path of
// each from that value (see `pathsWritten`). Not where the callback was stopped before it `ended`:
// 11ty's may write more there.
//
// `heldSince`, for a failed callback, is given the objects that are now other than what was made of
// them before it: those written inside, and what they are copies of (see `lostFromShared`).
//
// `learns`: the call is for what the callback writes on any page. One that may make the value of a key,
// or an object inside it, where a page has none may write all of it.
function lostWrites({ items, log, ended = false, learns = false, heldSince }, succeeded, shared = false, earlier = []) {
  const found = new Map();
  const add = (i, inData, key, inside = null) => {
    if (learns && inside !== null && siteAssigns(new Set([key, ...inside.flatMap((path) => path.slice(0, -1))]))) inside = null;
    const id = `${i} ${inData} ${key}`;
    // One written itself is unknown whole.
    if (inside === null) found.set(id, [i, inData, toWellFormed(key)]);
    else if (!found.has(id)) found.set(id, [i, inData, toWellFormed(key), inside]);
  };
  const raws = items.map((item) => {
    const raw = unwrapProxy(item);
    return [raw, dataNow(raw)];
  });
  const places = new Map();
  raws.forEach(([item, data], i) => {
    places.set(item, [i, false]);
    if (data !== null) places.set(data, [i, true]);
  });
  // An item's `data` replaced is each of its keys that differs written. What was written onto an
  // object it had before counts too, as the new one may be a copy of it.
  const replaced = new Set();
  for (const { target, key, before } of log) {
    const at = places.get(target);
    if (key !== "data" || before === undefined || at === undefined || at[1]) continue;
    const i = at[0];
    if (before !== null && !places.has(before)) places.set(before, [i, true]);
    if (replaced.has(i)) continue;
    replaced.add(i);
    // The first one logged is what it had when the call began.
    const now = raws[i][1];
    if (!isAllItsOwn(before) || !isAllItsOwn(now)) add(i, false, "data");
    else for (const k of keysThatDiffer(before, now)) add(i, true, k);
  }
  // Each with the keys written, or `null` where one isn't known.
  const within = new Map();
  for (const { target, key } of log) {
    const at = places.get(target);
    // With no key (a list reordered, a date set), the change is somewhere inside `target`.
    if (at !== undefined && typeof key === "string") {
      // Told above, key by key.
      if (at[1] || key !== "data") add(at[0], at[1], key);
    } else if (at === undefined) {
      const keys = within.has(target) ? within.get(target) : new Set();
      within.set(target, keys === null || typeof key !== "string" ? null : keys.add(key));
    }
  }
  if (within.size && !succeeded) {
    const seen = new Map();
    const holdsOne = (v) => {
      v = unwrapProxy(v);
      if (v === null || typeof v !== "object" || utilTypes.isProxy(v)) return false;
      if (within.has(v)) return true;
      if (places.has(v)) return false;
      let held = seen.get(v);
      if (held !== undefined) return held;
      seen.set(v, false);
      held = Reflect.ownKeys(v).some((k) => {
        const d = reflectOwnDescriptor(v, k);
        return d !== undefined && "value" in d && holdsOne(d.value);
      });
      seen.set(v, held);
      return held;
    };
    raws.forEach(([item, data], i) => {
      for (const [from, inData] of [[item, false], [data, true]]) {
        if (from === null || utilTypes.isProxy(from)) continue;
        for (const k of Reflect.ownKeys(from)) {
          if (typeof k !== "string" || (!inData && k === "data")) continue;
          const d = reflectOwnDescriptor(from, k);
          if (d !== undefined && "value" in d && holdsOne(d.value)) add(i, inData, k, inData && ended ? pathsWritten(d.value, within, holdsOne) : null);
        }
      }
    });
    const stale = new Set(within.keys());
    if (shared) lostFromShared(raws, within, holdsOne, ended, add, stale);
    if (heldSince !== undefined) earlier.push(...heldSince(stale, places));
  }
  return [...found.values()];
}

// Whether the site's own code, as loaded so far, assigns to a member of one of `names`. Blind to a
// name that is computed, to `Object.assign` and the like, and to what packages do.
function siteAssigns(names) {
  const name = `(?:${[...names].map((n) => n.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|")})`;
  const assigns = new RegExp(String.raw`(?:\.\s*${name}|\[\s*(["'\x60])${name}\1\s*\])\s*(?:\?\?|\|\||&&)?=(?![=>])`);
  return [...loadedModules].some((file) => {
    if (file.endsWith(".json") || /[\\/]node_modules[\\/]/.test(file)) return false;
    try {
      return assigns.test(readFileRaw(file, "utf8"));
    } catch {
      return true;
    }
  });
}

// The keys of an item, and of its `data`, that Brrrty keeps as they were whatever is lost.
let keptKeys = [new Set(), new Set()];

// Whether Brrrty withholds all that the writes of a failed callback changed. `found`: what
// `lostWrites` made of `log`. Not so where one is under a key that Brrrty keeps, or under none.
function allWithheld({ items, log }, found) {
  if (found.some(([, inData, key]) => keptKeys[inData ? 1 : 0].has(key))) return false;
  const places = new Set();
  const raws = items.map((item) => {
    const raw = unwrapProxy(item);
    const data = dataNow(raw);
    places.add(raw).add(data);
    return [raw, data];
  });
  const left = new Set();
  for (const { target, key } of log) {
    if (!places.has(target)) left.add(target);
    else if (typeof key !== "string") return false;
  }
  const seen = new Set();
  const todo = [];
  for (const [i, inData, key] of found) {
    if (left.size === 0) break;
    todo.push(plainAt(raws[i][inData ? 1 : 0], key));
    while (todo.length !== 0 && left.size !== 0) {
      const v = todo.pop();
      if (!isObject(v) || seen.has(v) || places.has(v)) continue;
      seen.add(v);
      left.delete(v);
      if (!utilTypes.isProxy(v)) for (const k of Reflect.ownKeys(v)) todo.push(plainAt(v, k));
    }
  }
  return left.size === 0;
}

// What each page's computed functions returned, by the key each sets. Two pages given one object
// have one in 11ty, and Brrrty gives each its own copy: a write to one copy is found through this.
const computedGave = new Map();
const computedPage = (inputPath, url) => JSON.stringify([inputPath, url]);

function noteGave(data, set, value) {
  const page = unwrapProxy(ownDescriptor(data, "page")?.value);
  if (!isObject(page)) return;
  const name = computedPage(ownDescriptor(page, "inputPath")?.value, ownDescriptor(page, "url")?.value);
  let gave = computedGave.get(name);
  if (gave === undefined) computedGave.set(name, (gave = new Map()));
  // A large one is often built anew for each page: holding them all may be more than fits in
  // memory. One that pages share, the site holds.
  const v = unwrapProxy(value);
  gave.set(set, givenValues.has(v) ? new WeakRef(v) : v);
}

// What is under `key` of a plain object or list, without running any of the site's code.
function plainAt(v, key) {
  if (!isObject(v) || utilTypes.isProxy(v)) return undefined;
  const d = reflectOwnDescriptor(v, key);
  return d !== undefined && "value" in d ? unwrapProxy(d.value) : undefined;
}

// Adds to `lostWrites` what other pages hold of the objects written to inside a computed value:
// `within` has the items' copies, which are matched with what the functions returned.
function lostFromShared(raws, within, holdsCopy, ended, add, stale) {
  const gaveTo = ([item]) =>
    [...(computedGave.get(computedPage(item.inputPath, item.url)) ?? [])].map(([set, v]) => [set, v instanceof WeakRef ? v.deref() : v]);
  const originals = new Map();
  const seen = new Set();
  const match = (copy, original) => {
    if (!isObject(copy) || !isObject(original) || seen.has(copy) || !holdsCopy(copy)) return;
    seen.add(copy);
    if (within.has(copy)) {
      const keys = within.get(copy);
      const had = originals.has(original) ? originals.get(original) : new Set();
      originals.set(original, keys === null || had === null ? null : new Set([...had, ...keys]));
    }
    for (const k of Reflect.ownKeys(copy)) match(plainAt(copy, k), plainAt(original, k));
  };
  for (const raw of raws) {
    for (const [set, value] of gaveTo(raw)) {
      match(set.split(".").reduce(plainAt, raw[1]), value);
    }
  }
  if (originals.size === 0) return;
  // Each page's own copy of one is as stale as the one written to.
  const paired = new Set();
  const pair = (copy, original) => {
    if (!isObject(copy) || !isObject(original) || utilTypes.isProxy(copy) || paired.has(copy)) return;
    paired.add(copy);
    if (originals.has(original)) {
      stale.add(original);
      stale.add(copy);
    }
    for (const k of Reflect.ownKeys(copy)) pair(plainAt(copy, k), plainAt(original, k));
  };
  for (const raw of raws) {
    for (const [set, value] of gaveTo(raw)) pair(set.split(".").reduce(plainAt, raw[1]), value);
  }
  const held = new Map();
  const holds = (v) => {
    v = unwrapProxy(v);
    if (!isObject(v) || utilTypes.isProxy(v)) return false;
    if (originals.has(v)) return true;
    let found = held.get(v);
    if (found !== undefined) return found;
    held.set(v, false);
    found = Reflect.ownKeys(v).some((k) => holds(plainAt(v, k)));
    held.set(v, found);
    return found;
  };
  raws.forEach((raw, i) => {
    for (const [set, value] of gaveTo(raw)) {
      if (!holds(value)) continue;
      const [top, ...under] = set.split(".");
      const paths = ended ? pathsWritten(value, originals, holds, true) : null;
      add(i, true, top, paths && paths.map((path) => [...under, ...path]));
    }
  });
}

// The same where that can't be worked out: every key that was written, on each item, all of its data,
// and each value of its own that something may have been written inside.
function anyWrites(items, log) {
  const written = new Set(["data"]);
  for (const { key } of log) if (typeof key === "string") written.add(key);
  return items.flatMap((item, i) => {
    const raw = unwrapProxy(item);
    const own = utilTypes.isProxy(raw) ? [] : Reflect.ownKeys(raw);
    const holds = own.filter((k) => typeof k === "string" && isObject(reflectOwnDescriptor(raw, k).value));
    return [...new Set([...written, ...holds])].map((key) => [i, false, toWellFormed(key)]);
  });
}

// Adds what the call wrote to its `reply`. That looks at values the site's code made, so it may
// fail, as on one nested too deep. The call is then refused, and all it may have written is unknown.
function tellWrites(reply, lost, onto) {
  try {
    const wrote = !REPLAY_ROLE && onto !== null && onto.log.length ? wroteOnto(onto) : null;
    const earlier = [];
    const lose = lost !== null && lost.log.length ? lostWrites(lost, gaveValue(reply), true, earlier) : null;
    if (earlier.length) reply.changedLists = [...new Set([...(reply.changedLists ?? []), ...earlier])];
    if (wrote !== null) reply.wroteOnto = wrote;
    if (lose !== null) {
      reply.lost = lose;
      lost.withheld = allWithheld(lost, lose);
    }
    return reply;
  } catch {
    const { okText, rawText, ...failed } = reply;
    if (gaveValue(reply)) failed.refused = "a function writes onto the pages it is given in a way Brrrty can't work out, so it can't tell what 11ty has there";
    if (lost !== null && lost.log.length) {
      failed.lost = anyWrites(lost.items, lost.log);
      // Nor which of the earlier collections hold what it wrote to.
      if (lost.heldSince !== undefined) failed.changedLists = [...new Set([...(failed.changedLists ?? []), ...lost.heldSince(null)])];
    }
    if (!REPLAY_ROLE && onto !== null && onto.log.length) {
      const items = onto.own === null ? onto.sent.filter((o) => isObject(o) && !Array.isArray(o) && isItem(o)) : [...collectionPages(onto.own).items.values()];
      // On any page: which it was isn't known either.
      const keys = new Set(anyWrites(items.length ? items : [{}], onto.log).map(([, , key]) => key));
      failed.wroteOnto = [...keys].map((key) => [null, null, null, false, key]);
    }
    return failed;
  }
}

const MAX_PATHS = 64;

// The path from `value` of each key written inside it, in the order its object lists them, where all
// that leads to them is plain objects. `null`: they can't all be told that way, or one is gone.
// `within`: the keys written, by object.
// `copied`: `value` is one the writes weren't made to, so it lacks the new keys they set.
function pathsWritten(value, within, holdsOne, copied = false) {
  const paths = [];
  const path = [];
  const above = new Set();
  const walk = (v) => {
    v = unwrapProxy(v);
    const proto = Array.isArray(v) || utilTypes.isProxy(v) ? undefined : Object.getPrototypeOf(v);
    if (proto === undefined || (proto !== null && Object.getPrototypeOf(proto) !== null) || above.has(v)) return false;
    if (within.has(v)) {
      const keys = within.get(v);
      if (keys === null || ![...keys].every((k) => reflectOwnDescriptor(v, k)?.enumerable ?? copied)) return false;
      const listed = copied ? [...keys] : Reflect.ownKeys(v).filter((k) => keys.has(k));
      for (const k of listed) paths.push([...path, k].map(toWellFormed));
    }
    if (paths.length > MAX_PATHS) return false;
    above.add(v);
    for (const k of Reflect.ownKeys(v)) {
      const d = reflectOwnDescriptor(v, k);
      if (d === undefined || !("value" in d) || !holdsOne(d.value)) continue;
      if (typeof k !== "string") return false;
      path.push(k);
      if (!walk(d.value)) return false;
      path.pop();
    }
    above.delete(v);
    return true;
  };
  return walk(value) ? paths : null;
}

function noteWrite(target, key) {
  if (target !== undefined) noteLost(target, key);
  markWrote(target ?? null);
}

function markWrote(target) {
  pageKeys = new WeakMap();
  lastData.item = null;
  const st = W();
  st.wrote = true;
  st.writes.add(target);
}

// What Brrrty is told of `targets`, which a refused call wrote to, so that it refuses the pages that
// show them: the ids of the values it defined, `dates` (the times of the dates it changed, as they
// were: a date has no id), and `other` where one can't be told. A value that came in the request
// itself is the call's own, and no page has it.
function wroteTo(targets) {
  const ids = new Set();
  let other = false;
  const dates = new Set();
  for (const t of targets) {
    if (dateBefore.has(t)) {
      dates.add(dateBefore.get(t));
      continue;
    }
    if (t === null) {
      other = true;
      continue;
    }
    const v = ownLists.get(t)?.of ?? t;
    const id = idOf.get(v);
    if (id !== undefined) ids.add(id);
    else if (utilTypes.isDate(v) || utilTypes.isMap(v) || forgotten.has(v)) other = true;
  }
  const required = (ids.size > 0 || dates.size > 0 || other) && dataModuleRequired();
  return { ids: [...ids].sort((a, b) => a - b), dates: [...dates].sort((a, b) => a - b), other, required };
}

// A `require` or `import` call: of a literal (its text is kept), or of anything else.
const LOADS = /(?<![\w$.])(?:require|import)\s*\(\s*(?:(['"`])([^'"`$\n]*)\1\s*\)|[^)\s])/g;
let requiredBy = { files: -1, is: false };

// Whether the site's code may have what a data file's module gave from the module itself: a file
// that isn't a data file's loads one, or a file one loads, with `require` or `import`. Told by the
// files' text, so a `require` that a function has yet to run counts. So does one of a computed name.
function dataModuleRequired() {
  const files = [...new Set([...loadedModules, ...Object.keys(requireHere.cache)])].filter((f) => path.isAbsolute(f) && /\.[cm]?[jt]sx?$/.test(f) && !/[\\/]node_modules[\\/]/.test(f));
  if (files.length === requiredBy.files) return requiredBy.is;
  const real = (f) => {
    try {
      return fs.realpathSync(f);
    } catch {
      return f;
    }
  };
  // The files `file` names, and whether it may load one it doesn't name.
  const named = (file) => {
    const to = [];
    let computed = false;
    let text;
    try {
      text = String(readFileRaw(file, "utf8"));
    } catch {
      return { to, computed: true };
    }
    const names = [...text.matchAll(IMPORTS)].map((m) => m[2]);
    for (const m of text.matchAll(LOADS)) {
      if (m[2] === undefined) computed = true;
      else names.push(m[2]);
    }
    for (const name of names) {
      for (const conditions of [undefined, importConditions()]) {
        try {
          to.push(real(resolveFrom(file, name, conditions)));
        } catch {}
      }
    }
    return { to, computed };
  };
  const data = new Set([...loadedRoots.values()].map(real));
  // A `Set` also visits what is added to it on the way.
  for (const file of data) {
    for (const f of named(file).to) if (!/[\\/]node_modules[\\/]/.test(f)) data.add(f);
  }
  const is = files.map(real).some((file) => {
    if (data.has(file)) return false;
    const { to, computed } = named(file);
    return computed || to.some((f) => data.has(f));
  });
  requiredBy = { files: files.length, is };
  return is;
}
// The time each changed date had before the call.
const dateBefore = new WeakMap();

function bothWrote(a, b) {
  return a === null ? b : { ids: [...a.ids, ...b.ids], dates: [...a.dates, ...b.dates], other: a.other || b.other, required: a.required || b.required };
}

// What takes the writes of the config collection callback that is running (see `addCollection`):
// `follows` says whether Brrrty can follow one. Any other write is noted.
let itemWrites = null;

// The keys an item has of its own: 11ty reads these to build and place the page, or Brrrty makes
// them itself, so a write to one is refused (`outputPath` aside, in a collection callback). Any
// other key is a property of the site's own, which only templates and functions read.
const ITEMS_OWN = new Set([
  "_templateContent", "content", "data", "date", "filePathStem", "fileSlug", "groupNumber",
  "inputPath", "page", "pageNumber", "rawInput", "template", "templateContent", "url",
]);

// --- What a call sets on a collection item. ---
//
// A function a template calls may set a property of its own on the items it is given (`p.words =
// 120`). 11ty's items are live, so whatever runs later sees it. Brrrty's pages render side by side,
// so it lets the call have the property and takes it off again when the call returns. That is
// right only where nothing else in the build looks at such a property. So each look at an item that
// could tell is noted, by the property's name, here and in Brrrty's own templates
// (`traps::note_item_miss`), whenever it comes: where one meets the name of a property that was
// set, the build runs again, and refuses the call.

// The names of the properties calls set, and those not yet told to Brrrty.
const droppedKeys = new Set();
let newlyDropped = [];
// The names that were looked for on an item that lacked them, and whether one's names were listed.
const missedKeys = new Set();
let itemsListed = false;

function dropSeen(what, on = "a collection item") {
  againNoDrops = true;
  if (process.env.BRRRTY_JS_TRACE) process.stderr.write(`note: a function sets a property on ${on}, and ${what}\n`);
  redo(`a function sets a property on ${on}, and ${what}`);
}

// `k` was looked for on the item `t`, which may lack it. What a config collection callback looks
// at, 11ty has it look at before any page renders.
function noteItemMiss(t, k) {
  if (typeof k !== "string" || !followsDrops || itemWrites !== null || missedKeys.has(k) || hasOwn.call(t, k)) return;
  missedKeys.add(k);
  if (droppedKeys.has(k)) dropSeen(`\`${k}\` is read where that call didn't set it`);
}

function noteItemListed() {
  // It may have been what prints an item, with its `page`.
  notePagesListed();
  if (itemsListed || !followsDrops || itemWrites !== null) return;
  itemsListed = true;
  if (droppedKeys.size > 0) dropSeen("something lists the properties of an item");
}

// Whether a collection item can be reached from `values`, for what looks past the wrappers. Where
// that can't be told, it is taken to be so.
function holdsItem(values) {
  if (itemsListed || !followsDrops || itemWrites !== null) return false;
  const seen = new Set();
  const left = values.filter(isObject);
  while (left.length !== 0) {
    let v = left.pop();
    if (utilTypes.isProxy(v)) v = targetOf.get(v) ?? guardTarget.get(v);
    if (seen.has(v)) continue;
    seen.add(v);
    if (v === undefined || utilTypes.isProxy(v) || utilTypes.isPromise(v) || utilTypes.isMapIterator(v) || utilTypes.isSetIterator(v)) return true;
    if (isItem(v) || seen.size > 10000) return true;
    if (isPageObject(v) && v !== S().thisPage) notePagesListed();
    if (ArrayBuffer.isView(v)) continue;
    if (utilTypes.isMap(v)) Map.prototype.forEach.call(v, (x, k) => left.push(...[k, x].filter(isObject)));
    else if (utilTypes.isSet(v)) Set.prototype.forEach.call(v, (x) => isObject(x) && left.push(x));
    for (const k of Reflect.ownKeys(v)) {
      const d = reflectOwnDescriptor(v, k);
      if (isObject(d.value)) left.push(d.value);
    }
  }
  return false;
}

// What one call sets on items while it runs, and no later.
function itemDrops() {
  // The keys it set, by item.
  const set = new Map();
  return {
    follows(t, k, v, r) {
      // With stand-ins, not every look is seen: the write sends the build back.
      if (plainReads || typeof k !== "string" || !isItem(t) || !idOf.has(t) || membraneOf.get(t) !== r) return false;
      if (isObject(v) || !["undefined", "object", "boolean", "number", "string"].includes(typeof v)) return false;
      const mine = set.get(t);
      if (mine?.has(k)) return true;
      if (hasOwn.call(t, k) || ITEMS_OWN.has(k) || k === "outputPath" || k.startsWith("_") || k in Object.prototype) return false;
      if (mine === undefined) set.set(t, new Set([k]));
      else mine.add(k);
      if (!droppedKeys.has(k)) {
        droppedKeys.add(k);
        newlyDropped.push(k);
        if (missedKeys.has(k)) dropSeen(`\`${k}\` is read where that call didn't set it`);
        else if (itemsListed) dropSeen("something lists the properties of an item");
      }
      return true;
    },
    end() {
      for (const [t, keys] of set) for (const k of keys) delete t[k];
    },
  };
}

// --- What functions keep on `this.page`. ---
//
// 11ty gives a page's filters and shortcodes its one `page` object, so they may keep something
// there for each other: footnotes, a counter, a cache. Here it stays on the worker's object, where
// the page's later calls find it. Brrrty's templates don't see it, and other pages render side by
// side with this one, so it is right only where just the page's own calls look at such a property.
// As with `itemDrops`, every other look that could tell is noted, here and in Brrrty's templates
// (`traps::note_item_miss`), and where one meets the name of a property that was kept, the build
// runs again and refuses the call.

// What 11ty, a plugin of its own or Brrrty puts on a `page`, some of it only once its place is known.
const PAGES_OWN = new Set([
  "date", "fileSlug", "filePathStem", "inputPath", "lang", "outputFileExtension", "outputPath", "rawInput", "templateSyntax", "url",
]);
// What is kept, by page (see `pageName`): `{ of, keys, url }`, the object it is on now, the names,
// and the `url` by which a transform finds it.
const keptOnPages = new Map();
const keptByUrl = new Map();
// The names that were kept, on any page, and those looked for elsewhere on a page without them.
const pageKeysKept = new Set();
const pageKeysMissed = new Set();
let newlyKeptOnPage = [];
let pagesListed = false;
const ON_PAGE = "its page's `page`";

function isPageObject(v) {
  return hasOwn.call(v, "inputPath") && hasOwn.call(v, "fileSlug") && hasOwn.call(v, "filePathStem") && !hasOwn.call(v, "page");
}

// `k` was looked for on the `page` object `t`.
function notePageLook(t, k) {
  if (hasOwn.call(t, k) ? !pageKeysKept.has(k) : pageKeysMissed.has(k) && !pageKeysKept.has(k)) return;
  if (!followsDrops || itemWrites !== null || t === S().thisPage) return;
  pageKeysMissed.add(k);
  if (pageKeysKept.has(k)) dropSeen(`\`${String(k)}\` is read where that may not show`, ON_PAGE);
}

function notePagesListed() {
  if (pagesListed || !followsDrops || itemWrites !== null) return;
  pagesListed = true;
  if (pageKeysKept.size > 0) dropSeen("something lists the properties of one", ON_PAGE);
}

// Whether the running call may keep `k` on `t`: its own page's `page`, and no property 11ty goes by.
function mayKeep(t, k) {
  const s = S();
  if (!followsDrops || s.closed || t !== s.thisPage || PAGES_OWN.has(k) || k in Object.prototype) return false;
  return !hasOwn.call(t, k) || keptOnPages.get(s.thisPageName)?.keys.has(k) === true;
}

function noteKeptOnPage(t, k) {
  const name = S().thisPageName;
  let kept = keptOnPages.get(name);
  if (kept === undefined) keptOnPages.set(name, (kept = { of: t, keys: new Set() }));
  const url = ownDescriptor(t, "url")?.value;
  if (typeof url === "string") keptByUrl.set(`${t.inputPath}\0${url}`, kept);
  kept.keys.add(k);
  if (pageKeysKept.has(k)) return;
  pageKeysKept.add(k);
  // No template names a symbol.
  if (typeof k === "string") newlyKeptOnPage.push(k);
  if (pageKeysMissed.has(k)) dropSeen(`\`${String(k)}\` is read where that may not show`, ON_PAGE);
  else if (pagesListed) dropSeen("something lists the properties of one", ON_PAGE);
}

// Puts what the page's calls kept on `t`, its `page` from now on: Brrrty makes another once it
// knows the page's `url`, where 11ty has the same one all along.
function bringKept(kept, t) {
  if (kept === undefined || kept.of === t) return;
  for (const k of kept.keys) {
    const d = ownDescriptor(kept.of, k);
    if (d === undefined) Reflect.deleteProperty(t, k);
    else Object.defineProperty(t, k, d);
  }
  kept.of = t;
}

// `base`, one of the membranes, for a `page` object.
const pageMembranes = new Map();
function pageMembraneOf(base) {
  let own = pageMembranes.get(base);
  if (own !== undefined) return own;
  const quick = base !== objectMembrane;
  own = {
    ...base,
    get(t, k, r) {
      // Most reads are of its `url` or the like, by functions that look a page up among all: for
      // those, this is all `readThrough` does.
      if (quick && !pageKeysKept.has(k)) {
        const v = Reflect.get(t, k, r);
        if (typeof v === "string") {
          if (++readMeter.n > readMeter.max) throw readMeter.over();
          return v;
        }
      }
      notePageLook(t, k);
      // What the site's code put there is its own, and no data Brrrty gave it.
      if (pageKeysKept.has(k) && keptThere(t, k)) return Reflect.get(t, k, r);
      return base.get(t, k, r);
    },
    getOwnPropertyDescriptor(t, k) {
      notePageLook(t, k);
      if (pageKeysKept.has(k) && keptThere(t, k)) return reflectOwnDescriptor(t, k);
      return base.getOwnPropertyDescriptor(t, k);
    },
    has(t, k) {
      notePageLook(t, k);
      return Reflect.has(t, k);
    },
    ownKeys(t) {
      if (!pagesListed && t !== S().thisPage) notePagesListed();
      return Reflect.ownKeys(t);
    },
    set(t, k, v, r) {
      if (!mayKeep(t, k)) return sameThere(t, k, v) || base.set(t, k, v, r);
      if (!Reflect.set(t, k, v)) return false;
      noteKeptOnPage(t, k);
      return true;
    },
    defineProperty(t, k, d) {
      if (!mayKeep(t, k)) return base.defineProperty(t, k, d);
      if (!Reflect.defineProperty(t, k, d)) return false;
      noteKeptOnPage(t, k);
      return true;
    },
    deleteProperty(t, k) {
      if (hasOwn.call(t, k) && !(mayKeep(t, k) && keptThere(t, k))) return base.deleteProperty(t, k);
      return Reflect.deleteProperty(t, k);
    },
  };
  pageMembranes.set(base, own);
  return own;
}

// Whether `k` of the own page's `t` is `v` already, so that setting it changes nothing.
function sameThere(t, k, v) {
  const d = t === S().thisPage ? reflectOwnDescriptor(t, k) : undefined;
  return d !== undefined && "value" in d && d.writable === true && Object.is(d.value, unwrapProxy(v));
}

function keptThere(t, k) {
  return t === S().thisPage && keptOnPages.get(S().thisPageName)?.keys.has(k) === true;
}

// The keys of an item's `data` that 11ty reads again to build, place or collect the page: Brrrty
// has already used them, so a write to one is refused.
const REREAD = new Set([
  "collections", "eleventy", "eleventyAllowMissingExtension", "eleventyComputed", "eleventyDataSchema",
  "eleventyExcludeFromCollections", "eleventyImport", "layout", "page", "pagination", "pkg", "tags",
  "templateEngineOverride",
]);

// What computed functions that read the collections wrote onto the data of the pages there, by
// that data: each key to the computed key whose functions write it. The value stays theirs, so a
// later call may change it where it is.
const pageSlots = new WeakMap();
// The lists and plain objects in those values, to the same computed key.
const writtenBy = new WeakMap();

// Notes the lists and objects in a value one of them returned, and says whether one was written
// onto a page: each is in its own page's data in 11ty, so one also written onto a page would show
// there what later calls add to it.
function returnsWritten(value, met = new Set()) {
  const v = unwrapProxy(value);
  if (!isObject(v) || met.has(v) || isItem(v)) return false;
  met.add(v);
  if (writtenBy.has(v)) return true;
  sentObjects.addReturned(v);
  return Object.values(v).some((x) => returnsWritten(x, met));
}

// Whether what a function returned is still waiting: it is a promise that hasn't settled, or
// something else with a `then`, which only settles later.
function stillWaits(value) {
  if (!isObject(value)) return false;
  if (!utilTypes.isPromise(value)) return typeof value.then === "function";
  return /^[^{]*\{\s*<pending>/.test(inspectValue(value, { depth: 0, customInspect: false, getters: false }));
}

// The pages in a `collections` object, worked out once for all the calls that are given it: each
// item's data to the item, the same by page (see `dataKeyOf`), the data written onto, the keys
// there that Brrrty was told a call wrote (see `wroteOnto`), and whether a
// function given it has waited (see `stillWaits`). It is looked at under any guard, so nothing
// counts as a read of the site's.
const pagesIn = new WeakMap();

function collectionPages(data) {
  const unguarded = (v) => guardTarget.get(v) ?? unwrapProxy(v);
  const given = ownDescriptor(data, "collections")?.value;
  if (!isObject(given)) return { items: new Map(), byPage: new Map(), written: new Set(), told: new Map(), waited: false };
  const collections = unguarded(given);
  let pages = pagesIn.get(collections);
  if (pages !== undefined) return pages;
  pagesIn.set(collections, (pages = { items: new Map(), byPage: new Map(), written: new Set(), told: new Map(), waited: false }));
  for (const k of Reflect.ownKeys(collections)) {
    const value = reflectOwnDescriptor(collections, k)?.value;
    const list = isObject(value) ? unguarded(value) : null;
    if (!Array.isArray(list)) continue;
    for (const item of list) {
      const raw = unwrapProxy(item);
      const d = isObject(raw) ? ownDescriptor(raw, "data")?.value : undefined;
      if (!isObject(d)) continue;
      const theirs = unwrapProxy(d);
      pages.items.set(theirs, raw);
      // One of the site's own, put there by a call: its traps are the site's code.
      const which = utilTypes.isProxy(theirs) ? null : dataKeyOf(theirs);
      if (which !== null) pages.byPage.set(which, theirs);
      if (pageSlots.has(theirs)) pages.written.add(theirs);
    }
  }
  return pages;
}

// For the computed key `by`: whether a value written onto the data of a page can be followed, and
// noting its lists and objects as written. `items`: see `collectionPages`.
function writtenValues(items, by) {
  const followable = (v, inside = new Set()) => {
    if (v === null || typeof v !== "object") return typeof v !== "function" && typeof v !== "symbol" && typeof v !== "bigint";
    v = unwrapProxy(v);
    if (items.has(v) || utilTypes.isProxy(v)) return false;
    if (isItem(v)) return true;
    // An object Brrrty sent, or a function returned, is in other data too, where a later change to
    // it wouldn't show.
    if (idOf.has(v) || sentObjects.hasReturned(v)) return false;
    if (isDateValue(v)) return true;
    if (inside.has(v) || (!Array.isArray(v) && !isPlainObject11ty(v))) return false;
    inside.add(v);
    const ok = Reflect.ownKeys(v).every((k) => {
      const d = ownDescriptor(v, k);
      return typeof k === "string" && "value" in d && followable(d.value, inside);
    });
    inside.delete(v);
    return ok;
  };
  const noteOwn = (value, met = new Set()) => {
    const v = unwrapProxy(value);
    if (!isObject(v) || met.has(v) || isItem(v)) return;
    met.add(v);
    writtenBy.set(v, by);
    for (const x of Object.values(v)) noteOwn(x, met);
  };
  return { followable, noteOwn };
}

// Follows what one call of the computed key `by`, for the page with data `own`, writes onto the
// data of the pages in its `collections`. 11ty hands out the live pages: here the write lands on
// the worker's copy of the item, which later calls are given too, and is sent back with the last
// call's value (see `all`).
function pageWrites(own, by) {
  const pages = collectionPages(own);
  const { items, byPage, written } = pages;
  // The page's own item: in 11ty its data is the very object the function is given.
  const me = dataKeyOf(own);
  const self = me === null ? undefined : byPage.get(me);
  for (const key of pageSlots.get(self)?.keys() ?? []) own[key] = self[key];

  const { followable, noteOwn } = writtenValues(items, by);
  // What this call set. The function may still change it, which nothing sees: it made it.
  const set = [];
  let open = true;
  // Whether it wrote once it, or a call before it, had waited.
  let late = false;

  return {
    // Whether this call wrote onto a page.
    get wrote() {
      return set.length > 0;
    },
    // Whether it can't be followed because it, or one before it, waited.
    get outOfOrder() {
      return pages.waited && (late || written.size > 0);
    },
    follows(target, key, value) {
      // 11ty starts every page's function before any goes on after a wait, so only what one does
      // before it returns is in the order of the pages.
      if (!open || pages.waited) {
        if (items.has(target === own ? self : target) || writtenBy.has(target)) late = true;
        return false;
      }
      const data = target === own ? self : target;
      if (data !== undefined && items.has(data)) {
        if (typeof key !== "string" || REREAD.has(key) || !followable(value)) return false;
        let slots = pageSlots.get(data);
        if (slots === undefined) pageSlots.set(data, (slots = new Map()));
        // 11ty runs every page's first computed key before any page's second.
        if (slots.has(key) && slots.get(key) !== by) return false;
        slots.set(key, by);
        written.add(data);
        if (data !== target) data[key] = value;
      } else if (writtenBy.get(target) !== by || !followable(value)) {
        return false;
      }
      noteOwn(value);
      set.push(value);
      return true;
    },
    // The function returned `value`.
    returns(value) {
      open = false;
      pages.waited ||= stillWaits(value);
    },
    // Looks at what the call set as it left it. False when it can't be followed.
    settle() {
      for (const value of set) {
        if (!followable(value)) return false;
        noteOwn(value);
      }
      return true;
    },
    // Everything written onto the pages, once the last function has run, as
    // `[inputPath, url, outputPath, key, value]`; null when a value can't be followed. Only now: a
    // function may change a list it kept with no write seen here, and nothing reads it in between
    // but the functions, which are given the worker's own.
    all() {
      const out = [];
      for (const data of written) {
        const item = items.get(data);
        for (const key of pageSlots.get(data).keys()) {
          const value = data[key];
          if (!followable(value)) return null;
          out.push([item.inputPath, item.url, item.page?.outputPath ?? item.outputPath, key, value]);
        }
      }
      return out;
    },
  };
}

// A promise that is always waiting is stopped being counted after this many steps: nothing else
// (a timer, a file) goes on until the count ends.
const MOST_STEPS = 2000;

// Counts the steps of the promises from now: how many times all that could go on has. `now` is null
// once it isn't known, as after a wait for something else than a promise. `ended` runs at the end of
// each step, when nothing else of the next one has.
function promiseSteps(ended) {
  const steps = { now: 0, done: false };
  (async () => {
    while (!steps.done && steps.now !== null) {
      await null;
      ended();
      steps.now = steps.now < MOST_STEPS ? steps.now + 1 : null;
    }
  })();
  return steps;
}

// The values computed functions put on pages' data where the order of the pages isn't known: by
// that data, each key to its slot, and each list in one to the same slot.
const addedSlots = new WeakMap();
const slotOfList = new WeakMap();

// `pageWrites` where the order 11ty runs the pages in isn't known, or not fully.
//
// 11ty starts every page's function at once, in the order of the pages, and each goes on a promise
// step at a time. So what two pages add to one list comes in the order of the steps they add it at,
// and, at the same step, in the order of the pages. Each call here says what it added itself, and
// at which step; Brrrty puts the lists together, and knows which orders there are.
//
// That holds only for calls that take nothing from one another, which nothing here can tell: the
// replay check starts them all at once, as 11ty does (see `together`), and compares.
function pageAdds(own, by) {
  const { items, byPage } = collectionPages(own);
  const me = dataKeyOf(own);
  const self = me === null ? undefined : byPage.get(me);
  for (const key of addedSlots.get(self)?.keys() ?? []) own[key] = self[key];
  const { followable, noteOwn } = writtenValues(items, by);
  // What this call did with each slot it wrote.
  const wrote = new Map();
  // Those it put a list in: it made that one, and can add to it with no write seen. What is new
  // there at the end of a step was added in it.
  const made = new Map();
  const lookAtMade = () => {
    for (const [slot, u] of made) {
      const { length } = unwrapProxy(slot.data[slot.key]);
      if (length === u.seen) continue;
      u.seen = length;
      u.to = steps.now ?? Infinity;
    }
  };
  const steps = promiseSteps(lookAtMade);
  let open = true;

  const writes = (slot) => {
    const now = steps.now ?? Infinity;
    let u = wrote.get(slot);
    if (u === undefined) {
      const value = slot.data[slot.key];
      // `from` and `to`: the steps it first and last wrote at.
      u = { from: now, to: now, before: Array.isArray(value) ? value.slice() : value, replaces: false, seen: 0 };
      wrote.set(slot, u);
    }
    u.to = now;
    return u;
  };

  return {
    get wrote() {
      return wrote.size > 0;
    },
    outOfOrder: false,
    follows(target, key, value) {
      if (!open || typeof key !== "string" || !followable(value)) return false;
      const listed = slotOfList.get(target);
      if (listed !== undefined) {
        if (listed.by !== by) return false;
        const u = writes(listed);
        u.seen = key === "length" ? value : Math.max(u.seen, Number(key) + 1);
        return true;
      }
      const data = target === own ? self : target;
      if (data === undefined || !items.has(data) || REREAD.has(key)) return false;
      // A key that page's own function sets later: Brrrty can't read what it holds.
      if (trapGetters.has(reflectOwnDescriptor(data, key)?.get)) return false;
      let slots = addedSlots.get(data);
      if (slots === undefined) addedSlots.set(data, (slots = new Map()));
      let slot = slots.get(key);
      const first = slot === undefined;
      // `list`: whether what it holds was all added to the end of a list; null until a call has
      // ended that wrote it.
      if (first) slot = { data, key, by, list: null };
      else if (slot.by !== by) return false;
      if (Array.isArray(value)) {
        // One list on two pages.
        if ((slotOfList.get(value) ?? slot) !== slot) return false;
        slotOfList.set(value, slot);
      }
      const u = writes(slot);
      if (first) {
        slots.set(key, slot);
        u.replaces = Object.hasOwn(data, key);
      }
      if (Array.isArray(value)) {
        u.seen = value.length;
        made.set(slot, u);
      } else {
        made.delete(slot);
      }
      if (data !== target) data[key] = value;
      return true;
    },
    returns() {},
    close() {
      open = false;
      steps.done = true;
      lookAtMade();
    },
    settle: () => true,
    // What the call added, as `[inputPath, url, outputPath, key, value, step, list, texts]`: the
    // step is -1 when it isn't known, `list` says the value is what it added to the end of a list,
    // and `texts` is for the replay check (see `textsOf`). Null when it can't be followed.
    all() {
      const out = [];
      for (const [slot, u] of wrote) {
        const value = unwrapProxy(slot.data[slot.key]);
        if (!followable(value)) return null;
        noteOwn(value);
        const list = Array.isArray(value) && !u.replaces;
        let added = value;
        if (slot.list === null) {
          slot.list = list;
        } else {
          // A later one can only add to the end of a list.
          if (!list || !slot.list || !u.before.every((x, i) => i < value.length && x === value[i])) return null;
          added = value.slice(u.before.length);
        }
        const step = u.from === u.to && u.to !== Infinity ? u.to : -1;
        out.push([...pageNames(items.get(slot.data)), slot.key, added, step, list, textsOf(added)]);
      }
      return out;
    },
  };
}

const pageNames = (item) => [item.inputPath, item.url, item.page?.outputPath ?? item.outputPath];

// The text of a value, or of each element of a list, each by itself: the same whatever else is in
// the list.
function textsOf(value) {
  const text = (v) => JSON.stringify(encodeValue(unwrapProxy(v), register));
  return Array.isArray(value) ? value.map(text) : [text(value)];
}

// The replay check of the calls `pageAdds` follows: starts them all at once, in the order given, on
// data none of them has changed, as 11ty's `resolveRemainingComputedData` does. So each finds what
// the others have done by then, in the data, in a variable of its own or anywhere else. Each call's
// reply goes out by itself, in the step its function ends in: they end together too, and all their
// texts at once may be more than fits in memory. The reply to the request says only what they left
// on the pages, for Brrrty to compare with what it put together from calls made one after another.
async function together(req) {
  // Each page's data as its own function has it, by its item's: one object in 11ty.
  const ownOf = new Map();
  // By the item's data too, what its functions set (see `startedAtOnce`).
  const pages = new Map();
  // The keys written, by item's data, with the item.
  const written = new Map();
  const calls = req.calls.map((call) => {
    const own = getPage(call.page).data;
    const { items, byPage } = collectionPages(own);
    const me = dataKeyOf(own);
    const self = me === null ? undefined : byPage.get(me);
    if (self !== undefined) {
      ownOf.set(self, own);
      if (!pages.has(self)) pages.set(self, { own, keys: new Set(), refused: false });
      pages.get(self).keys.add(call.set);
    }
    return { call, own, self, items };
  });
  // A call that failed after it wrote made the worker forget the values it was sent.
  let dropShared;
  const group = calls.some((c) => c.call.late === "steps") ? startedAtOnce(pages) : null;
  // Makes a call. `ended` runs in the very step 11ty goes on from it in, when it has set the key.
  const run = async ({ call, own, self, items }, ended) => {
    let gaveUp = false;
    // Whether the function is still running, before it has given anything.
    let running = true;
    const goOn = () => {
      if (self !== undefined) group?.ends(self, call.set);
      ended();
    };
    const send = (reply) => {
      if (gaveUp) return;
      if (reply.dropShared) dropShared = true;
      if (reply.okText === undefined && self !== undefined) group?.fails(self);
      frame("r", call.id, reply, null, call.handle);
      // 11ty waits for what the function gives, a promise or not: a step for any other value.
      if (running) Promise.resolve().then(goOn);
      else goOn();
    };
    const { followable } = writtenValues(items, call.set);
    const follower = {
      wrote: false,
      outOfOrder: false,
      follows(target, key, value) {
        if (typeof key !== "string" || !followable(value)) return false;
        if (slotOfList.has(target)) return true;
        const data = target === own ? self : target;
        if (data === undefined || !items.has(data) || REREAD.has(key)) return false;
        this.wrote = true;
        const keys = written.get(data) ?? { item: items.get(data), names: new Set() };
        written.set(data, keys);
        keys.names.add(key);
        if (Array.isArray(value)) slotOfList.set(value, keys);
        if (data !== target) data[key] = value;
        const theirs = ownOf.get(data);
        if (theirs !== undefined && theirs !== target) theirs[key] = value;
        return true;
      },
      returns() {},
      close() {},
      settle: () => true,
      all: () => [],
    };
    const made = async () => {
      try {
        // Where the build followed no writes this doesn't either, and so looks at no more of what
        // the function returns than the build did.
        const made = pageCall(call, call.writes === undefined ? null : follower, send, group);
        running = false;
        await made;
      } catch (e) {
        if (e instanceof Stale) throw e;
        send(failedReply(e));
      }
    };
    if (call.never !== true) return made();
    // The first run gave up on it: it runs, and nothing waits for it.
    made().catch(() => {});
    send({ ...NEVER_SETTLES });
    gaveUp = true;
  };
  const states = [];
  const before = activeKinds();
  const start = (c, ended) => {
    const s = freshState();
    s.clockFeed = Array.isArray(c.call.feed) ? feedOf(c.call.feed) : null;
    states.push(s);
    return requestContext.run({ ...requestContext.getStore(), op: "pageCall", s }, run, c, ended);
  };
  // The pages start at once, and each page's next key in the step its last one is set in, as in 11ty's
  // `ComputedData._setupDataEntry`.
  const ofPage = new Map();
  for (const c of calls) {
    const own = ofPage.get(c.call.page);
    if (own === undefined) ofPage.set(c.call.page, [c]);
    else own.push(c);
  }
  await Promise.all(
    [...ofPage.values()].map(
      (own) =>
        new Promise((resolve, reject) => {
          const next = (n) => {
            if (n === own.length) resolve();
            else start(own[n], () => next(n + 1)).catch(reject);
          };
          next(0);
        }),
    ),
  );
  if (group !== null) group.steps.done = true;
  // What they left running writes to the base state from here on (see `handleRequest`).
  for (const s of states) {
    s.closed = true;
    if (s.wrote) baseState.wrote = true;
    for (const t of s.writes) baseState.writes.add(t);
    for (const [d, t] of s.touchedDates) if (!baseState.touchedDates.has(d)) baseState.touchedDates.set(d, t);
    for (const m of s.touchedMaps) baseState.touchedMaps.add(m);
  }
  // One may still add to a list it made, which 11ty shows: the pages render later. Where none wrote,
  // what they leave running (a socket kept open) is no matter.
  const running = written.size > 0 && !(await settledSince(before));
  const left = [];
  for (const [data, { item, names }] of written) {
    for (const key of names) left.push([...pageNames(item), key, textsOf(unwrapProxy(data[key]))]);
  }
  return { dropShared, late: group?.tied || undefined, okText: `{"written":${JSON.stringify(encodeValue(left, register))},"running":${running}}` };
}

// How many of each kind of thing (a timer, a file, a socket) Node waits for, without the timer of the
// replies held back: it may be gone at the next count, and one of the site's would pass for it.
function activeKinds() {
  const kinds = new Map();
  for (const kind of process.getActiveResourcesInfo()) kinds.set(kind, (kinds.get(kind) ?? 0) + 1);
  if (heldTimer !== null) kinds.set("Timeout", (kinds.get("Timeout") ?? 0) - 1);
  return kinds;
}

// Waits until nothing runs that wasn't there `before`. False when that takes too long.
async function settledSince(before) {
  const until = rawNow() + 5000;
  await new Promise((r) => setImmediate(r));
  // The wait's own timer is no longer listed when its promise goes on.
  for (;;) {
    const more = [...activeKinds()].some(([kind, n]) => n > (before.get(kind) ?? 0));
    if (!more) return true;
    if (rawNow() > until) return false;
    await new Promise((r) => realSetTimeout(r, 10));
  }
}

// How many reads of the site's data one call of a site's filter on a Nunjucks environment may
// make (see `njkRunner`): the same read costs microseconds through the membrane and nanoseconds in
// 11ty, so a filter that goes over a thousand-page collection on every page takes an hour. The
// count follows the function and its arguments, not the clock, so a replay refuses the same calls.
const readMeter = { n: 0, max: Infinity, over: null };

// The list methods that call back once per element. On a wrapped list they go over the list
// itself and hand the callback each element as a read through the membrane would (watched, and
// counted as a read), so a filter over thousands of items doesn't trap twice per item.
const LIST_WALKS = new Map(
  ["filter", "map", "forEach", "find", "findIndex", "some", "every"].map((n) => [n, Array.prototype[n]]),
);

// The list methods that look for a value. A number, text or the like is the same value in the list
// itself as through the membrane, so it is looked for there, as one read. An object isn't (the
// list holds it unwrapped), so that search goes through the membrane.
const LIST_SEARCHES = new Map(["includes", "indexOf", "lastIndexOf"].map((n) => [n, Array.prototype[n]]));

function listSearch(native, t, r) {
  return function (x) {
    const direct = this === r && !isObject(x);
    return Reflect.apply(native, direct ? t : this, arguments);
  };
}

function listMethod(k, v, t, r, see = watch) {
  if (LIST_WALKS.get(k) === v) return listWalk(k, v, t, r, see);
  if (LIST_SEARCHES.get(k) === v) return listSearch(v, t, r);
  if (LIST_REORDERS.get(k) === v) return listReorder(v, t, r, see);
  return v;
}

// The list methods that only put a list's elements in another order. On a wrapped list one runs on
// a copy, whose elements are as the membrane gives them. Where that comes out as the list was,
// nothing changed, in 11ty either. Where it doesn't, a call whose reorders Brrrty follows notes the
// order the list had (see `reorderOf`), and for any other it is a write.
const LIST_REORDERS = new Map(["sort", "reverse"].map((n) => [n, Array.prototype[n]]));

function listReorder(native, t, r, see) {
  return function () {
    // Borrowed for another list, or one with holes, which `sort` moves to the end: as it is.
    if (this !== r) return Reflect.apply(native, this, arguments);
    for (let i = 0; i < t.length; i++) if (!Object.prototype.hasOwnProperty.call(t, i)) return Reflect.apply(native, this, arguments);
    if ((readMeter.n += t.length) > readMeter.max) throw readMeter.over();
    const before = t.slice();
    const copy = before.map((x) => see(x));
    Reflect.apply(native, copy, arguments);
    const after = copy.map((x) => unwrapProxy(x));
    if (after.every((x, i) => Object.is(x, t[i]))) return r;
    noteLost(t);
    const { reordered } = S();
    const own = ownLists.get(t);
    if (own !== undefined) {
      firstReorder ??= scopesEnded;
      // Too late to tell of it.
      if (own.scope.over) keepsList(own.of);
    } else if (reordered === null) markWrote(t);
    else if (!reordered.has(t)) reordered.set(t, before);
    for (let i = 0; i < after.length; i++) t[i] = after[i];
    return r;
  };
}

// What a call that returned `result` did to the order of its arguments, and the lists put back as
// they were: Brrrty's copy keeps its order, as other pages' calls run in between, and Brrrty hands
// the new one to the pages 11ty would show it to. `null` when it reordered nothing. A change it
// can't be told is a write.
function reorderOf(reordered, args, result) {
  if (reordered.size === 0) return null;
  let told = null;
  for (const [list, before] of reordered) {
    const after = list.slice();
    for (let i = 0; i < before.length; i++) list[i] = before[i];
    const arg = args.findIndex((a) => unwrapProxy(a) === list);
    // One list, an argument itself, that the site's code didn't make (`sentObjects`), and that the
    // result doesn't hold inside something else.
    if (reordered.size > 1 || arg === -1 || after.length !== before.length || sentObjects.has(list) || (result !== list && holds(result, list))) {
      for (const l of reordered.keys()) markWrote(l);
      return null;
    }
    const places = new Map();
    before.forEach((x, i) => (places.has(x) ? places.get(x).push(i) : places.set(x, [i])));
    told = { arg, order: after.map((x) => places.get(x).shift()), same: result === list };
  }
  return told;
}

// Whether `value` holds `list` in the plain objects and lists the call made.
function holds(value, list) {
  const seen = new Set();
  const todo = [value];
  while (todo.length) {
    const v = unwrapProxy(todo.pop());
    if (v === list) return true;
    if (v === null || typeof v !== "object" || seen.has(v) || idOf.has(v)) continue;
    seen.add(v);
    for (const k of Reflect.ownKeys(v)) {
      const d = reflectOwnDescriptor(v, k);
      if (d && "value" in d) todo.push(d.value);
    }
  }
  return false;
}

function listWalk(name, native, t, r, see) {
  return function (cb, thisArg) {
    // Borrowed for another list (`list.filter.call(other, f)`), or nothing to call: as it is.
    if (this !== r || typeof cb !== "function") return Reflect.apply(native, this, arguments);
    const each = (x, i) => {
      if (++readMeter.n > readMeter.max) throw readMeter.over();
      return cb.call(thisArg, see(x), i, r);
    };
    if (name === "filter") {
      const out = [];
      native.call(t, (x, i) => {
        if (each(x, i)) out.push(see(x));
      });
      return out;
    }
    if (name === "find") {
      let found;
      native.call(t, (x, i) => (each(x, i) ? ((found = see(x)), true) : false));
      return found;
    }
    return native.call(t, each);
  };
}

// A read of `k` through the membrane around `t`; `see` wraps what it gives.
function readThrough(t, k, r, see) {
  if (++readMeter.n > readMeter.max) throw readMeter.over();
  const v = Reflect.get(t, k, r);
  if (v === null || typeof v !== "object") {
    if (v === undefined && isItem(t)) noteItemMiss(t, k);
    return typeof v === "function" && Array.isArray(t) ? listMethod(k, v, t, r, see) : v;
  }
  const d = reflectOwnDescriptor(t, k);
  if (d && !d.configurable && "value" in d && !d.writable) return v;
  // A collection item's `data` is that page's data, and its `page` the
  // page's one `page` object.
  if (k === "data" && isItem(t)) {
    const given = dataOfItem(v);
    if (liveRoots !== 0 && d !== undefined && "value" in d) noteLastData(t, v, given);
    return given;
  }
  if (k === "page") return pageObject(v);
  return see(v);
}

// Whether `follower` can follow a write. It looks at the value, and fails on one nested too deep:
// the write isn't followed then, and is noted like any other.
function canFollow(follower, t, k, v, r) {
  if (follower === null) return false;
  try {
    return follower.follows(t, k, v, r);
  } catch {
    return false;
  }
}

const membrane = {
  get: (t, k, r) => readThrough(t, k, r, watch),
  getOwnPropertyDescriptor(t, k) {
    const d = openDescriptor(t, k);
    if (d && "value" in d && d.configurable) d.value = watch(d.value);
    return d;
  },
  set(t, k, v, r) {
    noteUnfollowed(t);
    const follower = itemWrites ?? S().follower ?? S().drops;
    const followed = canFollow(follower, t, k, unwrapProxy(v), r);
    noteLost(t, k, followed);
    if (!followed) markWrote(t);
    else pageKeys.delete(t);
    lastData.item = null;
    return Reflect.set(t, k, unwrapProxy(v));
  },
  defineProperty(t, k, d) {
    noteWrite(t, k);
    if ("value" in d) d = { ...d, value: unwrapProxy(d.value) };
    return Reflect.defineProperty(t, k, d);
  },
  deleteProperty(t, k) {
    noteUnfollowed(t);
    noteWrite(t, k);
    return Reflect.deleteProperty(t, k);
  },
  setPrototypeOf(t, p) {
    noteWrite(t);
    return Reflect.setPrototypeOf(t, p);
  },
  preventExtensions(t) {
    noteWrite(t);
    return Reflect.preventExtensions(t);
  },
};

// --- What a render writes to an object in its page's data. ---
//
// 11ty merges the data files, the layouts' front matter and the page's into new objects for each
// page. So a page's plain object, reached through plain objects only, is that page's own: a tag that
// writes to it changes it for the rest of the page and for its layouts. Lists are passed as they are,
// so an object in one is the same on every page.
//
// Here pages share one of each, and render side by side. So the writes of a render (`liquidRunner`)
// go to copies that only it reads: `objectMembrane` looks them up by the object they are of. When
// the render ends, `end` says what is left under the top-level keys, and refuses what 11ty shows in
// more places than that.

// How many renders have such copies: with none, a read needn't ask.
let writtenRenders = 0;
// The keys whose value 11ty itself goes by, or gives every page.
const NOT_THE_PAGES = new Set(["page", "collections", "content", "layout", "pagination", "pkg"]);
// Whether a render of this site may write to such an object at all. Where none may, the wrappers do
// without the traps for it, which make listing an object's keys slower, and each object has one for
// all pages. None may where a data file gave an object it froze: 11ty's merge doesn't copy that, and
// which it was isn't known here.
let writesFollowed = false;
// Keeping track of what each render reads, which following takes, costs time on every read. So a
// build does it only once a tag has written to such an object, and is run again for that. Until then
// `writesFollowed` says only that each page has wrappers of its own, which 11ty's identities need.
const followAsked = process.env.BRRRTY_JS_TAG_WRITES === "follow";
delete process.env.BRRRTY_JS_TAG_WRITES;
let writesTracked = false;
frozenHook = (o) => {
  if (clockPhase === "load" && !frozenArgument.has(o)) writesFollowed = writesTracked = false;
};

// Whether `fn`'s source shows a write to something that may not be its own: `a[k] = v`,
// `a.b.c = v` (not `this.x = v`), `delete`, `Object.assign`. Such a tag's site is tracked from the
// start, which saves it running the build again. Where this is wrong either way, only time is lost.
function showsWrite(fn) {
  let source;
  try {
    source = String(fn);
  } catch {
    return false;
  }
  if (/[\w$\])]\[(?:[^[\]]|\[[^[\]]*\])*\]\s*(?:[-+*/]|\|\||\?\?|&&)?=(?![=>])/.test(source)) return true;
  if (/\bdelete\s|\bObject\.assign\b|\bReflect\.set\b|\bdefineProperty\b/.test(source)) return true;
  const members = source.matchAll(/(?<![\w$.])([A-Za-z_$][\w$]*(?:\??\.[\w$]+)+)\s*(?:[-+*/]|\|\||\?\?|&&)?=(?![=>])/g);
  return [...members].some(([, to]) => !/^this\.[\w$]+$/.test(to));
}

// A tag's write to `t`, where reads aren't tracked: the build is made again with that.
function noteUnfollowed(t) {
  if (!S().unfollowed || Array.isArray(t) || isItem(t) || !isPlainObject11ty(t)) return;
  followNeeded = true;
  redo("a tag writes to an object in the page's data");
}
const SHARED_OBJECT = "writes to an object in the page's data that";

// `o` as the running render has it.
function asWritten(o) {
  if (writtenRenders === 0) return o;
  return S().objectWrites?.copies.get(o) ?? o;
}

// The site's code may keep an object of a page's data and read it in another call, or once every page
// is written. In 11ty it is still that page's own, with all that its tags wrote. Here those writes are
// in copies one render sees. So each page is given wrappers of its own (`ownedBy`), a request notes
// what it reaches from the data it was given (`reached`), and a read of anything else is a read of
// something kept: a page that wrote to that, before or after, is refused. Brrrty is told which
// (`newlyKept`) and looks when all is over.

// Each object read that way, with the pages whose it was: null where that can't be told.
const keptReads = new WeakMap();
const keptOwners = new Set();
// Each object a render wrote to, with the pages it was for.
const wroteIn = new WeakMap();
const wroteOwners = new Set();
// The kept values were forgotten (`dropPersistent`): one that is sent again is another object now.
let identitiesLost = false;
const keptFlagged = new Set();
let newlyKept = [];

function flagKept(page) {
  if (keptFlagged.has(page)) return;
  keptFlagged.add(page);
  newlyKept.push(page);
}

function noteKept(t, owner) {
  let owners = keptReads.get(t);
  if (owners === undefined) keptReads.set(t, (owners = new Set()));
  else if (owners.has(owner)) return;
  owners.add(owner);
  keptOwners.add(owner);
  for (const page of (identitiesLost ? wroteOwners : wroteIn.get(t)) ?? []) {
    if (owner === null || owner === page) flagKept(page);
  }
}

function noteWrote(t, page) {
  let pages = wroteIn.get(t);
  if (pages === undefined) wroteIn.set(t, (pages = new Set()));
  pages.add(page);
  wroteOwners.add(page);
  const owners = identitiesLost ? keptOwners : keptReads.get(t);
  if (owners !== undefined && (owners.has(null) || owners.has(page))) flagKept(page);
}

// Whether the running request `s` came to `t` from the data it was given.
const cameTo = (s, t) => !s.closed && s.reached.has(t);

// Starts what the running request reaches, for the page whose data's key is `key` (see `dataKeyOf`).
function startReach(key) {
  if (!writesFollowed) return;
  S().pageOwner = key === null ? null : key.split("\0")[0];
}

// Whose an object is: everybody's when it is in here, and else the page's whose data it was reached
// from. Those in a list are, with all in them, as 11ty passes a list as it is: `share` puts them here
// as they are decoded, before anything can be given one. An object that comes without its list says so
// itself (`define`). So are `page` and the like, and what the site's code made. `ownedBy` is the one place that goes by it, so that every way to an object gives
// the same wrapper.
const listed = new WeakSet();

// `v` was put in a list, or in something that is in one.
function share(v) {
  if (!writesFollowed || !isObject(v)) return;
  const todo = [v];
  while (todo.length !== 0) {
    const o = todo.pop();
    if (!isObject(o) || listed.has(o) || utilTypes.isProxy(o) || o instanceof OriginalDate || isItem(o) || pageOfData(o)) continue;
    listed.add(o);
    if (utilTypes.isMap(o)) Map.prototype.forEach.call(o, (x) => todo.push(x));
    // One still held as text is marked when it is read (`placeUnread`).
    for (const k of Object.keys(o)) todo.push(reflectOwnDescriptor(o, k).value);
  }
}

// Each page's wrappers, by the object they are of, and whose each is.
const ownedWrappers = new Map();
const ownerOf = new WeakMap();

// `v` as an object of the page `owner`: a plain object is that page's own, any other value
// everybody's.
function ownedBy(owner, v) {
  if (owner === null || !isObject(v) || Array.isArray(v) || targetOf.has(v) || utilTypes.isProxy(v)) return watch(v);
  if (v instanceof OriginalDate || !isPlainObject11ty(v) || isItem(v)) return watch(v);
  // What the site's code made is one object, whichever page it is given to. (Of what Brrrty defined,
  // the definition says.)
  if (!idOf.has(v) && sentObjects.has(v)) share(v);
  if (listed.has(v)) return watch(v);
  let page = ownedWrappers.get(owner);
  if (page === undefined) ownedWrappers.set(owner, (page = { wrappers: new WeakMap(), handler: ownedObject(owner) }));
  handOut(v);
  let p = page.wrappers.get(v);
  if (p === undefined) {
    p = wrapSent(v, page.handler);
    page.wrappers.set(v, p);
    targetOf.set(p, v);
    ownerOf.set(p, owner);
  }
  return p;
}

// `v` as the running request is given it, of its page's data.
function handOwned(v) {
  if (!writesFollowed || !isObject(v)) return watch(v);
  const s = S();
  if (writesTracked) s.reached.add(unwrapProxy(v));
  return ownedBy(s.pageOwner, v);
}

// `v`, a page's data or an argument from it, as `handOwned` gives it.
function handData(v) {
  if (!writesFollowed || !isObject(v)) return pageObject(v);
  const raw = unwrapProxy(v);
  if (writesTracked) S().reached.add(raw);
  if (raw !== v || Array.isArray(v) || pageKeyOf(v) !== null) return pageObject(v);
  return ownedBy(S().pageOwner, v);
}

// Whether `p`, a wrapper, is of something the running request didn't reach, and whose it was.
function keptBy(p) {
  const t = targetOf.get(p);
  if (t === undefined || isItem(t)) return undefined;
  const s = S();
  const view = viewHandlers.get(p);
  if (view !== undefined) return viewKept(view, s) ? ownerOfView(view) : undefined;
  const owner = ownerOf.get(p) ?? null;
  return cameTo(s, t) && (owner === null || owner === s.pageOwner) ? undefined : owner;
}

// `p` goes to what looks past the wrappers: if it was kept, all in it is read.
function noteEscape(p) {
  if (!isObject(p) || !targetOf.has(p)) return;
  const owner = keptBy(p);
  if (owner !== undefined) walkObjects(p, (o) => void noteKept(o, owner));
}

// The same for each wrapper in `values`, and in what the site's code made around them.
function noteEscapes(values) {
  const seen = new Set();
  const todo = [...values];
  while (todo.length !== 0) {
    const v = todo.pop();
    if (!isObject(v) || seen.has(v)) continue;
    seen.add(v);
    if (targetOf.has(v)) noteEscape(v);
    else if (utilTypes.isMap(v)) Map.prototype.forEach.call(v, (x, k) => todo.push(k, x));
    else if (utilTypes.isSet(v)) Set.prototype.forEach.call(v, (x) => todo.push(x));
    else if (!utilTypes.isProxy(v) && !ArrayBuffer.isView(v)) {
      for (const k of Reflect.ownKeys(v)) {
        const d = reflectOwnDescriptor(v, k);
        if (d !== undefined && "value" in d) todo.push(d.value);
      }
    }
  }
}

// Refuses `what` with values that hold an object the running render wrote to: what looks past the
// wrappers would find it as it was.
function refuseWritten(values, what) {
  if (writtenRenders === 0) return;
  const { copies = null } = S().objectWrites ?? {};
  if (copies !== null && copies.size !== 0 && values.some((v) => holdsAny(v, copies))) {
    throw refuse(`${what} an object in the page's data that it wrote to`);
  }
}

// A collection item, or its `data`, among `values` is read whole by what looks past the wrappers.
function noteDataPassed(values) {
  if (!writesTracked) return;
  noteEscapes(values);
  if ( values.some((v) => isObject(v) && (rootOfData.has(unwrapProxy(v)) || walkObjects(v, isItem)))) S().itemKeys.add("\0every");
}

// Whether `o` is a typed array (an image's bytes, say) with nothing on it but its numbers. Listing its
// keys makes a text of each index, a second for each megabyte, so what Node prints of it tells:
// with a property of the site's on it, that isn't what a new one of the same bytes gives.
// Only for JavaScript's own kinds and `Buffer`, asked as JavaScript made them: a class of the site's, or a
// `length` it put on one, would run its code.
const inspectBytes = util.inspect;
const BYTES_ONLY = { customInspect: false, showHidden: true, maxArrayLength: 0, depth: 0 };
const BYTES_ASKED = ["length", "buffer", "byteLength", "byteOffset", "BYTES_PER_ELEMENT", "constructor", Symbol.toStringTag];
const MANY_BYTES = 1024;
const bytesOf = Buffer.from;
const BYTE_KINDS = new Map([
  Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array,
  BigInt64Array, BigUint64Array, Float32Array, Float64Array,
].map((kind) => [kind.prototype, (...of) => new kind(...of)]));
BYTE_KINDS.set(Buffer.prototype, (...of) => bytesOf(...of));
const [bytesBuffer, bytesOffset, bytesLength] = ["buffer", "byteOffset", "length"].map((k) => {
  const { get } = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype), k);
  return (o) => Reflect.apply(get, o, []);
});
function onlyBytes(o) {
  if (!utilTypes.isTypedArray(o) || bytesLength(o) < MANY_BYTES) return false;
  const kind = BYTE_KINDS.get(Object.getPrototypeOf(o));
  // What printing it asks for by name.
  if (kind === undefined || BYTES_ASKED.some((k) => reflectOwnDescriptor(o, k) !== undefined)) return false;
  try {
    const bare = kind(bytesBuffer(o), bytesOffset(o), bytesLength(o));
    return inspectBytes(o, BYTES_ONLY) === inspectBytes(bare, BYTES_ONLY);
  } catch {
    return false;
  }
}

// What is in `v`, itself first, not going into collection items. `each` may return true to stop.
function walkObjects(v, each) {
  const seen = new Set();
  const todo = [v];
  while (todo.length !== 0) {
    const o = unwrapProxy(todo.pop());
    if (!isObject(o) || seen.has(o) || utilTypes.isProxy(o)) continue;
    seen.add(o);
    if (each(o) === true) return true;
    if (isItem(o) || onlyBytes(o)) continue;
    for (const k of Reflect.ownKeys(o)) {
      const d = openDescriptor(o, k);
      if (d !== undefined && "value" in d && isObject(d.value)) todo.push(d.value);
    }
  }
  return false;
}

function holdsAny(v, objects) {
  return walkObjects(v, (o) => objects.has(o));
}

// Each object in `root`, a value of a page's data, with what it is under and whether 11ty doesn't
// copy it for the page (it is in a list); null for one that is in two places. Kept: the values pages
// share don't change.
const placesIn = new WeakMap();
function objectPlaces(root) {
  let places = placesIn.get(root);
  if (places !== undefined) return places;
  places = new Map();
  const todo = [[root, { of: null, listed: false }]];
  while (todo.length !== 0) {
    const [o, place] = todo.pop();
    const known = places.get(o);
    if (known === null) continue;
    const own = known === undefined ? place : null;
    places.set(o, own);
    if (isItem(o)) continue;
    const listed = own?.listed || !isPlainObject11ty(o);
    for (const key of Reflect.ownKeys(o)) {
      const d = openDescriptor(o, key);
      const v = d !== undefined && "value" in d ? unwrapProxy(d.value) : null;
      if (isObject(v) && !utilTypes.isProxy(v)) todo.push([v, own === null ? null : { of: o, listed }]);
    }
  }
  placesIn.set(root, places);
  return places;
}

// The writes of one render to the objects in its data. What is under `ownKeys` is the page's alone,
// in a list too: only its own front matter gives it.
function objectWrites(ownKeys) {
  // The render's own copy of each object it wrote to.
  const copies = new Map();

  // The top-level key of `data` that each of them is under, as its values were `before`.
  const keysOf = (before) => {
    const keyOf = new Map();
    for (const [key, d] of before) {
      const root = "value" in d && key !== "collections" ? unwrapProxy(d.value) : null;
      if (!isObject(root) || utilTypes.isProxy(root)) continue;
      const places = objectPlaces(root);
      for (const o of copies.keys()) {
        if (!places.has(o)) continue;
        if (keyOf.has(o) || places.get(o) === null) throw refuse(`${SHARED_OBJECT} is in more than one place there`);
        if (listed.has(o) && !places.get(o).listed) throw refuse(`${SHARED_OBJECT} Brrrty can't tell the page of (\`${key}\`)`);
        if (places.get(o).listed && !ownKeys.includes(key)) throw refuse(`${SHARED_OBJECT} is in a list there (\`${key}\`), which 11ty's pages share`);
        keyOf.set(o, key);
      }
    }
    return keyOf;
  };

  const check = (data, keyOf) => {
    const valueOf = (key) => {
      const d = reflectOwnDescriptor(data, key);
      const v = d !== undefined && "value" in d ? unwrapProxy(d.value) : null;
      return isObject(v) ? v : {};
    };
    const paged = valueOf("pagination");
    if (Array.isArray(unwrapProxy(paged.items))) throw refuse(`${SHARED_OBJECT} 11ty gives every page of its pagination`);
    const computed = new Set(Object.keys(valueOf("eleventyComputed")).map((k) => k.split(".")[0]));
    for (const o of copies.keys()) {
      const key = keyOf.get(o);
      if (key === undefined) throw refuse(`${SHARED_OBJECT} didn't come with it, which 11ty may show on other pages`);
      if (NOT_THE_PAGES.has(key) || key.startsWith("eleventy")) throw refuse(`${SHARED_OBJECT} 11ty goes by, or gives every page (\`${key}\`)`);
      if (computed.has(key)) throw refuse(`${SHARED_OBJECT} a computed value gave (\`${key}\`), which 11ty may show on other pages`);
    }
  };

  return {
    copies,
    // Whether the write to `t`, through `r`, is to an object that may be the page's own. It then
    // has a copy, to write to.
    follows(t, key, r) {
      const s = S();
      if (typeof key !== "string" || key === "__proto__" || targetOf.get(r) !== t || !cameTo(s, t)) return false;
      if ((ownerOf.get(r) ?? s.pageOwner) !== s.pageOwner) return false;
      if (copies.has(t)) return true;
      if (!isPlainObject11ty(t) || isItem(t) || iced.has(t) || sitesOwn.has(t) || !Object.isExtensible(t)) return false;
      const keys = Reflect.ownKeys(t);
      // Values still held as text are opened first.
      if (!keys.every((k) => openDescriptor(t, k).configurable)) return false;
      if (copies.size === 0) writtenRenders++;
      copies.set(t, Object.create(Object.getPrototypeOf(t), ownDescriptors(t)));
      return true;
    },
    // The render ended. `before` is each property of its `data` as it was, `top` the values it set
    // at the top level. Gives `{ inside, made }`: the new value of each key it wrote inside, as
    // `[key, value]`, and whether it put an object of the site's own anywhere in the data, which
    // the site's code may hold too.
    end(data, before, top) {
      let made = false;
      const ownObject = (o) => !idOf.has(o) && !Array.isArray(o);
      const inside = [];
      if (copies.size !== 0) {
        const keyOf = keysOf(before);
        check(data, keyOf);
        const { pageOwner } = S();
        if (pageOwner === null) throw refuse(`${SHARED_OBJECT} Brrrty can't tell the page of`);
        for (const o of copies.keys()) noteWrote(o, pageOwner);
        // Those, and the objects they are in.
        const changed = new Set();
        for (const [o, key] of keyOf) {
          const places = objectPlaces(unwrapProxy(before.get(key).value));
          for (let at = o; at !== null; at = places.get(at).of) changed.add(at);
        }
        const moved = (v) => {
          if (holdsAny(v, changed)) throw refuse(`${SHARED_OBJECT} it also puts in another place there`);
          made ||= walkObjects(v, ownObject);
        };
        for (const v of top) if (isObject(v)) moved(v);
        // `o` with every change in it.
        const now = (o) => {
          const all = ownDescriptors(copies.get(o) ?? o);
          for (const key of Reflect.ownKeys(all)) {
            const d = all[key];
            const v = "value" in d ? unwrapProxy(d.value) : null;
            if (!isObject(v)) continue;
            const was = reflectOwnDescriptor(o, key);
            if (was === undefined || !("value" in was) || unwrapProxy(was.value) !== v) moved(v);
            else if (changed.has(v)) d.value = now(v);
          }
          return Array.isArray(o) ? Object.defineProperties([], all) : Object.create(Object.getPrototypeOf(o), all);
        };
        for (const key of new Set(keyOf.values())) inside.push([key, now(unwrapProxy(before.get(key).value))]);
      } else {
        made = top.some((v) => isObject(v) && walkObjects(v, ownObject));
      }
      return { inside, made };
    },
    close() {
      if (copies.size !== 0) writtenRenders--;
    },
  };
}

// `membrane` for a plain object, which a render may have a copy of. `seen(t, r)` notes a look at `t`
// and says how to read it: `of`, the object as the running render has it, and `see`, which wraps what
// it holds.
const writtenMembrane = (seen) => ({
  ...membrane,
  get(t, k, r) {
    const { of, see } = seen(t);
    return readThrough(of, k, r, see(k));
  },
  has: (t, k) => Reflect.has(seen(t).of, k),
  ownKeys: (t) => Reflect.ownKeys(seen(t).of),
  getOwnPropertyDescriptor(t, k) {
    const { of, see } = seen(t);
    const d = openDescriptor(of, k);
    if (d && "value" in d && d.configurable) d.value = see(k)(d.value);
    return d;
  },
  set(t, k, v, r) {
    const own = S().objectWrites;
    if (own === null || !own.follows(t, k, r)) return membrane.set(t, k, v, r);
    return Reflect.set(own.copies.get(t), k, unwrapProxy(v));
  },
});

// What `list`, or an object in one, holds.
const seeListed = (v) => {
  if (!isObject(v)) return v;
  const raw = unwrapProxy(v);
  listed.add(raw);
  if (writesTracked) S().reached.add(raw);
  return watch(v);
};
const seeKeptListed = (v) => {
  if (isObject(v)) listed.add(unwrapProxy(v));
  return watch(v);
};

const objectMembrane = writtenMembrane((t) => {
  const s = S();
  const reached = cameTo(s, t);
  const inList = listed.has(t);
  if (!reached || !inList) noteKept(t, null);
  const see = !inList ? watch : reached ? seeListed : seeKeptListed;
  return { of: reached ? asWritten(t) : t, see: () => see };
});
objectMembrane.deleteProperty = (t, k) => deleteWritten(t, k, membraneOf.get(t));

const listMembrane = {
  ...membrane,
  get: (t, k, r) => readThrough(t, k, r, cameTo(S(), t) ? seeListed : seeKeptListed),
  getOwnPropertyDescriptor(t, k) {
    const d = openDescriptor(t, k);
    if (d && "value" in d && d.configurable) d.value = (cameTo(S(), t) ? seeListed : seeKeptListed)(d.value);
    return d;
  },
};

// `objectMembrane` and `listMembrane` where reads aren't tracked: what a list holds is still marked.
const untrackedMembrane = {
  ...membrane,
  get: (t, k, r) => readThrough(t, k, r, Array.isArray(t) || listed.has(t) ? seeKeptListed : watch),
  getOwnPropertyDescriptor(t, k) {
    const d = openDescriptor(t, k);
    if (d && "value" in d && d.configurable) d.value = (Array.isArray(t) || listed.has(t) ? seeKeptListed : watch)(d.value);
    return d;
  },
};

// `ownedObject` where reads aren't tracked.
function untrackedObject(owner) {
  const see = (v) => ownedBy(owner, v);
  const under = (t, k) => (SHARED_AT_ROOT.has(k) && pageOfData(t) ? seeKeptListed : see);
  return {
    ...membrane,
    get: (t, k, r) => readThrough(t, k, r, under(t, k)),
    getOwnPropertyDescriptor(t, k) {
      const d = openDescriptor(t, k);
      if (d && "value" in d && d.configurable) d.value = under(t, k)(d.value);
      return d;
    },
  };
}

// The handler for the objects of the page `owner`.
function ownedObject(owner) {
  if (!writesTracked) return untrackedObject(owner);
  const live = (v) => {
    if (!isObject(v)) return v;
    S().reached.add(unwrapProxy(v));
    return ownedBy(owner, v);
  };
  const kept = (v) => ownedBy(owner, v);
  const handler = writtenMembrane((t) => {
    const s = S();
    const reached = s.pageOwner === owner && cameTo(s, t);
    if (!reached) noteKept(t, owner);
    const see = reached ? live : kept;
    return { of: reached ? asWritten(t) : t, see: (k) => (SHARED_AT_ROOT.has(k) && pageOfData(t) ? seeListed : see) };
  });
  handler.deleteProperty = (t, k) => deleteWritten(t, k, ownedWrappers.get(owner).wrappers.get(t));
  return handler;
}

// Whether `t` is all of a page's data.
const pageOfData = (t) => hasOwn.call(t, "page") && hasOwn.call(t, "eleventy");

function deleteWritten(t, k, r) {
  const own = S().objectWrites;
  if (own === null || !own.follows(t, k, r)) return membrane.deleteProperty(t, k);
  return Reflect.deleteProperty(own.copies.get(t), k);
}

// The items whose names Brrrty doesn't know, each with why: a callback set other pages on one of
// several (`$n` in the wire form).
const unlistedItems = new WeakMap();

// `membrane` for a collection item, whose every look that could tell of a property is noted (see
// `itemDrops`; a read is in `readThrough`).
const itemMembrane = {
  ...membrane,
  get(t, k, r) {
    if (k === "data" && t === lastData.item && S().liveRoot === lastData.live) {
      if (++readMeter.n > readMeter.max) throw readMeter.over();
      lastData.again++;
      return lastData.given;
    }
    return readThrough(t, k, r, watch);
  },
  getOwnPropertyDescriptor(t, k) {
    noteItemMiss(t, k);
    return membrane.getOwnPropertyDescriptor(t, k);
  },
  has(t, k) {
    noteItemMiss(t, k);
    return Reflect.has(t, k);
  },
  ownKeys(t) {
    if (unlistedItems.has(t)) throw refuse(unlistedItems.get(t));
    noteItemListed();
    return Reflect.ownKeys(t);
  },
};

// --- The lists one render of a custom engine is given. ---
//
// 11ty gives every render the same lists, so one that reverses or sorts a list in place changes it
// for the pages after it. Such a render (`addExtension`'s `compile`) gets wrappers of its own, for
// `collections` and for each list in the page's data, around copies of the lists: what it does to
// their order is then its own, however long it waits, and Brrrty is told of it (`end`) and hands
// the new order to the pages 11ty would show it to.
//
// That is right only while the site's code keeps none of those wrappers: 11ty's next render has the
// same list again, not another one. So a wrapper that is used once its render is over, that is the key
// of a weak collection, or that the garbage collector finds still held (`findKept`) sends the build
// back (`keepsList`), and it runs again with one wrapper of each list for every render, as `watch`
// gives them. A reorder is a write there, and refused.

// The lists of the renders, by the copy the render has: `{ of, scope }`.
const ownLists = new WeakMap();
// `set` as JavaScript made it, for Brrrty's own weak maps of wrappers (see `noteKey`).
const ownWeakSet = WeakMap.prototype.set;
// The wrappers of what 11ty gives every render, with the value each is of.
const sharedWrappers = new WeakMap();
// Whether a list can be reached through an object of a render's data (`reachesList`).
const reaches = new WeakMap();
// The wrappers of the renders that are over, by references that don't keep them.
let overScopes = [];
// How many renders ended, and how many of them when the garbage collector last ran for them.
let scopesEnded = 0;
let scopesLooked = 0;
// How many had when a render first reordered a list.
let firstReorder = null;
let looks = 0;

function keepsList(of) {
  if (process.env.BRRRTY_JS_TRACE) {
    process.stderr.write(`note: kept after its render: ${Array.isArray(of) ? "a list" : `an object with ${Object.keys(of).slice(0, 8).join(", ")}`}\n`);
  }
  againShared = true;
  redo("a custom engine keeps a list its render was given");
}

// Whether there is a list in `value`. What is in a collection item isn't the render's own (see
// `RenderScope.watch`).
function reachesList(value) {
  const start = guardTarget.get(value) ?? value;
  if (!isObject(start)) return false;
  const known = reaches.get(start);
  if (known !== undefined) return known;
  let any = false;
  const seen = new Set();
  const todo = [value];
  while (todo.length > 0 && !any) {
    const v = todo.pop();
    const o = guardTarget.get(v) ?? v;
    if (!isObject(o) || seen.has(o) || (o === v && utilTypes.isProxy(o))) continue;
    seen.add(o);
    if (Array.isArray(o)) any = true;
    else if (isPlainObject11ty(o) && !isItem(o)) {
      for (const k of Object.keys(o)) {
        const d = reflectOwnDescriptor(o, k);
        if (d && isObject(d.value)) todo.push(d.value);
      }
    }
  }
  reaches.set(start, any);
  return any;
}

// The garbage collector doesn't show the key of a weak collection, nor what a `WeakRef` is of.
{
  const noteKey = (k) => {
    const of = isObject(k) ? sharedWrappers.get(k) : undefined;
    if (of !== undefined) keepsList(of);
  };
  for (const [proto, name] of [
    [WeakMap.prototype, "set"],
    [WeakSet.prototype, "add"],
  ]) {
    const native = proto[name];
    const { [name]: standIn } = {
      [name](k, v) {
        if (this !== sharedWrappers) noteKey(k);
        return Reflect.apply(native, this, [k, v]);
      },
    };
    disguise(standIn, native);
    Object.defineProperty(proto, name, { value: standIn, writable: true, configurable: true, enumerable: false });
  }
}
const OwnWeakRef = WeakRef;
globalThis.WeakRef = new Proxy(OwnWeakRef, {
  construct(t, args, as) {
    const of = isObject(args[0]) ? sharedWrappers.get(args[0]) : undefined;
    if (of !== undefined) keepsList(of);
    return Reflect.construct(t, args, as);
  },
});

// The list Brrrty defined where a render left its copy in that order, else the copy.
function listOf(copy) {
  const { of, scope } = ownLists.get(copy);
  if (scope.over) scope.late(of);
  return copy.length === of.length && copy.every((x, i) => Object.is(x, of[i])) ? of : copy;
}

class RenderScope {
  // `left`: the replay gives the render these lists in another order than they are defined in, as
  // `end` tells of them.
  constructor(left = []) {
    this.over = false;
    this.left = new Map(left.map(({ list, order }) => [list, order]));
    // Its wrappers, and its copies of the lists, by the value Brrrty defined. Once it is over, the
    // wrappers by references that don't keep them: what the site's code kept of it is then only
    // what it still has.
    this.wrappers = new Map();
    // Every wrapper by such a reference, with the value it is of.
    this.given = [];
    // The value each of them is of, by the wrapper (see `releaseWebcData`).
    this.made = new WeakMap();
    // WebC's contexts that it used, until it is over (see `webcCompiled`).
    this.webc = { contexts: new Set(), setups: new Set() };
    // The handlers of its views that keep the views of what is in them.
    this.caches = [];
    this.copies = new Map();
    // The collections it read.
    this.names = new Set();
    this.state = S();
    // The name and list of every one of `collections`, once it was given that.
    this.within = null;
    const scope = this;
    this.see = (v) => scope.watch(v);
    this.handler = {
      ...membrane,
      get(t, k, r) {
        if (scope.over) scope.late(ownLists.get(t)?.of ?? t);
        scope.look(t);
        return readThrough(t, k, r, scope.see);
      },
      getOwnPropertyDescriptor(t, k) {
        if (scope.over) scope.late(ownLists.get(t)?.of ?? t);
        scope.look(t);
        const d = reflectOwnDescriptor(t, k);
        if (d && "value" in d && d.configurable) d.value = scope.see(d.value);
        return d;
      },
    };
    this.collectionsHandler = {
      ...this.handler,
      get(t, k, r) {
        scope.names.add(k);
        return scope.handler.get(t, k, r);
      },
      getOwnPropertyDescriptor(t, k) {
        scope.names.add(k);
        return scope.handler.getOwnPropertyDescriptor(t, k);
      },
    };
  }

  // A look at `t`, an object or this scope's copy of a list, maybe by what kept it.
  look(t) {
    if (!writesTracked) return;
    if (this.over || S() !== this.state) noteKept(t, null);
    else for (const v of Array.isArray(t) ? t : []) if (isObject(v)) this.state.reached.add(unwrapProxy(v));
  }

  // A read of `of` after the render ended.
  late(of) {
    if (reachesList(of)) keepsList(of);
  }

  // `p`, a wrapper of `of`, goes to the site's code.
  gave(p, of) {
    if (!REPLAY_ROLE && reachesList(of)) {
      this.given.push({ ref: new OwnWeakRef(p), of });
      Reflect.apply(ownWeakSet, this.made, [p, of]);
    }
    return p;
  }

  known(v) {
    const p = this.wrappers.get(v);
    return this.over ? p?.deref() : p;
  }

  keep(v, p) {
    this.wrappers.set(v, this.over ? new OwnWeakRef(p) : p);
    if (!REPLAY_ROLE) sharedWrappers.set(p, v);
    return this.gave(p, v);
  }

  watch(v) {
    if (this.over) this.late(v);
    if (v === null || typeof v !== "object") return v;
    const known = this.known(v);
    if (known !== undefined) return known;
    if (targetOf.has(v) || utilTypes.isProxy(v)) return v;
    let p;
    if (Array.isArray(v)) {
      // Only a list Brrrty defined can be told of, and a trap in one stays one.
      if (!idOf.has(v) || trappedLists.has(v)) return watch(v);
      const copy = this.start(v).slice();
      this.copies.set(v, copy);
      ownLists.set(copy, { of: v, scope: this });
      p = new Proxy(copy, this.handler);
      targetOf.set(p, copy);
    } else {
      // An item is one for every page, and so is what is read through it.
      if (v instanceof OriginalDate || !isPlainObject11ty(v) || isItem(v)) return watch(v);
      // Nothing in it can be in another order: it is one object for every render, as in 11ty.
      if (!reachesList(v)) return watch(v);
      p = new Proxy(v, this.handler);
      targetOf.set(p, v);
    }
    return this.keep(v, p);
  }

  // The order the render is given the list in.
  start(of) {
    const order = this.left.get(idOf.get(of));
    return order === undefined ? of : order.map((i) => of[i]);
  }

  // The page's `collections`; `fresh`: a new wrapper each time, as a paginated page has.
  collections(v, fresh) {
    if (this.over) this.late(v);
    const known = fresh ? undefined : this.known(v);
    if (known !== undefined) return known;
    const as = guardedAs.get(v);
    if (as === undefined && (targetOf.has(v) || utilTypes.isProxy(v) || !isPlainObject11ty(v))) return null;
    const o = as === undefined ? v : guardTarget.get(v);
    this.within ??= Object.keys(o).flatMap((k) => {
      const d = reflectOwnDescriptor(o, k);
      return d && Array.isArray(d.value) ? [[k, d.value]] : [];
    });
    let p;
    if (as === undefined) {
      p = new Proxy(o, this.collectionsHandler);
      targetOf.set(p, o);
    } else {
      p = guarded(o, as.c, as.decoyed, this.see, (k) => this.names.add(k));
    }
    return this.keep(v, p);
  }

  // The render is over: what it did to the order of each list, by the list's id. `null` when that
  // can't be told.
  end() {
    const moves = [];
    for (const [of, copy] of this.copies) {
      const start = this.start(of);
      if (copy.length === of.length && copy.every((x, i) => Object.is(x, start[i]))) continue;
      const places = new Map();
      of.forEach((x, i) => (places.has(x) ? places.get(x).push(i) : places.set(x, [i])));
      const order = copy.map((x) => places.get(x)?.shift());
      const list = idOf.get(of);
      if (list === undefined || copy.length !== of.length || order.includes(undefined)) return null;
      moves.push({ list, order });
    }
    return moves;
  }

  // The lists the render left different.
  changedLists() {
    const lists = [];
    for (const [of, copy] of this.copies) {
      const start = this.start(of);
      if (copy.length !== of.length || copy.some((x, i) => !Object.is(x, start[i]))) lists.push(of);
    }
    return lists;
  }

  close() {
    this.over = true;
    if (!REPLAY_ROLE && this.given.length > 0) {
      overScopes.push(this.given);
      scopesEnded++;
    }
    for (const [v, p] of this.wrappers) this.wrappers.set(v, new OwnWeakRef(p));
    // What Brrrty kept of its views isn't the site's keeping them: the helpers that
    // eleventy-plugin-webc sets hold the render's data.
    for (const handler of this.caches) handler.kids = null;
    this.caches = [];
    this.copies.clear();
    this.given = [];
  }
}

// Node's own garbage collector, run to the end.
let collectGarbage;
let ownTurn;
let finding = null;
const gcLeaves = process.env.BRRRTY_JS_TEST_GC_LEAVES !== undefined;
delete process.env.BRRRTY_JS_TEST_GC_LEAVES;
const realSetImmediate = setImmediate;

// Whether to look for what the renders so far left. Each look costs a whole garbage collection, so
// there are none while no render reorders a list, then one after each of the next renders, and then
// only as the renders grow by an eighth. What is kept to the end is found by the last look, before the
// replay check. What is kept for less is found by the look it is there for, or when it is read (`late`).
//
// A look costs far more than its collection: V8 drops compiled code that names an object, or a shape
// of one, that the collection took, and compiles it again (parsing took twice as long). So where the
// build leaves the order check out (`configChecked`) there is only the last one: the same code passed
// the others in the build that ran it.
const EVERY_RENDER = 16;
function lookIsDue() {
  if (firstReorder === null || configChecked !== null) return false;
  const renders = scopesEnded - firstReorder;
  const since = scopesEnded - scopesLooked;
  return since > 0 && (renders <= EVERY_RENDER || since * 8 >= renders);
}

// The first of `given` that something holds, after a collection. One collection can leave what nothing
// holds (in one build of four of a site with 250 pages), and the next one or two always took it, so
// what is there is collected again. No code of the site's runs in between: it
// could let go of what it kept.
function stillHeld(given) {
  const there = () => given.filter(({ ref }) => ref.deref() !== undefined);
  let held = there();
  for (let i = 0; i < 5 && held.length > 0; i++) {
    // Reading a reference keeps its object until the microtasks of the turn have run. Those of a
    // context with a queue of its own run now.
    ownTurn ??= createContext({}, { microtaskMode: "afterEvaluate" });
    runInContext("0", ownTurn);
    collectGarbage();
    given = held;
    held = there();
  }
  return held[0];
}

// Look for wrappers of the renders that are over which the site's code still has. Requests that ask
// at the same time share one look.
function findKept() {
  finding ??= new Promise((resolve, reject) => {
    // A reference that was just made or read keeps its object until the turn ends.
    realSetImmediate(() => {
      finding = null;
      try {
        if (collectGarbage === undefined) {
          setFlagsFromString("--expose-gc");
          collectGarbage = runInNewContext("gc");
        }
        // For the tests: one wrapper is still there after the first collection.
        if (gcLeaves) overScopes.at(-1)?.[0].ref.deref();
        collectGarbage();
        looks++;
        scopesLooked = scopesEnded;
        const kept = stillHeld(overScopes.flat());
        if (kept !== undefined) keepsList(kept.of);
        overScopes = [];
        resolve();
      } catch (e) {
        reject(e);
      }
    });
  });
  return finding;
}

// What a call may change: the copy of a list or object that a filter in the same expression
// returned. Writes to it aren't noted; what is inside it is watched as ever.
const ownedMembrane = {
  ...membrane,
  // Its order is the call's own to change.
  get: (t, k, r) => (Array.isArray(t) && LIST_REORDERS.has(k) && t[k] === LIST_REORDERS.get(k) ? t[k] : membrane.get(t, k, r)),
  set: (t, k, v) => Reflect.set(t, k, unwrapProxy(v)),
  defineProperty: (t, k, d) => Reflect.defineProperty(t, k, "value" in d ? { ...d, value: unwrapProxy(d.value) } : d),
  deleteProperty: (t, k) => Reflect.deleteProperty(t, k),
  setPrototypeOf: (t, p) => Reflect.setPrototypeOf(t, p),
  preventExtensions: (t) => Reflect.preventExtensions(t),
};

// What a call made that no one else holds, by the token its request gave it (`keep`): the
// next call of the same expression takes it by the same token (`owned`). Taking it removes it.
const keptResults = new Map();
// A replay may run the first call of every page before the second of any.
const KEPT_MAX = REPLAY_ROLE ? 1 << 16 : 1024;

function takeKept(token) {
  const kept = keptResults.get(token);
  keptResults.delete(token);
  return kept;
}

function keepResult(token, kept) {
  if (keptResults.size >= KEPT_MAX) {
    const [old, { value }] = keptResults.entries().next().value;
    keptResults.delete(old);
    // The call it was for gets Brrrty's copy.
    for (const r of lentLists.get(value)?.renders.values() ?? []) for (const c of r.copies) if (c.token === old) c.token = null;
  }
  keptResults.set(token, kept);
}

// --- The lists the site's filters keep and give again (`lentLists`). ---
//
// 11ty renders one page after another, so a page finds such a list as its own calls left it. Here
// other pages' calls come in between. So the worker notes the order each render left each list in,
// puts the list back in it when the render's next call gets it, and looks after each call whether
// what the render has of the list (a variable, a loop, an argument) is in the order it is in now:
// in 11ty all of those are the list itself.
//
// Of each list: `id`; `now`, the order it was last seen in; `version`, how often that changed;
// `renders`, by render, the `order` it left the list in and the `copies` it was given, each with
// its order and the token of the call that is to take the list itself instead (or null).

function sameOrder(a, b) {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    if (a[i] !== b[i] && !Object.is(unwrapProxy(a[i]), unwrapProxy(b[i]))) return false;
  }
  return true;
}

// Whether two lists hold the same values, each as often.
function sameMembers(a, b) {
  if (a.length !== b.length) return false;
  const count = new Map();
  for (const x of a) count.set(unwrapProxy(x), (count.get(unwrapProxy(x)) ?? 0) + 1);
  return b.every((x) => {
    const n = count.get(unwrapProxy(x)) ?? 0;
    count.set(unwrapProxy(x), n - 1);
    return n > 0;
  });
}

// Notes the order the site's code left `list` in.
function seeOrder(list, lent) {
  if (sameOrder(list, lent.now)) return;
  // A sort put the items themselves where the list had Brrrty's views of them.
  const views = new Map(lent.now.map((x) => [unwrapProxy(x), x]));
  for (let i = 0; i < list.length; i++) {
    const x = unwrapProxy(list[i]);
    if (views.has(x)) list[i] = views.get(x);
  }
  lent.now = list.slice();
  lent.version++;
}

// Puts `list` in the order `render` left it in, if other renders only reordered it since.
function backToOrder(list, lent, render) {
  const order = lent.renders.get(render)?.order;
  if (order === undefined || Object.isFrozen(list) || sameOrder(order, lent.now) || !sameMembers(order, lent.now)) return;
  order.forEach((x, i) => (list[i] = x));
  lent.now = order;
  lent.version++;
  // Something other than this render changed it, so the site keeps it. Nothing else may tell: the list
  // is as it was again, and one that then goes to a loop is followed no more (`crossedLists`).
  lent.kept = true;
}

// By render, the lists it has copies of, or that are known to be kept. Weakly: once nothing of the
// site's holds a list, nothing can change it.
const listsOf = new Map();

// What a call of `render` does to such lists: to `taken`, the one handed to it, to those that wait
// for a later call of the expression under the tokens `open` (`a | f | g(x)`: `f` gave one, `x`
// runs, then `g` gets it), to the one it gives, and to all others the render has, which any function
// may change that isn't known to touch nothing (`free`). Null for a call that has to do with none.
function lentCall(render, taken, open, linked, free) {
  const others = free ? undefined : listsOf.get(render);
  if (!linked && open.length === 0 && others === undefined) return null;
  const lists = new Map();
  const waiting = new Set(open);
  const add = (list, other = false) => {
    if (list === undefined || lists.has(list)) return;
    const lent = lentLists.get(list) ?? (other ? crossedLists.get(list) : undefined);
    if (lent === undefined) return;
    const from = lent.version;
    seeOrder(list, lent);
    // Brrrty has copies of one that crossed that it knows nothing of.
    if (lentLists.has(list)) backToOrder(list, lent, render);
    lists.set(list, { lent, from, left: lent.version, other });
  };
  const own = taken === null ? undefined : lentLists.get(taken.value)?.renders.get(render);
  if (own !== undefined) own.copies = own.copies.filter((c) => c.token !== taken.token);
  if (taken !== null) add(taken.value);
  for (const token of open) if (keptResults.has(token)) add(keptResults.get(token).value);
  for (const ref of others ?? []) add(ref.deref(), true);
  let mixed = false;
  const done = {};
  // What Brrrty is told of a list.
  const told = (lent) => [lent.id, lent.version, lent.kept && lent.version > 0 ? 1 : 0];
  return {
    // The call waits for something: other calls run from here on.
    waits() {
      for (const [list, l] of lists) {
        seeOrder(list, l.lent);
        l.left = l.lent.version;
        l.waited = true;
        const r = l.lent.renders.get(render);
        if (r !== undefined) r.order = l.lent.now;
      }
    },
    // The call is over.
    ended() {
      for (const [list, l] of lists) {
        const between = l.waited && l.lent.version !== l.left;
        // Only others changed it while this call waited, as far as can be seen: the render has it as
        // it was. (The order check runs the call alone.)
        if (between && l.other && sameOrder(list, l.lent.now)) {
          l.from = l.lent.version;
          continue;
        }
        // Another call found the list as this one had it half done, or changed it meanwhile.
        if (between) mixed = true;
        seeOrder(list, l.lent);
        const r = l.lent.renders.get(render);
        if (r === undefined) continue;
        // Changed by a function it wasn't given to.
        if (l.other && r.order !== l.lent.now && !sameOrder(r.order, l.lent.now)) l.lent.kept = true;
        r.order = l.lent.now;
      }
    },
    // It gives `list`, in the order `render` left it in unless this call changed that.
    gives(list) {
      const lent = lentLists.get(list);
      if (lent === undefined || lists.has(list)) return;
      const from = lent.version;
      if (sameOrder(list, lent.now)) backToOrder(list, lent, render);
      else seeOrder(list, lent);
      lists.set(list, { lent, from, left: lent.version, other: false });
    },
    // It gave `list`, to be taken under `token` (or null).
    gave(list, id, token) {
      let lent = lentLists.get(list);
      if (lent === undefined) {
        lent = { id, now: list.slice(), version: 0, renders: new Map(), kept: false };
        lentLists.set(list, lent);
      } else if (list !== taken?.value) {
        lent.kept = true;
      }
      let r = lent.renders.get(render);
      if (r === undefined) {
        lent.renders.set(render, (r = { order: lent.now, copies: [] }));
        let refs = listsOf.get(render);
        if (refs === undefined) listsOf.set(render, (refs = new Set()));
        refs.add(new WeakRef(list));
      }
      r.order = lent.now;
      if (token !== null || !r.copies.some((c) => c.token === null && c.order === lent.now)) r.copies.push({ token, order: lent.now });
      if (!lists.has(list)) lists.set(list, { lent, from: lent.version, left: lent.version, other: false });
      done.lent = told(lent);
    },
    // What Brrrty is told of it.
    report() {
      const resorted = [];
      let outdated = false;
      for (const { lent, from } of lists.values()) {
        if (lent.version !== from) resorted.push(told(lent));
        const r = lent.renders.get(render);
        outdated ||= r !== undefined && r.copies.some((c) => !(c.token !== null && waiting.has(c.token)) && !sameOrder(c.order, r.order));
      }
      if (resorted.length > 0) done.resorted = resorted;
      if (outdated) done.outdated = true;
      // Not in a replay, which runs one call at a time: the replies then differ.
      if (mixed) done.mixed = true;
      return done;
    },
  };
}

// Those of `renders` that were given a list the site is known to keep and to change (`kept`, or
// changed since any of these calls saw it).
function withUnsteadyLists(renders) {
  const unsteady = (ref) => {
    const list = ref.deref();
    const lent = list && (lentLists.get(list) ?? crossedLists.get(list));
    return lent !== undefined && ((lent.kept && lent.version > 0) || !sameOrder(list, lent.now));
  };
  return renders.filter((r) => [...(listsOf.get(r) ?? [])].some(unsteady));
}

// Every list a function gave, with the order it was in then and the call Brrrty made that it was
// given in, and those that another call gave again, which the config keeps. A page may show one in
// a loop, with no link for `lentCall` to follow it by.
const listsGivenOnce = new WeakMap();
const listsGivenAgain = new Map();
let listsGivenChanged = false;

// Notes a list that a function of the config, or one of a page, gave: the only place that says what
// "given again" means. One call may give a new list several times: a filter gives it to the computed
// function that called it, which returns it. `passedIn`: the caller had the list already. `late`: it
// is noted when the page may have changed it already, so the order now says nothing.
function noteListGiven(list, passedIn = false, turn = S().turn, late = false) {
  const first = listsGivenOnce.get(list);
  if (first === undefined) {
    // The config may keep one that was passed in too, from here on.
    listsGivenOnce.set(list, { order: list.slice(), turn, late });
    return;
  }
  const again = listsGivenAgain.get(list);
  if (passedIn || (again === undefined && first.turn === turn)) return;
  const order = again ?? first.order;
  listsGivenChanged ||= late || first.late || !sameOrder(list, order);
  listsGivenAgain.set(list, order);
}

// A `.11ty.js` template (or a permalink or computed function) calls the config's functions itself,
// outside `runOnce`: the list one gives is noted the same way (#1448).
function callNotingList(fn, self, args) {
  const result = fn.apply(self, args);
  const { turn } = S();
  const note = (value, late) => {
    const list = unwrapProxy(value);
    noteListOfCall(fn, args, list);
    if (!Array.isArray(list) || Object.isFrozen(list)) return;
    noteListGiven(list, args.some((a) => unwrapProxy(a) === list), turn, late);
  };
  if (utilTypes.isPromise(result)) notePromised(result, note);
  else note(result, false);
  return result;
}

// A promise is handed on as it is (one derived from it would be another object, settling later). The
// list of one that has its value is noted before the caller gets the promise, as a list given
// without one is: the caller may change it before it waits (#1564). Otherwise a `then` on the side
// notes it. That `then` handles a rejection, so there is none until the promise is seen to have
// given a value: a rejection nothing waits for stays unhandled.
const NativePromise = Promise;
const nativeThen = Promise.prototype.then;
const inspect = util.inspect;
const unsettled = new Map();
let stopSettled = null;

function showPromise(promise) {
  return inspect(promise, { depth: 0, breakLength: Infinity, maxArrayLength: 0, maxStringLength: 0, customInspect: false, colors: false });
}

function promiseState(shown) {
  return /^[^{]*\{\s*<(pending|rejected)>/.exec(shown)?.[1] ?? "fulfilled";
}

// The list a fulfilled promise has, read without waiting: Node has no public call for it, but
// `inspect` looks into the promise and hands the value to its `inspect.custom`. Undefined when there
// is none, or none that can be read this way (one of another realm or an array class).
function listInPromise(promise, shown) {
  // Only for a plain array: `inspect.custom` of anything else could be the site's.
  if (!/^[^{]*\{\s*\[(?:Array)?\]/.test(shown)) return undefined;
  const { custom } = inspect;
  const own = Object.getOwnPropertyDescriptor(Array.prototype, custom);
  let list;
  try {
    Object.defineProperty(Array.prototype, custom, {
      configurable: true,
      value() {
        list ??= this;
        return "";
      },
    });
  } catch {
    // The site has frozen it.
    return undefined;
  }
  try {
    inspect(promise, { depth: 0, customInspect: true });
  } finally {
    if (own) Object.defineProperty(Array.prototype, custom, own);
    else delete Array.prototype[custom];
  }
  return list;
}

// `note(value, late)`: at once for a list the promise already has. Any other comes after the caller
// has the promise, and may have changed the list: `late`.
function notePromised(promise, note) {
  // The `then` of a subclass would run the site's code.
  if (Object.getPrototypeOf(promise) !== NativePromise.prototype || Object.hasOwn(promise, "constructor")) return;
  const shown = showPromise(promise);
  const state = promiseState(shown);
  if (state === "fulfilled") {
    const list = listInPromise(promise, shown);
    if (list === undefined) nativeThen.call(promise, (value) => note(value, true));
    else note(list, false);
  }
  if (state !== "pending") return;
  let notes = unsettled.get(promise);
  if (notes === undefined) unsettled.set(promise, (notes = []));
  notes.push(note);
  stopSettled ??= v8.promiseHooks.onSettled(promiseSettled);
}

// Runs as `promise` is being settled, before it has its state.
function promiseSettled(promise) {
  if (!unsettled.has(promise)) return;
  queueMicrotask(() => {
    const notes = unsettled.get(promise);
    // Resolved with another promise, it is pending yet, and settles once more.
    const state = notes && promiseState(showPromise(promise));
    if (notes === undefined || state === "pending") return;
    unsettled.delete(promise);
    if (unsettled.size === 0) {
      stopSettled();
      stopSettled = null;
    }
    if (state === "fulfilled") nativeThen.call(promise, (value) => notes.forEach((note) => note(value, true)));
  });
}

// Whether a list the config keeps has changed, as far as the orders it was given in and is in now
// show.
function keptListChanged() {
  return listsGivenChanged || [...listsGivenAgain].some(([list, order]) => !sameOrder(list, order));
}

// The object itself, not a copy: what the call writes to it lands where 11ty's writes land,
// so a list the earlier function also kept sees the same change.
function ownedView(v) {
  const p = new Proxy(v, ownedMembrane);
  targetOf.set(p, v);
  return p;
}

// --- Lists and collection items, frozen instead of trapped. ---
//
// A filter that goes over a collection on every page reads millions of properties, and a trap for
// each is most of the build. Where the worker vouches for every file (`exportsMode` is "frozen":
// strict code only, and the watcher sees each error a write to a frozen object throws, caught or
// not), a list and a collection item Brrrty defined have a frozen stand-in instead of a Proxy:
// - a list is a list of its elements as `watch` gives them;
// - an item, and its `data`, has its texts, numbers and dates as they are, and a getter for each
//   object it holds, which gives what the Proxy's trap would.
// `watch` gives the same stand-in every time, and no Proxy of the same value, so what is one
// object in 11ty is one here. A write throws, and the build runs again with every write trapped;
// a look at a property's descriptor, which tells a stand-in from the value, sends it back too.
let plainReads = false;
// What a stand-in's getters need, in private fields of the stand-in itself: the value it stands
// for, the handler that would trap its reads and, for an item, its `data` as last read.
class StandIn extends (function (o) {
  return o;
}) {
  #value;
  #handler;
  #data;
  constructor(o, value, handler) {
    super(o);
    this.#value = value;
    this.#handler = handler;
  }
  static read(self, k) {
    const o = StandIn.#own(self);
    return o === null ? undefined : o.#handler.get(o.#value, k, o);
  }
  static data(self) {
    const o = StandIn.#own(self);
    if (o === null) return undefined;
    // While a page's own function runs, `data` may be that page's (see `dataOfItem`).
    if (liveRoots !== 0) return o.#handler.get(o.#value, "data", o);
    return (o.#data ??= o.#handler.get(o.#value, "data", o));
  }
  // `self` may be an object made from the stand-in (`Object.create(item)`).
  static #own(self) {
    let o = self;
    while (isObject(o)) {
      if (#value in o) return o;
      o = Object.getPrototypeOf(o);
    }
    return null;
  }
}
// The getter for each key, one for all stand-ins: they keep one shape, which V8 reads quickly.
const plainGetters = new Map();
const itemData = function () {
  return StandIn.data(this);
};

function plainGetter(k) {
  let get = plainGetters.get(k);
  if (get === undefined) {
    get = function () {
      return StandIn.read(this, k);
    };
    plainGetters.set(k, get);
    plainAccessors.add(get);
  }
  return get;
}

// A write to a key with a getter alone throws an error the watcher doesn't count, so the setter
// says it.
function plainSetter() {
  noteWrite();
}
// The functions a look at a stand-in's properties would find, where the value has none.
const plainAccessors = new WeakSet([itemData, plainSetter]);

// The only way a stand-in gets a getter. Freezing doesn't stop a setter, so it must always be the
// one that notes the write: another (a trap's own, say) would let a change through unseen.
function standInAccessor(p, k, get) {
  defineProperty(p, k, { get, set: plainSetter, enumerable: true });
}

// Only what the wire makes has a stand-in: no symbol, nothing hidden, no key of a list beyond its
// elements.
function plainKeys(v, extra) {
  if (!idOf.has(v)) return null;
  const keys = Reflect.ownKeys(v);
  return keys.length === Object.keys(v).length + extra ? keys : null;
}

function sealStandIn(p) {
  objectFreeze(p);
  frozenByUs.add(p);
  watchedObjects.add(p);
  return p;
}

// The frozen stand-in for the list or collection item `v`, or null where a Proxy must do.
function plainOf(v) {
  if (!Array.isArray(v)) {
    const p = isItem(v) && !unlistedItems.has(v) ? plainObject(v, membrane) : null;
    if (p !== null) membraneOf.set(v, p);
    return p;
  }
  if (plainKeys(v, 1) === null) return null;
  // A read of what a stand-in holds isn't seen, and a tag may write to an object in a list.
  if (writesTracked && v.some((x) => isObject(x) && !isDateValue(x) && !isItem(x))) return null;
  const p = new Array(v.length);
  // Before its elements: a list may hold itself.
  membraneOf.set(v, p);
  targetOf.set(p, v);
  const trapped = trappedLists.has(v);
  for (let i = 0; i < v.length; i++) {
    if (!hasOwn.call(v, i)) continue;
    // A trap stays one: read here, it would refuse a call that never reads the element, and leave
    // this list half filled for the next.
    const d = trapped ? reflectOwnDescriptor(v, i) : undefined;
    if (d !== undefined && d.get) standInAccessor(p, i, d.get);
    else p[i] = plainDate(watch(v[i]));
  }
  return sealStandIn(p);
}

// The frozen stand-in for the object `v`, whose objects are read as `handler` reads them.
function plainObject(v, handler) {
  const keys = plainKeys(v, 0);
  if (keys === null) return null;
  const p = Object.create(Object.getPrototypeOf(v));
  new StandIn(p, v, handler);
  targetOf.set(p, v);
  for (const k of keys) {
    const d = reflectOwnDescriptor(v, k);
    const fixed = "value" in d && (d.value === null || typeof d.value !== "object" || isDateValue(d.value));
    const get = k === "data" && handler === membrane ? itemData : plainGetter(k);
    if (fixed) defineProperty(p, k, { value: plainDate(d.value), enumerable: true });
    else standInAccessor(p, k, get);
  }
  return sealStandIn(p);
}

// `instanceof` asks a Proxy for its prototype, which a placeholder that may not be used refuses.
function isDateValue(v) {
  return !utilTypes.isProxy(v) && v instanceof OriginalDate;
}

// A Date read without a trap: its setters say when it is changed (see `watchedObjects`).
function plainDate(v) {
  if (isObject(v) && isDateValue(v)) watchedObjects.add(v);
  return v;
}

// A Date is handed out as it is: its time is checked after the call (see `takeWrote`). A function
// may keep it and change it in a later call that doesn't read it: its setters have it checked
// after that call too.
const handedDates = new WeakSet();
function noteDate(v) {
  const seen = W().touchedDates;
  if (!seen.has(v)) {
    seen.set(v, OriginalDate.prototype.getTime.call(v));
    handedDates.add(v);
  }
  return v;
}

// --- The Maps of the data. ---
//
// A Map crosses as its entries, so the one a function is handed is made again from them: Brrrty's
// templates never see a change to it. It is handed out as it is, as a Date is, so a change is found
// by its own methods, which say so whoever calls them and whenever (`mapWritten`), and by comparing
// what it holds, which finds one made in any other way (`Map.prototype.set.call(map, ...)`, a
// property of the site's own). Both count from the first call that was handed Maps inside its
// arguments (`sealedMaps`): before that no filter was given one, and only a function that writes
// to one is refused.
const sentMaps = new WeakSet();
let mapsSealed = false;
// A template changed a Map before `mapsSealed`: its page may print it, another page can't.
let mapChangedByTemplate = false;
// What each Map held when it was first handed out, by the Map.
const handedMaps = new Map();
// Up to how many values a Map is compared after each call that was handed it. A larger one is
// compared when the build is over.
const MAP_COMPARED = 2000;

function noteMap(v) {
  if (!mapsSealed || !sentMaps.has(v)) return v;
  let held = handedMaps.get(v);
  if (held === undefined) handedMaps.set(v, (held = mapHolds(v)));
  if (held.length <= MAP_COMPARED) W().touchedMaps.add(v);
  return v;
}

// All that a Map holds, and the lists, objects and Maps in it, as a flat list. No getter is run.
function mapHolds(map) {
  const held = [];
  const seen = new Set([map]);
  const see = (x) => {
    held.push(x);
    if (isObject(x) && typeof x !== "function" && !utilTypes.isProxy(x)) seen.add(x);
  };
  // What is added while it is walked is walked too.
  for (const o of seen) {
    held.push(Object.getPrototypeOf(o));
    if (utilTypes.isDate(o)) held.push(OriginalDate.prototype.getTime.call(o));
    if (utilTypes.isMap(o)) {
      const items = mapItems(o);
      held.push(items.length);
      items.forEach(see);
    }
    for (const k of Reflect.ownKeys(o)) {
      const d = openDescriptor(o, k);
      held.push(k);
      if ("value" in d) see(d.value);
      else held.push(d.get);
    }
  }
  return held;
}

function mapIsSame(map) {
  const held = handedMaps.get(map);
  const now = mapHolds(map);
  return now.length === held.length && now.every((x, i) => Object.is(x, held[i]));
}

// The Map `map` is about to be changed by a method of its own.
function mapWritten(map) {
  // Said once: `handedMapChanged` is for what no call was refused for.
  handedMaps.delete(map);
  if (mapsSealed || S().inFunction) markWrote(map);
  else mapChangedByTemplate = true;
}

// Whether a Map isn't what it was when it was handed out, once the build's calls are over.
function handedMapChanged() {
  for (const map of handedMaps.keys()) if (!mapIsSame(map)) return true;
  return false;
}

// The lists Brrrty defined that the site's code may have kept: every one it was handed, by whatever
// path (an argument, `this.ctx`, a collection item's data), as `watch` is the one place that hands
// them out. A list handed as an argument to a function that provably keeps none (`letsListsGo`)
// isn't one. The ids not yet told to Brrrty wait in `newlyHeld`: it doesn't follow a new order of
// such a list, which the code that kept it would show too.
const heldLists = new WeakSet();
let newlyHeld = [];
let lettingGo = null;

function noteHeldList(v) {
  if (v === lettingGo || heldLists.has(v)) return;
  const id = idOf.get(v);
  if (id === undefined) return;
  heldLists.add(v);
  newlyHeld.push(id);
}

// `pageObject(v)` for the argument at `i` of a call of `fn`.
function handArgument(fn, v, i) {
  const list = unwrapProxy(v);
  if (!Array.isArray(list) || !letsListsGo(fn, i)) return handData(v);
  lettingGo = list;
  try {
    return handData(v);
  } finally {
    lettingGo = null;
  }
}

function membraneFor(v) {
  return !writesFollowed ? membrane : !writesTracked ? untrackedMembrane : Array.isArray(v) ? listMembrane : objectMembrane;
}

function watch(v) {
  if (v === null || typeof v !== "object") return v;
  if (Array.isArray(v)) noteHeldList(v);
  handOut(v);
  // Most reads are of a value already wrapped.
  const known = membraneOf.get(v);
  if (known) return known;
  if (targetOf.has(v) || utilTypes.isProxy(v)) return v;
  if (v instanceof OriginalDate) return noteDate(v);
  if (!Array.isArray(v) && !isPlainObject11ty(v)) return noteMap(v);
  if (plainReads && !maySendOld(v)) {
    const plain = plainOf(v);
    if (plain !== null) return plain;
  }
  const p = wrapSent(v, isItem(v) ? itemMembrane : isPageObject(v) ? pageMembraneOf(membraneFor(v)) : membraneFor(v));
  membraneOf.set(v, p);
  targetOf.set(p, v);
  return p;
}

// --- Which object is which. ---
//
// 11ty merges the data files into each page's data (`Merge` in
// @11ty/eleventy-utils): every page gets its own copy of each plain
// object, down to the first list or other value, which pages share. So
// `site.author` is one object within a page and another in the next,
// while `site.posts` and what is in it are the same everywhere. Brrrty
// keeps one of each value, so a page's data is read through a view: a
// plain object reached from the page's data through plain objects only
// is that page's own (one view for each place), and anything else is one
// for everybody (`watch`).
//
// A paginated page's data is 11ty's `ProxyWrap` of the pagination's values
// over the template's data: reading a plain object that the template's
// data has gives a new wrapper every time, so `data.site !== data.site`
// there. `page`, the frozen `eleventy` and `pkg`, the alias, and computed
// values the template's data didn't have are the values themselves.

const SHARED_AT_ROOT = new Set(["page", "eleventy", "pkg", "collections"]);
const SAME_WHEN_PAGED = new Set(["page", "eleventy", "pkg"]);
// The live `page` objects by what they say, and the data of the pages
// being read, so that one page has one of each however it is reached.
const pageObjects = new Map();
// The same, by the object itself, so a filter that reads `item.page` of thousands of items on
// every page doesn't make each one's key again. A write to any of them drops both.
let pageObjectOf = new WeakMap();
const rootOfData = new WeakMap();
// How many requests have a `liveRoot`: with none, an item's `data` is the same on every read.
let liveRoots = 0;
function setLiveRoot(root) {
  const s = S();
  if ((s.liveRoot === null) !== (root === null)) liveRoots += root === null ? -1 : 1;
  s.liveRoot = root;
}


// The key of each `page` object Brrrty defined, worked out once: a computed function that goes over
// a collection reads every item's `data` on every page. A write to one drops them all.
let pageKeys = new WeakMap();

function pageKeyOf(page) {
  if (page === null || typeof page !== "object") return null;
  let key = pageKeys.get(page);
  if (key === undefined) {
    key = pageKeyText(page);
    if (idOf.has(page)) pageKeys.set(page, key);
  }
  return key;
}

function pageKeyText(page) {
  const d = ownDescriptor(page, "inputPath");
  if (!d || typeof d.value !== "string") return null;
  const text = (name) => {
    const x = ownDescriptor(page, name);
    if (!x || !("value" in x)) return "";
    // Not by the date's own method: this is no read of the site's (see `sentDate`).
    return `${typeof x.value}:${isObject(x.value) && isDateValue(x.value) ? OriginalDate.prototype.toString.call(x.value) : String(x.value)}`;
  };
  // `date`, `outputFileExtension` and `templateSyntax` are in the key too: the page `addDateParsing`
  // callbacks see (no `date` yet) is not the page the preprocessors and templates get.
  return `${d.value}\0${text("url")}\0${text("outputPath")}\0${text("date")}\0${text("outputFileExtension")}\0${text("templateSyntax")}`;
}

// What `page` says beyond which page it is: its computed keys. A permalink function placing a
// paginated page sees it before computed data gave it `lang`, and its renders must not get that one.
function pageSays(page) {
  return Object.keys(page)
    .sort()
    .map((k) => {
      const d = ownDescriptor(page, k);
      const v = d && "value" in d ? d.value : undefined;
      // The page's whole source is left out: `inputPath` already tells which.
      return k === "rawInput" || v === null || typeof v === "object" ? k : `${JSON.stringify(k)}:${typeof v}:${String(v)}`;
    })
    .join("\0");
}

function pageObject(v) {
  // One for everybody, as what is in a list.
  if (writesFollowed && isObject(v)) seeListed(v);
  const known = pageObjectOf.get(v);
  if (known !== undefined) return handOut(known);
  if (targetOf.has(v) || utilTypes.isProxy(v)) return v;
  const which = Array.isArray(v) ? null : pageKeyOf(v);
  if (which === null) return watch(v);
  const key = `${which}\0${pageSays(v)}`;
  let p = pageObjects.get(key);
  if (!p) {
    p = watch(v);
    pageObjects.set(key, p);
  }
  pageObjectOf.set(v, p);
  return handOut(p);
}

function isItem(t) {
  return hasOwn.call(t, "inputPath") && hasOwn.call(t, "url") && hasOwn.call(t, "page");
}

// What identifies a page's data: its `page`, and which of a pagination's
// pages it is.
function dataKeyOf(data) {
  const page = ownDescriptor(data, "page");
  const key = page && "value" in page ? pageKeyOf(unwrapProxy(page.value)) : null;
  if (key === null) return null;
  const pg = ownDescriptor(data, "pagination");
  const at = pg && pg.value !== null && typeof pg.value === "object" ? unwrapProxy(pg.value).pageNumber : undefined;
  return `${key}\0${typeof at === "number" ? at : ""}`;
}

// Whether `dataKeyOf(data)` is `key`, which isn't put together for that where its first part tells: a
// function that looks a page up in a collection asks this of every item, for every link of every page.
function hasDataKey(data, key) {
  const page = ownDescriptor(data, "page");
  const which = page && "value" in page ? pageKeyOf(unwrapProxy(page.value)) : null;
  return which !== null && which.length < key.length && key.startsWith(which) && key === dataKeyOf(data);
}

// A collection item's `data`: the data of the page being built when it
// is that page's, and one view of it otherwise.
function dataOfItem(v) {
  // One that has a view is a plain object.
  const known = rootOfData.get(v);
  if (known === undefined && (targetOf.has(v) || utilTypes.isProxy(v) || Array.isArray(v) || !isPlainObject11ty(v))) return watch(v);
  const lr = S().liveRoot;
  if (lr !== null && lr.key !== null && hasDataKey(v, lr.key)) return lr.view;
  if (known !== undefined) return known;
  const p = rootView(v, null, plainReads, true);
  rootOfData.set(v, p);
  return p;
}

// The item whose `data` was read last, what that gave, and whose page was being built (`live`): a
// computed function that goes over a collection reads `item.data.title`, `item.data.tags` and so on, and
// finding out each time whose data it is takes longer than the read. Forgotten at any write, and at
// each line from Brrrty. Only for values Brrrty defined: the site may change its own unseen.
const lastData = { item: null, live: null, given: null, again: 0 };

function noteLastData(item, data, given) {
  // (For any other call it is the same whoever asks, and found at once.)
  const live = S().liveRoot;
  if (live === null || live.key === null) return;
  // Of a page that shares its `page` with others, or the one being built, which it is can change.
  if (rootOfData.get(data) !== given) return;
  if (!idOf.has(item) || sitesOwn.has(item) || !idOf.has(data) || sitesOwn.has(data)) return;
  const page = ownDescriptor(data, "page");
  const at = page !== undefined && "value" in page ? unwrapProxy(page.value) : null;
  if (at === null || !pageKeys.has(at) || live.key.startsWith(pageKeys.get(at))) return;
  lastData.item = item;
  lastData.live = live;
  lastData.given = given;
}

// The handler of each view, by the view.
const viewHandlers = new WeakMap();

// Whether what `handler` views isn't the data of what `s` runs. What is read through a collection
// item is noted by its key instead (`itemKeys`).
function viewKept({ top }, s) {
  if (top === null || top.item) return false;
  const live = s.liveRoot;
  return s.closed || live === null || viewHandlers.get(live.view)?.top !== top;
}

const ownerOfView = ({ top }) => ownKey(top)?.split("\0")[0] ?? null;

// Before a look at `t` through its view: whether the request reaches what it holds.
function lookAt(handler, t) {
  if (!writesTracked) return true;
  if (!viewKept(handler, S())) return true;
  noteKept(t, ownerOfView(handler));
  return false;
}

const ownHandler = {
  __proto__: null,
  get(t, k, r) {
    if (++readMeter.n > readMeter.max) throw readMeter.over();
    const reaches = lookAt(this, t);
    const v = Reflect.get(t, k, r);
    if (v === null || typeof v !== "object") return v;
    if (writesTracked && reaches) S().reached.add(unwrapProxy(v));
    const d = reflectOwnDescriptor(t, k);
    if (d && !d.configurable && "value" in d && !d.writable) return v;
    return handOut(this.child(k, v));
  },
  getOwnPropertyDescriptor(t, k) {
    const reaches = lookAt(this, t);
    const d = openDescriptor(t, k);
    if (d && "value" in d && d.configurable && d.value !== null && typeof d.value === "object") {
      if (writesTracked && reaches) S().reached.add(unwrapProxy(d.value));
      d.value = handOut(this.child(k, d.value));
    }
    return d;
  },
  set: membrane.set,
  defineProperty: membrane.defineProperty,
  deleteProperty: membrane.deleteProperty,
  setPrototypeOf: membrane.setPrototypeOf,
  preventExtensions: membrane.preventExtensions,
  // The view of the value at `k`.
  child(k, v) {
    const scope = this.scope;
    const see = scope === null ? watch : scope.see;
    if (scope !== null && this.root && k === "collections") {
      const own = scope.collections(v, this.paged);
      if (own !== null) return own;
    }
    // An item's data holds a data file's list in the order it was made in: Brrrty is told what a
    // call read of it.
    if (this.item) S().itemKeys.add(k);
    if (targetOf.has(v) || utilTypes.isProxy(v)) {
      // An open `collections` is a wrapper already; a paginated page
      // reads a new one each time.
      if (this.paged && k === "collections" && typeof k === "string") return freshView(v, false);
      return v;
    }
    if (typeof k !== "string" || Array.isArray(v) || !isPlainObject11ty(v)) return see(v);
    if (this.root && k === "page") return pageObject(v);
    // A collection item is the live page, put there after 11ty's merge (a config collection linked
    // the page to it, a computed function returned it): no page has its own copy.
    if (isItem(v)) return watch(v);
    if (this.root) {
      if (k === "eleventy" || k === "pkg") iceReserved(v);
      if (this.paged) {
        if (SAME_WHEN_PAGED.has(k)) return watch(v);
        if (this.same.has(k)) return see(v);
        return freshView(v, k !== "pagination", scope);
      }
      if (SHARED_AT_ROOT.has(k)) return watch(v);
    } else if (this.fresh) {
      return freshView(v, true, scope);
    }
    // What the calling template handed the function is the page's own
    // (see `liveOwn`): the same object here as there.
    const lo = S().liveOwn;
    if (lo !== null && lo.args.has(v) && ownKey(this.top) === lo.key) return lo.args.get(v);
    // An object of the page's own, as `this.ctx` and an argument give it.
    if (writesFollowed) {
      if (listed.has(v)) return see(v);
      const owner = scope === null && !this.top?.item ? ownerOfView(this) : null;
      if (owner !== null) return ownedBy(owner, v);
    }
    if (this.kids === null) scope?.caches.push(this);
    const kids = (this.kids ??= new Map());
    const have = kids.get(k);
    if (have !== undefined && have.t === v) return have.p;
    const p = view(v, { __proto__: viewHandler(), root: false, paged: false, fresh: false, same: null, kids: null, top: this.top, scope });
    scope?.gave(p, v);
    kids.set(k, { t: v, p });
    return p;
  },
};

// 11ty freezes `eleventy` and `pkg`, and what is in them.
const iced = new WeakSet();
function iceReserved(v) {
  if (v === null || typeof v !== "object" || iced.has(v) || utilTypes.isProxy(v)) return;
  iced.add(v);
  if (!Array.isArray(v) && !isPlainObject11ty(v)) return;
  for (const k of Object.keys(v)) {
    const d = ownDescriptor(v, k);
    if (d && "value" in d) iceReserved(d.value);
  }
  objectFreeze(v);
}

// The same where tags may write to a page's data: a look at its keys counts too.
const followedHandler = {
  __proto__: ownHandler,
  has(t, k) {
    lookAt(this, t);
    return Reflect.has(t, k);
  },
  ownKeys(t) {
    lookAt(this, t);
    return Reflect.ownKeys(t);
  },
};
const viewHandler = () => (writesTracked ? followedHandler : ownHandler);

function view(v, handler) {
  const p = new Proxy(v, handler);
  if (writesTracked && handler.top) viewHandlers.set(p, handler);
  targetOf.set(p, unwrapProxy(v));
  return p;
}

// A wrapper nothing else has: with `deep`, what is read through it is
// new each time as well; without, it is the values themselves.
function freshView(v, deep, scope = null) {
  if (scope !== null) return scope.gave(view(v, deep ? { __proto__: FRESH, scope } : scope.handler), v);
  return view(v, deep ? FRESH : membrane);
}
// Nothing is kept for a view like that, so they share one handler.
const FRESH = { __proto__: ownHandler, root: false, paged: false, fresh: true, same: null, kids: null, top: null, scope: null };

// A page's data as its functions and templates see it. `same` names the
// keys of a paginated page's data that are the values themselves, when
// known (see `pageOpen`).
// `item`: it is a collection item's.
// `scope`: the render it is for has lists of its own.
function rootView(data, same, plain = false, item = false, scope = null) {
  if (data === null || typeof data !== "object" || targetOf.has(data) || utilTypes.isProxy(data)) return watch(data);
  if (Array.isArray(data) || !isPlainObject11ty(data)) return watch(data);
  const pg = ownDescriptor(data, "pagination");
  const pgv = pg && "value" in pg ? unwrapProxy(pg.value) : null;
  const paged = pgv !== null && typeof pgv === "object" && Array.isArray(pgv.items) && typeof pgv.pageNumber === "number";
  let keys = null;
  if (paged) {
    keys = new Set(same || []);
    if (typeof pgv.alias === "string") keys.add(pgv.alias.split(".")[0]);
    if (same === null) {
      // Not known: a computed value is taken to be one the template's
      // data didn't have.
      const computed = ownDescriptor(data, "eleventyComputed");
      const cv = computed && "value" in computed ? unwrapProxy(computed.value) : null;
      if (cv !== null && typeof cv === "object") for (const k of Object.keys(cv)) keys.add(k);
    }
  }
  const handler = { __proto__: viewHandler(), root: true, paged, fresh: false, same: keys, kids: null, top: null, data, key: undefined, item, scope };
  handler.top = handler;
  const p = (plain ? plainObject(data, handler) : null) ?? view(data, handler);
  if (writesTracked) viewHandlers.set(p, handler);
  // Not among what the scope looks for after the render: 11ty makes this object new for every
  // page, so code that only keeps it (the helpers eleventy-plugin-webc sets) can't tell. A list
  // read through it later is caught then.
  return p;
}

// A function a Nunjucks or Liquid template calls gets its arguments from
// Brrrty, not through the page's data. In 11ty they are the page's own
// objects, so `p.data.author === author` holds for the page's own item in
// a collection and for no other. Brrrty says whose template is calling
// (`own`), and while the call runs, a plain object among its arguments
// is what that page's data gives wherever it holds the same value.


// Which page a root view's data is (see `dataKeyOf`), worked out once.
function ownKey(top) {
  if (top === null) return null;
  if (top.key === undefined) top.key = dataKeyOf(top.data);
  return top.key;
}

// Before a call: a write nothing was running for. A function kept the
// data it was given and changed it after it returned (in a timer, or a
// promise nothing waited for), so what the workers keep may have changed:
// they forget it, and the build is refused.
function lateWrite() {
  const wrote = takeWrote();
  const used = lateMapUse;
  lateMapUse = null;
  if (wrote === null) return used === null ? null : { refused: used, impure: true };
  refusedChange();
  dropPersistent();
  return {
    wrote,
    refused: used ??
      "a function or a template changes the data it was given after it returns (in a timer, or a promise nothing waits for), which 11ty keeps for later pages and templates; Brrrty can't follow that",
    impure: true,
    dropShared: true,
  };
}

// After a call: what it wrote to of its data (see `wroteTo`), or null.
function takeWrote() {
  // A request's own, and what an earlier request left running wrote since.
  let out = false;
  const targets = new Set();
  for (const st of S() === baseState ? [baseState] : [S(), baseState]) {
    for (const [d, t] of st.touchedDates) {
      // `Object.is`: an Invalid Date's time is `NaN`, which is the same when unchanged.
      if (Object.is(OriginalDate.prototype.getTime.call(d), t)) continue;
      out = true;
      noteLost(d);
      dateBefore.set(d, t);
      targets.add(d);
    }
    st.touchedDates = new Map();
    for (const map of st.touchedMaps) {
      // One changed by its own methods was noted.
      if (!handedMaps.has(map) || mapIsSame(map)) continue;
      handedMaps.delete(map);
      out = true;
      targets.add(map);
    }
    st.touchedMaps = new Set();
    out ||= st.wrote;
    st.wrote = false;
    for (const t of st.writes) targets.add(t);
    st.writes = new Set();
  }
  if (out && !itemsMayBeOld) {
    const told = new Set(S().lost?.log.map((w) => w.target));
    // Not a date: an item holds its own in more places than the key that is told.
    // Whether what is told is withheld is known once it is (see `finishRequest`).
    itemsMayBeOld = targets.size === 0 || ![...targets].every((t) => told.has(t) && !dateBefore.has(t));
  }
  return out ? wroteTo(targets) : null;
}

// Forget the kept values: one was changed. Brrrty defines what it needs
// again, under new ids.
function dropPersistent() {
  if (writesTracked) identitiesLost = true;
  for (const o of objects) if (o !== null && typeof o === "object") forgotten.add(o);
  objects = [];
  idOf = new Map();
  pageObjects.clear();
  pageObjectOf = new WeakMap();
  pageKeys = new WeakMap();
  lastData.item = null;
  heldRanges = [];
  keptVars.clear();
}

// --- What a function keeps after a refused change. ---
//
// Brrrty sends the values again as they were, without what a refused call changed, which 11ty kept.
// A function that keeps one of these may show it in a later call that isn't handed it, so no page
// shows that Brrrty knows of. So a value sent since is marked as it is wrapped (`wrapSent`,
// `sentDate`), each request notes what it is handed (`handed`), and any read of a marked value by a
// request that wasn't handed it refuses that call. Its wrapper stays the same one, so what a
// function keeps by object is found again.

// Set once a change is refused. A build whose calls Brrrty follows never has it, and pays nothing.
let sentMayBeOld = false;
// Set once something was changed that no key withheld from an item stands for: what isn't in a
// collection callback's log, and what `allWithheld` says no to. For the rest, Brrrty sends the items
// again with a trap under each key written, so one kept since can be read. (One kept before a later refused change lacks the traps of
// that: its id is forgotten.) Of any other change the items say nothing.
let itemsMayBeOld = false;
const mayBeOld = new WeakSet();

const READS_KEPT = "reads a value that the config kept from an earlier call, which may lack what a refused function changed since";

// What a try of a collection's callback says of a result that isn't the same in every order.
const FOLLOWS = "the result follows the order the pages were added in";

// The kept values lack a change that was refused, or will once Brrrty sends them again. (A replay
// runs only what the build didn't refuse.)
function refusedChange() {
  if (!REPLAY_ROLE) sentMayBeOld = true;
}

// Whether `v` was sent since: what was before is forgotten, and has the change.
const maySendOld = (v) => sentMayBeOld && idOf.has(v);

// `v`, as the running request is handed it.
function handOut(v) {
  if (sentMayBeOld && isObject(v)) S().handed.add(unwrapProxy(v));
  return v;
}

// What the call before it in an expression made is handed with all it holds: a call may give that on
// without a look at it (`sort` doesn't read a list of one).
function handMade(made) {
  if (!sentMayBeOld) return;
  const seen = new Set();
  const todo = [made];
  while (todo.length !== 0) {
    const o = unwrapProxy(todo.pop());
    if (!isObject(o) || seen.has(o)) continue;
    seen.add(o);
    handOut(o);
    // What Brrrty sent goes by its id, and a read inside it hands out what that gives.
    if (mayBeOld.has(o) || utilTypes.isProxy(o) || !(Array.isArray(o) || isPlainObject11ty(o))) continue;
    for (const k of Object.keys(o)) todo.push(ownDescriptor(o, k)?.value);
  }
}

// The page in a call's `this` isn't wrapped, so its date is read there without a trap.
function handThis(self) {
  if (!sentMayBeOld || !isObject(self)) return;
  const page = unwrapProxy(ownDescriptor(self, "page")?.value);
  if (isObject(page) && !utilTypes.isProxy(page)) handOut(ownDescriptor(page, "date")?.value);
}

// Before a read of anything of `o`, whatever the key.
function noteOldRead(o) {
  if (!isObject(o) || !mayBeOld.has(o)) return;
  // Every key of this item that lacks a change is a trap, here and in a page that is given it.
  if (!itemsMayBeOld && idOf.has(o) && isItem(o)) return;
  const s = S();
  if (!s.handed.has(o)) s.refusedInCall ??= READS_KEPT;
}

// The Proxy for `v`, with `handler`.
function wrapSent(v, handler) {
  if (!maySendOld(v)) return new Proxy(v, handler);
  mayBeOld.add(v);
  return new Proxy(v, checkingReads(handler));
}

// `handler`, with every trap that reads the object noting that first.
const checkingHandlers = new WeakMap();
function checkingReads(handler) {
  let checking = checkingHandlers.get(handler);
  if (checking === undefined) {
    checking = { __proto__: handler };
    for (const trap of ["get", "has", "ownKeys", "getOwnPropertyDescriptor"]) {
      const read = handler[trap] ?? Reflect[trap];
      checking[trap] = function (o, ...rest) {
        noteOldRead(o);
        return Reflect.apply(read, this, [o, ...rest]);
      };
    }
    checkingHandlers.set(handler, checking);
  }
  return checking;
}

// A date is handed out as it is. One sent since a refused change has a prototype of its own, whose
// methods note the read.
let checkingDate = null;
function sentDate(d) {
  if (!sentMayBeOld) return d;
  mayBeOld.add(d);
  handOut(d);
  if (checkingDate === null) {
    checkingDate = Object.create(OriginalDate.prototype);
    for (const k of Reflect.ownKeys(OriginalDate.prototype)) {
      const read = OriginalDate.prototype[k];
      if (k === "constructor" || typeof read !== "function") continue;
      const { [read.name]: checked } = {
        [read.name](...args) {
          noteOldRead(this);
          return Reflect.apply(read, this, args);
        },
      };
      defineProperty(checkingDate, k, { value: checked, writable: true, configurable: true, enumerable: false });
    }
    datePrototypes.add(checkingDate);
  }
  return Object.setPrototypeOf(d, checkingDate);
}

// --- The clock, timers and random numbers. ---
//
// `Date.now()`, `new Date()`, `Date()`, `Intl.DateTimeFormat`'s `format()`
// with no date, `performance.now()`, `process.hrtime()`, `process.uptime()`
// and the random sources of `Math` and `crypto` give what they always give,
// as under 11ty, and each value is recorded: while the data files load,
// for the whole load; during a page's call, for that call (sent back with
// its reply). The replay check (see `replay` in the client) hands each
// replayed load and call the same values, so the check only sees what the
// order of calls changes. A value read in a `vm` context isn't seen.

const OriginalDate = Date;
const originalNow = Date.now;
// seeded: start
// Seeded `Math.random` and `crypto`, the same code in xtask's preload
// (`seed-random.cjs`) and Brrrty's Node worker (a test compares the two). Each
// place in the code that draws has its own mulberry32 stream, so draws made
// elsewhere (11ty's dependencies draw as they load) don't shift a site's
// numbers. `stream(below)` is the stream of the place that called `below`.
function seededStreams(seed) {
  const streams = new Map();
  const stackBelow = (below) => {
    const trace = {};
    const limit = Error.stackTraceLimit;
    Error.stackTraceLimit = 24;
    Error.captureStackTrace(trace, below);
    const stack = String(trace.stack);
    Error.stackTraceLimit = limit;
    return stack.split("\n").slice(1);
  };
  // This file, whose own frames are never the calling place.
  const own = /(?:at |\()([^()]+):\d+:\d+\)?$/.exec(stackBelow()[0])[1];
  // The line of a function made from text names first where it was made: in the worker, this file.
  const placeOf = (line) => (line.includes("(eval at ") ? line.slice(line.lastIndexOf(", ")) : line);
  // Nor are Node's, or nanoid's: a place that asks for an id is the one that draws it.
  const passed = (line) => line.includes(own) || /[( ]node:|[\\/]node_modules[\\/]nanoid[\\/]/.test(line);
  return function stream(below) {
    // The caller's file name, line and column: the two builds' folders differ.
    const frame = stackBelow(below)
      .map(placeOf)
      .filter((line) => !passed(line))
      .map((line) => /([^\/\\( ]+):(\d+:\d+)\)?$/.exec(line.replace(/\?[^:)]*/, "")))
      .find(Boolean);
    const place = frame ? `${frame[1]}:${frame[2]}` : "";
    return function next() {
      let a = streams.get(place);
      if (a === undefined) {
        a = 0x811c9dc5;
        for (const c of `${seed}:${place}`) a = Math.imul(a ^ c.codePointAt(0), 0x01000193) >>> 0;
      }
      a = (a + 0x6d2b79f5) >>> 0;
      streams.set(place, a);
      let t = Math.imul(a ^ (a >>> 15), a | 1);
      t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  };
}

// `crypto`'s random functions, giving the seeded stream of the calling place.
// Each calls the real one first, so it refuses what Node refuses.
function seedCrypto(crypto, stream) {
  const draw = (length, next) => Uint8Array.from({ length }, () => next() * 256);
  const bytesOf = (v) => (ArrayBuffer.isView(v) ? new Uint8Array(v.buffer, v.byteOffset, v.byteLength) : new Uint8Array(v));
  // The part of `buffer` a `randomFill` call names, its offset and size in elements.
  const partOf = (buffer, offset = 0, size) => {
    const unit = buffer.BYTES_PER_ELEMENT ?? 1;
    const bytes = bytesOf(buffer);
    return bytes.subarray(offset * unit, size === undefined ? bytes.length : (offset + size) * unit);
  };
  const { randomBytes, randomFillSync, randomFill, randomUUID, randomInt } = crypto;
  const web = crypto.webcrypto;
  const getRandomValues = web.getRandomValues.bind(web);

  crypto.randomBytes = function seededBytes(size, callback) {
    const next = stream(seededBytes);
    if (typeof callback !== "function") {
      const bytes = randomBytes(size, callback);
      bytes.set(draw(bytes.length, next));
      return bytes;
    }
    let drawn;
    randomBytes(size, (error, bytes) => {
      if (!error) bytes.set(drawn);
      callback(error, bytes);
    });
    drawn = draw(size, next);
  };
  crypto.randomFillSync = function seededFillSync(buffer, offset, size) {
    const next = stream(seededFillSync);
    randomFillSync(buffer, offset, size);
    const part = partOf(buffer, offset, size);
    part.set(draw(part.length, next));
    return buffer;
  };
  crypto.randomFill = function seededFill(buffer, ...rest) {
    const next = stream(seededFill);
    const callback = rest.pop();
    if (typeof callback !== "function") return randomFill(buffer, ...rest, callback);
    let drawn;
    randomFill(buffer, ...rest, (error) => {
      if (!error) partOf(buffer, ...rest).set(drawn);
      callback(error, buffer);
    });
    drawn = draw(partOf(buffer, ...rest).length, next);
  };
  crypto.randomUUID = function seededUUID(options) {
    const next = stream(seededUUID);
    randomUUID(options);
    const bytes = Buffer.from(draw(16, next));
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    return bytes.toString("hex").replace(/^(.{8})(.{4})(.{4})(.{4})/, "$1-$2-$3-$4-");
  };
  crypto.randomInt = function seededInt(...args) {
    const next = stream(seededInt);
    const callback = typeof args.at(-1) === "function" ? args.pop() : null;
    const checked = randomInt(...args);
    const [min, max] = args.length > 1 ? args : [0, args[0] ?? checked + 1];
    const n = min + Math.floor(next() * (max - min));
    if (callback === null) return n;
    randomInt(...args, (error) => callback(error, n));
  };
  // `node:crypto`'s own `getRandomValues` calls this one.
  web.getRandomValues = function seededValues(array) {
    const next = stream(seededValues);
    getRandomValues(array);
    const bytes = bytesOf(array);
    bytes.set(draw(bytes.length, next));
    return array;
  };
  web.randomUUID = function seededWebUUID() {
    return crypto.randomUUID();
  };
}
// seeded: end
// `BRRRTY_JS_RANDOM_SEED` is set only by Brrrty's corpus and compat harness.
const seeded = process.env.BRRRTY_JS_RANDOM_SEED !== undefined ? seededStreams(process.env.BRRRTY_JS_RANDOM_SEED) : null;
const originalRandom = Math.random;
let clockPhase = "load"; // "load" | "calls"
const clockRecord = [];



// One read of an ambient source: `real()` gives it, `toJson`/`fromJson`
// carry it in the record.
// A record is a list of `[kind, value]`, or of `[kind, value, n]` for a
// value read `n` times in a row: a loop that waits for the time
// (`while (Date.now() < t + 100)`) reads it millions of times. A replayed
// load or call is handed its own values first; a replayed call that reads
// more of a kind than it read the first time (a value it saves, read first
// by another page the first time: `t ??= new Date()`) gets the first run's
// values of that kind in the order the first run read them.
let globalFeed = null; // by kind, a `feedOf` each
// The entries of `clockRecord` before this one belong to a load that has been
// sent, or started before the one that is reading: they don't grow.
let clockSeal = 0;

// Values handed back, read in order without taking the list apart.
const feedOf = (list) => ({ list, at: 0, used: 0, taken: 0 });

// The next value of `feed`, if it is one of `kind`.
function takeFed(feed, kind) {
  const next = feed.list[feed.at];
  if (next === undefined || next[0] !== kind) return undefined;
  feed.taken += 1;
  if (++feed.used >= (next[2] ?? 1)) {
    feed.at += 1;
    feed.used = 0;
  }
  return next;
}

// While `atFixedTime` runs, how many reads it made; else null.
let fixedReads = null;
// What each clock gives there: what its first read gave.
const fixedValues = new Map();
const CLOCKS = new Set(["now", "perf", "hrtime", "hrbig", "uptime"]);

// Runs `read` with the clocks standing still, at the same time in every run, and outside the
// record: for Brrrty's own reads of a site's getter, which compare what it gives.
function atFixedTime(read) {
  const outer = fixedReads;
  fixedReads = 0;
  try {
    return read();
  } finally {
    fixedReads = outer;
  }
}

// While `atOneTime` runs, the time its first read gave, and how many reads it made; else null.
let oneTime = null;

// Runs `read` with `Date.now()` standing still at the time it is, which is read and recorded once:
// for sending a value whose getters are read twice, a moment apart.
function atOneTime(read) {
  const outer = oneTime;
  oneTime = { at: undefined, reads: 0 };
  try {
    return read();
  } finally {
    oneTime = outer;
  }
}

function ambient(kind, real, toJson = (v) => v, fromJson = (v) => v) {
  // Code that waits for time to pass would never end: past so many reads it gets the real clock.
  if (fixedReads !== null && CLOCKS.has(kind) && fixedReads++ < STOPPED_READS) {
    if (!fixedValues.has(kind)) fixedValues.set(kind, real());
    return fixedValues.get(kind);
  }
  const still = oneTime !== null && kind === "now" && oneTime.reads++ < STOPPED_READS ? oneTime : null;
  if (still !== null && still.at !== undefined) return still.at;
  const st = S();
  const calling = clockPhase === "calls";
  let fed = st.clockFeed === null ? undefined : takeFed(st.clockFeed, kind);
  if (fed === undefined && calling && globalFeed !== null && globalFeed.has(kind)) fed = takeFed(globalFeed.get(kind), kind);
  const v = fed === undefined ? real() : undefined;
  const json = fed === undefined ? toJson(v) : fed[1];
  const record = calling ? st.callClock : clockRecord;
  const last = record.length > (calling ? 0 : clockSeal) ? record[record.length - 1] : undefined;
  if (last !== undefined && last[0] === kind && last[1] === json) last[2] = (last[2] ?? 1) + 1;
  else record.push([kind, json]);
  const gave = fed === undefined ? v : fromJson(json);
  if (still !== null) still.at = gave;
  return gave;
}

// A clock frozen at `SOURCE_DATE_EPOCH` (whole seconds) needs
// `BRRRTY_JS_FREEZE_CLOCK=1` as well: the epoch alone leaves JavaScript's clock
// live, as 11ty's is. Only Brrrty's own harnesses (xtask, `doctor --verify`) set
// it, instead of preloading a shim that would send the worker to the walk.
const frozenNowMs = process.env.BRRRTY_JS_FREEZE_CLOCK === "1" && /^[0-9]+$/.test(process.env.SOURCE_DATE_EPOCH ?? "") ? Number(process.env.SOURCE_DATE_EPOCH) * 1000 : null;
// A call whose clock is stopped (`req.now`) sees it move a millisecond at each read after this
// many: it may be waiting for time to pass (`while (Date.now() < t + 5)`), and would never end.
// It never sees the live clock, so the same reads give the same times in every order tried.
const STOPPED_READS = 1000;
const unstoppedNow = () => {
  const st = S();
  if (st.stoppedNow === null) return originalNow.call(OriginalDate);
  return st.stoppedNow + Math.max(0, ++st.stoppedReads - STOPPED_READS);
};
const nowMs = () => ambient("now", () => (frozenNowMs !== null ? frozenNowMs : unstoppedNow()));

// Replace a function property, whatever kind of property it is; one that
// can't be replaced stays as it is.
function setFn(obj, name, fn) {
  try {
    const d = ownDescriptor(obj, name);
    Object.defineProperty(obj, name, {
      value: fn,
      writable: true,
      configurable: true,
      enumerable: d ? d.enumerable : false,
    });
  } catch {
    // Left as it is.
  }
}

function PatchedDate(...args) {
  if (!new.target) return new OriginalDate(nowMs()).toString();
  // It takes the time of another without asking it.
  if (sentMayBeOld && args.length === 1) noteOldRead(args[0]);
  return Reflect.construct(OriginalDate, args.length ? args : [nowMs()], new.target);
}
Object.setPrototypeOf(PatchedDate, OriginalDate);
Object.defineProperty(PatchedDate, "prototype", { value: OriginalDate.prototype, writable: false });
Object.defineProperty(PatchedDate, "name", { value: "Date" });
Object.defineProperty(PatchedDate, "length", { value: 7 });
PatchedDate.now = function now() {
  return nowMs();
};
Object.defineProperty(OriginalDate.prototype, "constructor", { value: PatchedDate, writable: true, configurable: true, enumerable: false });
globalThis.Date = PatchedDate;
if (isNative(OriginalDate)) ownBuiltIns.add(PatchedDate);
// `structuredClone` throws on a Proxy, and templates read data through views: clone the
// value the view stands for. A view nested inside another value is unwrapped on a retry,
// through every container structuredClone itself walks: lists (holes kept), Maps, Sets and
// ordinary objects, class instances included (cloned as plain objects either way).
const nativeStructuredClone = globalThis.structuredClone;
const objectToString = Object.prototype.toString;
function unwrapDeep(v, seen) {
  if (v === null || typeof v !== "object") return v;
  const u = unwrapProxy(v);
  if (sentMayBeOld) noteOldRead(u);
  if (seen.has(u)) return seen.get(u);
  if (Array.isArray(u)) {
    const out = new Array(u.length);
    seen.set(u, out);
    for (const k of Object.keys(u)) out[k] = unwrapDeep(u[k], seen);
    return out;
  }
  if (utilTypes.isMap(u)) {
    const out = new Map();
    seen.set(u, out);
    for (const [k, x] of u) out.set(unwrapDeep(k, seen), unwrapDeep(x, seen));
    return out;
  }
  if (utilTypes.isSet(u)) {
    const out = new Set();
    seen.set(u, out);
    for (const x of u) out.add(unwrapDeep(x, seen));
    return out;
  }
  // Dates, buffers, errors, boxed primitives and the like tag themselves; they hold no views.
  if (isPlainObject11ty(u) || (!utilTypes.isProxy(u) && objectToString.call(u) === "[object Object]")) {
    const out = {};
    seen.set(u, out);
    for (const k of Object.keys(u)) out[k] = unwrapDeep(u[k], seen);
    return out;
  }
  return u;
}
if (typeof nativeStructuredClone === "function") {
  globalThis.structuredClone = function structuredClone(value, ...rest) {
    if (holdsItem([value])) noteItemListed();
    try {
      refuseWritten([value], "clones");
      noteDataPassed([value]);
      if (sentMayBeOld) noteOldRead(unwrapProxy(value));
      return nativeStructuredClone(unwrapProxy(value), ...rest);
    } catch (e) {
      if (e && e.name === "DataCloneError") return nativeStructuredClone(unwrapDeep(value, new Map()), ...rest);
      throw e;
    }
  };
}
// So does `v8.serialize`.
{
  const original = v8.serialize;
  setFn(v8, "serialize", disguise(new Proxy(original, {
    apply(t, self, args) {
      if (holdsItem(args)) noteItemListed();
      refuseWritten(args, "serializes");
      noteDataPassed(args);
      try {
        return Reflect.apply(t, self, args);
      } catch (e) {
        if (e && e.name === "Error" && args.length > 0) return Reflect.apply(t, self, [unwrapDeep(args[0], new Map())]);
        throw e;
      }
    },
  }), original));
}
Math.random = function random() {
  return ambient("random", () => (seeded === null ? originalRandom.call(Math) : seeded(random)()));
};

// `Intl.DateTimeFormat`: with no date, `format` and `formatToParts` read
// the clock themselves.
{
  const proto = Intl.DateTimeFormat.prototype;
  const formatGetter = ownDescriptor(proto, "format").get;
  Object.defineProperty(proto, "format", {
    configurable: true,
    enumerable: false,
    get() {
      const bound = formatGetter.call(this);
      return (date) => bound(date === undefined ? nowMs() : date);
    },
  });
  if (isNative(formatGetter)) ownBuiltIns.add(ownDescriptor(proto, "format").get);
  const toParts = proto.formatToParts;
  proto.formatToParts = function formatToParts(date) {
    return toParts.call(this, date === undefined ? nowMs() : date);
  };
  if (isNative(toParts)) ownBuiltIns.add(proto.formatToParts);
}

{
  const perf = globalThis.performance;
  const perfNow = perf.now.bind(perf);
  setFn(perf, "now", function now() {
    return ambient("perf", perfNow);
  });
  const realHrtime = process.hrtime;
  const hrBig = process.hrtime.bigint;
  const patched = function hrtime(prev) {
    const t = ambient("hrtime", () => realHrtime());
    if (!prev) return t;
    let s = t[0] - prev[0];
    let ns = t[1] - prev[1];
    if (ns < 0) {
      s -= 1;
      ns += 1e9;
    }
    return [s, ns];
  };
  patched.bigint = function bigint() {
    return ambient("hrbig", () => hrBig(), (v) => String(v), (v) => BigInt(v));
  };
  process.hrtime = patched;
  const uptime = process.uptime;
  process.uptime = function () {
    return ambient("uptime", () => uptime());
  };
}

{
  const hex = (b) => Buffer.from(b.buffer, b.byteOffset, b.byteLength).toString("hex");
  const fill = (target, h) => {
    Buffer.from(h, "hex").copy(Buffer.from(target.buffer, target.byteOffset, target.byteLength));
    return target;
  };
  // Under the harness's seed the wrappers below record the seeded draws.
  if (seeded !== null) seedCrypto(nodeCrypto, seeded);
  const rb = nodeCrypto.randomBytes;
  setFn(nodeCrypto, "randomBytes", function randomBytes(size, cb) {
    const bytes = ambient("bytes", () => rb(size), hex, (h) => Buffer.from(h, "hex"));
    if (typeof cb === "function") {
      setImmediate(() => cb(null, bytes));
      return;
    }
    return bytes;
  });
  const uuid = nodeCrypto.randomUUID;
  setFn(nodeCrypto, "randomUUID", function randomUUID(options) {
    return ambient("uuid", () => uuid(options));
  });
  const rint = nodeCrypto.randomInt;
  setFn(nodeCrypto, "randomInt", function randomInt(...args) {
    const cb = typeof args[args.length - 1] === "function" ? args.pop() : null;
    const n = ambient("int", () => rint(...args));
    if (cb) {
      setImmediate(() => cb(null, n));
      return;
    }
    return n;
  });
  const rfs = nodeCrypto.randomFillSync;
  setFn(nodeCrypto, "randomFillSync", function randomFillSync(buf, offset = 0, size) {
    const view = ArrayBuffer.isView(buf) ? new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength) : new Uint8Array(buf);
    const n = size ?? view.byteLength - offset;
    const part = view.subarray(offset, offset + n);
    ambient("bytes", () => rfs(part), hex, (h) => fill(part, h));
    return buf;
  });
  const grv = nodeCrypto.getRandomValues;
  setFn(nodeCrypto, "getRandomValues", function getRandomValues(arr) {
    return ambient("bytes", () => grv.call(nodeCrypto.webcrypto, arr), hex, (h) => fill(arr, h));
  });
  const web = globalThis.crypto;
  if (web) {
    const wgrv = web.getRandomValues.bind(web);
    const wuuid = web.randomUUID.bind(web);
    setFn(web, "getRandomValues", function getRandomValues(arr) {
      return ambient("bytes", () => wgrv(arr), hex, (h) => fill(arr, h));
    });
    setFn(web, "randomUUID", function randomUUID() {
      return ambient("uuid", () => wuuid());
    });
  }
  nodeModule.syncBuiltinESMExports();
}

// --- What the data's own code may not change. ---
//
// 11ty hands templates the values data files give as they are (lists, and
// what is in them; plain objects are copied into each page as it is
// placed), and its `getData` merges them only after every global data
// file has loaded. Brrrty's templates read each value as Brrrty received
// it. So:
// - each value a data file gives is recorded in full when it loads
//   ("complete": every own key, string or symbol, enumerable or not, each
//   getter read again, prototypes). A hidden property or a symbol key of a
//   plain object 11ty copies into its pages is kept apart: its copies have
//   neither, so a change there counts only where a page can have the
//   object itself: a function returned it, or a template's own data holds
//   it (see `sameRecord`);
// - once the global data files have loaded, any of their values changed
//   since is sent again (`loadsChanged`), as 11ty's pages see it;
// - at the start of the pages' calls, a value changed since (by a template
//   or directory data file loading later) stops the build;
// - after each call, a quicker walk (values, list items, enumerable key
//   counts, prototypes, Dates, getters) of every value, plus the built-in
//   prototypes; a call that defines a property on one of these objects
//   gets the complete walk instead. Any change stops the build.
// A property added with a symbol key by plain assignment, and removed
// again before the end of the build, is seen only by the complete walk at
// the end (`exportsFinal`).
//
// Freezing. The walk after each call costs as much as the data files'
// values weigh, every call. Where the worker can vouch that every
// function is strict (see `cantVouch`), it freezes those values instead
// when the pages' calls begin ("frozen" mode): a frozen object can't
// change, so there is nothing to walk. What a walk would have found is
// then a write that fails, and a failed write never passes unseen:
// - in strict code and in JavaScript's own functions it throws a
//   TypeError, and a thread of the worker's own watches every exception
//   the worker throws through the inspector, caught or not;
// - `Reflect.set` and its kin answer `false`, and are wrapped;
// - a Date's time isn't a property, so Date's setters are wrapped.
// Code that asks whether an object is frozen, or for a property's
// attributes, would see the worker's doing: those questions are wrapped
// too. Any of these, and anything else the worker can't vouch for, ends
// the build with `again`: Brrrty then runs it once more with the walk,
// which decides as it always has. So a build that stays frozen is one in
// which no call tried to change these values at all, and the walk would
// have passed after every call.
// What freezing can't hold still is walked as before: an object with a
// getter (its value may change), a Proxy, a RegExp (`lastIndex`), a
// typed array, and the built-in prototypes.

// Every value a data file gave: value -> file.
const loadedRoots = new Map();
// Complete records, by value, as of its load (or as last sent).
const loadRecords = new Map();
let quickRecords = null;
let finalRecords = null;
let replaying = false;
let exportChange = null;
// Every object inside a recorded value, and the built-in prototypes: a
// property defined on one of them marks the call for the complete walk.
let watchedObjects = new WeakSet();
let definedOnWatched = false;

function markDefinedOn(target) {
  if (!isObject(target)) return;
  // The prototypes are compared in full either way, so one of them doesn't
  // call for the walk of the data.
  if (PROTO_SET.has(target)) definedOnProto = true;
  else if (watchedObjects.has(target)) definedOnWatched = true;
}

// Wrap a function of the reflection API: `before` sees its first argument.
function wrapFirst(obj, name, before, after) {
  const original = obj[name];
  if (typeof original !== "function") return;
  const wrapped = function (target, ...rest) {
    before(target, rest);
    const r = original.call(this, target, ...rest);
    if (after) after(target, rest, r);
    return r;
  };
  defineProperty(wrapped, "name", { value: original.name, configurable: true });
  defineProperty(wrapped, "length", { value: original.length, configurable: true });
  setFn(obj, name, disguise(wrapped, original));
}

function isObject(v) {
  return v !== null && (typeof v === "object" || typeof v === "function");
}

// Questions that show whether the worker froze an object, and requests to
// freeze one that are no longer what they would be. Under the walk
// nothing is frozen, and nothing stands in for these.
if (!walkOnly) {
  for (const [obj, name] of [
    [Object, "isFrozen"],
    [Object, "isSealed"],
    [Object, "isExtensible"],
    [Reflect, "isExtensible"],
    [Object, "getOwnPropertyDescriptor"],
    [Object, "getOwnPropertyDescriptors"],
    [Reflect, "getOwnPropertyDescriptor"],
    [Object, "freeze"],
    [Object, "seal"],
    [Object, "preventExtensions"],
    [Reflect, "preventExtensions"],
  ]) {
    wrapFirst(obj, name, (target, rest) => {
      // A Proxy may stand in front of one of them; the worker's own
      // (around a page's data) only when what is behind it is one.
      const behind = isObject(target) ? (targetOf.get(target) ?? guardTarget.get(target) ?? target) : target;
      if (exportsMode === "frozen" && isObject(behind) && (frozenByUs.has(behind) || frozenByUs.has(target) || (behind === target && utilTypes.isProxy(target)))) {
        cantVouch(`the site's code calls \`${obj === Object ? "Object" : "Reflect"}.${name}\` on a value a data file gave`);
      }
      // `Error.prepareStackTrace` is the worker's own property here (see
      // below): a look at how it is defined shows that.
      const whole = name === "getOwnPropertyDescriptors" || name === "freeze" || name === "seal" || name === "preventExtensions" || name === "isFrozen" || name === "isSealed";
      if (target === Error && (whole || rest[0] === "prepareStackTrace")) {
        redo(`the site's code looks at how \`Error.prepareStackTrace\` is defined (\`${obj === Object ? "Object" : "Reflect"}.${name}\`)`);
      }
      // So is `eval`, a property with a getter here.
      if (target === globalThis && (whole || rest[0] === "eval" || rest[0] === "Error")) {
        redo(`the site's code looks at how \`${rest[0] === "Error" ? "Error" : "eval"}\` is defined (\`${obj === Object ? "Object" : "Reflect"}.${name}\`)`);
      }
    }, (target, rest, r) => {
      // By whatever route (a Proxy around `Error`, say): the worker's own
      // getter or setter in the answer means the site's code now holds
      // what it needs to take the property away and put it back unseen.
      if (!isObject(r)) return;
      if (holdsStackHook(r)) {
        redo(`the site's code looks at how \`Error.prepareStackTrace\` is defined (\`${obj === Object ? "Object" : "Reflect"}.${name}\`)`);
      } else if (name === "getOwnPropertyDescriptors") {
        const d = ownDescriptor(r, "prepareStackTrace");
        if (d && isObject(d.value) && holdsStackHook(d.value)) redo("the site's code looks at how `Error.prepareStackTrace` is defined (`Object.getOwnPropertyDescriptors`)");
      }
    });
  }
  for (const name of ["__lookupGetter__", "__lookupSetter__"]) {
    const original = Object.prototype[name];
    if (typeof original !== "function") continue;
    const standIn = {
      [name](key) {
        const r = original.call(this, key);
        if (typeof r === "function" && stackHooks.has(r)) {
          redo(`the site's code looks at how \`Error.prepareStackTrace\` is defined (\`${name}\`)`);
        }
        // Found by whatever route (an object made from a stand-in, a Proxy around one).
        if (typeof r === "function" && plainAccessors.has(r)) {
          redo(`the site's code looks for a getter or a setter on a value it is given (\`${name}\`)`);
        }
        return r;
      },
    }[name];
    setFn(Object.prototype, name, disguise(standIn, original));
  }
  for (const [obj, name] of [
    [Object, "defineProperty"],
    [Object, "defineProperties"],
    [Reflect, "defineProperty"],
    [Reflect, "deleteProperty"],
  ]) {
    wrapFirst(obj, name, (target, rest) => {
      if (target === globalThis) {
        const named = name === "defineProperties" ? isObject(rest[0]) && Reflect.ownKeys(rest[0]).includes("Error") : rest[0] === "Error";
        if (named) redo(`the site's code defines the global \`Error\` itself (\`${obj === Object ? "Object" : "Reflect"}.${name}\`)`);
        return;
      }
      if (target !== Error) return;
      const named = name === "defineProperties" ? isObject(rest[0]) && Reflect.ownKeys(rest[0]).includes("prepareStackTrace") : rest[0] === "prepareStackTrace";
      if (named) redo(`the site's code defines \`Error.prepareStackTrace\` itself (\`${obj === Object ? "Object" : "Reflect"}.${name}\`)`);
    });
  }
}
// What a function can learn of the function that called it. A function in
// a file loaded as strict that wasn't written so (see `asStrict`) shows
// here as no caller at all.
if (!walkOnly) {
  for (const name of ["caller", "arguments"]) {
    const d = ownDescriptor(Function.prototype, name);
    if (!d || typeof d.get !== "function") continue;
    const get = d.get;
    defineProperty(Function.prototype, name, {
      ...d,
      get: disguise(
        {
          get() {
            noStrictify = true;
            if (strictified.size > 0) redo(`the site's code asks a function for its \`${name}\`, which a file loaded as strict hides or refuses`);
            return get.call(this);
          },
        }.get,
        get,
      ),
    });
  }
}

// --- Stack traces. ---
//
// A file loaded as strict has `"use strict";` ahead of its first line and a
// check around each `this` used as a value, so V8 counts the columns after
// them from further left than the file has them.
// Node formats a stack trace with `Error.prepareStackTrace` (its own
// function, unless the site's code sets one), so the worker's stands in
// for it: Node's own, handed frames whose text has the columns the file
// has, and without the frame of the worker's stand-in for
// `Module.prototype._compile`. It prints, compares and restores as Node's
// own. A formatter the site's code sets instead gets the frames
// themselves, which give a function and its `this` only for sloppy code:
// that is a `sawStrict`. `delete Error.prepareStackTrace` can't be seen
// as it happens, so the property is looked at after every request
// (`checkStackHook`).
const nodePrepare = Error.prepareStackTrace;
let stackGetter = null;
let stackSetter = null;

// Whether a property descriptor carries the worker's getter or setter
// for `Error.prepareStackTrace`.
function holdsStackHook(d) {
  if (stackHooks.size === 0) return false;
  const get = ownDescriptor(d, "get");
  const set = ownDescriptor(d, "set");
  return (get !== undefined && stackHooks.has(get.value)) || (set !== undefined && stackHooks.has(set.value));
}
// Node formats a stack trace with `globalThis.Error.prepareStackTrace`,
// whatever `globalThis.Error` is by then: an object of the site's own put
// in its place, with a formatter on it, gets the frames without touching
// the property above. So `Error` on the global object is the worker's
// property too, guarded the same way: setting it to anything else is a
// `sawStrict`, and its getter and setter are watched for as the other
// two are.
let errorGetter = null;
let errorSetter = null;
// The four of them: the site's code must never come to hold one.
const stackHooks = new Set();
// The worker's own file, as a frame names it.
let ownFile = null;

function asWrittenFrames(trace) {
  if (!Array.isArray(trace) || (strictLines.size === 0 && compileStandIn === null)) return trace;
  if (process.sourceMapsEnabled === true) {
    // Node maps the frames itself, from the frames' own positions.
    sawStrict("source maps are on, and a file loaded as strict shows other columns");
    return trace;
  }
  let out = null;
  for (let i = 0; i < trace.length; i++) {
    const frame = trace[i];
    let fixed = frame;
    try {
      if (frame !== null && typeof frame === "object" && typeof frame.getFileName === "function") {
        const file = frame.getFileName();
        if (file === ownFile && ownFile !== null && compileStandIn !== null && frame.getFunction() === undefined && /^Module\.(_compile|<anonymous>) /.test(String(frame))) {
          fixed = null;
        } else if (file === "node:internal/modules/cjs/loader" && compileStandIn !== null && String(frame).startsWith("Module.<anonymous> (")) {
          // Node's own `_compile`, which V8 names by the property that
          // holds it: the worker's stand-in holds that place now.
          fixed = `Module._compile${String(frame).slice("Module.<anonymous>".length)}`;
        } else if (strictLines.size > 0) {
          const text = String(frame);
          let now = text;
          if (typeof file === "string" && strictLines.has(file)) now = columnsAsWritten(now, file);
          if (text.includes("eval at ")) {
            for (const other of strictLines.keys()) if (other !== file && now.includes(other)) now = columnsAsWritten(now, other);
          }
          if (now !== text) fixed = now;
        }
      }
    } catch {
      fixed = frame;
    }
    if (fixed !== frame && out === null) out = trace.slice(0, i);
    if (out !== null && fixed !== null) out.push(fixed);
  }
  return out === null ? trace : out;
}

// `text` with every place in `file` at the column the file has it.
function columnsAsWritten(text, file) {
  const needle = `${file}:`;
  let out = "";
  let from = 0;
  for (;;) {
    const at = text.indexOf(needle, from);
    if (at === -1) break;
    const start = at + needle.length;
    const place = /^(\d+):(\d+)/.exec(text.slice(start, start + 40));
    out += text.slice(from, start);
    from = start;
    if (place !== null) {
      out += `${place[1]}:${writtenColumn(file, Number(place[1]) - 1, Number(place[2]) - 1) + 1}`;
      from += place[0].length;
    }
  }
  return out + text.slice(from);
}

if (!walkOnly) {
  if (typeof nodePrepare !== "function") {
    // A Node whose formatter the worker can't call: every file stays as
    // written.
    noStrictify = true;
  } else {
    try {
      const probe = {};
      Error.prepareStackTrace = (_, frames) => frames;
      Error.captureStackTrace(probe);
      const frames = probe.stack;
      ownFile = Array.isArray(frames) && frames.length ? frames[0].getFileName() : null;
    } catch {
      ownFile = null;
    } finally {
      Error.prepareStackTrace = nodePrepare;
    }
    const standIn = function (error, trace) {
      return Reflect.apply(nodePrepare, this, [error, asWrittenFrames(trace)]);
    };
    defineProperty(standIn, "name", { value: nodePrepare.name, configurable: true });
    defineProperty(standIn, "length", { value: nodePrepare.length, configurable: true });
    disguise(standIn, nodePrepare);
    let current = standIn;
    const d = ownDescriptor(Error, "prepareStackTrace");
    stackGetter = function () {
      return current;
    };
    stackSetter = function (v) {
      if (v === standIn || v === nodePrepare) {
        current = standIn;
        return;
      }
      // The site's own formatter gets the frames themselves; anything
      // that isn't a function leaves Node's own, with V8's columns.
      sawStrict("the site's code formats stack traces itself (`Error.prepareStackTrace`)");
      current = v;
    };
    defineProperty(Error, "prepareStackTrace", {
      get: stackGetter,
      set: stackSetter,
      configurable: true,
      enumerable: d ? d.enumerable : true,
    });
    const realError = Error;
    let currentError = realError;
    const g = ownDescriptor(globalThis, "Error");
    errorGetter = function () {
      return currentError;
    };
    errorSetter = function (v) {
      if (v !== realError) sawStrict("the site's code puts an `Error` of its own in place of the global one");
      currentError = v;
    };
    defineProperty(globalThis, "Error", {
      get: errorGetter,
      set: errorSetter,
      configurable: true,
      enumerable: g ? g.enumerable : false,
    });
    for (const f of [stackGetter, stackSetter, errorGetter, errorSetter]) stackHooks.add(f);
  }
  // Call sites as objects, with V8's columns.
  for (const name of ["getCallSites", "getCallSite"]) {
    const original = util[name];
    if (typeof original !== "function") continue;
    setFn(
      util,
      name,
      disguise(function (...args) {
        sawStrict(`the site's code asks for its call sites (\`util.${name}\`)`);
        return original.apply(this, args);
      }, original),
    );
  }
  nodeModule.syncBuiltinESMExports();
}

// After a request: `Error.prepareStackTrace` must still be the worker's
// property (see above).
function checkStackHook() {
  if (stackGetter === null) return;
  const d = reflectOwnDescriptor(Error, "prepareStackTrace");
  const g = reflectOwnDescriptor(globalThis, "Error");
  if (!d || d.get !== stackGetter || d.set !== stackSetter || !g || g.get !== errorGetter || g.set !== errorSetter) {
    stackGetter = null;
    stackSetter = null;
    redo("the site's code defines `Error.prepareStackTrace`, or the global `Error`, itself");
  }
}
// Whether `v` is a frozen stand-in (see `plainOf`).
function plainStandIn(v) {
  return isObject(v) && frozenByUs.has(v) && targetOf.has(v);
}
// A write that answers `false` instead of throwing.
wrapFirst(Reflect, "set", () => {}, (target, rest, r) => {
  const receiver = rest.length >= 3 ? rest[2] : target;
  if (r === false && plainStandIn(receiver)) noteWrite(receiver);
  if (r === false && exportsMode === "frozen" && isObject(receiver) && watchedObjects.has(receiver)) {
    cantVouch("the site's code sets a property of a value a data file gave (`Reflect.set`)");
  }
});
for (const name of ["__defineGetter__", "__defineSetter__"]) {
  const original = Object.prototype[name];
  if (typeof original !== "function") continue;
  setFn(Object.prototype, name, function (...args) {
    markDefinedOn(this);
    return original.apply(this, args);
  });
}
// A Date's time: no property holds it, so freezing doesn't.
for (const name of Object.getOwnPropertyNames(Date.prototype)) {
  if (!/^set[A-Z]/.test(name) || typeof Date.prototype[name] !== "function") continue;
  const original = Date.prototype[name];
  setFn(Date.prototype, name, function (...args) {
    if (handedDates.has(this)) noteDate(this);
    if (plainReads && watchedObjects.has(this)) {
      if (!dateBefore.has(this)) dateBefore.set(this, OriginalDate.prototype.getTime.call(this));
      noteWrite(this);
    }
    if (exportsMode === "frozen" && watchedObjects.has(this)) {
      cantVouch(`the site's code changes a Date a data file gave (\`${name}\`)`);
    }
    return original.apply(this, args);
  });
}

// What prints an object would show a stand-in's getters: it is handed the value itself, in a copy
// of the site's own list or object where that holds one.
function forPrinting(v, seen = new Map()) {
  if (!isObject(v) || typeof v === "function") return v;
  if (plainStandIn(v)) return targetOf.get(v);
  if (seen.has(v)) return seen.get(v);
  seen.set(v, v);
  if (utilTypes.isProxy(v)) return v;
  if (utilTypes.isMap(v) || utilTypes.isSet(v)) {
    for (const x of v) {
      if (forPrinting(x, seen) !== x) redo("the site's code prints a Map or a Set that holds a collection's items");
    }
    return v;
  }
  if (ArrayBuffer.isView(v)) return v;
  const found = [];
  for (const k of Reflect.ownKeys(v)) {
    const d = reflectOwnDescriptor(v, k);
    if (!("value" in d) || !isObject(d.value)) continue;
    const x = forPrinting(d.value, seen);
    if (x !== d.value) found.push([k, { ...d, value: x }]);
  }
  if (found.length === 0) return v;
  if (!Array.isArray(v) && !isPlainObject11ty(v)) {
    redo("the site's code prints an object of a class of its own that holds a collection's items");
    return v;
  }
  const copy = Array.isArray(v) ? new Array(v.length) : Object.create(Object.getPrototypeOf(v));
  const all = ownDescriptors(v);
  for (const [k, d] of found) all[k] = d;
  Object.defineProperties(copy, all);
  return copy;
}
// What to print for `args`: it goes by an object's properties, not by reading them.
function printed(args) {
  if (heldIn.length !== 0) openFor(args);
  refuseWritten(args, "prints");
  noteDataPassed(args);
  return plainReads ? args.map((x) => forPrinting(x)) : args;
}
for (const name of ["inspect", "format", "formatWithOptions"]) {
  const original = util[name];
  const standIn = new Proxy(original, {
    apply(t, self, args) {
      // It looks past a wrapper.
      if (holdsItem(args)) noteItemListed();
      return Reflect.apply(t, self, printed(args));
    },
  });
  setFn(util, name, disguise(standIn, original));
}
// `console` formats with Node's own copy of these, not with the ones above. (`console.trace` is left
// as it is: it leaves itself out of the stack it prints, but not a function in front of it.)
function printValues(target) {
  for (const name of ["log", "info", "debug", "warn", "error", "dir", "dirxml", "table", "group", "groupCollapsed", "assert"]) {
    const original = target[name];
    if (typeof original !== "function") continue;
    const standIn = new Proxy(original, {
      apply(t, self, args) {
        return Reflect.apply(t, self, printed(args));
      },
    });
    setFn(target, name, disguise(standIn, original));
  }
  return target;
}
{
  const { Console } = console;
  const standIn = new Proxy(Console, {
    apply: (t, self, args) => printValues(Reflect.apply(t, self, args)),
    construct: (t, args, newTarget) => printValues(Reflect.construct(t, args, newTarget === standIn ? t : newTarget)),
  });
  printValues(console);
  setFn(console, "Console", disguise(standIn, Console));
}
nodeModule.syncBuiltinESMExports();

// The objects with a value held as text (see `Held`), for `openAll`. Weak: some are for one call.
let heldIn = [];
let lastHeldIn = null;
// How many there may be before the ones that are gone are looked for.
let heldInMax = 1024;
function noteHeldIn(o) {
  if (lastHeldIn?.deref() === o) return;
  lastHeldIn = new OwnWeakRef(o);
  heldIn.push(lastHeldIn);
  if (heldIn.length > heldInMax) {
    heldIn = heldIn.filter((ref) => ref.deref() !== undefined);
    heldInMax = Math.max(1024, heldIn.length * 2);
  }
}

const BUILTIN_PROTOS = [
  Object.prototype, Array.prototype, String.prototype, Number.prototype, Boolean.prototype,
  Function.prototype, OriginalDate.prototype, RegExp.prototype, Map.prototype, Set.prototype,
  Promise.prototype, Symbol.prototype, Error.prototype, Intl.DateTimeFormat.prototype,
];
const PROTO_SET = new Set(BUILTIN_PROTOS);
// In the order of `BUILTIN_PROTOS`.
const PROTO_NAMES = [
  "Object", "Array", "String", "Number", "Boolean", "Function", "Date", "RegExp", "Map", "Set",
  "Promise", "Symbol", "Error", "Intl.DateTimeFormat",
];
// Set by a call that defined a property on a built-in prototype: compare them all.
let definedOnProto = false;

function protosRecord(skip) {
  const out = [];
  BUILTIN_PROTOS.forEach((p, n) => {
    for (const k of Reflect.ownKeys(p)) {
      const d = reflectOwnDescriptor(p, k);
      if (skip && skip(n, p, k, d)) continue;
      out.push(k, d.value, d.get, d.set, d.enumerable, d.writable);
    }
    out.push(Object.getPrototypeOf(p));
  });
  return out;
}
let startProtos = protosRecord();
let startKeys = BUILTIN_PROTOS.map((p) => new Set(Reflect.ownKeys(p)));
// The members added since the baseline that only code naming them can see
// (dart-sass adds one on its first compile): name -> `Array.prototype.name`.
// The build is refused if a template uses one of the names.
const addedMembers = new Map();
// The code and template strings Rust sent to run, which are in no file the site's code read.
const ranTexts = [];
const ranSeen = new Set();
function noteRan(text, where) {
  if (typeof text !== "string" || ranSeen.has(text)) return;
  ranSeen.add(text);
  ranTexts.push({ text, where });
}
// What the last `protosHarmed` found, for the message.
let harmedMember = null;
// Names that code calls or reads without naming them.
const IMPLICIT_NAMES = new Set(["toJSON", "then", "toString", "valueOf", "toLocaleString", "constructor"]);

// Whether the built-in prototypes changed in a way a template could see
// without naming what changed. A new member that nothing enumerates (or one of
// `Function.prototype`, as dart2js assigns), under a name nothing answered to
// before, isn't one: it is noted in `addedMembers`.
function protosHarmed() {
  if (sameList(protosRecord(), startProtos)) return false;
  const added = [];
  const rest = protosRecord((n, p, k, d) => {
    if (startKeys[n].has(k) || typeof k !== "string" || IMPLICIT_NAMES.has(k)) return false;
    // Only a `for...in` over a function lists what a function inherits.
    if (d.enumerable && p !== Function.prototype) return false;
    const above = Object.getPrototypeOf(p);
    if (above !== null && k in above) return false;
    added.push([k, `${PROTO_NAMES[n]}.prototype.${k}`]);
    return true;
  });
  if (!sameList(rest, startProtos)) {
    harmedMember = changedMember(new Set(added.map(([, label]) => label)));
    return true;
  }
  for (const [k, label] of added) addedMembers.set(k, label);
  protoQuick = protoQuickRecord();
  return false;
}

// The first member that was added, replaced or removed, for the message.
function changedMember(unseen) {
  for (let n = 0; n < BUILTIN_PROTOS.length; n++) {
    const p = BUILTIN_PROTOS[n];
    const now = new Set(Reflect.ownKeys(p));
    for (const k of new Set([...startKeys[n], ...now])) {
      if (startKeys[n].has(k) && now.has(k)) {
        const at = startIndex(n, k);
        const d = reflectOwnDescriptor(p, k);
        if (sameList([d.value, d.get, d.set, d.enumerable, d.writable], startProtos.slice(at + 1, at + 6))) continue;
      }
      const label = `${PROTO_NAMES[n]}.prototype.${String(k)}`;
      if (!startKeys[n].has(k) && (unseen.has(label) || addedMembers.has(k))) continue;
      return label;
    }
  }
  return null;
}

// Where the record of prototype `n`'s member `key` starts in `startProtos`.
function startIndex(n, key) {
  let at = 0;
  for (let i = 0; i < n; i++) at += startKeys[i].size * 6 + 1;
  return at + [...startKeys[n]].indexOf(key) * 6;
}

// The same check, quickly, for a call that defined no property through
// `Object.defineProperty` and its kin (those are wrapped, and send the
// call to `protosRecord`). Without them a call can only assign to a
// property or delete one. So: each prototype's own prototype; each data
// property's value (an assignment changes it, a delete leaves
// `undefined`); each accessor still there (deleted and set again it would
// be a data property, and enumerable); and how many keys are enumerable
// (none of JavaScript's own are; any key an assignment adds, or adds
// again, is).
function protoQuickRecord() {
  return BUILTIN_PROTOS.map((p) => {
  const keys = [];
  const vals = [];
  const accessors = [];
  for (const k of Reflect.ownKeys(p)) {
    const d = reflectOwnDescriptor(p, k);
    if ("value" in d && d.value !== undefined) {
      keys.push(k);
      vals.push(d.value);
    } else {
      accessors.push(k);
    }
  }
  return [p, keys, vals, accessors, Object.getPrototypeOf(p), Object.keys(p).length];
  });
}
let protoQuick = protoQuickRecord();
// What a data file did to a built-in prototype, by the first file that did.
let protoFile = null;
// The config, and the modules it requires, have run: what they added to the
// prototypes is there in 11ty's templates too, so it's the baseline.
// Everything the prototype/watch tracking holds is reset here, in one place:
// the config's own `defineProperty` on a prototype set `definedOnWatched`, and
// left set it would send a frozen build back on the first page call.
function rebaselineProtos() {
  startProtos = protosRecord();
  startKeys = BUILTIN_PROTOS.map((p) => new Set(Reflect.ownKeys(p)));
  addedMembers.clear();
  definedOnProto = false;
  protoQuick = protoQuickRecord();
  protoFile = null;
  definedOnWatched = false;
}
const hasOwn = Object.prototype.hasOwnProperty;

function protosSame() {
  for (let n = 0; n < protoQuick.length; n++) {
    const q = protoQuick[n];
    const p = q[0];
    if (Object.getPrototypeOf(p) !== q[4]) return false;
    const keys = q[1];
    const vals = q[2];
    for (let i = 0; i < keys.length; i++) {
      if (p[keys[i]] !== vals[i]) return false;
    }
    const accessors = q[3];
    for (let i = 0; i < accessors.length; i++) {
      if (!hasOwn.call(p, accessors[i])) return false;
    }
    if (Object.keys(p).length !== q[5]) return false;
  }
  return true;
}

function sameList(a, b) {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) {
    const x = a[i];
    const y = b[i];
    if (x !== y && !(x !== x && y !== y)) return false;
  }
  return true;
}

// The complete record of `v`: every object's identity (an object read
// through a getter by its shape only, since a getter may build it anew),
// prototype, and every own key with its kind, attributes and value; a
// getter is read, and what it gives is recorded too.
// How many entries a record may hold: a value past this is refused, as an
// array of more than V8 can hold (about 134 million) would crash the worker.
const RECORD_LIMIT = Number(process.env.BRRRTY_JS_RECORD_LIMIT) || 100_000_000;
class RecordTooLarge extends Error {
  constructor() {
    super("a value too large to check for changes (class instances that link to each other many times over)");
  }
}
const TOO_LARGE_TEXT = new RecordTooLarge().message;

// The one place a loaded root is recorded, so a change to it can be seen
// later. Gives false (and records nothing) where the root is too large: the
// caller must then refuse every read of it, as no function can be checked.
function recordRoot(root, file) {
  try {
    const record = completeRecord(root, false);
    loadedRoots.set(root, file);
    loadRecords.set(root, record);
    return true;
  } catch (e) {
    if (!(e instanceof RecordTooLarge)) throw e;
    return false;
  }
}

// Roots recorded by their surface only.
const surfaceRoots = new WeakSet();
let anySurface = false;

// A root too large to record whole: its surface (the plain objects, lists and
// Maps, down to the functions and class instances) is recorded like any other
// root, so every guard that watches loaded roots covers all a page can read.
// The functions and instances it stops at are marked `uncheckable`, which
// makes every encoding refuse them. False where even the surface is too large.
function recordSurface(root, file) {
  surfaceRoots.add(root);
  if (recordRoot(root, file)) return (anySurface = true);
  surfaceRoots.delete(root);
  return false;
}

// Record a template's own data, then encode it. Where even its surface is
// too large to record, every read of it is refused.
//
// Not under `asData`: 11ty copies a plain object in it only where the data
// before it had nothing or another plain object under that key. In place
// of a string or a list, the page gets the object itself.
function encodeTemplateData(root, file) {
  if (recorded(root, file)) return encodeValue(root, register, true);
  return { $x: TOO_LARGE_TEXT };
}

function recorded(root, file) {
  return loadedRoots.has(root) || recordRoot(root, file) || recordSurface(root, file);
}

// What to do once the reply in hand is sent, before anything else runs.
let afterReply = null;

// The text of a data file's value, recorded as `encodeTemplateData` does: as plain
// JSON where it is nothing else, which costs far less on both sides.
function rootText(root, file, parts) {
  if (root === null || typeof root !== "object") return JSON.stringify(encodeValue(root, register));
  const flat = new FlatRecord();
  const plain = asData(() => plainText(root, parts, flat));
  if (plain !== undefined && plain.entries < RECORD_LIMIT) {
    if (!flat.ordinary) {
      // Its record can't be too large, and nothing reads it until the next
      // request: it is taken while Brrrty reads the reply.
      afterReply = () => recorded(root, file);
    } else if (!loadedRoots.has(root)) {
      loadedRoots.set(root, file);
      loadRecords.set(root, flat);
    }
    return plain.text;
  }
  if (!recorded(root, file)) return JSON.stringify({ $x: TOO_LARGE_TEXT });
  return plain?.text ?? JSON.stringify(asData(() => encodeValue(root, register)));
}

// Run `encode`, which encodes values of global or directory data files: 11ty's pages get copies of
// the plain objects in them (see `sameRecord`). Not for a template's own data.
function asData(encode) {
  sentObjects.asData = true;
  try {
    return encode();
  } finally {
    sentObjects.asData = false;
  }
}

// A root's record again, for comparing with the one taken at load. A root
// that has grown past the limit since is never the same: a fresh list that
// matches nothing, so it is reported as changed.
function recheckRecord(v, mark = false, byShape = false, surface = surfaceRoots.has(v)) {
  try {
    return completeRecord(v, mark, byShape, surface, loadRecords.get(v)?.length);
  } catch (e) {
    if (!(e instanceof RecordTooLarge)) throw e;
    return [{}];
  }
}

// Whether the root `v` is as it was at load.
function rootUnchanged(v) {
  const was = loadRecords.get(v);
  if (!(was instanceof FlatRecord)) return sameRecord(recheckRecord(v), was);
  return was.holds() || sameRecord(recheckRecord(v), completeAtLoad(v, was));
}

// The complete record of the root `v` as it was when `flat` was made. What tells a change that a
// page could see from one it couldn't is in the complete records.
function completeAtLoad(v, flat) {
  return completeRecord(v, false, false, false, 0, flat.reader());
}

// In a record, after a key: its value is recorded further on, or the property
// isn't an ordinary one and its attributes follow.
const LATER = Symbol("later");
const UNUSUAL = Symbol("unusual");

// How many lists and objects the complete records went over, for the trace.
let recordedParts = 0;

// With `surface`, it stops at each function and class instance, and marks it.
// `was`: how the plain value was before (the `reader` of a `FlatRecord`), to record that.
function completeRecord(v, mark, byShape = false, surface = surfaceRoots.has(v), expected = 0, was = null) {
  // A record taken again is most often as long as before: room for it at the
  // start saves growing the list.
  const out = expected > 0 ? new Array(expected) : [];
  let n = 0;
  const seen = new Map();
  // The values still to record, and whether each was read through a getter.
  const stack = [v];
  const shapes = [byShape];
  // Whether 11ty hands each to templates as it is, or copies it (see `enc`).
  const shares = [byShape];
  // Those met only where 11ty copies them so far.
  const copied = new Set();
  const stopped = [];
  // The hidden properties and symbol keys of objects 11ty copies, which its copies don't have.
  const unseenOf = [];
  const unseenParts = [];
  while (stack.length) {
    const x = stack.pop();
    const viaGetter = shapes.pop();
    const shared = shares.pop();
    // (Nothing can look inside a stand-in, or change it.)
    if (x === null || (typeof x !== "object" && typeof x !== "function") || isStandIn(x)) {
      out[n++] = x;
      continue;
    }
    if (typeof x === "function") {
      out[n++] = x;
      if (surface) stopped.push(x);
      continue;
    }
    const proto = was === null ? Object.getPrototypeOf(x) : was.proto(x);
    const byReference = shared || !(proto === objectPrototype || proto === null) || (was === null && objectIsFrozen(x) && !frozenByUs.has(x));
    // One recorded as a copy is recorded again where a template gets the object itself.
    if (seen.has(x) && !(byReference && copied.delete(x))) {
      out[n++] = seen.get(x);
      continue;
    }
    if (!seen.has(x)) {
      seen.set(x, -1 - seen.size);
      if (!byReference) copied.add(x);
    }
    if (n > RECORD_LIMIT) throw new RecordTooLarge();
    if (mark) watchedObjects.add(x);
    out[n++] = viaGetter ? "object" : x;
    out[n++] = proto;
    if (surface && !crossesOpen(x)) {
      stopped.push(x);
      continue;
    }
    if (was === null && x instanceof OriginalDate) out[n++] = OriginalDate.prototype.getTime.call(x);
    if (utilTypes.isProxy(x)) continue;
    // A Map's entries aren't properties, and templates read them.
    if (utilTypes.isMap(x)) {
      const entries = mapItems(x);
      out[n++] = entries.length;
      for (let i = entries.length - 1; i >= 0; i--) {
        stack.push(entries[i]);
        shapes.push(viaGetter);
        shares.push(true);
      }
    }
    // `Reflect.ownKeys`, as its two halves: V8 lists them far faster.
    const before = was === null ? null : was.properties(x);
    const names = before === null ? ownNames(x) : [...before.keys()];
    const symbols = before === null ? ownSymbols(x) : [];
    const keys = symbols.length === 0 ? names : names.concat(symbols);
    // How many of them are recorded here, once that is known.
    const count = n++;
    let recorded = 0;
    for (let i = keys.length - 1; i >= 0; i--) {
      const k = keys[i];
      const d = before === null ? reflectOwnDescriptor(x, k) : before.get(k);
      if (!byReference && (typeof k === "symbol" ? !WELL_KNOWN.has(k) : !d.enumerable)) {
        unseenOf.push(x);
        unseenParts.push(x, k, d.enumerable, d.configurable, d.writable, d.get, d.set, "value" in d ? d.value : getterValue(x, d.get));
        continue;
      }
      recorded++;
      out[n++] = k;
      // An ordinary property, as nearly all are, is its key and its value.
      if (d.writable === true && d.enumerable && d.configurable) {
        const value = d.value;
        // A string, number or the like is recorded here: only what has parts
        // of its own waits its turn.
        if (value === null || (typeof value !== "object" && typeof value !== "function")) {
          out[n++] = value;
        } else {
          out[n++] = LATER;
          stack.push(value);
          shapes.push(viaGetter);
          shares.push(byReference);
        }
        continue;
      }
      out[n++] = UNUSUAL;
      out[n++] = d.enumerable;
      out[n++] = d.configurable;
      if ("value" in d) {
        out[n++] = d.writable;
        stack.push(d.value);
        shapes.push(viaGetter);
        shares.push(byReference);
      } else {
        out[n++] = d.get;
        out[n++] = d.set;
        stack.push(getterValue(x, d.get));
        shapes.push(true);
        shares.push(byReference);
      }
    }
    out[count] = recorded;
  }
  recordedParts += seen.size;
  // Only a record that is whole marks anything.
  for (const x of stopped) uncheckable.set(x, TOO_LARGE_TEXT);
  out.length = n;
  // What is in there is reached only from the object itself, so all of it is recorded.
  if (unseenOf.length > 0) out.unseen = { of: unseenOf, record: completeRecord(unseenParts, mark, true, surface) };
  return out;
}

// Whether two complete records of a value say that no template or function sees a change. What
// 11ty's copies don't have (`unseen`) counts once the object itself crossed other than as part of
// a data file's value: a function returned it, or a template's own data holds it, and a page can
// read all of it there.
function sameRecord(a, b) {
  if (!sameList(a, b)) return false;
  if (a.unseen === undefined && b.unseen === undefined) return true;
  const crossed = (r) => r.unseen !== undefined && r.unseen.of.some((x) => sentObjects.hasCrossed(x));
  if (!crossed(a) && !crossed(b)) return true;
  return a.unseen !== undefined && b.unseen !== undefined && sameList(a.unseen.record, b.unseen.record);
}

// A Map's keys and values, in turn.
const mapForEach = Map.prototype.forEach;
function mapItems(m) {
  const out = [];
  mapForEach.call(m, (v, k) => out.push(k, v));
  return out;
}

// Freeze `x` where that holds it still. False where it doesn't: `x` is
// then walked as before.
function hold(x) {
  if (utilTypes.isProxy(x) || utilTypes.isRegExp(x) || ArrayBuffer.isView(x) || utilTypes.isAnyArrayBuffer(x)) return false;
  if (objectIsFrozen(x)) return true;
  try {
    objectFreeze(x);
  } catch {
    return false;
  }
  frozenByUs.add(x);
  return true;
}

const objectPrototype = Object.prototype;
// Node's own comparison, as it was before the site's code could replace it.
const deepSame = util.isDeepStrictEqual;
// Counting a list's keys makes a string of every index. From this many items
// on, asking Node to compare the list with its copy costs less.
const LONG_LIST = 16;

// How many keys the list `x` has, or `ONLY_INDEXES` when they are its indexes,
// all of them, and nothing else: an index comes before any other key.
const ONLY_INDEXES = -1;
function keyCount(x) {
  const keys = Object.keys(x);
  return keys.length === x.length && (x.length === 0 || keys[x.length - 1] === String(x.length - 1)) ? ONLY_INDEXES : keys.length;
}

// Whether the list `x`, whose items are those of `items`, has as many keys as
// `keyCount` said. Node's comparison sees a gap and a key that isn't an index
// without listing the indexes, and as the items are the same it doesn't look
// inside them. `items` can have a gap but no such key, so it stands for a list
// of indexes only. A no (a class of list of its own) is only a reason to count.
function sameKeyCount(x, items, count) {
  if (count === ONLY_INDEXES && items.length >= LONG_LIST && deepSame(x, items)) return true;
  return keyCount(x) === count;
}

// Whether going through the keys of the plain object `x` gives `keys`, in
// order, with the values `vals`. V8 reads a property faster this way than by
// a name out of a list, and makes no list of the keys. A NaN isn't the same
// as itself here, so a no is only a reason to look properly.
function sameByListing(x, keys, vals) {
  let i = 0;
  for (const k in x) {
    if (i === keys.length || k !== keys[i] || x[k] !== vals[i]) return false;
    i++;
  }
  return i === keys.length;
}

// The quick record of `v`, as `quickSame` checks it. With `freezing`,
// each object in it is frozen, and only what freezing can't hold still
// is recorded.
function quickRecord(v, freezing = false) {
  const out = [];
  const seen = new Set();
  const stack = [v];
  const surface = surfaceRoots.has(v);
  while (stack.length) {
    const x = stack.pop();
    if (x === null || typeof x !== "object" || seen.has(x) || isStandIn(x)) continue;
    seen.add(x);
    watchedObjects.add(x);
    // An instance in a surface-recorded root: a page can't read inside it.
    if (surface && !crossesOpen(x)) continue;
    const proto = Object.getPrototypeOf(x);
    const held = freezing && hold(x);
    if (Array.isArray(x)) {
      if (!held) out.push(x, proto, 0, x.slice(), keyCount(x));
      // A key this walk doesn't follow (a symbol, one that isn't
      // enumerable) may lead to an object that isn't frozen.
      if (freezing && Reflect.ownKeys(x).length !== Object.keys(x).length + 1) out.soft = true;
      for (let i = 0; i < x.length; i++) stack.push(x[i]);
      continue;
    }
    if (x instanceof OriginalDate) {
      // Frozen or not, its time changes only through Date's setters,
      // which say so.
      if (!freezing) out.push(x, proto, 1, OriginalDate.prototype.getTime.call(x), 0);
      continue;
    }
    if (utilTypes.isMap(x) && !utilTypes.isProxy(x)) {
      // Freezing doesn't hold a Map's entries.
      const items = mapItems(x);
      out.push(x, proto, 3, items, 0);
      for (const item of items) stack.push(item);
    }
    const keys = Object.keys(x);
    const vals = new Array(keys.length);
    const getters = [];
    for (let i = 0; i < keys.length; i++) {
      const d = ownDescriptor(x, keys[i]);
      if (d && !("value" in d)) {
        // What a getter gives is compared by its shape: it may build it anew.
        getters.push(i);
        vals[i] = recheckRecord(readGetter(x, keys[i]), false, true, surface);
      } else {
        vals[i] = d ? d.value : undefined;
        stack.push(vals[i]);
      }
    }
    if (!held || getters.length) out.push(x, proto, 2, [keys, vals, getters], keys.length);
    if (freezing && Reflect.ownKeys(x).length !== keys.length) out.soft = true;
  }
  // `soft`: something in the value can still change (what is recorded
  // here, or behind a key this walk doesn't follow).
  if (out.length) out.soft = true;
  out.surface = surface;
  return out;
}

// A getter's value, read twice as the encoding reads it: one that gives a
// different number or string each time is refused where it crosses, so it
// counts as one fixed token here; one that builds a new object each time
// is compared by what is in it.
const UNSTABLE = "a getter whose value changes as it is read";

function getterValue(x, get) {
  if (!get) return;
  try {
    const a = get.call(x);
    const b = get.call(x);
    if (a === b || (a !== a && b !== b)) return a;
    if (a !== null && b !== null && typeof a === "object" && typeof b === "object") return a;
    return UNSTABLE;
  } catch {
    return "a getter that throws";
  }
}

function readGetter(x, k) {
  const d = ownDescriptor(x, k);
  return d && !("value" in d) ? getterValue(x, d.get) : x[k];
}

// Whether every value still is as `rec` (from `quickRecord`) has it.
function quickSame(rec) {
  // `for...in` goes on to the prototype's keys: it can stand in for an
  // object's own only where the prototype has none to give.
  const listable = Object.keys(objectPrototype).length === 0;
  for (let j = 0; j < rec.length; j += 5) {
    const x = rec[j];
    if (Object.getPrototypeOf(x) !== rec[j + 1]) return false;
    const kind = rec[j + 2];
    if (kind === 0) {
      const items = rec[j + 3];
      if (x.length !== items.length) return false;
      for (let i = 0; i < items.length; i++) {
        const a = x[i];
        const b = items[i];
        if (a !== b && !(a !== a && b !== b)) return false;
      }
      if (!sameKeyCount(x, items, rec[j + 4])) return false;
    } else if (kind === 1) {
      const t = OriginalDate.prototype.getTime.call(x);
      if (t !== rec[j + 3] && !(t !== t && rec[j + 3] !== rec[j + 3])) return false;
    } else if (kind === 3) {
      if (!sameList(mapItems(x), rec[j + 3])) return false;
    } else {
      const [keys, vals, getters] = rec[j + 3];
      const proto = rec[j + 1];
      if (getters.length === 0 && (proto === null || (listable && proto === objectPrototype)) && sameByListing(x, keys, vals)) continue;
      let gi = 0;
      for (let i = 0; i < keys.length; i++) {
        const was = vals[i];
        if (gi < getters.length && getters[gi] === i) {
          gi++;
          if (!sameList(recheckRecord(readGetter(x, keys[i]), false, true, rec.surface), was)) return false;
          continue;
        }
        const now = x[keys[i]];
        if (now !== was && !(now !== now && was !== was)) return false;
      }
      // The keys in their order: 11ty's templates list them in it.
      const nowKeys = Object.keys(x);
      if (nowKeys.length !== keys.length) return false;
      for (let i = 0; i < keys.length; i++) if (nowKeys[i] !== keys[i]) return false;
    }
  }
  return true;
}

let realRoot = root;
try {
  realRoot = fs.realpathSync(root);
} catch {
  realRoot = root;
}

// Asked of the system in one go: `fs.realpathSync` looks at each folder on the way. Only on Linux, as
// macOS gives the names back as the disk spells them.
const realFile = process.platform === "linux" ? fs.realpathSync.native : fs.realpathSync;

function relFile(file) {
  let real = file;
  try {
    real = realFile(file);
  } catch {
    real = file;
  }
  const base = real.startsWith(realRoot + path.sep) ? realRoot : root;
  return path.relative(base, base === realRoot ? real : file).split(path.sep).join("/");
}

let calledCount = 0;
let walkedCount = 0;
// How often the built-in prototypes were compared (`BRRRTY_JS_TRACE`).
let comparedCount = 0;
// The walk costs as much as the data files hold, so a site with big data
// files and many calls would spend all its time on it. Walks are limited to
// this share of the time since the first call; the calls since the last walk
// wait for the next one (or for the walk at the end of the build, which
// stops the build the same way), and are all named if it finds a change.
const WALK_SHARE = 0.2;
// Once the walks have taken this long (ms), their share is `LONG_WALK_SHARE`: by then a build has
// seen most of what its functions do. The first calls of each function are walked after all the
// same, within `WALK_SHARE`, so one that comes late in the build is looked at as closely.
const WALK_BUDGET = 500;
const LONG_WALK_SHARE = 0.02;
const FIRST_CALLS = 10;
// The same where the build leaves the order check out (`configChecked`): the last build that ran it
// walked after more of these functions' calls, and passed. One that finds a change runs again with
// the check, and walks as often as ever.
const CHECKED_WALK_BUDGET = 100;
const CHECKED_FIRST_CALLS = 1;
// How many calls each function has had, up to `FIRST_CALLS`, by the function itself, the template, or
// the custom extension's name.
const callsOf = new Map();
const UNWALKED_NAMED = 20;
let walkMs = 0;
let callsSince = 0;
// Comparing the built-in prototypes takes about as long as a small call: it has a limit of its
// own, and what it misses is found the same way.
const COMPARE_SHARE = 0.02;
let compareMs = 0;
// The longest of them (`BRRRTY_JS_TRACE`): the last one may go over the limit by as much.
let longestCompare = 0;
// The calls since the last walk, and since the prototypes were last compared.
let unwalked = { calls: [], more: false };
let uncompared = { calls: [], more: false };

function addUnchecked(list, labelOf) {
  if (list.calls.length < UNWALKED_NAMED) list.calls.push(labelOf);
  else list.more = true;
}

// Which of the calls in `list` made a change, for a message: the one, or `among` and their names.
function whoChanged(list, among) {
  const names = [...new Set(list.calls.map((f) => f()))];
  return names.length === 1 && !list.more ? names[0] : `${among} (one of ${names.join(", ")}${list.more ? ", ..." : ""})`;
}

function protosChanged(who) {
  const what = harmedMember === null ? "`Array.prototype` and the like" : `\`${harmedMember}\``;
  return `${who} changes one of JavaScript's built-in prototypes (${what}), which 11ty's templates use and Brrrty's don't`;
}

function usesName(text, name) {
  const escaped = name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return new RegExp(`(?<![A-Za-z0-9_$])${escaped}(?![A-Za-z0-9_$])`).test(text);
}

function addedMemberUsed(label, where, name) {
  return `a function the pages call adds \`${label}\` while pages render, and ${where} uses the name \`${name}\`: what it sees there in 11ty depends on whether the function has run yet. Add it at the top of the config instead`;
}

// Whether the time zone is no longer the one the proofs about dates were made in: what Brrrty
// remembers of those functions isn't what they would give now.
function checkTimeZone(labelOf) {
  if (!timeZoneCounts || exportChange !== null || process.env.TZ === startTimeZone) return;
  exportChange = `${labelOf()} changes the time zone (\`process.env.TZ\`) while pages render, so what a filter makes of a date follows the order of the calls, which isn't 11ty's in Brrrty. Set it at the top of the config instead`;
}

// The same where Brrrty gives the `JSON.stringify` of a text itself (`onlyGivesJson`).
function checkJson(labelOf) {
  if (!jsonCounts || exportChange !== null || !jsonReplaced()) return;
  exportChange = `${labelOf()} replaces \`JSON.stringify\` while pages render, so what a filter makes with it follows the order of the calls, which isn't 11ty's in Brrrty. Replace it at the top of the config instead`;
}

// The same where a proven function makes a Nunjucks `SafeString` and the class is no longer that one.
function checkSafeString(labelOf) {
  if (safeStringsAt.length === 0 || exportChange !== null || !safeStringReplaced()) return;
  exportChange = `${labelOf()} replaces Nunjucks's \`SafeString\` while pages render, so what a filter makes with it follows the order of the calls, which isn't 11ty's in Brrrty. Replace it at the top of the config instead`;
}

// The same where a proven function uses Luxon.
function checkLuxon(labelOf, all = false) {
  if (!luxonCounts || exportChange !== null) return;
  const what = luxonChanged(all);
  if (what !== null) exportChange = `${labelOf()} changes Luxon's ${what} while pages render, so what a filter makes of a date follows the order of the calls, which isn't 11ty's in Brrrty. Change them at the top of the config instead`;
}

// Whether to walk after a call, `since` ms after the first one. `early`: it is one of the first of
// its function.
function walkIsDue(since, early) {
  if (walkMs > WALK_SHARE * since) return false;
  const budget = configChecked === null ? WALK_BUDGET : CHECKED_WALK_BUDGET;
  return early || walkMs <= Math.max(budget, LONG_WALK_SHARE * since);
}

// After a call from a page: whether it changed what the data files gave.
// Run once the call's reply is sent, before the next request.
// `key` is what `callsOf` counts it by. Never one that other functions share: they would use up its
// first calls. A call with none always counts as one of the first.
function checkAfterCall(labelOf, key) {
  checkTimeZone(labelOf);
  checkJson(labelOf);
  checkSafeString(labelOf);
  checkLuxon(labelOf);
  if (quickRecords === null || exportChange !== null) return;
  calledCount++;
  const complete = definedOnWatched;
  definedOnWatched = false;
  const onProto = definedOnProto;
  definedOnProto = false;
  if (complete && exportsMode === "frozen") {
    // Whether it changed anything, the walk says.
    cantVouch("the site's code defines a property on a value a data file gave");
    return;
  }
  const now = rawNow();
  if (callsSince === 0) callsSince = now;
  addUnchecked(unwalked, labelOf);
  addUnchecked(uncompared, labelOf);
  if (onProto || complete || compareMs <= COMPARE_SHARE * (now - callsSince)) {
    comparedCount++;
    if ((onProto || complete || !protosSame()) && protosHarmed()) {
      exportChange = protosChanged(whoChanged(uncompared, "a function the pages call"));
      return;
    }
    uncompared = { calls: [], more: false };
    const took = rawNow() - now;
    compareMs += took;
    longestCompare = Math.max(longestCompare, took);
  }
  const had = key === undefined ? 0 : (callsOf.get(key) ?? 0);
  if (key !== undefined && had < FIRST_CALLS) callsOf.set(key, had + 1);
  const first = configChecked === null ? FIRST_CALLS : CHECKED_FIRST_CALLS;
  if (!complete && !walkIsDue(now - callsSince, had < first)) return;
  walkData(complete);
}

// Looks for a change to what the data files gave, by the calls since the last walk, and says in
// `exportChange` what it finds. After a call, and at the end of the build for the calls no walk
// came after. Unless `complete`, a property with a symbol key or one that isn't listed isn't seen.
function walkData(complete) {
  const started = rawNow();
  walkedCount++;
  const since = unwalked;
  unwalked = { calls: [], more: false };
  for (const [v, rec] of quickRecords) {
    const changed = complete ? !rootUnchanged(v) : !quickSame(rec);
    if (changed) {
      const who = since.calls.length ? whoChanged(since, "a function from the data") : "a function from the data";
      exportChange = `${who} changes the data ${relFile(loadedRoots.get(v))} gives (an \`all.sort()\`, a \`list.push()\` or a property set on a value the file exports), which 11ty's templates then show changed from that call on; Brrrty's templates show the data as it loaded, so the pages would differ. Sort or add to a copy instead (\`[...all].sort()\`)`;
      return;
    }
  }
  walkMs += rawNow() - started;
}

// Mark a call that defines a property on a watched object.
for (const [obj, name] of [
  [Object, "defineProperty"],
  [Object, "defineProperties"],
  [Reflect, "defineProperty"],
  [Object, "setPrototypeOf"],
  [Reflect, "setPrototypeOf"],
  [Reflect, "deleteProperty"],
  [Object, "freeze"],
  [Object, "seal"],
]) {
  wrapFirst(obj, name, (target) => {
    markDefinedOn(target);
    if (plainStandIn(target)) noteWrite(target);
  });
}
// --- The thread that watches the worker's exceptions. ---
//
// It asks the inspector to stop this thread at every exception, caught or
// not, counts the ones a failed write to a frozen object throws, and lets
// the thread go on. Nothing else slows down: code that throws nothing
// runs as before.
// How many of the last errors the watcher keeps the places of.
const RING = 64;
// How many exceptions the watcher stops at before it gives up (see
// `checkWatcher`): a stop costs about half a millisecond, in the build's
// worker and in both replays, so a site that throws this many is faster
// walked. `BRRRTY_JS_PAUSE_LIMIT` sets another number, for the tests.
const PAUSE_LIMIT = /^\d+$/.test(process.env.BRRRTY_JS_PAUSE_LIMIT || "") ? Number(process.env.BRRRTY_JS_PAUSE_LIMIT) : 500;
delete process.env.BRRRTY_JS_PAUSE_LIMIT;
const WATCHER = `
const { workerData, parentPort } = require("node:worker_threads");
const inspector = require("node:inspector");
const flags = workerData;
const session = new inspector.Session();
session.connectToMainThread();
// The text of V8's errors for a write a frozen object refuses, and for a
// Proxy whose target's frozen properties it must show as they are.
const WRITE = /read only|not extensible|Cannot delete|Cannot redefine|Cannot define|on proxy/;
// The other errors only strict mode throws, whatever is around them.
const STRICT_ONLY = /which has only a getter|Cannot create property|may not be accessed on strict mode|Assignment to constant variable/;
const RING = ${RING};
const LIMIT = ${PAUSE_LIMIT};
function pathHash(file) {
  let h = 0x811c9dc5;
  for (let i = 0; i < file.length; i++) {
    h ^= file.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h | 0;
}
// Every script's file, by the id the inspector gives it.
const scripts = new Map();
session.on("Debugger.scriptParsed", (m) => {
  if (m.params && m.params.url) scripts.set(m.params.scriptId, m.params.url);
});
// What a paused exception is, once its message is known: \`null\` for a
// value that isn't an object (V8 throws none), \`undefined\` where the
// message can't be had.
function classify(p, message) {
  if (message === null) return;
  const write = message === undefined || WRITE.test(message);
  if (write) Atomics.add(flags, 0, 1);
  // What kind of error, for a file loaded as strict that wasn't written
  // so: 1, one only strict mode throws; 4, one the watcher can't place;
  // 5, any other, which is strict mode's doing only where the file reads
  // a property of \`this\` or assigns to a name (the worker has the
  // places).
  const kind = message === undefined ? 4 : write || STRICT_ONLY.test(message) ? 1 : 5;
  // Where it was thrown, for the worker to tell whether a file it loaded
  // as strict threw it.
  const top = p.callFrames && p.callFrames[0];
  let file = (top && (top.url || scripts.get(top.location && top.location.scriptId))) || "";
  const query = file.indexOf("?");
  if (query !== -1) file = file.slice(0, query);
  if (file.startsWith("file:")) {
    try {
      file = require("node:url").fileURLToPath(file);
    } catch {}
  }
  const n = Atomics.load(flags, 2);
  const at = 4 + (n % RING) * 4;
  Atomics.store(flags, at, pathHash(file));
  Atomics.store(flags, at + 1, top && top.location ? top.location.lineNumber : -1);
  Atomics.store(flags, at + 2, top && top.location ? top.location.columnNumber || 0 : 0);
  Atomics.store(flags, at + 3, kind);
  Atomics.store(flags, 2, n + 1);
}
// The error's own \`message\` decides, not the text the inspector shows
// for it: that starts with the error's \`name\`, which the site's code can
// set, while V8 writes the message on the error itself as it throws.
session.on("Debugger.paused", (m) => {
  const p = m.params || {};
  const resume = () => session.post("Debugger.resume");
  if (p.reason !== "exception" && p.reason !== "promiseRejection") {
    resume();
    return;
  }
  // Past the limit the watcher stops looking: the worker sees the count
  // and has the build run again, walking (each stop costs more than the
  // site's code spends throwing).
  if (Atomics.add(flags, 3, 1) + 1 > LIMIT && LIMIT > 0) {
    session.post("Debugger.setPauseOnExceptions", { state: "none" }, resume);
    return;
  }
  const d = p.data;
  const done = (message) => {
    try {
      classify(p, message);
    } finally {
      resume();
    }
  };
  if (!d || d.type !== "object") {
    done(d ? null : undefined);
    return;
  }
  if (!d.objectId) {
    done(undefined);
    return;
  }
  try {
    session.post("Runtime.getProperties", { objectId: d.objectId, ownProperties: true, generatePreview: false }, (e, r) => {
      if (e || !r || !Array.isArray(r.result)) {
        done(undefined);
        return;
      }
      const own = r.result.find((x) => x.name === "message");
      // No message at all is an error of the site's own making.
      if (!own) done("");
      else if (own.value && own.value.type === "string" && typeof own.value.value === "string") done(own.value.value);
      else done(undefined);
    });
  } catch {
    done(undefined);
  }
});
parentPort.on("message", (m) => {
  if (m === "on") {
    session.post("Debugger.setPauseOnExceptions", { state: "all" }, (e) => parentPort.postMessage(e ? "failed" : "on"));
  }
  if (m === "bye") {
    try {
      session.disconnect();
    } catch {}
    Atomics.store(flags, 1, 1);
    Atomics.notify(flags, 1);
    process.exit(0);
  }
});
setInterval(() => {}, 1 << 30);
session.post("Debugger.enable", (e) => parentPort.postMessage(e ? "failed" : "ready"));
`;

let watcher = null;
// A frozen object of the worker's own, for one last failed write (see
// `exportsFinal`), and how Node wraps a CommonJS module.
const WATCHED_SAMPLE = objectFreeze({ a: 1 });
const WRAP_SAMPLE = typeof nodeModule.wrap === "function" ? nodeModule.wrap("X") : undefined;

// The thread, started while the data files load (the build's own worker
// only: a replay's compares replies), so it is there when the calls begin.
function launchWatcher() {
  try {
    const flags = new Int32Array(new SharedArrayBuffer(4 * (4 + RING * 4)));
    // It takes none of this process's own flags (`--eval` among them).
    const thread = new Thread(WATCHER, { eval: true, workerData: flags, stdout: true, stderr: true, execArgv: [], argv: [] });
    thread.unref();
    const ready = new Promise((resolve) => {
      thread.once("message", (m) => resolve(m === "ready"));
      thread.once("error", () => resolve(false));
      thread.once("exit", () => resolve(false));
    });
    return { thread, flags, ready };
  } catch {
    return null;
  }
}
const launched = unprovable === null ? launchWatcher() : null;
delete process.env.BRRRTY_ROLE;

// Turn the watcher on and try it: each kind of write a frozen object
// refuses must be counted, on this Node. False when it can't be relied on.
async function startWatcher() {
  if (launched === null) return false;
  const { thread, flags } = launched;
  try {
    const timeout = new Promise((resolve) => {
      const timer = setTimeout(() => resolve(false), 3000);
      timer.unref();
    });
    if (!(await Promise.race([launched.ready, timeout]))) {
      thread.terminate();
      return false;
    }
    const on = new Promise((resolve) => thread.once("message", (m) => resolve(m === "on")));
    thread.postMessage("on");
    if (!(await Promise.race([on, timeout]))) {
      thread.terminate();
      return false;
    }
    // `lookAhead` found that the build walks: there is nothing to watch for.
    if (unprovable !== null) {
      stopWatcher();
      return false;
    }
    watcher = { thread, flags, seen: 0, strictSeen: 0 };
    const o = objectFreeze({ a: 1, list: objectFreeze([2, 1]) });
    const tries = [
      () => {
        o.a = 2;
      },
      () => {
        o.b = 1;
      },
      () => {
        delete o.a;
      },
      () => {
        o.a++;
      },
      () => {
        o.list[0] = 2;
      },
      () => {
        o.list.length = 0;
      },
      () => o.list.push(1),
      () => o.list.pop(),
      () => o.list.sort(),
      () => Object.assign(o, { a: 2 }),
      () => defineProperty(o, "a", { value: 2 }),
      () => defineProperty(o, "c", { value: 2 }),
      () => Object.setPrototypeOf(o, null),
      () => {
        o.__proto__ = null;
      },
      () => new Proxy(o, { get: () => 2 }).a,
    ];
    for (const attempt of tries) {
      const before = Atomics.load(flags, 0);
      let threw = false;
      try {
        attempt();
      } catch {
        threw = true;
      }
      if (!threw || Atomics.load(flags, 0) !== before + 1) {
        stopWatcher();
        return false;
      }
    }
    watcher.seen = Atomics.load(flags, 0);
    watcher.strictSeen = Atomics.load(flags, 2);
    canStrictify = !walkOnly && loadHooks;
    return true;
  } catch {
    thread.terminate();
    watcher = null;
    return false;
  }
}

// Let go of the inspector before Node exits, or Node says it is waiting
// for a debugger.
function stopWatcher() {
  if (launched === null || launched.stopped) return;
  launched.stopped = true;
  const { thread, flags } = launched;
  watcher = null;
  if (process.env.BRRRTY_JS_TRACE) process.stderr.write(`note: the watcher stopped at ${Atomics.load(flags, 3)} exceptions (${process.env.BRRRTY_ROLE_NAME || "worker"})\n`);
  try {
    thread.postMessage("bye");
    Atomics.wait(flags, 1, 0, 500);
  } catch {
    // It is gone already.
  }
}
process.on("exit", stopWatcher);

// Whether a write to a frozen object failed since the last look, or a
// file loaded as strict threw what strict mode throws.
function checkWatcher() {
  if (watcher === null) return;
  const { flags } = watcher;
  const stops = Atomics.load(flags, 3);
  if (PAUSE_LIMIT > 0 && stops > PAUSE_LIMIT) {
    redo(`the site's code throws more than ${PAUSE_LIMIT} errors, and watching each one costs more than walking the data`);
    return;
  }
  // A site that throws in every call will pass the limit: it is sent
  // back as soon as that shows, before most of the build is done for
  // nothing. (A burst of errors in a few calls is not that.)
  watcher.streak = stops !== watcher.stops ? (watcher.streak || 0) + 1 : 0;
  watcher.stops = stops;
  if (PAUSE_LIMIT > 0 && watcher.streak >= 100) {
    redo("the site's code throws an error in each of 100 requests in a row, and watching each one costs more than walking the data");
    return;
  }
  const n = Atomics.load(flags, 0);
  if (n !== watcher.seen) {
    watcher.seen = n;
    if (plainReads && replaying) redo("the site's code tries to change a value it is given");
    if (exportsMode === "frozen") cantVouch("the site's code tries to change a value a data file gave, or shows it through a Proxy");
  }
  const m = Atomics.load(flags, 2);
  if (m !== watcher.strictSeen) {
    const from = watcher.strictSeen;
    watcher.strictSeen = m;
    if (strictified.size === 0) return;
    // More than the watcher keeps places for: one of them may be ours.
    let ours = m - from > RING;
    for (let i = from; i < m && !ours; i++) {
      const at = 4 + (i % RING) * 4;
      const places = placesOf(Atomics.load(flags, at));
      if (places === undefined) continue;
      if (places === null) {
        ours = true;
        continue;
      }
      const line = Atomics.load(flags, at + 1);
      const column = Atomics.load(flags, at + 2);
      const kind = Atomics.load(flags, at + 3);
      ours = kind === 5 ? inPlaces(places, places.this, line, column) || inPlaces(places, places.assign, line, column) : true;
    }
    if (ours) redo("a CommonJS file with no \"use strict\" throws an error that strict mode may have caused");
  }
}

// The watcher, turned on and tried, before the first file loads.
const watching = startWatcher();

// A failed write to a frozen value also throws where no call is running to catch it: in a timer,
// or a promise nothing waits for. The same code throws nothing in 11ty, so Node must not end over
// it, nor the site's own handler hear of it. Every error nothing caught passes here, whichever way
// it came: where the watcher saw such a write, the build is sent back like after any other, and
// what is running stops waiting (it may wait for the code that threw).
const waiting = new Set();
if (!walkOnly) {
  const original = process.emit;
  const standIn = {
    emit(name) {
      if (name === "uncaughtException" || name === "unhandledRejection") {
        checkWatcher();
        if (again !== null) {
          for (const w of waiting) w.stop(askAgain());
          return true;
        }
      }
      return Reflect.apply(original, this, arguments);
    },
  }.emit;
  setFn(process, "emit", disguise(standIn, original));
}

// A promise nothing can settle any more (`new Promise(() => {})`, a callback never called)
// would leave its request unanswered for ever: 11ty's Node exits there, but stdin keeps this
// one up. So once requests wait and Brrrty has sent nothing for a while, stdin stops holding
// Node up, and `beforeExit` says whether anything else does. It must say so twice, a while
// apart: the first time, a timer the site let go of (`unref`) may still be due.
//
// That takes seconds, and a filter may do it on every page. So where all that waits is of a kind
// that never settled before, the looks are close together, and a request the replay check knows
// the first run gave up on is given up on as soon as Node has nothing else to do.
const NEVER_SETTLES = { refused: "a function returned a promise that never settles: nothing is left running that could settle it", never: true };
const IDLE_CHECK_MS = 5000;
const KNOWN_CHECK_MS = 25;
let heard = 0; // Pieces of stdin read.
let heardAtCheck = -1;
let letGo = false;
let idleTimer;
// The kinds of request (`waitKind`) that never settled.
const neverSettled = new Set();

function allWaiting(is) {
  for (const w of waiting) if (!is(w)) return false;
  return waiting.size > 0;
}
const isKnown = (w) => neverSettled.has(w.kind);
const isGivenUp = (w) => w.never;

function checkIdleIn(ms) {
  realClearTimeout(idleTimer);
  idleTimer = realSetTimeout(checkIdle, ms).unref();
}

function checkIdle() {
  // A question's answer comes on stdin: Brrrty is working on it.
  if (waiting.size > 0 && laterAnswers.size === 0 && heard === heardAtCheck) letStdinGo();
  heardAtCheck = heard;
  checkIdleIn(allWaiting(isKnown) ? KNOWN_CHECK_MS : IDLE_CHECK_MS);
}
checkIdleIn(IDLE_CHECK_MS);

function letStdinGo() {
  letGo = true;
  process.stdin.unref?.();
}

function holdOn() {
  if (!letGo) return;
  letGo = false;
  process.stdin.ref?.();
}

process.on("beforeExit", () => {
  if (!letGo) return;
  holdOn();
  if (!allWaiting((w) => w.never || w.idleAt === heard)) {
    for (const w of waiting) w.idleAt = heard;
    return;
  }
  for (const w of waiting) {
    neverSettled.add(w.kind);
    w.stop({ ...NEVER_SETTLES });
  }
});

// What a request that never settles says about others: a filter or shortcode, about its other
// calls; a page's own step or render, about those of other pages.
function waitKind(req) {
  return req.op === "call" || req.op === "chain" ? `${req.op} ${req.handle ?? req.handles}` : req.op;
}

// What `run` replies to `req`, or that the build is sent back or that nothing can settle it,
// whichever is first. It is in `waiting` until then, and no longer.
function untilSentBack(req, run) {
  return new Promise((resolve, reject) => {
    const over = (settle) => (value) => {
      waiting.delete(w);
      settle(value);
    };
    // `idleAt`: `heard` when Node was last found with nothing to do while this waited.
    const w = { kind: waitKind(req), never: req.never === true, idleAt: -1, stop: over(resolve) };
    waiting.add(w);
    run().then(w.stop, over(reject));
    if (allWaiting(isGivenUp)) letStdinGo();
    // The looks start over, so that each request is given the same time.
    heardAtCheck = -1;
    checkIdleIn(allWaiting(isKnown) ? KNOWN_CHECK_MS : IDLE_CHECK_MS);
  });
}

// The handles below this are the config's functions.
let configHandles = 0;
// Those of them that calls have run, whichever way (`callFunction`, `provenCall`, a chain): which way
// one goes differs from build to build, and the next build looks for those that aren't here.
const configCalled = new Set();
// Those called in a way not proven to touch no state.
const configTouched = new Set();
// Where the build leaves the order check out, those the build that last ran it called, and the first
// call of another that may change state: what it keeps (a list, a count, an object) no check has seen
// change.
let configChecked = null;
let uncheckedCall = null;

// The lists the config's functions gave for plain arguments (and the plain objects, which may hold
// one), as a fingerprint of the call and one of what the list held, when it was given and once the
// pages' calls are over. A function called with a new argument may change a list it keeps that only
// one page is given (#1567): the same call then gives, or ends with, another list than the last check
// saw. A call no build saw says nothing.
const listCalls = new Map();
const listsSeen = new Set();
// Where the build leaves the order check out, those of the build that last ran it, by call.
let listsChecked = null;
let otherList = null;
// How many calls are kept track of, how many lists of one call are looked at again at the end, how
// many different ones it may give before it is left alone, and how much of one is read.
const LIST_CALLS = 5000;
const LISTS_AGAIN = 16;
const LISTS_DIFFERENT = 32;
const LIST_PARTS = 2000;

const fingerprint = (text) => nodeCrypto.createHash("sha1").update(text).digest("base64").slice(0, 12);

// What `value` holds, as text. Never nothing: what can't be read here (a function, a getter, a
// private field) leaves a mark, and so does the rest where the budget ends, so the parts beside it
// still count. Only `budget.brrrtys` says that the text is of no use: some of it is Brrrty's data,
// which changes with the content, and that is no change the site's code made.
function textOf(value, budget) {
  const v = unwrapProxy(value);
  if (--budget.left < 0) return "...";
  if (typeof v === "string") {
    budget.left -= v.length >> 6;
    return JSON.stringify(v);
  }
  if (typeof v === "function" || typeof v === "symbol") return typeof v;
  if (v === null || typeof v !== "object") return `${typeof v} ${v}`;
  if (idOf.has(v) || frozenByUs.has(v)) {
    budget.brrrtys = true;
    return "...";
  }
  // Reading one would run the site's code.
  if (utilTypes.isProxy(v)) return "proxy";
  if (utilTypes.isDate(v)) return `date ${dateTime.call(v)}`;
  // Its keys are its bytes.
  if (ArrayBuffer.isView(v)) return `bytes ${v.byteLength}`;
  if (budget.within.has(v)) return "itself";
  budget.within.add(v);
  const parts = [];
  // Whether there is room for more.
  const add = (part) => {
    parts.push(part);
    return budget.left >= 0 && !budget.brrrtys;
  };
  if (utilTypes.isMap(v)) mapEach.call(v, (held, key) => budget.left < 0 || add(`${textOf(key, budget)}=>${textOf(held, budget)}`));
  else if (utilTypes.isSet(v)) setEach.call(v, (held) => budget.left < 0 || add(textOf(held, budget)));
  for (const key of Object.keys(v)) {
    const d = Object.getOwnPropertyDescriptor(v, key);
    if (!add(`${JSON.stringify(key)}:${"value" in d ? textOf(d.value, budget) : "getter"}`)) break;
  }
  budget.within.delete(v);
  return `${Array.isArray(v) ? v.length : "o"}{${parts.join()}}`;
}
const dateTime = Date.prototype.getTime;
const mapEach = Map.prototype.forEach;
const setEach = Set.prototype.forEach;

const readBudget = () => ({ left: LIST_PARTS, within: new Set(), brrrtys: false });

// Arguments that are texts, numbers and lists of them, whoever's the list is.
function plainArguments(args) {
  const budget = readBudget();
  const one = (x) => {
    if (typeof x === "symbol" || typeof x === "function" || (x !== null && typeof x === "object")) return undefined;
    const text = textOf(x, budget);
    // Two calls whose arguments are alike only as far as they are read aren't the same call.
    return budget.left < 0 ? undefined : text;
  };
  const parts = [];
  for (const arg of args) {
    const a = unwrapProxy(arg);
    let text;
    if (!Array.isArray(a)) text = one(a);
    else if (a.length <= budget.left) {
      const held = [];
      // No further than the first item that isn't plain: most lists here are collections.
      for (let i = 0; i < a.length && held.length === i; i++) {
        const item = one(a[i]);
        if (item !== undefined) held.push(item);
      }
      if (held.length === a.length) text = `[${held.join()}]`;
    }
    if (text === undefined) return undefined;
    parts.push(text);
  }
  return parts.join();
}

function listHolds(given) {
  // Most lists are of texts and numbers, which are read in one go.
  const flat = Array.isArray(given) && given.length <= LIST_PARTS && given.every((x) => typeof x === "string" || typeof x === "number" || typeof x === "boolean");
  if (flat) return fingerprint(JSON.stringify(given));
  const budget = readBudget();
  const text = textOf(given, budget);
  return budget.brrrtys ? undefined : fingerprint(text);
}

// Notes that `list` is held as `call` gave it. Where the check is left out and the last one saw the
// call give other lists only, the build needs it.
function noteListHeld(call, at, list) {
  const holds = listHolds(list);
  if (holds === undefined) return;
  listsSeen.add(`${call} ${holds}`);
  at.different.add(holds);
  const checked = listsChecked?.get(call);
  if (otherList === null && checked !== undefined && !checked.has(holds)) otherList = at.handle;
}

// `given`: a list, frozen or not, or a plain object, which may hold one (any other is a text marked
// safe, a promise or the like, and its text may be new in each build, as an id's is). Each is read
// when the call first gives it and once more at the end, not every time: a kept list may be long,
// and given to every page. That gives up a change that is undone again before the end.
function noteListOfCall(fn, args, given) {
  if (!Array.isArray(given) && !isPlainObject11ty(given)) return;
  const handle = handleOf.get(fn);
  if (handle === undefined || handle >= configHandles) return;
  const plain = plainArguments(args);
  if (plain === undefined) return;
  const call = fingerprint(`${handle} ${plain}`);
  let at = listCalls.get(call);
  if (at === undefined) {
    if (listCalls.size >= LIST_CALLS) return;
    at = { handle, read: new WeakSet(), lists: new Set(), different: new Set() };
    listCalls.set(call, at);
  }
  // One that gives too many different lists is left alone (see `listsOfCalls`).
  if (at.read.has(given) || at.different.size > LISTS_DIFFERENT) return;
  at.read.add(given);
  if (at.lists.size < LISTS_AGAIN) at.lists.add(given);
  noteListHeld(call, at, given);
}

// Those lists as they are once the pages' calls are over, and every call's fingerprints.
function listsOfCalls() {
  for (const [call, at] of listCalls) for (const list of at.lists) noteListHeld(call, at, list);
  return [...listsSeen].filter((seen) => listCalls.get(seen.split(" ")[0]).different.size <= LISTS_DIFFERENT);
}

// A call of the config's function `handle`, which may change state.
function noteConfigCall(handle) {
  if (handle >= configHandles) return;
  configCalled.add(handle);
  configTouched.add(handle);
  if (configChecked !== null && uncheckedCall === null && !configChecked.has(handle)) uncheckedCall = handle;
}

// A call of it that is proven to touch no state.
function noteFreeCall(handle) {
  if (handle < configHandles) configCalled.add(handle);
}

// A call with `args`, whichever way it goes. `free`: it is proven to touch no state. One that only
// reads the lists and objects it is given touches none either, if reading them runs no code.
function noteCallWith(handle, fn, args, free) {
  if (free || (callMayCount(handle) && readsArgumentsOnly(fn) && args.every(readsWithoutCode))) noteFreeCall(handle);
  else noteConfigCall(handle);
}

// Whether `noteConfigCall` would change what the build does, now or once the pages' calls begin: the
// arguments are only looked through where it would.
function callMayCount(handle) {
  if (handle >= configHandles || configTouched.has(handle)) return false;
  return configChecked === null ? clockPhase !== "calls" : uncheckedCall === null && !configChecked.has(handle);
}

// How many more values a build looks at for that. Past it a call counts as one that may change state.
let readsLeft = 100000;

// Whether nothing done with `v` can run code of the site's: it is a plain value, or a list or object
// that holds only such, with no function (its own `toString`, `toJSON` or `join`), no getter and no
// class of its own. Looking runs none either.
function readsWithoutCode(v) {
  const todo = [v];
  const seen = new Set();
  while (todo.length > 0) {
    const x = todo.pop();
    if (typeof x === "function") return false;
    if (x === null || typeof x !== "object" || seen.has(x)) continue;
    if (utilTypes.isProxy(x)) return false;
    seen.add(x);
    const proto = Object.getPrototypeOf(x);
    if (proto !== null && proto !== Object.prototype && proto !== Array.prototype) return false;
    const keys = Reflect.ownKeys(x);
    readsLeft -= keys.length + 1;
    if (readsLeft < 0) return false;
    for (const key of keys) {
      const own = Object.getOwnPropertyDescriptor(x, key);
      if (!("value" in own)) return false;
      todo.push(own.value);
    }
  }
  return true;
}

// What that call is of, if there was one: the build has to run again, with the check.
function needsCheckFor() {
  if (uncheckedCall !== null) return `${describeFn(handles[uncheckedCall])} is called, which the last check didn't see`;
  return otherList === null ? undefined : `${describeFn(handles[otherList])} gives a list or an object that isn't as the last check saw it`;
}

function register(fn) {
  let at = handleOf.get(fn);
  if (at === undefined) {
    handles.push(fn);
    at = handles.length - 1;
    handleOf.set(fn, at);
  }
  if (at >= loadHandles) S().mentionedMade = true;
  return at;
}

class Trap {
  // `what`: what it stands for, when that is a part of the data that can't cross; `list`: an array.
  constructor(why, onUse = 0, what = undefined, list = false) {
    this.why = why;
    this.onUse = onUse;
    this.what = what;
    this.list = list;
  }
}

// A request refers to a kept value the worker no longer has: a call
// changed one since Brrrty wrote the request, and the worker forgot them
// all. Brrrty sends the request again, the values with it.
class Stale extends Error {
  constructor(id) {
    super(`no kept value ${id}`);
  }
}
// The requests Brrrty sent together with one that was stale: none of the
// rest runs.
let staleTicket = null;
// The requests Brrrty sent together for one page, one of which failed:
// the page's steps after it don't run.
let brokenTicket = null;
const PAGE_STEPS = new Set(["pageOpen", "pageVars", "pageCall", "pageSet"]);
const HOLE = new Trap("a hole");

// A value from its wire form. One that is itself a trap (an argument Brrrty can't hand over) has
// no key whose read could refuse, so it refuses here: a stand-in would answer `typeof`, `===` or
// a truth test wrongly.
function fromWire(w, def = false) {
  const v = decodeWire(w, def);
  if (v instanceof Trap) throw refuse(v.why);
  return v;
}

// --- Values held as text. ---
//
// An item's `data` has its page's computed values, and one that describes the site (a graph, a
// file tree) is large, on every page, and seldom read there. Brrrty sends such a value as text, once
// however many pages have it (`held`), and the definition says where it goes (`$h`). It is read, as
// the page's own value with the ids Brrrty gave it, the first time anything looks at it.
class Held {
  constructor(id, n, key) {
    this.id = id;
    this.n = n;
    this.key = key;
    this.ranges = heldRanges;
    this.value = undefined;
    // Its text is what this worker sent of a data file's value (see `ownText`).
    this.own = false;
  }
}

// How many texts `ownText` kept.
let ownTexts = 0;
// From how many characters on a data file's value is kept as text.
const OWN_MIN = 4096;

// Keeps `text`, what Brrrty is sent of a data file's value, so that Brrrty needn't send it back for
// a page's data (`own` in wire.rs). The key it is kept by, or undefined where the text alone doesn't
// say all there is to the value, or is short.
function ownText(text) {
  if (text.length < OWN_MIN || /\{"\$(?![ounjJi]")/.test(text)) return undefined;
  heldTexts.set(`own ${ownTexts}`, text);
  return ownTexts++;
}

// Such a value takes the ids from `req.id` on. It is made when something first reads it.
function defineOwn(req) {
  if (defProblem !== null) return;
  const h = new Held(req.id, req.n, `own ${req.key}`);
  h.own = true;
  heldRanges.push(h);
}
// The texts, by the key Brrrty gave each.
const heldTexts = new Map();
// The held values whose ids this worker still knows, in the order of their ids. `dropPersistent`
// starts a new list.
let heldRanges = [];
// How many of them were read, for the trace.
let heldRead = 0;
// The getters that open one: a look at a property's descriptor opens it first.
const heldGetters = new WeakSet();

function openHeld(h) {
  if (h.value !== undefined) return h.value;
  heldRead++;
  const known = h.ranges === heldRanges;
  const at = nextObject;
  const held = heldTexts.get(h.key);
  let end;
  nextObject = h.id;
  if (h.own && held.includes('{"$i":')) finishedParts = [];
  try {
    h.value = decodeWire(JSON.parse(held), known);
    end = nextObject;
  } finally {
    nextObject = at;
    finishedParts = null;
  }
  // A value the worker forgot since: what is in it is as forgotten.
  if (!known) forget(h.value);
  else if (h.own && end - h.id !== h.n) defProblem = `definition ${h.id} holds ${end - h.id} values, not ${h.n}`;
  return h.value;
}

function forget(v) {
  if (v === null || typeof v !== "object" || forgotten.has(v)) return;
  forgotten.add(v);
  for (const k of Object.keys(v)) {
    const d = ownDescriptor(v, k);
    if ("value" in d) forget(d.value);
  }
}

function placeHeld(o, k, h) {
  placeUnread(o, k, () => openHeld(h));
}

// Put at `k` of `o` what `read` gives, asked for when something first looks at it.
function placeUnread(o, k, read) {
  noteHeldIn(o);
  const get = () => {
    const v = read();
    if (writesFollowed && (Array.isArray(o) || listed.has(o))) share(v);
    const d = ownDescriptor(o, k);
    if (d !== undefined && d.get === get && d.configurable) {
      defineProperty(o, k, { value: v, writable: true, enumerable: true, configurable: true });
    }
    return v;
  };
  heldGetters.add(get);
  defineProperty(o, k, {
    get,
    set(v) {
      defineProperty(o, k, { value: v, writable: true, enumerable: true, configurable: true });
    },
    enumerable: true,
    configurable: true,
  });
}

// What a call is sent, for the worker's own code, which looks at what is in it with `copyHeld` or
// `openDescriptor`: the page's data 11ty hands a Markdown library, and a Nunjucks template's
// variables. Most of it isn't read. The values in it that are held as text stay so until something
// looks at them.
function argumentUnopened(w) {
  if (!isObject(w) || Array.isArray(w)) return fromWire(w);
  const keys = Object.keys(w);
  const marked = keys.length !== 0 && keys[0].charCodeAt(0) === 36;
  if (marked && (keys[0] !== "$o" || w.$c)) return fromWire(w);
  const o = {};
  for (const [k, x] of marked ? w.$o : Object.entries(w)) place(o, k, unopened(x) ?? decodeWire(x, false));
  return o;
}

// The value `x` refers to in its wire form, where that is one still held as text.
function unopened(x) {
  if (!isObject(x) || typeof x.$R !== "number" || objects[x.$R] !== undefined) return undefined;
  const h = heldWith(x.$R);
  return h !== undefined && h.id === x.$R && h.value === undefined ? h : undefined;
}

// A new object with what `Object.assign` would copy from `from`, an argument of a call. What is
// held as text in it is held there too.
function copyHeld(from) {
  const to = {};
  // Listing the keys of what the call was handed looks at each (`membrane`).
  const raw = targetOf.get(from) ?? from;
  for (const k of Object.keys(raw)) {
    const d = reflectOwnDescriptor(raw, k);
    if (d === undefined || d.get === undefined || !heldGetters.has(d.get)) place(to, k, from[k]);
    else placeUnread(to, k, () => from[k]);
  }
  return to;
}

// The descriptor of `k`, a value held as text opened first.
function openDescriptor(o, k) {
  const d = reflectOwnDescriptor(o, k);
  if (d === undefined || d.get === undefined || !heldGetters.has(d.get)) return d;
  d.get();
  return reflectOwnDescriptor(o, k);
}

// The object with the id `id`, which may be in a value still held as text.
function objectAt(id) {
  const o = objects[id];
  if (o !== undefined) return o;
  const h = heldWith(id);
  if (h === undefined || h.value !== undefined) return undefined;
  openHeld(h);
  return objects[id];
}

// The value held as text whose ids `id` is one of.
function heldWith(id) {
  let [from, to] = [0, heldRanges.length];
  while (from < to) {
    const mid = (from + to) >> 1;
    if (heldRanges[mid].id <= id) from = mid + 1;
    else to = mid;
  }
  const h = heldRanges[from - 1];
  return h === undefined || id >= h.id + h.n ? undefined : h;
}

// While a text of `ownText` is read: its lists and objects, each once what is in it was read. That is
// the order `encodeValue` numbers them in, and how the text says that one is in a second place (`$i`).
let finishedParts = null;

// The values held as text that printing `args` may show, opened: `util.inspect` shows a property's
// getter, not its value. Most of what is printed (an error a function threw) holds none.
function openFor(args) {
  const seen = new Set();
  const left = args.filter(isObject);
  while (left.length !== 0) {
    let v = left.pop();
    if (utilTypes.isProxy(v)) v = targetOf.get(v) ?? guardTarget.get(v);
    if (seen.has(v)) continue;
    seen.add(v);
    // What these show isn't in their properties, or is up to code of the site's.
    if (
      v === undefined ||
      utilTypes.isProxy(v) ||
      utilTypes.isPromise(v) ||
      utilTypes.isMapIterator(v) ||
      utilTypes.isSetIterator(v) ||
      utilTypes.isWeakMap(v) ||
      utilTypes.isWeakSet(v) ||
      util.inspect.custom in v
    ) {
      return openAll();
    }
    if (ArrayBuffer.isView(v)) continue;
    if (utilTypes.isMap(v)) Map.prototype.forEach.call(v, (x, k) => left.push(...[k, x].filter(isObject)));
    else if (utilTypes.isSet(v)) Set.prototype.forEach.call(v, (x) => isObject(x) && left.push(x));
    for (const k of Reflect.ownKeys(v)) {
      const d = reflectOwnDescriptor(v, k);
      if ("value" in d) {
        if (isObject(d.value)) left.push(d.value);
      } else if (heldGetters.has(d.get)) {
        // Nothing else is held in it.
        d.get();
      } else if (d.get !== undefined && !(k === "stack" && utilTypes.isNativeError(v))) {
        // One of the site's own, which `getters: true` runs. (An error's `stack` is text.)
        return openAll();
      }
    }
  }
}

// Every value still held as text, opened.
function openAll() {
  for (const h of heldRanges) openHeld(h);
  for (const ref of heldIn) {
    const o = ref.deref();
    if (o === undefined) continue;
    for (const k of Object.keys(o)) openDescriptor(o, k);
  }
  heldIn = [];
}

// Put what `decodeWire` gave at `k` of the list or object `o`: a trap as a key that refuses.
// Everything `decodeWire` builds is filled through here, so no `Trap` is ever a plain value.
function place(o, k, v) {
  if (v === HOLE) {
    delete o[k];
  } else if (v instanceof Trap) {
    if (v.onUse === 1) trapOnUse(o, k, v.why, v.what, v.list);
    else trapKey(o, k, v.why, v.onUse >= 2, v.onUse === 3, v.what);
    if (Array.isArray(o)) trappedLists.add(o);
  } else if (v instanceof Held) {
    placeHeld(o, k, v);
  } else if (hasOwn.call(o, k)) {
    o[k] = v;
  } else {
    // A key named `__proto__` is an own property, as in parsed JSON.
    defineProperty(o, k, { value: v, writable: true, enumerable: true, configurable: true });
  }
}

// A value from its wire form, in place where it can be, or a `Trap`: what `JSON.parse`
// made is the value, with each marker in it replaced. With `def`, every
// list and object takes the next id, in the order Brrrty wrote them.
// Only `fromWire` and `place` may take what it gives.
function decodeWire(w, def) {
  if (w === null || typeof w !== "object") return w;
  if (Array.isArray(w)) {
    if (def) idOf.set(w, nextObject), (objects[nextObject++] = w);
    for (let i = 0; i < w.length; i++) {
      const x = w[i];
      if (x === null || typeof x !== "object") continue;
      const v = decodeWire(x, def);
      if (v !== x) place(w, i, v);
    }
    if (writesFollowed) for (const x of w) share(x);
    if (finishedParts !== null) finishedParts.push(w);
    return w;
  }
  const keys = Object.keys(w);
  if (keys.length !== 0 && keys[0].charCodeAt(0) === 36) return fromMarker(w, keys[0], def);
  if (def) {
    idOf.set(w, nextObject);
    objects[nextObject++] = w;
  }
  for (let i = 0; i < keys.length; i++) {
    const k = keys[i];
    const x = w[k];
    if (x === null || typeof x !== "object") continue;
    const v = decodeWire(x, def);
    if (v !== x) place(w, k, v);
  }
  if (finishedParts !== null) finishedParts.push(w);
  return w;
}

function fromMarker(w, tag, def) {
  switch (tag) {
    case "$R": {
      const v = objectAt(w.$R);
      if (v === undefined) throw new Stale(w.$R);
      return v;
    }
    case "$h": {
      // Only in a definition: the ids of what is in it are the ones after the last.
      const h = new Held(nextObject, w.$h[0], w.$h[1]);
      nextObject += h.n;
      heldRanges.push(h);
      return h;
    }
    case "$j":
      // A data file's plain value: nothing in it is a marker, and its ids are taken in the same
      // order (see `plainText`).
      return decodeWire(w.$j, def);
    case "$J":
      // The same, but for parts in several places, and `undefined`.
      return decodeWire(w.$J, def);
    case "$u":
      return;
    case "$n":
      return Number(w.$n);
    case "$d":
    case "$D":
      // Handed to a function like any other, in `this.page` too, which `watch` never sees. `$D` is
      // an Invalid Date.
      return noteDate(sentDate(new Date(tag === "$d" ? w.$d : NaN)));
    case "$m": {
      // An entry has no getter to refuse with, so a Map that holds a trap is one itself. Every
      // entry is read first: each takes its ids.
      const entries = w.$m.map(([k, x]) => [decodeWire(k, def), decodeWire(x, def)]);
      const trap = entries.flat().find((x) => x instanceof Trap);
      // For a part of the data that can't cross, one that says it is an object, as the Map is.
      if (trap !== undefined) return trap.what === undefined ? trap : new Trap(trap.why, 1, trap.what);
      const map = Object.defineProperties(new Map(entries), sealedProperties);
      sentMaps.add(map);
      return map;
    }
    case "$f":
      // A function, or a live class instance the worker handed Brrrty as a `$printable`.
      if (typeof handles[w.$f] !== "function" && !(handles[w.$f] !== null && typeof handles[w.$f] === "object")) throw new Error(`no function ${w.$f}`);
      return handles[w.$f];
    case "$t":
      return new Trap(w.$t, w.u === undefined ? 0 : w.u, w.x, w.a === 1);
    case "$hole":
      return HOLE;
    case "$tpl": {
      // A collection item's `template`: only `read()` is supported, and it gives the raw source
      // (the body without front matter) as `{ content }`.
      const what = "of a collection item, 11ty's internal template object; Brrrty supports only `template.read()`, `template.frontMatter` and `content`";
      // `data` (the front matter) isn't carried, so reading it refuses; the object stays plain so
      // that awaiting it doesn't probe a `then`.
      const result = { content: w.$tpl };
      // `frontMatter` (the page's own front matter, as 11ty's `template.frontMatter`) is carried
      // when the item has it; `template.read().data` stays unsupported.
      const front = w.$fm === undefined ? undefined : { data: fromWire(w.$fm, def), content: w.$tpl };
      trapKey(result, "data", `reads \`template.read().data\` ${what}`);
      // Any other member of 11ty's gray-matter result (`excerpt`, `orig`, ...) refuses. `then` is
      // an own, hidden property so that awaiting the result doesn't count as reading a member.
      Object.defineProperty(result, "then", { value: undefined, enumerable: false });
      const read = guarded(result, { missing: `reads \`template.read().{key}\` ${what}` });
      // As many promise steps as 11ty's, which returns a promise it keeps (see `pageAdds`).
      const kept = Promise.resolve(read);
      const template = { read: async () => kept };
      if (front !== undefined && !writesTracked) template.frontMatter = front;
      else if (front !== undefined) {
        // In 11ty its lists are those of the page's data, which a tag may write inside.
        const get = () => {
          S().itemKeys.add("\0every");
          return front;
        };
        defineProperty(template, "frontMatter", { get, enumerable: true, configurable: true });
      }
      return guarded(template, { missing: `reads \`template.{key}\` ${what}`, list: `lists the members of \`template\` ${what}` });
    }
    case "$as":
      return changeKept(w, def);
    case "$o": {
      const o = {};
      const id = def ? nextObject++ : -1;
      if (def) idOf.set(o, id);
      for (const [k, x] of w.$o) {
        // (`__proto__` is in it already.)
        if ((x === null || typeof x !== "object") && !(k in o)) o[k] = x;
        else place(o, k, decodeWire(x, def));
      }
      if (w.$n) unlistedItems.set(o, w.$n);
      const made = w.$c ? guarded(o, w.$c, w.$c.missing !== undefined) : o;
      if (def) objects[id] = made;
      if (finishedParts !== null) finishedParts.push(made);
      return made;
    }
    case "$i": {
      // It has its id already, as in `own` in wire.rs.
      const part = finishedParts?.[w.$i];
      if (part === undefined) throw new Error(`no part ${w.$i}`);
      return part;
    }
    default:
      throw new Error(`not a wire form: ${JSON.stringify(w).slice(0, 200)}`);
  }
}

// A collection item, or its `data`, as it is from now on: 11ty changes the live page, so the object
// this worker has of it becomes `w.v`, and all that holds it (a list a function kept) sees that. It
// takes the next id, and so do the values in it, as in any definition.
function changeKept(w, def) {
  lastData.item = null;
  const o = objects[w.$as];
  if (!def || !isObject(o)) return decodeWire(w.v, def);
  idOf.set(o, nextObject);
  objects[nextObject++] = o;
  if (w.v.$n) unlistedItems.set(o, w.v.$n);
  const entries = (w.v.$o ?? Object.entries(w.v)).map(([k, x]) => [k, decodeWire(x, def)]);
  const keys = entries.map(([k]) => k);
  for (const p of [membraneOf.get(o), rootOfData.get(o)]) {
    if (p !== undefined && frozenByUs.has(p) && !staysRight(p, entries)) redo("the data of a page changed after a function read it");
  }
  const links = new Set(w.l);
  for (const [k, v] of entries) {
    // Set by its own line (see `setLinks`); what is there until then is the callback's own.
    if (!links.has(k) || !hasOwn.call(o, k)) placeLatest(o, k, v);
  }
  const had = Reflect.ownKeys(o);
  if (had.length !== keys.length || had.some((k, i) => k !== keys[i])) {
    const all = ownDescriptors(o);
    for (const k of had) delete o[k];
    for (const k of keys) defineProperty(o, k, all[k]);
  }
  return o;
}

// Whether `p`, a frozen stand-in for an object that now holds `entries`, still reads as it: its
// objects and traps are read from the object itself, but the rest was copied.
function staysRight(p, entries) {
  const had = Reflect.ownKeys(p);
  return had.length === entries.length && entries.every(([k, v], i) => {
    if (had[i] !== k) return false;
    const d = reflectOwnDescriptor(p, k);
    return !("value" in d) || copies(v, d.value, new Map());
  });
}

// The lists and objects of the site's own that a callback wrote onto items, with the copy Brrrty
// has of each.
const sitesOwn = new WeakMap();

// `place`, but a value the site's code put there stays when `v` is Brrrty's copy of it: it is what
// other functions hold, and takes the copy's id.
function placeLatest(o, k, v) {
  lastData.item = null;
  const now = isObject(v) && !(v instanceof Trap) ? ownDescriptor(o, k) : undefined;
  // What Brrrty sent before is no value of the site's: the new one needn't be read to tell.
  if (v instanceof Held && now !== undefined && isObject(now.value) && (!idOf.has(now.value) || sitesOwn.has(now.value))) v = openHeld(v);
  if (now !== undefined && "value" in now && isObject(now.value)) {
    const pairs = new Map();
    if (copies(v, now.value, pairs)) {
      for (const [copy, own] of pairs) {
        sitesOwn.set(own, copy);
        const id = idOf.get(copy);
        if (id === undefined) continue;
        objects[id] = own;
        idOf.set(own, id);
      }
      return;
    }
  }
  place(o, k, v);
}

// Whether `v`, from Brrrty, is a copy of the site's `own`: `pairs` gets each list and object in it
// with the site's. A collection item in it is no copy but the item itself.
function copies(v, own, pairs) {
  if (!isObject(v) || !isObject(own)) return Object.is(v, own);
  own = unwrapProxy(own);
  if (v === own || pairs.get(v) === own) return true;
  if (utilTypes.isProxy(v) || utilTypes.isProxy(own) || (idOf.has(own) && !sitesOwn.has(own))) return false;
  if (isDateValue(v) || isDateValue(own)) {
    const time = OriginalDate.prototype.getTime;
    return isDateValue(v) && isDateValue(own) && Object.is(time.call(v), time.call(own));
  }
  if (Array.isArray(v) !== Array.isArray(own) || (!Array.isArray(v) && !(isPlainObject11ty(v) && isPlainObject11ty(own)))) return false;
  const keys = Reflect.ownKeys(v);
  if (keys.length !== Reflect.ownKeys(own).length) return false;
  pairs.set(v, own);
  return keys.every((k) => {
    const [a, b] = [reflectOwnDescriptor(v, k), reflectOwnDescriptor(own, k)];
    return b !== undefined && "value" in a && "value" in b && copies(a.value, b.value, pairs);
  });
}

// One definition: the value takes `req.id`, and what is in it the ids
// after, `req.n` in all.
function define(req) {
  if (defProblem !== null) return;
  try {
    nextObject = req.id;
    fromWire(req.v, true);
    if (req.s === 1) share(objects[req.id]);
    if (nextObject - req.id !== req.n) defProblem = `definition ${req.id} holds ${nextObject - req.id} values, not ${req.n}`;
  } catch (e) {
    // It refers to a value this worker forgot (a call here changed
    // one, and Brrrty wrote this before it heard): the values it would
    // have defined stay unknown, and a request that refers to one is
    // told so, as for any forgotten value.
    if (e instanceof Stale) {
      // The ids it had handed out by then hold values half read, wire
      // markers still in them: they are unknown too.
      for (let id = req.id; id < req.id + req.n; id++) delete objects[id];
      while (heldRanges.length && heldRanges[heldRanges.length - 1].id >= req.id) heldRanges.pop();
      return;
    }
    defProblem = `definition ${req.id}: ${e && e.message}`;
  }
}

// The values under the keys of a defined object that link it to others, which may link back: set
// once all of them are defined.
function setLinks(req) {
  if (defProblem !== null) return;
  const o = objects[req.id];
  if (o === undefined) return;
  try {
    for (const [k, w] of req.v) placeLatest(o, k, decodeWire(w, false));
  } catch (e) {
    // It leads to a value this worker forgot since Brrrty wrote this: without its links the object
    // would read wrong, so it and what holds it are forgotten too, and Brrrty sends them again.
    if (e instanceof Stale) dropPersistent();
    else defProblem = `the links of ${req.id}: ${e && e.message}`;
  }
}

// The argument as text: 11ty merges the global data files over this same
// object, so a data function that changes it changes every page's data.
function argumentPrint() {
  return argument === undefined ? "" : JSON.stringify(encodeValue(argument, () => -1));
}

// The argument's text as of the last check: it only changes when a data
// function changes the argument, which stops the build.
let argumentText;

// What 11ty itself freezes of the argument (`eleventy` and `pkg`).
const frozenArgument = new WeakSet();

function deepFreeze(o) {
  if (o && typeof o === "object" && !objectIsFrozen(o)) {
    objectFreeze(o);
    frozenArgument.add(o);
    for (const k of Object.keys(o)) deepFreeze(o[k]);
  }
  return o;
}

// --- Loading data files as Eleventy 3.1.8 does. ---

let isEsm = false;
try {
  isEsm = JSON.parse(fs.readFileSync(path.join(root, "package.json"), "utf8")).type === "module";
} catch {
  isEsm = false;
}

const requestPromiseCache = new Map();
// The JSON text last sent for each load, by call mode and path.
const scopeData = new Map(); // page id -> the data of a page being rendered (WebC expressions)
const scopeSetup = new Map(); // page id -> component key -> the build's run of its `webc:setup`
const setupRuns = new Map(); // component key -> its `webc:setup` run (once per build, as in @11ty/webc)
const lastSent = new Map();
let argument;

// `dynamicImportAbsolutePath` from src/Util/Require.js, without the JSON
// and cache-busting paths Brrrty never takes.
function dynamicImportAbsolutePath(absolutePath, type) {
  let urlPath;
  try {
    urlPath = new URL(`file:${absolutePath}`).toString();
  } catch {
    urlPath = absolutePath;
  }
  let promise;
  if (requestPromiseCache.has(urlPath)) {
    promise = requestPromiseCache.get(urlPath);
  } else {
    promise = import(urlPath);
    requestPromiseCache.set(urlPath, promise);
  }
  return promise.then((target) => {
    if (Object.keys(target).length === 1 && "default" in target) {
      return target.default;
    }
    if (type === "cjs" && "default" in target) {
      let match = true;
      for (const key in target) {
        if (key === "default") continue;
        if (key === "module.exports") continue;
        if (target[key] !== target.default[key]) {
          match = false;
        }
      }
      if (match) {
        return target.default;
      }
    }
    return Object.assign({}, target);
  });
}

// How 11ty imports a data file: ESM for `.mjs`, and `.js` in a
// `"type": "module"` project; CommonJS otherwise.
function dataType(absolutePath) {
  const ext = path.extname(absolutePath).slice(1);
  return ext === "mjs" || (ext === "js" && isEsm) ? "esm" : "cjs";
}

// Whether `promise` waits for more than other promises. 11ty runs all of those before anything else,
// so a data function that needs only them holds each page up as long.
async function waits(promise) {
  if (!utilTypes.isPromise(promise)) return true;
  let settled = false;
  const done = () => {
    settled = true;
  };
  promise.then(done, done);
  for (let i = 0; i < 1000 && !settled; i++) await undefined;
  return !settled;
}

// What a data file's function or its format's parser gave, which 11ty calls for each template:
// one that waits puts that template after those that wait for less.
async function calledValue(given, state) {
  if (given !== null && typeof given === "object" && typeof given.then === "function") {
    if (await waits(given)) state.waited = "call";
  }
  return await given;
}

// `getDataValue` from src/Data/TemplateData.js, for JavaScript files.
// `changed` is set when a data function changed its argument.
// Whether the function a data file exports makes its lists and objects anew on each call, going by its
// first two: the templates it applies to then have none in common.
const firstGiven = new Map();
function madeAnew(file, value, parts) {
  const first = firstGiven.get(file);
  if (typeof first === "boolean") return first;
  // The first call's are kept as they came: most files are loaded once.
  if (first === undefined && parts.length > 0) {
    firstGiven.set(file, parts);
    return false;
  }
  const seen = new Set();
  const todo = [value];
  while (todo.length > 0) {
    const v = todo.pop();
    if (!isObject(v) || seen.has(v)) continue;
    seen.add(v);
    if (utilTypes.isProxy(v)) continue;
    for (const k of Object.keys(v)) {
      const d = reflectOwnDescriptor(v, k);
      if (d && "value" in d) todo.push(d.value);
    }
  }
  if (first === undefined) {
    firstGiven.set(file, seen);
    return false;
  }
  let anew = true;
  for (const v of first) if (seen.has(v)) anew = false;
  firstGiven.set(file, anew);
  return anew;
}

async function getDataValue(absolutePath, call, state) {
  if (!fs.existsSync(absolutePath)) return {};
  // A file of an `addDataExtension` extension: the config's parser reads it (11ty's
  // `TemplateData.getDataValue` for a non-JavaScript file).
  const custom = dataExtensions.get(path.extname(absolutePath).slice(1));
  if (custom) {
    // 11ty's `_parseDataFile`: with `read: false` the parser gets `(path, path)`; read text is
    // trimmed (`loadContents`), and a blank file is `{}` without calling the parser.
    if (!custom.read) return await calledValue(custom.parser(absolutePath, absolutePath), state);
    let contents = fs.readFileSync(absolutePath, custom.encoding);
    if (typeof contents === "string") {
      contents = contents.trim();
      if (!contents) return {};
    }
    return await calledValue(custom.parser(contents, absolutePath), state);
  }
  const imported = dynamicImportAbsolutePath(absolutePath, dataType(absolutePath));
  // Before 22.12 or so, Node itself reads any module's file without blocking, so there has to be a
  // top-level `await` too, in the file or in one it imports.
  if ((await waits(imported)) && importTime(absolutePath, MOST_IMPORTED_BY_DATA, resolveImport) === "outside") {
    state.waited = "load";
  }
  let value = await imported;
  if (call && typeof value === "function") {
    state.called = true;
    if (argumentText === undefined) argumentText = argumentPrint();
    value = await calledValue(value(argument || {}), state);
    state.changed = argumentPrint() !== argumentText;
  }
  return value;
}

// `isPlainObject` from @11ty/eleventy-utils, which sees through a Proxy.
function isPlainObject(value) {
  if (value === null || typeof value !== "object") return false;
  const proto = Object.getPrototypeOf(value);
  return !proto || proto === Object.prototype;
}

// A Proxy of a plain object, as 11ty's merge copies it (`for...in`, each
// key read once). Anything else stays as it is.
function rootValue(value) {
  if (!utilTypes.isProxy(value) || !isPlainObject(value)) return value;
  const copy = {};
  for (const key in value) copy[key] = value[key];
  return copy;
}

// --- JavaScript templates, as Eleventy 3.1.8's src/Engines/JavaScript.js,
// src/Util/GetJavaScriptData.js and src/Engines/Util/ContextAugmenter.js
// make and render them (MIT, see NOTICE). ---

// Every template and JavaScript layout loaded, by id: its instance, file,
// and whether a layout's `this.page` is set up.
const templates = [];
// The names 11ty puts on a template's `this` as functions, in its order:
// its own filters, then the config's (`templateSetup`).
let filterNames = [];
// The JS config's own filters (name -> function), which run right here with
// the template as `this`, as 11ty's `augmentFunction` does.
let nodeFilters = new Map();
// The names the bundle plugin has among them, and its `getBundle` and `getBundleFileUrl`
// (`templateSetup`).
let bundleThis = new Set();
let bundleGets = {};

// `EleventyImport(inputPath, isEsm ? "esm" : "cjs", { cacheBust: true })`:
// the engine isn't cacheable, so each template's URL is busted, and the
// type is the project's, whatever the extension. 11ty busts it with the
// time; here it is how many times this worker has imported the file, which
// is as new, and the same in the next build: Node's compile cache keeps an
// ES module by its URL.
const templateImports = new Map();
function importTemplate(absolutePath) {
  let urlPath;
  try {
    const u = new URL(`file:${absolutePath}`);
    const times = templateImports.get(absolutePath) ?? 0;
    templateImports.set(absolutePath, times + 1);
    u.searchParams.set("_cache_bust", String(times));
    urlPath = u.toString();
  } catch {
    urlPath = absolutePath;
  }
  const type = isEsm ? "esm" : "cjs";
  let promise = requestPromiseCache.get(urlPath);
  if (!promise) {
    promise = import(urlPath);
    requestPromiseCache.set(urlPath, promise);
  }
  return promise.then((target) => {
    if (Object.keys(target).length === 1 && "default" in target) {
      return target.default;
    }
    if (type === "cjs" && "default" in target) {
      let match = true;
      for (const key in target) {
        if (key === "default") continue;
        if (key === "module.exports") continue;
        if (target[key] !== target.default[key]) {
          match = false;
        }
      }
      if (match) {
        return target.default;
      }
    }
    return Object.assign({}, target);
  });
}

// `JavaScript._getInstance`.
function getInstance(mod) {
  const noop = function () {
    return "";
  };
  const originalModData = mod?.data;
  if (typeof mod === "object" && mod.default && isEsm) {
    mod = mod.default;
  }
  if (typeof mod === "string" || mod instanceof Buffer || mod.then) {
    return { render: () => mod };
  } else if (typeof mod === "function") {
    if (mod.prototype?.data || mod.prototype?.render) {
      if (!("render" in mod.prototype)) {
        mod.prototype.render = noop;
      }
      if (!("data" in mod.prototype) && !mod.data && originalModData) {
        mod.prototype.data = originalModData;
      }
      return new mod();
    }
    return {
      ...(originalModData ? { data: originalModData } : undefined),
      render: mod,
    };
  } else if ("data" in mod || "render" in mod) {
    if (!mod.render) {
      mod.render = noop;
    }
    if (!mod.data && originalModData) {
      mod.data = originalModData;
    }
    return mod;
  }
  return;
}

// 11ty's own refusal of a template: it stops the whole build.
function invalidTemplate(message) {
  const e = new Error(message);
  e.brrrtyInvalid = true;
  return e;
}

// Load a template or a JavaScript layout: its instance, then its data as
// `getJavaScriptData` reads it, copied as `#getFrontMatterData` copies it
// (`Object.assign({}, extraData)`).
async function loadTemplate(req) {
  let made;
  if (req.custom) {
    const inst = customInstance(req.custom.ext, req.path, req.custom.content, req.layout === true);
    const root = Object.assign({}, await customExtraData(req.custom.ext, req.path));
    const wire = encodeTemplateData(root, req.path);
    const entry = customEntry(req.custom.ext);
    templates.push({ inst, file: req.path, layout: req.layout === true, pageSet: false, ownLists: !isJsAlias(entry) });
    return { template: templates.length - 1, okText: JSON.stringify(wire) };
  }
  const early = preloaded.get(req.path);
  if (early) {
    preloaded.delete(req.path);
    if (early.error) throw early.error;
    made = early.made;
  } else {
    made = await makeTemplate(req.path);
  }
  const { inst, data, waits } = made;
  const root = Object.assign({}, data);
  const wire = encodeTemplateData(root, req.path);
  templates.push({ inst, file: req.path, layout: req.layout === true, pageSet: false });
  const reply = { template: templates.length - 1, okText: JSON.stringify(wire) };
  if (hasOwnText(inst)) reply.ownText = true;
  if (req.layout === true) reply.load = waits ? "outside" : importTime(req.path);
  return reply;
}

// Whether an instance turns into text its own way, not as `[object Object]`.
function hasOwnText(inst) {
  return inst.toString !== Object.prototype.toString || inst.valueOf !== Object.prototype.valueOf || Symbol.toPrimitive in inst || Symbol.toStringTag in inst;
}

// A file of a custom extension (`addExtension`), as 11ty's src/Engines/Custom.js renders it:
// `compile(content, inputPath)` makes the render function (once), which the page's data goes
// to. `undefined` from `compile` skips the page. `init` runs before the first compile.
// The config a custom extension's `compile` and `init` see as `this.config`. 11ty gives the
// resolved config; Brrrty models some of it, and refuses to read the rest rather than hand back
// `undefined` where 11ty has a value.
function customThisConfig(layout = false) {
  const functions = () => withBundleShortcodes(filterFunctions(AS_CALLED));
  const javascriptFunctions = () => (layout && helperGlobalsGuarded ? notingHelpers(functions()) : functions());
  return configStandIn({ javascriptFunctions }, (does) => new Error(`${does} in an \`addExtension\` function is not available in Brrrty yet: 11ty gives the resolved config there`), "this.config");
}

// 11ty's resolved config: what Brrrty has of it, and `more`.
function configStandIn(more, error, name) {
  const keys = {
    dir: () => resolvedConfig("dir"),
    ignores: () => customConfig.ignores,
    // The filters and shortcodes by name, as 11ty's `config.javascriptFunctions` holds them.
    javascriptFunctions: () => withBundleShortcodes(filterFunctions(AS_CALLED)),
    pathPrefix: () => resolvedConfig("pathPrefix"),
    ...more,
  };
  // New in 11ty 3: before it, there is no such key.
  const absent = eleventyMajor() < 3 ? ["directories"] : [];
  if (absent.length === 0) keys.directories = () => resolvedConfig("directories");
  return standInFor(name, "11ty's `config`", keys, error, absent);
}

// The one way to hand the site's code an object of 11ty's that Brrrty has only part of. `keys` has
// a getter for each key Brrrty has and `absent` the keys it knows 11ty's doesn't have: reading one
// or asking `in` answers as 11ty does. Anything else (another key, listing the keys, a write, the
// prototype) throws `error(what)`, never looks empty. `name` is what the code calls the object
// and `what` whose it is.
function standInFor(name, what, keys, error, absent = []) {
  const has = (key) => typeof key === "string" && Object.hasOwn(keys, key);
  const at = (key) => `\`${name ? `${name}.` : ""}${String(key)}\``;
  const fail = (does) => {
    throw error(does);
  };
  return new Proxy({}, {
    get(_, key) {
      if (has(key)) return keys[key]();
      // `await` reads `then`, and turning it into text or a tag reads symbols: 11ty's has neither.
      if (typeof key === "symbol" || key === "then" || absent.includes(key)) return undefined;
      return fail(at(key));
    },
    has(_, key) {
      return has(key) || (absent.includes(key) ? false : fail(`${at(key)} (asked with \`in\`)`));
    },
    ownKeys: () => fail(`listing the keys of ${what}`),
    getOwnPropertyDescriptor: (_, key) => fail(`the property ${at(key)}`),
    set: (_, key) => fail(`writing ${at(key)}`),
    defineProperty: (_, key) => fail(`writing ${at(key)}`),
    deleteProperty: (_, key) => fail(`deleting ${at(key)}`),
    getPrototypeOf: () => fail(`the prototype of ${what}`),
    setPrototypeOf: () => fail(`writing the prototype of ${what}`),
    isExtensible: () => fail(`whether ${what} is frozen`),
    preventExtensions: () => fail(`freezing ${what}`),
  });
}

// `Custom.getExtraDataFromFile`: the data the entry's `getData` reads from the input file, which
// the page's front matter yields to. `getData: false` or none: nothing. A function: its result.
// `true` or a list of keys: those keys (`data` for `true`) of the instance
// `getInstanceFromInputPath` makes, read as `getJavaScriptData` reads them.
async function customExtraData(ext, inputPath) {
  const entry = customEntry(ext);
  if (entry.getData === false) return;
  if (!("getData" in entry)) {
    // An alias of `11ty.js` takes the data the aliased engine reads from the file.
    if (!isJsAlias(entry)) return;
    const { data } = await aliasMade(inputPath);
    return data;
  }
  await runCustomInit(entry);
  if (typeof entry.getData === "function") return entry.getData(eleventyInputPath(inputPath));
  let keys = new Set(entry.getData === true ? ["data"] : Array.isArray(entry.getData) ? entry.getData : []);
  if (typeof entry.getInstanceFromInputPath !== "function") {
    throw new Error(`\`getInstanceFromInputPath\` callback missing from '${entry.extension}' template engine plugin. It is required when \`getData\` is in use. You can set \`getData: false\` to opt-out of this.`);
  }
  const inst = await entry.getInstanceFromInputPath(eleventyInputPath(inputPath));
  if (inst && inst.eleventyDataKey) keys = new Set(inst.eleventyDataKey);
  const mixins = filtersThis(false);
  const results = await Promise.all([...keys].map(async (key) => {
    if (!(inst && key in inst)) return;
    const value = typeof inst[key] === "function" ? (Object.keys(mixins).length > 0 ? inst[key].call(mixins) : inst[key]()) : inst[key];
    const result = await value;
    if (key === "data" && typeof result !== "object") throw new Error(`Invalid data format returned from ${inputPath}: typeof ${typeof result}`);
    return result;
  }));
  const data = {};
  for (const r of results) Object.assign(data, r);
  return data;
}

// One `init` per extension (11ty's `Custom._runningInit`), awaited by every file of it.
const customInits = new Map();

async function runCustomInit(entry) {
  if (typeof entry.init !== "function") return;
  if (!customInits.has(entry)) {
    customInits.set(entry, Promise.resolve(entry.init.call({ config: customThisConfig(), bench: { get: () => ({ before() {}, after() {} }) } })));
  }
  await customInits.get(entry);
}

// The instances `renderString` made, by extension, file and string.
const customStrings = new Map();
// The slots their large replies are kept in (see `frame`): above every handle. One rendered once,
// as a page's own content is, has none: its text would be kept for nothing.
const STRING_SLOTS = 2 ** 31;
let stringSlots = 0;
function stringSlot(t) {
  t.renders = (t.renders ?? 0) + 1;
  if (t.renders === 2) t.slot = STRING_SLOTS + stringSlots++;
  return t.slot;
}

// What an aliased file's module made: once per file, by the replay check's preload when it
// ran (in the reordered order) or by the first load or render.
const aliasMades = new Map();
function aliasMade(file) {
  let p = aliasMades.get(file);
  if (!p) aliasMades.set(file, (p = makeTemplate(file)));
  return p;
}

// An entry whose `key` aliases the JavaScript template format: 11ty's `Custom` engine gives it
// that engine as its default, whose render runs the file as a `11ty.js` template.
function isJsAlias(entry) {
  return entry.key !== entry.extension && ["11ty.js", "11ty.cjs", "11ty.mjs"].includes(String(entry.key).toLowerCase());
}

// 11ty's `inputPath`: relative to the project with a leading `./`. Already-relative paths pass.
function eleventyInputPath(file) {
  const f = String(file);
  if (!path.isAbsolute(f)) return f;
  return `./${path.relative(root, f).split(path.sep).join("/")}`;
}

// On an instance of the worker's own, which the site's code never sees: a custom engine's render is
// called on what 11ty gives it, without the filters.
const UNSEEN = Symbol("unseen");

// A function of the site's keeps state, so the pages render one at a time, in 11ty's order. The
// config's load says so: only a config registers an extension.
let keepsState = false;

// `file`: for `renderFile`. 11ty calls `compile` for each one. A `compile`
// that keeps its result gives a cheap function from then on, where the first one makes the result
// each time it runs (a site's CSS was minified for every page). One that keeps nothing (Sass, as in
// 11ty's docs) costs the most itself. So `compile` runs again when the first render has ended and at
// each power of two, and for every render once the code of the function it gives has changed. A
// `compile` that counts its calls gives the same code: the order check sees that, and where it has
// found a function that keeps state, every render is 11ty's.
function customInstance(ext, inputPath, content, layout = false, file = false) {
  noteRan(content, relFile(inputPath));
  const entry = customEntry(ext);
  let compiled;
  let inner;
  let innerTrapped = false;
  let userFn;
  const codeOf = (fn) => Function.prototype.toString.call(fn);
  let renders = 0;
  // Whether a render has ended, and whether `compile` has run since.
  let ended = false;
  let looked = false;
  let keeps = keepsState;
  return {
    [UNSEEN]: true,
    get aliasedRender() {
      return inner?.render;
    },
    // What a refusal names: the extension's own `compile` and the function it returned, not this wrapper.
    describedRender() {
      return { name: `the \`${String(ext).toLowerCase()}\` extension's compiled render function`, fn: userFn };
    },
    async render(data) {
      renders++;
      const due = file && (keeps || (ended && !looked) || (renders & (renders - 1)) === 0);
      if (!compiled || due) {
        looked = ended;
        if (!compiled) await runCustomInit(entry);
        // `defaultRenderer`: the aliased engine's render function for this file.
        const outer = this;
        const defaultRenderer = isJsAlias(entry)
          ? async (d) => {
              inner ||= (await aliasMade(inputPath)).inst;
              // A layout's `this.page` is whichever page renders it first: refused, as a
              // `11ty.js` layout's is.
              if (layout) {
                if (!innerTrapped && !inner.page) {
                  innerTrapped = true;
                  trapKey(inner, "page", LAYOUT_PAGE);
                }
              } else if (inner.page === undefined && outer.page !== undefined) inner.page = outer.page;
              if (inner.eleventy === undefined && outer.eleventy !== undefined) inner.eleventy = outer.eleventy;
              Object.assign(inner, filterFunctions(onInstance(inner)));
              return inner.render.call(inner, d);
            }
          : undefined;
        const self = { config: customThisConfig(layout), addDependencies() {}, defaultRenderer };
        const made = typeof entry.compile === "function" ? entry.compile.call(self, content, eleventyInputPath(inputPath)) : defaultRenderer;
        compiled = Promise.resolve(made).then((fn) => {
          if (fn === undefined) return fn;
          if (typeof fn !== "function") throw new Error(`The \`compile\` function did not return a function. Received ${fn}`);
          if (userFn !== undefined && codeOf(fn) !== codeOf(userFn)) keeps = true;
          userFn = fn;
          return fn.bind({ defaultRenderer });
        });
      }
      const fn = await compiled;
      if (fn === undefined) return fn;
      const text = await fn(data);
      ended = true;
      return text;
    },
  };
}

// A permalink of a custom extension's page whose `compileOptions.permalink` is a function, as
// 11ty's `renderPermalink` runs it: the function gets the permalink and the input path; a
// function it returns is called with the page's data, anything else is rendered by the
// extension's `compile`.
// `value` is a permalink string, or the function a page's data has for it. The hook gets 11ty's
// `inputPath` (`./a.vto`, relative to the project), and it and the function it returns run with
// `this` = the config's JavaScript functions; a Buffer result is a string.
async function renderPermalinkValue(ext, file, value, data) {
  const entry = customEntry(ext);
  await runCustomInit(entry);
  const text = (r) => (Buffer.isBuffer(r) ? r.toString() : r);
  const inputPath = eleventyInputPath(file);
  const overridden = data?.templateEngineOverride !== undefined;
  const run = await permalinkCaller(entry, inputPath);
  const made = text(await run(entry.compileOptions.permalink, value, inputPath));
  // No permalink in the page's data (`undefined`, or `false`): what the hook returns is the
  // permalink as it is (11ty's `_getLink`), `undefined` the default.
  if ((value === undefined || value === false) && typeof made !== "function") return made;
  if (typeof made === "function") return text(await run(made, data));
  if (typeof made !== "string") {
    throw new Error(`The \`compileOptions.permalink\` function of \`.${ext}\` returned ${made === null ? "null" : typeof made} for ${inputPath}: it must return a string or a function`);
  }
  if (overridden) {
    // 11ty renders the string with the override's engine, and from then on asks that engine, not
    // this function, about the page's permalinks: only one both leave as it is has one answer.
    if (made === value && !/\{[{%#]/.test(made)) return made;
    throw refuse(`has a \`templateEngineOverride\`, and its extension's \`compileOptions.permalink\` returns a string that is changed or has template syntax, which Brrrty doesn't follow yet`);
  }
  const inst = customInstance(ext, inputPath, made);
  if (made !== undefined) lastCustomRender = inst;
  return inst.render(data);
}

// How 11ty calls a permalink function (`TemplateContent._renderFunction`): with its JavaScript
// functions as `this`. A plugin may have replaced that method on the site's own 11ty
// (eleventy-sass does, to hand its hook the template for a revision hash): then the replacement
// makes the call, with what of 11ty's Template Brrrty has as its `this`.
async function permalinkCaller(entry, inputPath) {
  // 11ty makes a `Template`, which inherits the method from `TemplateContent`.
  const replaced = (await replacedMethodEvenUnseen("Template", "_renderFunction")) ?? (await replacedMethodEvenUnseen("TemplateContent", "_renderFunction"));
  if (!replaced) return (fn, ...args) => fn.call(filtersThis(false), ...args);
  const template = templateStandIn(entry, inputPath);
  return (fn, ...args) => replaced.call(template, fn, ...args);
}

// The `this` of a replaced `_renderFunction`: 11ty's Template, as far as Brrrty has it. Anything
// else asked of it refuses the page.
function templateStandIn(entry, inputPath) {
  const error = (does) => refuse(`runs through a \`TemplateContent._renderFunction\` a plugin replaced, which needs ${does} from 11ty's Template, and Brrrty doesn't have it`);
  // Brrrty tracks what a build reads itself, so a dependency has nowhere to go.
  const addDependency = () => {};
  const uses = standInFor("config.uses", "11ty's `config.uses`", { addDependency: () => addDependency }, error);
  const config = configStandIn({ uses: () => uses }, error, "config");
  let content;
  return standInFor("", "11ty's Template", {
    config: () => config,
    inputPath: () => inputPath,
    inputContent: () => (content ??= Promise.resolve(templateInputContent(entry, inputPath, error))),
  }, error);
}

// 11ty's `TemplateContent.getInputContent`: a virtual template's content, or the whole file, front
// matter and all. An extension with `read: false` has none.
function templateInputContent(entry, inputPath, error) {
  const file = path.resolve(root, inputPath);
  const virtual = virtualTemplates.find((t) => path.resolve(root, resolvedConfig("directories").input, t.inputPath) === file);
  if (virtual) return virtual.content;
  if (entry.useJavaScriptImport || (!("read" in entry) && isJsAlias(entry))) throw error("the `inputContent` of a template 11ty runs as JavaScript");
  if ("read" in entry && !entry.read) return "";
  if (!fs.existsSync(file)) throw error("the `inputContent` of a template that isn't a file");
  return fs.readFileSync(file, "utf8");
}

// The instance the latest permalink string was rendered by, for the refusal's wording.
let lastCustomRender = null;

function customPermalinkInstance(ext, file, permalink) {
  noteRan(permalink, relFile(file));
  return {
    [UNSEEN]: true,
    describedRender() {
      return lastCustomRender?.describedRender?.() ?? { name: `the \`${String(ext).toLowerCase()}\` extension's render` };
    },
    render: (data) => renderPermalinkValue(ext, file, permalink, data),
  };
}

// Templates and data files the replay check imported ahead of their
// loads, in another order than the build's (`preload`), by path.
const preloaded = new Map();

// Import a template and make its instance and data, as 11ty does when
// its file has loaded.
async function makeTemplate(filePath) {
  const shown = relFile(filePath);
  let mod;
  try {
    mod = await importTemplate(filePath);
  } catch (e) {
    throw placeSyntaxError(e, filePath);
  }
  let inst;
  try {
    inst = getInstance(mod);
  } catch (e) {
    throw invalidTemplate(`11ty can't make a template of what ${shown} exports: ${e && e.message}`);
  }
  if (!inst) {
    throw invalidTemplate(`No JavaScript template returned from ${shown}. Did you assign module.exports (CommonJS) or export (ESM)?`);
  }
  let data;
  let waits = false;
  if (inst && "data" in inst) {
    data = typeof inst.data === "function" ? inst.data() : inst.data;
    waits = typeof data?.then === "function";
    data = await data;
    if (typeof data !== "object") {
      throw invalidTemplate(`Invalid data format returned from ${shown}: typeof ${typeof data}`);
    }
  }
  return { inst, data, waits };
}

// Whether a module's tree has an `await` outside its functions.
function awaitsAtTop(node) {
  if (node === null || typeof node !== "object") return false;
  if (Array.isArray(node)) return node.some(awaitsAtTop);
  if (node.type === "AwaitExpression" || (node.type === "ForOfStatement" && node.await)) return true;
  if (node.type === "VariableDeclaration" && node.kind === "await using") return true;
  if (/Function/.test(node.type)) return false;
  return Object.values(node).some(awaitsAtTop);
}

// What the modules imported at the top of the script `file` are named, or null when it has a
// top-level `await`. Throws when it can't be read or parsed.
function topImports(file) {
  const acorn = acornParser();
  const source = readFileRaw(file, "utf8");
  // Most files of a package need no parsing.
  if (!/\b(?:import|from|await)\b/.test(source)) return [];
  const ext = path.extname(file);
  // As Node tells the two apart: a `.js` file that no package.json calls a module is one if it
  // doesn't parse as a script. In a module `await (x)` waits, in a script it's a call.
  if (ext === ".cjs") return [];
  if (ext === ".js" && !moduleFolder(path.dirname(file))) {
    try {
      acorn.parse(source, SCRIPT);
      return [];
    } catch {
      // Not a script.
    }
  }
  const tree = acorn.parse(source, { ...SCRIPT, sourceType: "module" });
  if (awaitsAtTop(tree)) return null;
  // `import` and `export ... from` are at the top level, and only they have a `source` there.
  return tree.body.filter((node) => node.source).map((node) => node.source.value);
}

// What importing the script `file` waits for (`LoadTime` in brrrty-js): undefined for the file
// alone, "longer" for modules it imports, "outside" where one of them may wait for a timer, the
// disk or the network, or can't be told not to. `require()` and `import()` in a function don't count.
// `resolve` finds a package's file where Node can't be asked for the one `import` loads.
const MOST_IMPORTED = 200;
const MOST_IMPORTED_BY_DATA = 2000;
function importTime(file, most = MOST_IMPORTED, resolve = undefined) {
  const conditions = importConditions();
  const seen = new Set([file]);
  let imports = false;
  try {
    // Files added on the way are looked at too.
    for (const at of seen) {
      if (seen.size > most) return "outside";
      const ext = path.extname(at);
      if (ext === ".json") continue;
      if (ext !== ".js" && ext !== ".cjs" && ext !== ".mjs") return "outside";
      const names = topImports(at);
      if (names === null) return "outside";
      for (const name of names) {
        imports = true;
        if (nodeModule.isBuiltin(name)) continue;
        if (conditions === undefined && !name.startsWith(".")) {
          if (resolve === undefined) return "outside";
          seen.add(resolve(at, name));
          continue;
        }
        seen.add(resolveFrom(at, name, conditions));
      }
    }
  } catch {
    return "outside";
  }
  return imports ? "longer" : undefined;
}

// One line from Brrrty's answers pipe, waiting for it.
const answerBuf = Buffer.alloc(65536);
let answerPending = Buffer.alloc(0);

function readAnswer() {
  for (;;) {
    const nl = answerPending.indexOf(10);
    if (nl !== -1) {
      const line = answerPending.subarray(0, nl).toString("utf8");
      answerPending = answerPending.subarray(nl + 1);
      return line;
    }
    let n;
    try {
      n = fs.readSync(answersFd, answerBuf, 0, answerBuf.length, null);
    } catch (e) {
      if (e && e.code === "EAGAIN") {
        Atomics.wait(sleepCell, 0, 0, 1);
        continue;
      }
      throw e;
    }
    if (n === 0) throw new Error("Brrrty closed its answers");
    answerPending = Buffer.concat([answerPending, answerBuf.subarray(0, n)]);
  }
}

// The request each piece of code runs for (timers and promises keep the
// one they were made in), and the one in flight: a filter called from a
// timer a render left behind is not that request's.
const activeIds = new Set();

let strayFilter = null;

// What 11ty's own filters read of `this.page`.
const CALLER_PAGE_KEYS = ["url", "inputPath", "outputPath", "filePathStem", "lang"];

// `this.page` for a filter Brrrty runs, called on `self`: `{ page }` (null for none), `{}` when it
// is called on nothing (reading it throws in 11ty), or `{ unknown }` with why Brrrty refuses the
// read. Not every filter reads it, so a refusal here only counts once Brrrty's filter does. With a
// template instance (`onInstance`), its page stands in for a missing one (11ty's `augmentFunction`).
function callerPage(self, { inst }) {
  const st = S();
  const before = st.refusedInCall;
  try {
    const page = self?.page || inst?.page;
    if (!page) return inst || (self !== undefined && self !== null) ? { page: null } : {};
    const out = {};
    for (const key of CALLER_PAGE_KEYS) {
      const v = page[key];
      if (typeof v === "string") out[key] = v;
    }
    return { page: out };
  } catch (e) {
    if (!e || !e.brrrtyRefusal) throw e;
    st.refusedInCall = before;
    return { unknown: e.brrrtyRefusal };
  }
}

// Ask Brrrty to run one of its filters, as 11ty's own would run in
// JavaScript, and wait for the result. `caller` is its `callerPage`. `called` is what the
// site's code called, where that isn't `name`. A call left behind by its render gets nothing.
function askFilter(name, args, caller = {}, called = name) {
  const ctx = requestContext.getStore();
  if (!ctx || !activeIds.has(ctx.id)) {
    // Its answer would be counted against another request: say so at the
    // end of the build instead, naming where it came from.
    if (strayFilter === null) {
      const where = ctx && typeof ctx.template === "number" && templates[ctx.template] ? ` in ${relFile(templates[ctx.template].file)}` : "";
      strayFilter = `\`this.${called}\` is called${where} after its render ended (from a timer or a promise it didn't wait for), where Brrrty can't tell which page it belongs to`;
    }
    return;
  }
  if (answersFd === null) {
    throw refuse(`calls \`this.${name}\`, one of the filters 11ty gives a JavaScript template, which Brrrty can't run here`);
  }
  S().noteChanges?.();
  if (writesTracked) noteEscapes(args);
  refuseWritten(args, `gives \`${name}\`, which Brrrty runs itself,`);
  let text;
  try {
    text = JSON.stringify(encodeValue([...args.map(unwrapProxy), caller], register));
  } catch (e) {
    if (e && e.brrrtyRefusal) throw refuse(`passes \`this.${name}\` something that ${e.brrrtyRefusal}`);
    throw e;
  }
  const take = (answer) => {
    if (answer.refused !== undefined) throw refuse(String(answer.refused));
    return fromWire(answer.ok);
  };
  if (name !== "renderTransforms") {
    frame("q", ctx.id, { filter: name, okText: text });
    return take(JSON.parse(readAnswer()));
  }
  // The site's transforms run in this worker, so it can't block for the answer: Brrrty sends
  // them as requests of their own, which run while this call waits, and then the answer, on
  // stdin. 11ty's filter returns a promise too. Only a request that lets others run beside it
  // may wait like this (`handleLine`); the replay check is handed the first run's answer.
  if (!REPLAY_ROLE && !(clockPhase === "calls" && OVERLAPS.has(ctx.op))) {
    throw refuse(`calls \`this.${name}\` while the site loads, where Brrrty can't run it yet`);
  }
  ctx.asks = (ctx.asks ?? 0) + 1;
  const seq = ctx.asks;
  return new Promise((resolve) => {
    laterAnswers.set(`${ctx.id}:${seq}`, resolve);
    frame("q", ctx.id, { seq, filter: name, okText: text });
  }).then(take);
}

// The questions whose answers come on stdin, by request and place in it.
const laterAnswers = new Map();

function takeLaterAnswer(line) {
  const answer = JSON.parse(line);
  const key = `${answer.id}:${answer.seq}`;
  laterAnswers.get(key)?.(answer);
  laterAnswers.delete(key);
}

// 11ty's `renderTransforms(content, page, base)` asks for `page || this.page`: the whole object,
// which the site's transforms read, so it goes with the question.
function askRenderTransforms(self, [content, page, base], who) {
  const own = page || self?.page || who.inst?.page;
  return askFilter("renderTransforms", [content, own, base], callerPage(self, who));
}

// The functions 11ty puts on `this` for a render (`getJavaScriptFunctions`):
// one new wrapper per name, each render; each runs Brrrty's own filter.
// `who` says what a filter finds at `this.page`. There is no default, so that
// a caller can't leave it out and get "no page" without a word: it is one of
// `AS_CALLED`, `onInstance` or `onOpenPage`.
// `brrrtys` leaves out the config's functions: the site's own Nunjucks has its filters already.
function filterFunctions(who, brrrtys = false) {
  const { inst, open } = who;
  const out = {};
  for (const name of filterNames) {
    const own = brrrtys ? undefined : nodeFilters.get(name);
    if (own !== undefined) {
      out[name] = function (...args) {
        const ctx = this || {};
        if (inst) {
          for (const k of ["page", "eleventy"]) {
            if (!(k in ctx) && inst[k] !== undefined) ctx[k] = inst[k];
          }
        }
        return callNotingList(own, ctx, args);
      };
      continue;
    }
    // A template's `this` has the bundle plugin's functions. Others who take this table add them
    // themselves (`withBundleShortcodes`).
    if (name === "getBundle" || name === "getBundleFileUrl") {
      if (inst && typeof bundleGets[name] === "function") {
        out[name] = bundleGets[name];
        continue;
      }
    } else if (bundleThis.has(name)) {
      if (inst) out[name] = bundleTag(name, inst);
      continue;
    }
    // 11ty's own `url`, `slug` and `slugify` (see twins.mjs): nothing crosses to Brrrty.
    const twin = twins.get(name);
    if (twin !== undefined) {
      out[name] = twin;
      continue;
    }
    const modifier = COLLECTION_ITEM_FILTERS[name];
    if (modifier !== undefined) {
      // 11ty's own, run here: the items stay the worker's objects (the
      // same one each call returns, nothing sent to Brrrty and back).
      out[name] = collectionItemFilter(name, who);
      continue;
    }
    out[name] =
      name === "renderTransforms"
        ? function (...args) {
            return askRenderTransforms(this, args, who);
          }
        : function (...args) {
            return askFilter(name, args, callerPage(this, who));
          };
  }
  if (open) {
    for (const [name, fn] of Object.entries(out)) {
      out[name] = function (...args) {
        return fn.apply(open(this), args);
      };
    }
  }
  return out;
}

// A bundle's paired shortcode on a template's `this`, as 11ty's: `css(code, bucket, url)` adds
// the code to the page at `url`, by default `this.page`'s.
function bundleTag(name, inst) {
  return function (code, bucket, url) {
    const to = url || (this?.page ?? inst.page)?.url;
    // `permalink: false`: no page reads it.
    if (to === false) return "";
    return askFilter(`bundleThis:${name}`, [code, bucket, to]);
  };
}

// The function as 11ty registered it: `this` is what it is called on, so a call on an object
// without a page (computed data's `this`) finds none, and a detached call throws.
const AS_CALLED = Object.freeze({});

// A JavaScript template's own functions, called as 11ty's `augmentFunction` does: on
// `this || {}`, with the instance's `page` and `eleventy` copied on when it lacks them, so a
// detached call still sees them.
function onInstance(inst) {
  return { inst };
}

// eleventy-plugin-webc's helpers (`addContextToJavaScriptFunction`): `page` and `eleventy` are the
// open page's whatever the helper is called on, a detached call too. `data()` is that page's data.
// A call by name in an expression comes with the scope as `this` (`isScope`), which `with` adds and
// 11ty doesn't have. `read`, if given, hears the key when a helper looks at one of the two.
function onOpenPage(data, isScope, read) {
  return {
    open(self) {
      const bare = self === null || (typeof self !== "object" && typeof self !== "function") || isScope(self);
      const ctx = Object.create(bare ? Object.prototype : self);
      const from = data();
      for (const key of ["eleventy", "page"]) {
        const value = from?.[key];
        if (!value) continue;
        const own = (value) => Object.defineProperty(ctx, key, { value, writable: true, enumerable: true, configurable: true });
        if (read === undefined) own(value);
        else Object.defineProperty(ctx, key, { get: () => (read(key), value), set: own, enumerable: true, configurable: true });
      }
      return ctx;
    },
  };
}

// The bundle plugin's `getBundle` and `getBundleFileUrl` are in `filterNames` too, and their
// filter wrapper would refuse; the config's own (placeholder-returning) shortcodes replace it.
function withBundleShortcodes(fns) {
  const shortcodes = customConfig?.getShortcodes?.() ?? {};
  for (const name of ["getBundle", "getBundleFileUrl"]) {
    if (typeof shortcodes[name] === "function" && name in fns) fns[name] = shortcodes[name];
  }
  // A bundle's paired shortcode (`css(code, bucket, url)`) adds the code to the page's bundle.
  for (const name of Object.keys(customConfig?.getBundleManagers?.() ?? {})) {
    fns[name] = (...args) => askFilter(`bundle:${name}`, args);
  }
  return fns;
}

function collectionItemFilter(name, who) {
  const { inst } = who;
  const modifier = COLLECTION_ITEM_FILTERS[name];
  return function (collection, page, langCode) {
    const ctx = this || {};
    if (inst && !("page" in ctx) && inst.page !== undefined) ctx.page = inst.page;
    if (modifier === null) return collectionItemIndex(collection, page || ctx.page);
    if (i18nAdded) return localeCollectionItem(ctx, who, name, collection, page, langCode);
    return collectionItem(collection, page || ctx.page, modifier);
  };
}

function collectionItem(collection, page, modifier) {
  const at = collectionItemIndex(collection, page);
  if (at !== undefined && collection?.length && at + modifier >= 0 && at + modifier < collection.length) {
    return collection[at + modifier];
  }
}

// 11ty's `getCollectionItem` filters with the I18n plugin (src/Filters/GetLocaleCollectionItem.js,
// MIT, see NOTICE): the neighbour is found from the default language's page, then localized and
// looked up in `collections.all` of the `this` it is called on, not in the collection given. A
// JavaScript template's `this` has none, so 11ty finds nothing there. `locale_page` is Brrrty's,
// which reads the content map.
function localeCollectionItem(self, who, name, collection, pageOverride, langCode) {
  const modifier = COLLECTION_ITEM_FILTERS[name];
  const lang = langCode || self.page.lang;
  if (!lang) return collectionItem(collection, pageOverride || self.page, modifier);
  const localePage = (page, to) => {
    const { url, inputPath, filePathStem } = page;
    return askFilter("locale_page", [{ url, inputPath, filePathStem }, to], callerPage(self, who), name);
  };
  const own = pageOverride || self.page;
  const root = localePage(own);
  // The render has ended: `askFilter` has noted it, and the build is about to stop.
  if (root === undefined) return;
  // Unresolved is the page itself, whose `outputPath` also tells paginated pages apart.
  const item = collectionItem(collection, "__locale_page_resolved" in root ? root : own, modifier);
  if (!item) return;
  const local = localePage(item.data.page, lang);
  if (!("__locale_page_resolved" in local)) return item;
  const all = self.collections?.all || self.ctx?.collections?.all || self.context?.environments?.collections?.all || [];
  return collectionItem(all, local, 0);
}

// 11ty's `getCollectionItem` filters (src/Filters/GetCollectionItem.js,
// GetCollectionItemIndex.js): the offset from the page's own item, `null`
// for the index itself.
const COLLECTION_ITEM_FILTERS = {
  getCollectionItemIndex: null,
  getCollectionItem: 0,
  getPreviousCollectionItem: -1,
  getNextCollectionItem: 1,
};

function collectionItemIndex(collection, page) {
  let j = 0;
  for (const item of collection) {
    if (item.inputPath === page.inputPath && (item.outputPath === page.outputPath || item.url === page.url)) return j;
    j++;
  }
}

const LAYOUT_PAGE =
  "reads `this.page` in a JavaScript layout, which 11ty sets from whichever page renders the layout first, and its pages render at the same time";

// `@11ty/webc` 0.11 keeps contexts whose globals are a render's data: one for each template file
// (`fasterVmContext.cjs`), with what its last expression ran with, and one for each `webc:setup`
// script, which runs once (`moduleScript.cjs`). `findKept` would take what they hold for the site's
// keeping the lists. Each such slot is given up when the render is over; a read of one after that
// is as late as a read through anything else that was kept (`RenderScope.late`).
//
// Each render notes the contexts it used itself (`RenderScope.webc`), so what is done after it
// doesn't grow with the templates before it, and a render that runs beside it keeps its own.
function webcCompiled(mod, file) {
  if (typeof file !== "string") return;
  const at = file.replaceAll("\\", "/");
  // Puts `make(native)` in the place of `owner[name]`.
  const patch = (owner, name, make) => {
    const native = owner?.[name];
    if (typeof native === "function") owner[name] = make(native);
  };
  const used = () => requestContext.getStore()?.scope?.webc;
  if (at.endsWith("/@11ty/webc/src/fasterVmContext.cjs")) {
    patch(mod.exports?.FasterVmContext?.prototype, "getContextInstance", (native) => function () {
      const instance = Reflect.apply(native, this, arguments);
      used()?.contexts.add(instance);
      return instance;
    });
  } else if (at.endsWith("/@11ty/webc/src/moduleScript.cjs")) {
    guardHelperGlobals();
    patch(mod.exports?.ModuleScript, "evaluateScriptAndReturnAllGlobals", (native) => function (code, filePath, data) {
      used()?.setups.add(data);
      return Reflect.apply(native, this, arguments);
    });
  }
}

// eleventy-plugin-webc's helpers write `page` and `eleventy` on the global object when they are
// called by name, and all of `@11ty/webc` finds them there: an expression in a component that isn't
// given them, a `webc:type="render"` function, a filter's `this.page`. 11ty renders its layouts side
// by side, so in one they are those of whichever page called a helper last; here a page's layouts
// are done before the next page's. So a render of a layout may read them only inside the helper's
// own call, right after the write (`helpersInside`). A page's own content renders page by page in
// 11ty too.
let helpersInside = 0;
let helperGlobalsGuarded = false;
function guardHelperGlobals() {
  if (helperGlobalsGuarded) return;
  helperGlobalsGuarded = true;
  for (const key of ["page", "eleventy"]) {
    const d = reflectOwnDescriptor(globalThis, key);
    if (d && (!d.configurable || !("value" in d))) continue;
    let value = d?.value;
    Object.defineProperty(globalThis, key, {
      get() {
        if (helpersInside === 0 && requestContext.getStore()?.customLayout === true) throw refuse(globalOfAnyPage(key));
        return value;
      },
      set(v) {
        value = v;
      },
      enumerable: d?.enumerable ?? false,
      configurable: true,
    });
  }
}

function globalOfAnyPage(key) {
  return `reads \`${key}\` in a component that isn't given it, or \`this.${key}\` in a filter after an \`await\`, which in 11ty is that of whichever page called a filter last, often another page; \`$data.${key}\` is this page's`;
}

// The config's functions as a layout's engine gets them: a call notes that it is running, until it
// returns (what it does after an `await` is outside).
function notingHelpers(fns) {
  return new Proxy(fns, {
    get(target, k, r) {
      const fn = Reflect.get(target, k, r);
      if (typeof fn !== "function" || !Object.hasOwn(target, k)) return fn;
      return new Proxy(fn, {
        apply(f, self, args) {
          helpersInside++;
          try {
            return Reflect.apply(f, self, args);
          } finally {
            helpersInside--;
          }
        },
      });
    },
  });
}

// `scope`'s render is over: the slots of WebC's contexts that hold one of its wrappers, in the data
// or among a component's props (`webc.attributes`), give it up.
function releaseWebcData(scope) {
  const release = (object) => {
    if (!isObject(object)) return;
    for (const k of Object.keys(object)) {
      const d = Reflect.getOwnPropertyDescriptor(object, k);
      if (!d || !isObject(d.value)) continue;
      const of = scope.made.get(d.value);
      if (of === undefined) continue;
      // The shared wrapper is made only if read: making it hands the list out again.
      const get = () => {
        scope.late(of);
        return watch(of);
      };
      Reflect.defineProperty(object, k, { get, enumerable: d.enumerable, configurable: true });
    }
  };
  for (const { data } of scope.webc.contexts) {
    release(data);
    release(data?.webc?.attributes);
  }
  for (const data of scope.webc.setups) release(data);
  scope.webc = null;
}

// One render, as the function `JavaScript.compile()` returns: `page` and
// `eleventy` added to the instance unless it has them (so `this.page` is
// the first page's: Brrrty sends page 0's page as `first`), the filters
// assigned, then `render` called and awaited.
// `follows`: Brrrty follows what it does to the order of a list; else that is a write. A custom
// engine's render has lists of its own either way (see `RenderScope`).
async function renderTemplate(t, data, first, follows = false, left = undefined) {
  const st = S();
  st.refusedInCall = null;
  st.inFunction = false;
  const late = lateWrite();
  if (late) return late;
  const scope = t.ownLists === true && !plainReads && !sharedLists ? new RenderScope(left) : null;
  if (left !== undefined && scope === null) return { refused: `${describeRender(t.inst)} has no lists of its own` };
  try {
    const customLayout = t.ownLists === true && t.layout;
    if (scope === null && !customLayout) return await renderWith(t, data, first, scope, follows);
    return await requestContext.run({ ...requestContext.getStore(), scope, customLayout }, renderWith, t, data, first, scope, follows);
  } finally {
    if (scope !== null) {
      releaseWebcData(scope);
      scope.close();
    }
  }
}

async function renderWith(t, data, first, scope, follows) {
  const inst = t.inst;
  const wdata = rootView(data, null, false, false, scope);
  const before = S().liveRoot;
  setLiveRoot({ key: dataKeyOf(data), view: wdata });
  startReach(dataKeyOf(data));
  let value;
  let isBuffer = false;
  try {
    if (t.layout) {
      if (!t.pageSet) {
        t.pageSet = true;
        if (!inst.page) trapKey(inst, "page", LAYOUT_PAGE);
      }
    } else if (!inst.page) {
      const page = first !== undefined && first !== null && typeof first === "object" ? pageObject(first) : wdata.page;
      if (page) inst.page = page;
    }
    if (!inst.eleventy) {
      const eleventy = wdata.eleventy;
      if (eleventy) inst.eleventy = eleventy;
    }
    if (inst[UNSEEN] !== true) Object.assign(inst, filterFunctions(onInstance(inst)));
    addExportsToBundles(inst, wdata.page?.url);
    value = inst.render.call(inst, wdata);
    if (Buffer.isBuffer(value)) value = value.toString();
    if (value && typeof value.then === "function") {
      value = await value;
      if (Buffer.isBuffer(value)) {
        // 11ty hands the page's first transform this Buffer as it is (when no layout wraps it): the
        // reply says so, and Brrrty passes it on with the page.
        value = utf8Text(value);
        isBuffer = true;
      }
    }
  } catch (e) {
    setLiveRoot(before);
    noteCaught(0, false, () => renderNamed(inst).name);
    const failed = renderRefusal(inst, scope);
    if (failed) return failed;
    throw e;
  }
  if (writesTracked) noteEscapes([value]);
  setLiveRoot(before);
  noteCaught(0, true, () => renderNamed(inst).name);
  const failed = renderRefusal(inst, scope);
  if (failed) return failed;
  let text;
  try {
    // Writing a long text as JSON takes most of a call that gives it again: that is kept with it.
    const again = typeof value === "string" && !isBuffer && t.slot !== undefined;
    if (again && t.gave?.value === value) {
      text = t.gave.text;
    } else {
      const encoded = encodeValue(unwrapProxy(value), register);
      text = JSON.stringify(isBuffer ? { $b: encoded } : encoded);
      if (again) t.gave = text.length >= LARGE_REPLY ? { value, text } : undefined;
    }
  } catch (e) {
    if (e && e.brrrtyRefusal) return { refused: `${describeRender(inst)} returns something that ${e.brrrtyRefusal}` };
    throw e;
  }
  if (scope === null) return { okText: text };
  const moves = scope.end();
  if (moves === null) for (const list of scope.changedLists()) markWrote(list);
  if (moves === null || (moves.length > 0 && !follows)) {
    // The lists it reordered are its own: what the worker keeps is as it was.
    return renderRefusal(inst, scope) ?? changesData(inst, wroteTo(scope.changedLists()));
  }
  const reply = { okText: text, names: [...scope.names].filter((k) => typeof k === "string").sort() };
  if (moves.length > 0) reply.moves = moves;
  return reply;
}

// 11ty's `addExportsToBundles` (src/Engines/JavaScript.js): the template's `bundle` export (the
// key is each bundle's `bundleExportKey`) is a string for every bundle, or an object by bundle
// name whose value is a string (the default bucket) or an object by bucket.
function addExportsToBundles(inst, url) {
  const managers = customConfig?.getBundleManagers?.() ?? {};
  for (const name of Object.keys(managers)) {
    const key = managers[name].getBundleExportKey?.();
    if (!key || !inst[key]) continue;
    const value = inst[key];
    const add = (code, bucket) => managers[name].addToPage(url, code, bucket);
    if (typeof value === "string") {
      add(value, undefined);
    } else if (typeof value === "object") {
      const own = value[name];
      if (typeof own === "string") {
        add(own, undefined);
      } else if (own && typeof own === "object") {
        for (const bucket of Object.keys(own)) add(own[bucket], bucket);
      }
    }
  }
}

// What messages call the render of `inst`, and its function where it has one (see `placed`).
function renderNamed(inst) {
  if (inst.aliasedRender === undefined && typeof inst.describedRender === "function") return inst.describedRender();
  // A custom extension's instance describes the aliased file's render, not its own wrapper.
  const render = inst.aliasedRender ?? inst.render;
  return typeof render === "function" ? fnNamed(render) : { name: "the template's render" };
}

function describeRender(inst) {
  return placed(renderNamed(inst));
}

// Why a render that just ran can't be used, if it can't.
function renderRefusal(inst, scope) {
  // The lists of its own that it reordered: a change in 11ty, not here.
  const own = wroteTo(scope?.changedLists() ?? []);
  const kept = takeWrote();
  const wrote = bothWrote(kept, own);
  if (kept !== null) refusedChange();
  if (S().refusedInCall !== null) return { refused: `${refuserNamed(renderNamed(inst))} ${S().refusedInCall}`, wrote };
  if (kept === null) return null;
  dropPersistent();
  return { ...changesData(inst, wrote), dropShared: true };
}

function changesData(inst, wrote) {
  return {
    refused: `${describeRender(inst)} changes the data it is given (a \`list.sort()\` or a property set on it), which 11ty's later pages then see changed; Brrrty can't follow that, so sort or change a copy instead (\`[...list].sort()\`)`,
    wrote,
  };
}

// --- Errors. ---

function thrown(e) {
  if (e instanceof Error || (e && typeof e === "object" && typeof e.stack === "string")) {
    return {
      name: toWellFormed(String(e.name || "Error")),
      message: toWellFormed(String(e.message ?? "")),
      stack: toWellFormed(String(e.stack || "")),
      inspect: toWellFormed(String(e.brrrtyPlace || util.inspect(e))),
    };
  }
  const text = typeof e === "string" ? JSON.stringify(e) : util.inspect(e);
  return { name: "", message: toWellFormed(`Uncaught ${text}`), stack: "", inspect: "" };
}

// An ES module's SyntaxError from import() carries no file or line (Node
// prints them only for an uncaught one), so ask `node --check`, which does.
function placeSyntaxError(e, file) {
  if (!(e instanceof SyntaxError) || String(e.stack).includes(file)) return e;
  try {
    const r = spawnSync(process.execPath, ["--check", file], { encoding: "utf8", timeout: 10000 });
    const header = String(r.stderr || "").split("\n")[0];
    if (/^(file:\/\/|\/)\S*:\d+$/.test(header)) {
      Object.defineProperty(e, "brrrtyPlace", { value: header, enumerable: false });
    }
  } catch {
    // Keep the error as it is.
  }
  return e;
}

// --- Calling functions from data. ---

// A read Brrrty can't answer: a property whose value it doesn't have, or
// `this` where 11ty passes an object Brrrty doesn't model. The call is
// refused even when the site's code catches the error.


// A refused call is never used, so no error made after the refusal needs its stack: nunjucks
// builds and pretty-prints one for every error thrown through a render, which was about a fifth
// of a corpus site's time. The limit comes back when the tick ends.
let savedStackLimit = null;
let refusalCount = 0;

function refuse(why) {
  if (S().refusedInCall === null) S().refusedInCall = why;
  refusalCount++;
  // A build that never ends never reaches the summary, so say how it goes on the way.
  if (process.env.BRRRTY_JS_TRACE && refusalCount % 500 === 0) {
    process.stderr.write(`note: ${refusalCount} reads refused so far (latest: ${why})\n`);
  }
  if (savedStackLimit === null) {
    savedStackLimit = Error.stackTraceLimit;
    Error.stackTraceLimit = 0;
    queueMicrotask(() => {
      Error.stackTraceLimit = savedStackLimit;
      savedStackLimit = null;
    });
  }
  const e = new Error(`Brrrty: this function ${why}`);
  e.brrrtyRefusal = why;
  return e;
}

// The ids of the collection items whose content the running call read:
// with the content Brrrty sent (`filled`), or with none (`unfilled`). The
// reply says which, so Brrrty can record them as reads of the page.


const CONTENT_KEY_NAMES = new Set(["templateContent", "content"]);

// A definition's content for an item, sent once the item's page rendered:
// the item reads it from then on, and says so.
// Without `v`, its page renders again: the item is as it was before it had content.
const unfilledContent = new WeakMap();
function fillContent(req) {
  const o = objects[req.id];
  if (o === undefined || o === null || typeof o !== "object") return;
  if (!("v" in req)) {
    for (const [k, was] of unfilledContent.get(o) ?? []) {
      if (was !== undefined) Object.defineProperty(o, k, was);
      else delete o[k];
    }
    return;
  }
  if (!unfilledContent.has(o)) {
    unfilledContent.set(o, [...CONTENT_KEY_NAMES].map((k) => [k, Object.getOwnPropertyDescriptor(o, k)]));
  }
  const v = fromWire(req.v);
  const id = req.id;
  for (const k of CONTENT_KEY_NAMES) {
    const get = () => {
      const s = S();
      const without = s.gone?.has(id) ? unfilledContent.get(o).find(([name]) => name === k)[1]?.get : undefined;
      if (without !== undefined) return without.call(o);
      s.itemReadIds.add(id);
      s.noteChanges?.();
      return v;
    };
    trapGetters.add(get);
    try {
      Object.defineProperty(o, k, {
        get,
        set(x) {
          Object.defineProperty(o, k, { value: x, writable: true, enumerable: true, configurable: true });
        },
        enumerable: true,
        configurable: true,
      });
    } catch {
      // Frozen: it keeps refusing the read.
    }
  }
}

const trapWhys = new WeakMap();
// With `emptyInCollections`, the key is one a computed function sets once the collections are
// made: a collection callback of the config, which 11ty runs before that, reads `""`.
//
// With `emptyAtStart`, a computed function that reads the collections may find it `""` too, for as
// long as `lateValue` says.
function trapKey(o, k, why, emptyInCollections = false, emptyAtStart = false, what = undefined) {
  const get = () => {
    if (emptyInCollections && itemWrites !== null) return "";
    if (emptyAtStart) {
      const now = lateValue(o, k);
      if (now !== null) return now.value;
    }
    if (CONTENT_KEY_NAMES.has(k)) {
      const id = idOf.get(o);
      if (id !== undefined) {
        S().itemTrapIds.add(id);
        S().contentTraps.push({ id, caughtBy: null });
      }
    }
    throw refuse(why);
  };
  trapGetters.add(get);
  trapWhys.set(get, why);
  if (what !== undefined) withhold(get, what, 0);
  Object.defineProperty(o, k, {
    get,
    set(v) {
      Object.defineProperty(o, k, { value: v, writable: true, enumerable: true, configurable: true });
    },
    enumerable: true,
    configurable: true,
  });
}

const STILL_EMPTY = { value: "" };

// What 11ty has under the key `k`, which a computed function of the page with data `o` sets, for the
// running computed function: `{ value }`, or null when that can't be told. 11ty starts the first of
// every page at once and only then goes on, so it is `""` for a first one that hasn't waited yet. One
// that has, and a page's later ones, find what the others did in the meantime. Brrrty's build runs
// them one after another and takes it that none was done; the order check, which starts them at once
// too (see `together`), hands over the value of one that was, and compares what the function gives.
function lateValue(o, k) {
  const c = S().computed;
  if (c === null || c.late === undefined) return null;
  const later = c.late === "later";
  if (!c.returned && !later) return STILL_EMPTY;
  if (c.late === "start") return null;
  // (In the build, a later one that hasn't waited has no steps of its own yet.)
  const steps = c.group === null ? c.steps : c.group.steps;
  // After a wait for something else than a promise nothing is certain.
  const unsure = steps === null ? c.returned : steps.now === null;
  const now = unsure ? null : c.group === null ? STILL_EMPTY : c.group.finds(o, k, later);
  if (now === null) c.foundDone = c.group !== null;
  else c.readLate = true;
  return now;
}

// The computed functions `together` started, of the pages with the items' data `pages` (each with
// the page's own data and the keys its functions set): which are done, and whether a page's first
// function looked at a page in the very step that one's was done in, before that: there another order
// of the pages has it after.
function startedAtOnce(pages) {
  // By page, the keys that are set.
  const done = new Map([...pages.keys()].map((o) => [o, new Set()]));
  const found = new Map();
  const steps = promiseSteps(() => {});
  return {
    steps,
    tied: false,
    finds(o, k, later) {
      const page = pages.get(o);
      if (page === undefined) return null;
      const set = done.get(o);
      if (set.has(k)) {
        // One whose function was refused was never set: 11ty has a value there.
        const held = ownDescriptor(page.own, k);
        return page.refused || held === undefined || !("value" in held) ? null : { value: unwrapProxy(held.value) };
      }
      // Of a key whose function the build didn't come to nothing tells when it is done.
      if (!page.keys.has(k) && set.size === page.keys.size) return null;
      if (!later) found.set(o, steps.now);
      return STILL_EMPTY;
    },
    // A function of the page with `o` is done, and 11ty sets its `key` in this step.
    ends(o, key) {
      done.get(o).add(key);
      if (found.has(o) && (steps.now === null || found.get(o) === steps.now)) this.tied = true;
    },
    // A function of the page with `o` gave nothing Brrrty can use.
    fails(o) {
      pages.get(o).refused = true;
    },
  };
}

// A key whose value refuses any use (a read, a listing) but not the read of the key. The target is
// a plain object with no `apply`/`construct` traps, so `typeof` and `Array.isArray` match the `{}`
// 11ty hands a custom engine's permalink render by construction.
//
// With `what`, it stands for a part of the data that can't cross (`list`: an array): one object for
// each part, as in 11ty.
const standIns = new Map();
function trapOnUse(o, k, why, what = undefined, list = false) {
  const key = `${list ? 2 : 1}${what}`;
  let placeholder = what === undefined ? undefined : standIns.get(key);
  if (placeholder === undefined) {
    placeholder = refusingObject(why, list);
    if (what !== undefined) {
      standIns.set(key, placeholder);
      withhold(placeholder, what, list ? 2 : 1);
      anyStandIn = true;
    }
  }
  Object.defineProperty(o, k, { value: placeholder, writable: true, enumerable: true, configurable: true });
}

function refusingObject(why, list) {
  const fail = () => {
    throw refuse(why);
  };
  const placeholder = new Proxy(list ? [] : {}, {
    get: fail,
    set: fail,
    has: fail,
    deleteProperty: fail,
    defineProperty: fail,
    getOwnPropertyDescriptor: fail,
    ownKeys: fail,
    getPrototypeOf: fail,
  });
  useTraps.add(placeholder);
  return placeholder;
}

// `this` for a call where 11ty passes something Brrrty doesn't model.
function opaqueThis(what) {
  const fail = (key) => {
    throw refuse(`reads \`this${typeof key === "string" ? `.${key}` : ""}\`, which is ${what} in 11ty`);
  };
  return new Proxy(Object.create(null), {
    get: (_t, k) => fail(k),
    set: (_t, k) => fail(k),
    has: (_t, k) => fail(k),
    deleteProperty: (_t, k) => fail(k),
    defineProperty: (_t, k) => fail(k),
    getOwnPropertyDescriptor: (_t, k) => fail(k),
    ownKeys: () => fail(),
    getPrototypeOf: () => fail(),
    setPrototypeOf: () => fail(),
    isExtensible: () => fail(),
    preventExtensions: () => fail(),
  });
}

// `config.javascriptFunctions` as `this` of `pagination.before`. 11ty's is one object for the
// whole build, functions included, so a later call sees what this one wrote anywhere in it:
// Brrrty's is new each time, and refuses the write. Every object read out of it is wrapped the
// same way, so there is no unguarded one to write to.
function sharedThis(functions) {
  const wrapped = new WeakMap();
  const wrap = (value, path) => {
    if (value === null || (typeof value !== "object" && typeof value !== "function")) return value;
    let proxy = wrapped.get(value);
    if (proxy === undefined) {
      proxy = guard(value, path);
      wrapped.set(value, proxy);
    }
    return proxy;
  };
  const guard = (target, path) => {
    const fail = (at) => {
      throw refuse(`writes \`${at}\`, which 11ty keeps for every later \`pagination.before\``);
    };
    const failKey = (_t, k) => fail(`${path}.${String(k)}`);
    // What the target itself holds; an inherited value (`call`, `Object.prototype`) isn't 11ty's.
    // A proxy must give a fixed property's own value.
    const own = (k, d) => {
      const fixed = !d.configurable && !d.writable;
      return "value" in d && !fixed ? { ...d, value: wrap(d.value, `${path}.${String(k)}`) } : d;
    };
    return new Proxy(target, {
      get(t, k, receiver) {
        const d = Reflect.getOwnPropertyDescriptor(t, k);
        return d !== undefined && "value" in d ? own(k, d).value : Reflect.get(t, k, receiver);
      },
      getOwnPropertyDescriptor(t, k) {
        const d = Reflect.getOwnPropertyDescriptor(t, k);
        return d === undefined ? d : own(k, d);
      },
      set: failKey,
      defineProperty: failKey,
      deleteProperty: failKey,
      setPrototypeOf: () => fail(path),
      preventExtensions: () => fail(path),
    });
  };
  return wrap(functions, "this");
}

// The guard lists calls name: one value each, so its Map and proxy handler are built once.
const guardSets = new WeakMap();
function guardFor(list) {
  let set = guardSets.get(list);
  if (set === undefined) {
    const what = new Map(list);
    const fail = (key) => {
      throw refuse(`reads \`this.${key}\`, which is ${what.get(key)} in 11ty`);
    };
    set = {
      handler: {
        get: (t, k, r) => (what.has(k) ? fail(k) : Reflect.get(t, k, r)),
        has: (t, k) => (what.has(k) ? fail(k) : Reflect.has(t, k)),
      },
    };
    guardSets.set(list, set);
  }
  return set;
}

// `this` where only some keys are something Brrrty doesn't model: reading one refuses.
function guardedThis(target, set) {
  return new Proxy(target, set.handler);
}

// The parts of 11ty's Nunjucks `this` that Brrrty doesn't have. A function may list, copy and test
// them, as in 11ty; one that looks inside is refused.
function standIn(target, name, what) {
  const fail = (key) => {
    throw refuse(`reads \`this.${name}${typeof key === "string" ? `.${key}` : ""}\`, which is part of ${what} in 11ty`);
  };
  const any = (_t, k) => fail(k);
  const whole = () => fail();
  return new Proxy(target, {
    get: any,
    set: any,
    has: any,
    deleteProperty: any,
    defineProperty: any,
    getOwnPropertyDescriptor: any,
    ownKeys: whole,
    getPrototypeOf: whole,
    setPrototypeOf: whole,
    isExtensible: whole,
    preventExtensions: whole,
  });
}
const NJK_PARTS = {
  env: standIn({}, "env", "the Nunjucks environment"),
  blocks: standIn({}, "blocks", "Nunjucks's template blocks"),
  exported: standIn([], "exported", "Nunjucks's exported names"),
};
// The prototype of a filter's `this`, which is Nunjucks's render `Context`: a `for...in` lists
// these methods after the object's own keys, and reading one is refused.
const NJK_CONTEXT_PROTO = Object.create(
  Object.prototype,
  Object.fromEntries(
    ["constructor", "init", "lookup", "setVariable", "getVariables", "addBlock", "getBlock", "getSuper", "addExport", "getExported"].map((k) => [
      k,
      {
        get() {
          throw refuse(`reads \`this.${k}\`, a part of Nunjucks's \`this\` Brrrty doesn't have`);
        },
        set(value) {
          Object.defineProperty(this, k, { value, writable: true, enumerable: true, configurable: true });
        },
        enumerable: true,
        configurable: true,
      },
    ]),
  ),
);
// The own keys of `this` in the installed 11ty (`EleventyVersion::nunjucks_this_keys`).
const [NJK_FILTER_KEYS, NJK_SHORTCODE_KEYS] = (process.env.BRRRTY_NJK_THIS ?? "|").split("|").map((keys) => keys.split(" "));
// 11ty's `this` in Nunjucks: a filter's is the `Context`, a shortcode's a plain object.
// `augmented` has the `page` and `eleventy` 11ty puts on either, where there are any.
function nunjucksContext(filter, ctx, augmented) {
  const out = filter ? Object.create(NJK_CONTEXT_PROTO) : {};
  for (const k of filter ? NJK_FILTER_KEYS : NJK_SHORTCODE_KEYS) {
    if (k === "ctx") out.ctx = ctx;
    else if (hasOwn.call(NJK_PARTS, k)) out[k] = NJK_PARTS[k];
    else if (hasOwn.call(augmented, k)) out[k] = augmented[k];
  }
  return out;
}

// `this` in a Nunjucks filter or shortcode: `ctx` is the template's variables, read-only
// (11ty's is a copy the function could write to, which Brrrty can't carry back), and a filter's
// `this` has `getVariables()`, which gives the same object.
const NEEDS_CTX = "\u0001needs-ctx";
// Whether a function may read a Nunjucks template's variables, by its source: the only functions
// Brrrty sends them to. It mentions `ctx` or `getVariables`, or uses `this` other than as
// `this.name`, so something else gets hold of it (`helper(this)`, `this["c" + "tx"]`). A `this` in
// a string or a comment counts too: that only sends variables nobody reads. Decided before the
// call, so a call never runs twice.
const MAY_READ_CTX = /\b(ctx|getVariables)\b|\bthis\b(?!\s*\??\.\s*[\p{ID_Start}_$#\\])/u;
const readsCtxCache = new WeakMap();
// The same for a Liquid filter's `this.context`.
const MAY_READ_CONTEXT = /\bcontext\b|\bthis\b(?!\s*\??\.\s*[\p{ID_Start}_$#\\])/u;
const readsContextCache = new WeakMap();
function readsCtx(fn, liquid) {
  if (fn && fn.brrrtyUserFn) fn = fn.brrrtyUserFn;
  const cache = liquid ? readsContextCache : readsCtxCache;
  let r = cache.get(fn);
  if (r === undefined) {
    let src = "";
    try {
      src = Function.prototype.toString.call(fn);
    } catch {}
    r = (liquid ? MAY_READ_CONTEXT : MAY_READ_CTX).test(src);
    cache.set(fn, r);
  }
  return r;
}
// Whether a Liquid shortcode reads `this.ctx` by its source. `ctx` alone isn't enough: a canvas
// context is often called that. Another way to it (a helper given `this`) is refused at the read.
function readsLiquidCtx(fn) {
  if (fn && fn.brrrtyUserFn) fn = fn.brrrtyUserFn;
  let src = "";
  try {
    src = Function.prototype.toString.call(fn);
  } catch {}
  return /\bthis\b/.test(src) && /\bctx\b/.test(src);
}
// `eleventyConfig.getFilter(name)` for a filter the config didn't add: 11ty's own and Brrrty's
// built-ins (the same table a JavaScript template's `this` has), or undefined as 11ty answers for none.
let hostFilters = null;
function getFilterOf(name) {
  if (hostFilters === null) hostFilters = filterFunctions(AS_CALLED);
  if (Object.hasOwn(hostFilters, name)) return hostFilters[name];
  // While the config loads, the table is empty (`templateSetup` fills it after). 11ty hands back
  // its own filter then, and a plugin keeps it for render time: a stable wrapper that looks the
  // filter up when called.
  if (!templateSetupDone && EARLY_BUILT_INS.has(name)) return builtInWrapper(name);
  return undefined;
}
// A function for 11ty's own filter `name` that a config or plugin can keep while the config
// loads: it looks the filter up when called.
function builtInWrapper(name) {
  let wrapper = earlyWrappers.get(name);
  if (wrapper === undefined) {
    wrapper = function (...args) {
      return builtInFilter(name).apply(this, args);
    };
    earlyWrappers.set(name, wrapper);
  }
  return wrapper;
}
// 11ty's own universal filters (`config.mjs` answers `slugify` with the real package when it can
// resolve it, else this table's twin).
// Those the installed 11ty has (`EleventyVersion::filter_names`), less the two bundle shortcodes,
// which aren't filters. Brrrty has no `serverlessUrl`: calling it is refused by name.
const EARLY_BUILT_INS = new Set(
  (process.env.BRRRTY_ELEVENTY_FILTERS ?? "").split(" ").filter((n) => n && n !== "getBundle" && n !== "getBundleFileUrl"),
);
// 11ty's own filter of that name, whatever a config added under it since: what an early
// `getFilter` wrapper runs.
function builtInFilter(name) {
  if (name === "url") return twinUrl(builtInPathPrefix);
  if (name === "slug") return twinSlug;
  if (name === "slugify") return twinSlugify;
  const modifier = COLLECTION_ITEM_FILTERS[name];
  if (modifier !== undefined) return collectionItemFilter(name, AS_CALLED);
  return function (...args) {
    if (name === "renderTransforms") return askRenderTransforms(this, args, AS_CALLED);
    return askFilter(name, args, callerPage(this, AS_CALLED));
  };
}
let builtInPathPrefix = "/";
const earlyWrappers = new Map();
let templateSetupDone = false;
// A Liquid filter's `this.context`, of which Brrrty has `environments`.
function liquidContext(environments) {
  const no = (k) => {
    throw refuse(`reads \`this.context.${String(k)}\`, a part of LiquidJS's variable scope Brrrty doesn't have (it has \`environments\`)`);
  };
  const readOnly = () => {
    throw refuse("writes to `this.context`, which Brrrty gives a filter read-only");
  };
  return new Proxy(
    {},
    {
      get: (t, k) => (k === "environments" ? environments() : typeof k === "symbol" ? undefined : no(k)),
      has: (t, k) => k === "environments" || no(k),
      getOwnPropertyDescriptor: (t, k) => no(k),
      ownKeys: () => no("*"),
      set: readOnly,
      deleteProperty: readOnly,
      defineProperty: readOnly,
      setPrototypeOf: readOnly,
    },
  );
}

function nunjucksThis(target, sent, set, njk) {
  const liquid = njk.kind === "liquid";
  const filter = njk.kind === "filter";
  // Where the variables are on `this`, and what a message calls them.
  const key = liquid ? "context" : "ctx";
  const named = liquid ? "this.context.environments" : "this.ctx";
  const base = guardedThis(
    liquid ? (sent === null ? target : { ...target, [key]: sent.vars }) : nunjucksContext(filter, sent?.vars, target),
    set,
  );
  // An old 11ty's shortcodes don't get the variables.
  if (!liquid && !hasOwn.call(base, "ctx")) return base;
  const withheld = new Map(njk.withheld);
  const readOnly = (what) => () => {
    throw refuse(`${what} \`${named}\`, which Brrrty gives a function read-only`);
  };
  const failKey = (k) => {
    throw refuse(`reads \`${named}.${k}\`, which Brrrty can't hand to a function (${withheld.get(k)})`);
  };
  if (njk.lazy || njk.unavailable) {
    // Nothing was sent: Brrrty doesn't have the variables here, or nothing in the function's
    // source says it could get here (see `readsCtx`; `eval` can). The call is never repeated:
    // refuse.
    const need = () => {
      throw refuse(
        njk.unavailable
          ? `reads \`${named}\` where Brrrty doesn't have it${liquid ? " (in a `{% render %}` partial, say)" : ""}`
          : liquid
          ? "reads `this.context` without naming it in its own source, so Brrrty didn't send it (a function that mentions `context` gets it)"
          : "reads `this.ctx` without naming it in its own source, so Brrrty didn't send it (a function that mentions `ctx` or `getVariables` gets it)",
      );
    };
    const absent = new Proxy({}, { get: need, has: need, ownKeys: need, getOwnPropertyDescriptor: need });
    return new Proxy(base, {
      get: (t, k, r) => (k === key ? (liquid ? liquidContext(need) : absent) : filter && k === "getVariables" ? need : Reflect.get(t, k, r)),
      has: (t, k) => k === key || (filter && k === "getVariables") || Reflect.has(t, k),
    });
  }
  // Where a variable is (see `templateVars`).
  const { own } = sent;
  const at = own === null ? (t) => t : (t, k) => (hasOwn.call(own, k) ? own : t);
  const noteKey = (k) => S().varKeys.add(k);
  const ctx = new Proxy(sent.vars, {
    get: (t, k, r) => (noteKey(k), withheld.has(k) ? failKey(k) : k === "page" ? watch(Reflect.get(at(t, k), k, r)) : handOwned(Reflect.get(at(t, k), k, r))),
    getOwnPropertyDescriptor: (t, k) => {
      noteKey(k);
      if (withheld.has(k)) failKey(k);
      const d = openDescriptor(at(t, k), k);
      if (d && "value" in d && d.configurable) d.value = k === "page" ? watch(d.value) : handOwned(d.value);
      return d;
    },
    has: (t, k) => (withheld.has(k) ? failKey(k) : Reflect.has(t, k)),
    ownKeys: (t) => {
      if (withheld.size) failKey([...withheld.keys()][0]);
      if (njk.unplaced !== undefined) {
        throw refuse(`lists \`${named}\`, where Brrrty doesn't know the place of \`${njk.unplaced}\`: it was set over data that can't cross from JavaScript`);
      }
      noteKey("\0every");
      return Reflect.ownKeys(t);
    },
    set: readOnly("writes to"),
    deleteProperty: readOnly("deletes from"),
    defineProperty: readOnly("defines a property on"),
    setPrototypeOf: readOnly("changes the prototype of"),
  });
  const getVariables = function getVariables() {
    return ctx;
  };
  const given = liquid ? liquidContext(() => ctx) : ctx;
  return new Proxy(base, {
    get: (t, k, r) => (k === key ? given : filter && k === "getVariables" ? getVariables : Reflect.get(t, k, r)),
    has: (t, k) => k === key || (filter && k === "getVariables") || Reflect.has(t, k),
    // Not `sent.vars`, which other calls have too.
    getOwnPropertyDescriptor: (t, k) => {
      const d = reflectOwnDescriptor(t, k);
      if (d && k === key) d.value = given;
      return d;
    },
  });
}

// Where a function is defined, as `file:line:column` relative to the
// project, found with the inspector (only when a message needs it).
function fnPlace(fn) {
  if (process.env.BRRRTY_JS_TRACE) process.stderr.write("note: the inspector was asked where a function is\n");
  let session;
  try {
    session = new InspectorSession();
    session.connect();
    const scripts = new Map();
    session.on("Debugger.scriptParsed", (m) => scripts.set(m.params.scriptId, m.params.url));
    session.post("Debugger.enable");
    globalThis.__brrrtyFunction = fn;
    let objectId;
    session.post("Runtime.evaluate", { expression: "globalThis.__brrrtyFunction" }, (e, r) => {
      objectId = r && r.result && r.result.objectId;
    });
    let loc;
    if (objectId) {
      session.post("Runtime.getProperties", { objectId, ownProperties: true }, (e, r) => {
        const p = r && r.internalProperties && r.internalProperties.find((x) => x.name === "[[FunctionLocation]]");
        loc = p && p.value && p.value.value;
      });
    }
    session.post("Debugger.disable");
    if (!loc) return null;
    let file = scripts.get(loc.scriptId) || "";
    if (file.startsWith("file:")) file = fileURLToPath(file);
    if (!file) return null;
    const rel = path.relative(root, file);
    const shown = rel && !rel.startsWith("..") && !path.isAbsolute(rel) ? rel : file;
    return `${shown.split(path.sep).join("/")}:${loc.lineNumber + 1}:${writtenColumn(file, loc.lineNumber, loc.columnNumber) + 1}`;
  } catch {
    return null;
  } finally {
    delete globalThis.__brrrtyFunction;
    try {
      session && session.disconnect();
    } catch {
      // Nothing to disconnect.
    }
  }
}

// What messages call some functions, whole: "this template, or a tag, filter or shortcode it uses,".
// Or a function that gives it, where that takes a while.
const described = new WeakMap();

// What messages call `fn`: "the function `money`". `fn` is left out where no place follows.
function fnNamed(fn) {
  // A wrapper the config made names the function the user wrote.
  if (fn && fn.brrrtyUserFn) fn = fn.brrrtyUserFn;
  const whole = described.get(fn);
  if (whole !== undefined) return { name: typeof whole === "function" ? whole() : whole };
  return { name: `the function${fn && fn.name ? ` \`${toWellFormed(String(fn.name))}\`` : ""}`, fn };
}

// " (src/_data/fmt.js:3:10)", or nothing where that isn't known.
const placeTexts = new WeakMap();
function placeText(fn) {
  if (typeof fn !== "function") return "";
  let text = placeTexts.get(fn);
  if (text === undefined) {
    const place = fnPlace(fn);
    placeTexts.set(fn, (text = place ? ` (${place})` : ""));
  }
  return text;
}

function placed({ name, fn }) {
  return name + placeText(fn);
}

// "the function `money` (src/_data/fmt.js:3:10)".
function describeFn(fn) {
  const of = fn?.brrrtyCollection;
  return placed(of === undefined ? fnNamed(fn) : { name: `the callback of collection \`${of}\``, fn: fn.brrrtyUserFn });
}

// Where the place goes in a refusal that leaves it out (`PLACE_MARK` in client.rs).
const PLACE_MARK = "\u0001place\u0001";
// The functions such refusals are about: Brrrty asks for a place by its number here.
const refusers = [];
const refuserIds = new WeakMap();

// How a refusal for listing the names in `collections` starts (`LISTS_NAMES` in client.rs).
const LISTS_NAMES = "lists the names in `collections`";

// `placed`, for the function of the call that was just refused. Where the call read content that
// isn't there yet, the page is most likely a draft: it renders again, and no one sees the message.
// Nor does anyone where the call listed the names and every order of them then gives one output.
// Finding a place takes tens of milliseconds where much code is loaded, so Brrrty then asks for it
// if it shows the message after all.
function refuserNamed({ name, fn }) {
  const maybeUnseen = S().itemTrapIds.size !== 0 || S().refusedInCall?.startsWith(LISTS_NAMES);
  if (!maybeUnseen || typeof fn !== "function") return placed({ name, fn });
  let id = refuserIds.get(fn);
  if (id === undefined) refuserIds.set(fn, (id = refusers.push(fn) - 1));
  S().refuser = id;
  return name + PLACE_MARK;
}

// What a Liquid filter's promise gives in LiquidJS 9.42.0 to 10.9.0: its `toPromise` takes the
// reason of a rejection on a generator's last step as the value. (An async function returns it, so
// a reason that is itself a promise is awaited, and fails if it rejects.)
// Whether `String(value)` is `[object Promise]` and all there is to it: a promise of Node's own
// class with nothing added that says how it reads.
function printsAsPromise(value) {
  return (
    utilTypes.isPromise(value) &&
    Object.getPrototypeOf(value) === NativePromise.prototype &&
    Object.keys(value).length === 0 &&
    [value, NativePromise.prototype].every((o) => !Object.hasOwn(o, "toString") && !Object.hasOwn(o, "valueOf") && !Object.hasOwn(o, Symbol.toPrimitive)) &&
    Object.prototype.toString.call(value) === "[object Promise]"
  );
}

async function orReason(promise) {
  try {
    return await promise;
  } catch (e) {
    return e;
  }
}

// Run one call, once, as 11ty does. The reply's `refused` when it can't
// be used exactly. With `stays`, plain text comes back as `value` alone, not encoded.
// A promise of that only where the call gives something to wait for: a site may make tens of
// thousands of calls that don't, and each wait costs more than such a call.
// `use`: what is made of the result, in the same step the call ends in.
function runOnce(fn, thisArg, args, settle, page = null, own = null, link = null, safeString, stays = false, follows = false, use = (r) => r) {
  if (safeString !== "keep" && safeString !== "text" && safeString !== "refuse") {
    throw new Error(`a call must say what to do with a returned SafeString, not ${JSON.stringify(safeString)}`);
  }
  S().refusedInCall = null;
  S().inFunction = true;
  const trapsBefore = S().contentTraps.length;
  const noteTraps = (returned) => {
    if (ownRunners.has(fn)) S().runner = true;
    else noteCaught(trapsBefore, returned, () => functionName(fn));
  };
  // What the call before it in the expression made and no one else holds, as this call's input.
  const kept = link !== null && link.owned !== null && page === null && args.length > 0 ? takeKept(link.owned) : undefined;
  // One that was lent has gone to Brrrty another way by now, where a change wouldn't show: the call
  // then gets Brrrty's copy.
  const ownedObj = kept === undefined || (kept.lent !== null && lentLists.get(kept.value) !== kept.lent) ? null : kept.value;
  const late = lateWrite();
  if (late) return late;
  // A menu made before from the same collection (see `navigationReply`).
  const linked = link !== null && (link.keep !== null || link.owned !== null);
  const menu = page === null && !linked ? navigationReply(fn, args) : null;
  const made = menu?.replies.get(menu.key);
  if (made !== undefined) return navigationAgain(made);
  let moved = null;
  // The lists of `moved`: where the call is refused for something else, 11ty still keeps their order.
  let movedLists = [];
  const alsoMoved = (failed) => (movedLists.length === 0 ? {} : { wrote: bothWrote(failed.wrote ?? null, wroteTo(movedLists)) });
  const lists = link === null ? null : lentCall(link.render, ownedObj !== null && kept.lent !== null ? { value: ownedObj, token: link.owned } : null, link.open, linked, link.free);
  const took = ownedObj !== null && kept.lent !== null ? { took: true } : {};
  const copyIsOld = ownedObj === null && kept !== undefined && !sameOrder(kept.order, kept.lent.renders.get(link.render)?.order ?? kept.order);
  const chained = () => (lists === null ? {} : { ...took, ...lists.report(), ...(copyIsOld ? { outdated: true } : {}) });
  const before = S().liveRoot;
  // The result is a promise a template may only print.
  let printed = false;
  const threw = (e) => {
    setLiveRoot(before);
    S().liveOwn = null;
    lists?.ended();
    noteTraps(false);
    const failed = callRefusal(fn);
    if (failed) return { ...failed, ...alsoMoved(failed), ...chained() };
    throw e;
  };
  if (page !== null) setLiveRoot({ key: dataKeyOf(page.data), view: page.view });
  startReach(page !== null ? dataKeyOf(page.data) : (own?.key ?? null));
  handThis(thisArg);
  if (ownedObj !== null) handMade(ownedObj);
  let given;
  try {
    // A frozen value needs no watching, and a stack trace names the call
    // by what `this` is (`Object.name`, not `Proxy.name`).
    const self = isObject(thisArg) && frozenByUs.has(thisArg) ? thisArg : watch(thisArg);
    const handed = page !== null ? [page.view] : args.map((a, i) => (i === 0 && ownedObj !== null ? ownedView(ownedObj) : handArgument(fn, a, i)));
    if (own !== null) {
      own.args = new Map();
      for (let i = 0; i < args.length; i++) {
        if (handed[i] !== args[i] && isPlainObject11ty(args[i])) own.args.set(args[i], handed[i]);
      }
      S().liveOwn = own.args.size ? own : null;
    }
    let value;
    // A list it reorders while it runs, and no later: other calls run while it waits.
    const reordered = follows ? (S().reordered = new Map()) : null;
    // Another call this one makes while it runs has its own.
    const outer = S().drops;
    const drops = page === null && followsDrops ? (S().drops = itemDrops()) : null;
    try {
      value = navigationFns.has(fn) ? callNavigation(fn, self, handed) : fn.apply(self, handed);
      S().follower?.returns(value);
      // Only ever set: a filter the function calls after a wait comes through here too.
      if (S().computed && stillWaits(value)) S().computed.waits = true;
    } finally {
      S().drops = outer;
      drops?.end();
      S().reordered = null;
      if (reordered !== null) {
        const waits = isObject(value) && typeof value.then === "function";
        moved = reorderOf(reordered, args, waits ? null : unwrapProxy(value));
        if (moved !== null && waits) {
          moved = null;
          for (const l of reordered.keys()) markWrote(l);
        }
        if (moved !== null) movedLists = [...reordered.keys()];
      }
    }
    // Waited for, so that one that rejects fails here, as it ends 11ty's build.
    printed = settle === "printed" && printsAsPromise(value);
    if (printed) return waitFor(value);
    if (settle === "await" || settle === "awaitOrReason") {
      if (isObject(value)) return waitFor(value);
    } else if (value && typeof value.then === "function" && typeof value.catch === "function") {
      // Not awaited, as Nunjucks doesn't: don't let a rejection end Node.
      value.catch(() => {});
    }
    given = value;
  } catch (e) {
    return threw(e);
  }
  return gave(given);

  async function waitFor(value) {
    lists?.waits();
    try {
      value = await (settle === "awaitOrReason" ? orReason(value) : value);
    } catch (e) {
      return use(threw(e));
    }
    return use(gave(value));
  }

  function gave(value) {
    // While what the call was given is still its own.
    if (writesTracked) noteEscapes([value]);
    setLiveRoot(before);
    S().liveOwn = null;
    lists?.ended();
    const followedOwn = page !== null && S().mine !== null ? followOwn(page.data, S().mine) : null;
    noteTraps(true);
    const failed = callRefusal(fn);
    if (failed) return { ...failed, ...alsoMoved(failed), ...chained() };
    // The list itself, in its new order: Brrrty makes it.
    if (moved?.same) return { okText: "null", moved, ...chained() };
    const result = unwrapProxy(value);
    // One the call took from the call before it in the expression is only passed on.
    if (Array.isArray(result) && result !== ownedObj && !Object.isFrozen(result)) noteListGiven(result);
    if (result !== ownedObj) noteListOfCall(fn, args, result);
    // Text that isn't well formed goes on to the encoder, which refuses it.
    if (stays && typeof result === "string" && wellFormed(result)) return { value: result };
    // A list or object the call made and nothing has held: no encoding has covered it (Brrrty
    // holds none of it, nor does data the worker sent), and it isn't an argument. Decided before
    // the reply's own encoding covers it.
    // A list a filter gave before, in no other way, is still the site's own (see `lentLists`).
    const lend =
      linked &&
      Array.isArray(result) &&
      !Object.isFrozen(result) &&
      !idOf.has(result) &&
      !args.includes(result) &&
      !frozenByUs.has(result) &&
      (lentLists.has(result) || !sentObjects.has(result));
    const keepIt =
      link !== null &&
      link.keep !== null &&
      result !== null &&
      typeof result === "object" &&
      (Array.isArray(result) || isPlainObject11ty(result)) &&
      (lend || result === ownedObj || (!sentObjects.has(result) && !idOf.has(result) && !args.includes(result) && !frozenByUs.has(result)));
    let text;
    if (lend) lists.gives(result);
    lending = lend;
    try {
      // `keep`: a Nunjucks filter's `new SafeString(text)` crosses as its text, marked safe.
      // `text`: Liquid writes `String(value)`, so it is just its text. `refuse`: the caller can't
      // carry the safe marking, so it is refused like any other object.
      const safe = safeString === "refuse" ? undefined : safeStringText(result);
      // A `URL` a Nunjucks or Liquid filter returns crosses as its `href` in a `$url` form, which
      // Brrrty prints as `String(url)` does and refuses any other use of: the object's other parts
      // don't cross.
      const href = safe === undefined && safeString !== "refuse" ? urlText(result) : undefined;
      const sent = safe === undefined ? undefined : encodeValue(safe, register);
      const encoded = () => JSON.stringify(encodeValue(result, register, false, safeString === "keep", null, null, safeString === "refuse" ? "all" : "none", fn?.brrrtySending !== undefined));
      text = printed
        ? '{"$promise":1}'
        : typeof sent === "string"
          ? safeString === "keep"
            ? JSON.stringify({ $s: sent })
            : JSON.stringify(sent)
          : href !== undefined
            ? JSON.stringify({ $url: href })
            : page !== null
              ? computedText(fn, result)
              : fn?.brrrtySending !== undefined
                ? fn.brrrtySending(encoded)
                : encoded();
    } catch (e) {
      if (e && e.brrrtyRefusal) return { refused: `${describeFn(fn)} returns something that ${e.brrrtyRefusal}`, ...chained() };
      throw e;
    } finally {
      lending = false;
    }
    // Numbered by the first call that gave it, so that a replay's number is the same.
    if (lend) lists.gave(result, link.keep !== null ? link.keep * 2 : link.owned * 2 + 1, link.keep);
    if (keepIt) {
      const of = lend ? lentLists.get(result) : null;
      keepResult(link.keep, { value: result, lent: of, order: of?.now ?? null });
    }
    // Encoding the result read what the function had kept.
    if (S().refusedInCall !== null) return { ...callRefusal(fn), ...chained() };
    if (menu !== null) menu.replies.set(menu.key, navigationMade(text));
    const ownWrites = followedOwn === null ? undefined : JSON.stringify(encodeValue(followedOwn, register));
    // (A replay runs what the build ran and didn't refuse.)
    if (page !== null && S().sets !== null && !REPLAY_ROLE) noteGivenToPage(fn, S().sets, result, followedOwn ?? []);
    return { okText: text, value: result, moved, ownWrites, ...chained() };
  }
}

// The lists and objects of pages' own front matter that computed functions may write into. They are no
// values of the site's, with an id or not: a function has only Brrrty's wrappers of them.
const pagesOwn = new WeakSet();

// Notes those under the keys `mine` of a page's data, before its first function runs: what comes in
// after that may be the site's.
function notePagesOwn(data, mine) {
  const todo = mine.map((k) => ownDescriptor(data, k)?.value);
  while (todo.length > 0) {
    const v = todo.pop();
    if (!isObject(v) || utilTypes.isProxy(v) || pagesOwn.has(v) || sitesOwn.has(v)) continue;
    pagesOwn.add(v);
    for (const k of Reflect.ownKeys(v)) todo.push(ownDescriptor(v, k)?.value);
  }
}

// What a computed function wrote into objects of its own page's data, where Brrrty can follow it:
// `[key, value, listed]` for each key written under. 11ty keeps the write in the page's data, so
// Brrrty puts the key's new value there. Each object written to must be a plain object under one of
// the `mine` keys, whose values no other page has, and be in the data once, with everything around
// it: one that is in two places is one object in 11ty and would be two in Brrrty. `listed`: it is reached through a list,
// which 11ty's merge doesn't copy, so the front matter shows the write too. Null for anything else,
// with the writes left for `takeWrote` to refuse.
function followOwn(data, mine) {
  const st = W();
  if (!st.wrote || st.writes.size === 0 || (S() !== baseState && (baseState.wrote || baseState.writes.size > 0))) return null;
  for (const [d, t] of st.touchedDates) if (!Object.is(OriginalDate.prototype.getTime.call(d), t)) return null;
  for (const map of st.touchedMaps) if (handedMaps.has(map) && !mapIsSame(map)) return null;
  const targets = st.writes;
  for (const t of targets) if (!isObject(t) || utilTypes.isProxy(t) || !isPlainObject11ty(t)) return null;
  // Each target's places: `[key, listed]`.
  const found = new Map();
  // Whether each value seen holds a target, and the values come to a second time: a target inside
  // one of those is in the data twice, though it is met once.
  const holds = new Map();
  const again = new Set();
  let unseen = false;
  const visit = (v, key, listed) => {
    // A list or object a function made around the page's data holds Brrrty's wrappers of it.
    v = unwrapProxy(v);
    if (!isObject(v)) return false;
    let is = targets.has(v);
    if (is) {
      if (!found.has(v)) found.set(v, []);
      found.get(v).push([key, listed]);
    }
    if (holds.has(v)) {
      again.add(v);
      return holds.get(v);
    }
    holds.set(v, is);
    const inside = (x, inList) => {
      if (visit(x, key, listed || inList)) is = true;
    };
    for (const k of Reflect.ownKeys(v)) {
      const d = ownDescriptor(v, k);
      if (d === undefined) continue;
      // What a getter gives isn't known without running it.
      if ("value" in d) inside(d.value, Array.isArray(v));
      else unseen = true;
    }
    if (utilTypes.isMap(v)) {
      Map.prototype.forEach.call(v, (x, k) => {
        inside(k, true);
        inside(x, true);
      });
    } else if (utilTypes.isSet(v)) Set.prototype.forEach.call(v, (x) => inside(x, true));
    holds.set(v, is);
    return is;
  };
  for (const k of Object.keys(data)) if (k !== "collections") visit(data[k], k, false);
  if (unseen) return null;
  for (const v of again) if (holds.get(v)) return null;
  const keys = new Map();
  for (const t of targets) {
    const at = found.get(t);
    if (at === undefined || at.length !== 1) return null;
    const [key, listed] = at[0];
    if (!mine.has(key) || (keys.has(key) && keys.get(key) !== listed)) return null;
    keys.set(key, listed);
  }
  // Only what crosses as it is, and all of it is sent again: nothing by the id of its old value.
  const all = [];
  const plain = (v, inside) => {
    if (v === null || v === undefined || typeof v === "string" || typeof v === "number" || typeof v === "boolean") return true;
    if (typeof v !== "object" || utilTypes.isProxy(v)) return false;
    if (isDateValue(v)) return true;
    if (inside.has(v) || (!Array.isArray(v) && !isPlainObject11ty(v))) return false;
    inside.add(v);
    all.push(v);
    const ok = Reflect.ownKeys(v).every((k) => {
      if (Array.isArray(v) && k === "length") return true;
      const d = ownDescriptor(v, k);
      return typeof k === "string" && d.enumerable && "value" in d && plain(d.value, inside);
    });
    inside.delete(v);
    return ok;
  };
  if (![...keys.keys()].every((k) => plain(data[k], new Set()))) return null;
  for (const v of all) idOf.delete(v);
  st.wrote = false;
  st.writes = new Set();
  return [...keys].map(([k, listed]) => [k, data[k], listed]);
}

// The last large value each computed function gave (see `givenValues`).
const lastComputed = new WeakMap();
const sendApart = (id, text) => out(`\x1eBRRRTY p ${id} 0 ${Buffer.byteLength(text, "utf8")}\n${text}`, HOLDS);

// The text of `value`, which the computed function `fn` gave. One that describes the whole site is
// often the same on the next page: then it isn't encoded again.
function computedText(fn, value) {
  let last = lastComputed.get(fn);
  const wire = encodeValue(value, register, false, false, last?.wire ?? null, sendApart, "all");
  if (last === undefined || wire !== last.wire) {
    const text = JSON.stringify(wire);
    if (text.length < LARGE_REPLY || !standsAlone(text)) return text;
    last = { wire, text, id: null };
    lastComputed.set(fn, last);
  }
  // The page's data holds it from here on, and other values may hold that.
  if (isObject(value)) givenValues.set(value, last);
  return last.text;
}

// The `href` of a `URL` (the class itself, not a subclass), or undefined for any other value.
function urlText(v) {
  try {
    if (v !== null && typeof v === "object" && Object.getPrototypeOf(v) === URL.prototype) {
      const href = Object.getOwnPropertyDescriptor(URL.prototype, "href").get.call(v);
      return wellFormed(href) ? href : undefined;
    }
  } catch {
    // Not one.
  }
  return undefined;
}

// The text of a Nunjucks `SafeString` (a `String` subclass object with a `val` string, made by
// `nunjucks`'s runtime), or undefined for any other value.
function safeStringText(v) {
  try {
    if (v !== null && typeof v === "object" && v instanceof String && Object.getPrototypeOf(v) !== String.prototype) {
      // Its class has no `constructor` of its own in every Nunjucks, so it is known by its shape:
      // an own `val` text that both `toString` and `valueOf` give back.
      const val = Object.getOwnPropertyDescriptor(v, "val");
      if (val && typeof val.value === "string" && v.toString() === val.value && v.valueOf() === val.value) return val.value;
    }
  } catch {
    // Not one.
  }
  return undefined;
}

// The config's filters and shortcodes, by what they are registered as.
const registeredAs = new WeakMap();

// Brrrty's own runners. What they return says nothing about the site's functions they call, which
// are looked at where they are called (`noteInner`).
const ownRunners = new WeakSet();

const functionName = (fn) => registeredAs.get(fn) ?? fnNamed(fn).name;

// A function of the site's (what messages call it: `name`) ended. It caught the error of each content
// read since the `from`th that threw, if it returned; else of all but the last, which it may have
// passed on.
function noteCaught(from, returned, name) {
  const { contentTraps } = S();
  const end = contentTraps.length - (returned ? 0 : 1);
  for (let i = from; i < end; i++) contentTraps[i].caughtBy ??= name();
}

// Calls the site's function `fn` from inside a runner, by `run`, and notes what it caught.
function noteInner(fn, run) {
  const from = S().contentTraps.length;
  const ended = (returned) => noteCaught(from, returned, () => functionName(fn));
  const gave = (value) => {
    ended(true);
    return value;
  };
  const threw = (e) => {
    ended(false);
    throw e;
  };
  let value;
  try {
    value = run();
  } catch (e) {
    return threw(e);
  }
  return value && typeof value.then === "function" ? value.then(gave, threw) : gave(value);
}

// Why a call that just ran can't be used, if it can't.
function callRefusal(fn) {
  const wrote = takeWrote();
  if (wrote !== null) refusedChange();
  if (S().refusedInCall !== null) return { refused: `${refuserNamed(fnNamed(fn))} ${S().refusedInCall}`, wrote: wrote ?? undefined };
  if (wrote !== null) {
    // Kept values may be what it changed: Brrrty sends them again.
    dropPersistent();
    return {
      wrote,
      refused: `${describeFn(fn)} changes the data it is given, which 11ty keeps for later pages and templates; Brrrty can't follow that, so return a new value instead (to sort or reorder, do it on a copy: \`[...arr].sort(...)\`)`,
      dropShared: true,
    };
  }
  return null;
}

const pages = new Map();

// Whether setting the dotted `key` would go through a list (or a
// function): lodash would set a property on it, and lists are shared
// between pages.
function throughList(data, key) {
  const path = key.split(".");
  let o = data;
  for (let i = 0; i < path.length - 1; i++) {
    if (o === null || typeof o !== "object") return false;
    o = o[path[i]];
    if (Array.isArray(o) || typeof o === "function" || o instanceof Date) return true;
  }
  return false;
}

function getHandle(h) {
  const fn = handles[h];
  if (typeof fn !== "function") throw new Error(`no function ${h}`);
  return fn;
}

function getPage(id) {
  const p = pages.get(id);
  if (!p) throw new Error(`no page ${id}`);
  return p;
}

// The `this` of a computed or permalink function: 11ty binds it to its
// JavaScript filters and shortcodes (and `tmpl`, its Template).
const FILTERS_THIS = "11ty's filters and shortcodes";

// What 11ty hands a computed or permalink function as `this`
// (`_renderFunction`): `Object.assign({}, javascriptFunctions)`, the
// filters and shortcodes by name, which run Brrrty's own.
// A computed function's also has `tmpl` (`ComputedData.add`), 11ty's
// Template object, which Brrrty has no copy of; a plain permalink
// function's (`renderPermalink`) doesn't.
function filtersThis(computed) {
  const out = filterFunctions(AS_CALLED);
  if (computed) trapKey(out, "tmpl", "reads `this.tmpl`, 11ty's internal Template object");
  return out;
}


// --- `---js` front matter. ---

const AsyncFunction = Object.getPrototypeOf(async function () {}).constructor;

// The names @11ty/webc exposes from a `webc:setup` script, as node-retrieve-globals picks them: every
// function declaration at any depth, and every declarator whose id is a plain name, an array
// pattern's plain names, or an object pattern's `key: name` and shorthand properties. (Nothing
// else: not a nested pattern, a default, a rest or a class.) The script keeps a name only if it is
// defined where the script ends.
function setupNames(tree) {
  const names = new Set();
  const visit = (node) => {
    if (node === null || typeof node !== "object") return;
    if (Array.isArray(node)) {
      for (const n of node) visit(n);
      return;
    }
    if (node.type === "FunctionDeclaration") {
      names.add(node.id.name);
    }
    if (node.type === "VariableDeclarator") {
      const id = node.id;
      if (id.type === "ArrayPattern") {
        for (const e of id.elements) if (e && e.type === "Identifier") names.add(e.name);
      } else if (id.type === "ObjectPattern") {
        for (const p of id.properties) if (p.type === "Property" && typeof p.value.name === "string") names.add(p.value.name);
      } else if (id.name) {
        names.add(id.name);
      }
    }
    for (const k of Object.keys(node)) if (k !== "type") visit(node[k]);
  };
  visit(tree);
  return [...names];
}

// The names that bind in the wrapper's function scope and so hide the page's keys from the code
// that reads them: `var` declarators at any block depth and function declarations, plus the
// top level's own `let`/`const`/`class`. A walk that stops at function and class bodies, and leaves
// out a `let`/`const`/`class` inside a block, which is scoped to that block and hides nothing outside.
function setupOwn(tree) {
  const own = new Set();
  const visit = (node) => {
    if (node === null || typeof node !== "object") return;
    if (Array.isArray(node)) {
      for (const n of node) visit(n);
      return;
    }
    if (node.type === "FunctionDeclaration") {
      if (node.id) own.add(node.id.name);
      return;
    }
    if (node.type === "ClassDeclaration" || node.type === "FunctionExpression" || node.type === "ArrowFunctionExpression" || node.type === "ClassExpression") return;
    if (node.type === "VariableDeclaration" && node.kind === "var") {
      const all = [];
      for (const d of node.declarations) declaredNames(d.id, all);
      for (const n of all) own.add(n);
    }
    for (const k of Object.keys(node)) if (k !== "type") visit(node[k]);
  };
  // `tree` is the script inside the async wrapper: start at the wrapper's body. Its own statements
  // may also declare with `let`/`const`/`class`.
  const body = tree.body[0].expression.callee.body.body;
  for (const st of Array.isArray(body) ? body : [body]) {
    if (st.type === "VariableDeclaration" && st.kind !== "var") {
      const all = [];
      for (const d of st.declarations) declaredNames(d.id, all);
      for (const n of all) own.add(n);
    } else if (st.type === "ClassDeclaration" && st.id) own.add(st.id.name);
  }
  visit(body);
  return own;
}

// JavaScript's own names on a global object, as a `vm` context's has them.
let ownGlobals;
function globalDescriptors() {
  if (ownGlobals === undefined) {
    ownGlobals = Object.getOwnPropertyDescriptors(runInContext("globalThis", createContext({})));
    for (const k of Reflect.ownKeys(ownGlobals)) {
      const { enumerable, configurable, writable = true } = ownGlobals[k];
      ownGlobals[k] = { value: globalThis[k], enumerable, configurable, writable };
    }
  }
  return ownGlobals;
}

// The two objects a WebC script runs with. `scope` is for `with`: it says yes to any name, as a
// variable that isn't there reads as `undefined`. `self` is the script's `this`, in 11ty the global
// object of a `vm` context: the data is there to read by name, but `in` and `Object.keys` find only
// JavaScript's own names and what the script set.
//
// `data` is what the script reads: `has(k)`, `get(k)` and, for a name that isn't there, `missing(k)`.
// `hides(k)` is whether `scope` leaves a name to the script. `spreads` is whether 11ty's `this` gives
// its data to a spread (not in an expression, where webc keeps it out of the context's object).
function scriptObjects(code, data, { hides = () => false, spreads, looked = () => {} }) {
  const set = Object.create(null);
  const get = (k) => {
    if (k === Symbol.unscopables) return undefined;
    if (k in set) return set[k];
    return data.has(k) ? data.get(k) : data.missing(k);
  };
  const scope = new Proxy({}, {
    has: (_, k) => typeof k === "string" && !hides(k) && (k in set || data.has(k) || data.claims?.(k) || !(k in globalThis)),
    get: (_, k) => get(k),
    set: (_, k, value) => {
      set[k] = value;
      return true;
    },
  });
  const cannot = (what) => refuse(`is ${what} \`this\`, which in 11ty follows how it is looked at; read a key by its name (\`this.title\`)`);
  // A function the script declares is a key of 11ty's `this`, and isn't one of ours.
  const declares = (name) => {
    if (typeof name === "symbol") return;
    for (const [, declared] of code.matchAll(/\bfunction\b[\s*]*([\p{ID_Start}$_][\p{ID_Continue}$]*)/gu)) {
      if (name === undefined || name === declared) throw cannot(`the function \`${declared}\` on`);
    }
  };
  const target = {};
  let filled = false;
  const keys = () => {
    if (!filled) Object.defineProperties(target, globalDescriptors());
    filled = true;
    for (const k of Reflect.ownKeys(set)) Object.defineProperty(target, k, { value: set[k], writable: true, enumerable: true, configurable: true });
    return target;
  };
  const isData = (k) => !(k in set) && data.has(k);
  const self = new Proxy(target, {
    get: (_, k) => {
      if (!(k in set) && !data.has(k)) declares(k);
      return get(k);
    },
    set: (_, k, value) => {
      set[k] = value;
      return true;
    },
    has: (_, k) => {
      declares(k);
      return Reflect.has(keys(), k);
    },
    ownKeys: () => {
      if (spreads) throw cannot("a list of the keys of");
      declares();
      return Reflect.ownKeys(keys());
    },
    getOwnPropertyDescriptor: (_, k) => {
      declares(k);
      if (spreads) {
        looked(k);
        if (isData(k)) throw cannot(`the key \`${String(k)}\` of`);
      }
      return Reflect.getOwnPropertyDescriptor(keys(), k);
    },
    defineProperty: () => {
      throw cannot("a property defined on");
    },
    deleteProperty: () => {
      throw cannot("a key deleted from");
    },
    preventExtensions: () => {
      throw cannot("a freeze of");
    },
  });
  return { scope, self };
}

// Run `code` as @11ty/webc runs an expression or a `webc:type="js"` element: a script whose value is
// its last statement's. In a block, so that a function it declares is found before `scope` is asked
// for its name.
function runScript(code, { scope, self }) {
  return new RawFunction("__brrrtyScope", `with (__brrrtyScope) { return eval(${JSON.stringify(`{\n${code}\n}`)}); }`).call(self, scope);
}

// A script as a message shows it: its first line.
function shownScript(code) {
  const [line, ...rest] = code.trim().split("\n");
  return rest.length > 0 ? `${line} ...` : line;
}

// How many values `sameValue` looks at before it gives up and calls two of them different.
const SAME_VALUE_LIMIT = 10_000;

// Whether what two pages hold is the same, without running a getter or a trap: the same object (as
// what every page shares is), or lists, dates and plain objects with the same in them.
function sameValue(a, b, left = { n: SAME_VALUE_LIMIT }) {
  if (Object.is(a, b)) return true;
  if (a === null || b === null || typeof a !== "object" || typeof b !== "object" || --left.n < 0) return false;
  a = guardTarget.get(a) ?? unwrapProxy(a);
  b = guardTarget.get(b) ?? unwrapProxy(b);
  if (a === b) return true;
  if (utilTypes.isProxy(a) || utilTypes.isProxy(b)) return false;
  if (utilTypes.isDate(a) && utilTypes.isDate(b)) return Object.is(Date.prototype.getTime.call(a), Date.prototype.getTime.call(b));
  const proto = Object.getPrototypeOf(a);
  if (proto !== Object.getPrototypeOf(b) || (proto !== Object.prototype && proto !== Array.prototype && proto !== null)) return false;
  const keys = Reflect.ownKeys(a);
  if (keys.length !== Reflect.ownKeys(b).length) return false;
  return keys.every((k) => {
    const x = ownDescriptor(a, k);
    const y = ownDescriptor(b, k);
    return y !== undefined && "value" in x && "value" in y && sameValue(x.value, y.value, left);
  });
}

// The keys a `webc:setup` run read that `page` has another value for than the page it ran for.
function setupDiffers(run, page) {
  const at = (data, k) => (data !== null && typeof data === "object" && Object.hasOwn(data, k) ? ownDescriptor(data, k) : { value: undefined });
  return [...run.reads].filter((k) => {
    if (k === "$data") return !sameValue(run.page, page);
    const [x, y] = [at(run.page, k), at(page, k)];
    return !("value" in x && "value" in y && sameValue(x.value, y.value));
  });
}

function setupSharedWhy(file, differs) {
  return `the \`webc:setup\` script of ${file} reads the page's data (${differs.map((k) => `\`${k}\``).join(", ")}), and 11ty runs it once per build with the first page's data, so every later page would get that page's values; Brrrty won't guess which page 11ty renders first`;
}

function declaredNames(node, out) {
  switch (node.type) {
    case "Identifier":
      out.push(node.name);
      break;
    case "ArrayPattern":
      for (const e of node.elements) if (e) declaredNames(e, out);
      break;
    case "ObjectPattern":
      for (const p of node.properties) declaredNames(p.type === "Property" ? p.value : p, out);
      break;
    case "AssignmentPattern":
      declaredNames(node.left, out);
      break;
    case "RestElement":
      declaredNames(node.argument, out);
      break;
  }
}

// A dynamic `import()` compiled as if it lived in a file at the project root (what
// node-retrieve-globals does for 11ty), so Node's own loader resolves bare names, `exports`,
// `imports`, self-references, absolute paths and URL schemes exactly as 11ty sees them.
const importers = new Map();
function importFrom(dir, specifier) {
  let run = importers.get(dir);
  if (!run) {
    const file = path.join(dir, "__brrrty-front-matter.cjs");
    const m = new nodeModule(file);
    m.filename = file;
    m.paths = nodeModule._nodeModulePaths(dir);
    m._compile("module.exports = (s) => import(s);", file);
    run = m.exports;
    importers.set(dir, run);
  }
  return run(specifier);
}
function importFromRoot(specifier) {
  return importFrom(root, specifier);
}

// Runs the import and, when it fails, points the error at the import's own line in the block
// (Node's loader errors carry no frame inside the function Brrrty wraps the block in).
async function importAt(specifier, line) {
  try {
    return await importFromRoot(specifier);
  } catch (e) {
    if (e && typeof e === "object") e.stack = `${e.name}: ${e.message}\n    at <anonymous>:${line + 2}:1`;
    throw e;
  }
}

// Rewrites top-level `import`s as dynamic imports (as node-retrieve-globals does) so the block
// can run as a function body. Line breaks inside an import stay, so lines keep their numbers.
function importsAsDynamic(code, tree, names) {
  const spec = (src) => {
    const s = String(src.value);
    return s.startsWith(".")
      ? JSON.stringify(pathToFileURL(path.resolve(root, s)).href)
      : JSON.stringify(s);
  };
  let out = "";
  let at = 0;
  let n = 0;
  for (const node of tree.body) {
    if (node.type !== "ImportDeclaration") continue;
    const lines = code.slice(node.start, node.end).split("\n").length - 1;
    const tmp = `__brrrtyImport${n++}`;
    const parts = [`const ${tmp} = await __brrrtyDynamicImport(${spec(node.source)}, ${code.slice(0, node.start).split("\n").length});`];
    for (const sp of node.specifiers) {
      names.push(sp.local.name);
      if (sp.type === "ImportDefaultSpecifier") parts.push(`const ${sp.local.name} = ${tmp}.default;`);
      else if (sp.type === "ImportNamespaceSpecifier") parts.push(`const ${sp.local.name} = ${tmp};`);
      else {
        const imported = sp.imported.type === "Literal" ? sp.imported.value : sp.imported.name;
        parts.push(`const ${sp.local.name} = ${tmp}[${JSON.stringify(imported)}];`);
      }
    }
    out += code.slice(at, node.start) + parts.join(" ") + "\n".repeat(lines);
    at = node.end;
  }
  return out + code.slice(at);
}

// Puts the block's own line and column on an error thrown inside the function Brrrty wraps it in.
function placeFrontMatterError(e, file, header) {
  if (e && typeof e === "object" && typeof e.stack === "string") {
    const m = /<anonymous>:(\d+):(\d+)/.exec(e.stack);
    if (m) {
      const line = Number(m[1]) - header + 1;
      e.stack = `${e.name}: ${e.message}\n    at ${file}:${line}:${m[2]}`;
    }
  }
  return e;
}

async function runFrontMatter(code, file, inputPath) {
  const page = { inputPath };
  if (code.trimStart().startsWith("{")) {
    // gray-matter's own JavaScript engine: the block is one expression.
    try {
      const value = new RawFunction("page", `return (\n${code}\n);`)(page);
      return value !== null && typeof value === "object" ? value : {};
    } catch (e) {
      throw placeFrontMatterError(e, file, 3);
    }
  }
  const acorn = acornParser();
  if (acorn === null) throw new Error("Brrrty: cannot read the front matter's declarations (no parser in this Node)");
  const opts = { ecmaVersion: "latest", allowAwaitOutsideFunction: true };
  let tree;
  let body = code;
  const names = [];
  try {
    tree = acorn.parse(code, { ...opts, sourceType: "script" });
  } catch (e) {
    if (!/'import' and 'export'/.test(String(e && e.message))) throw e;
    tree = acorn.parse(code, { ...opts, sourceType: "module" });
    if (tree.body.some((n) => n.type.startsWith("Export"))) {
      throw new Error("`export` isn't allowed in front matter (11ty fails on it too)");
    }
    body = importsAsDynamic(code, tree, names);
  }
  for (const node of tree.body) {
    if (node.type === "VariableDeclaration") {
      for (const d of node.declarations) declaredNames(d.id, names);
    } else if (node.type === "FunctionDeclaration" || node.type === "ClassDeclaration") {
      names.push(node.id.name);
    }
  }
  const unique = [...new Set(names)];
  try {
    const fn = new AsyncFunction("page", "__brrrtyDynamicImport", `${body}\n;return {${unique.map((n) => `${JSON.stringify(n)}: ${n}`).join(",")}};`);
    return await fn(page, importAt);
  } catch (e) {
    throw placeFrontMatterError(e, file, 2);
  }
}

// The sets of a template's variables Brrrty sent last, by id: a call with the same ones as one
// before names them (see `SentVars` in the client, which keeps as many).
//
// `vars` are the variables. Those that aren't plain (a date, a trap) are made anew for each call,
// from `anew`, into `own`: a function may keep a date and change it when no call is watched, which
// must not show in another call.
const VARS_MAX = 64;
const keptVars = new Map();
function templateVars(w) {
  // A variable of that name comes in another form, or after the others.
  if (Object.keys(w)[0] !== "$vars") return { vars: fromWire(w), own: null };
  let kept;
  if (w.v === undefined) {
    kept = keptVars.get(w.$vars);
    if (kept === undefined) throw new Stale(w.$vars);
  } else {
    const anew = [];
    // Read before `argumentUnopened`, which changes what it is given.
    for (const [k, x] of w.v.$o ?? Object.entries(w.v)) if (!sameForAll(x)) anew.push([k, JSON.stringify(x)]);
    kept = { vars: argumentUnopened(w.v), anew };
    if (keptVars.size === VARS_MAX) keptVars.delete(keptVars.keys().next().value);
    keptVars.set(w.$vars, kept);
  }
  if (kept.anew.length === 0) return { vars: kept.vars, own: null };
  const own = {};
  for (const [k, text] of kept.anew) place(own, k, decodeWire(JSON.parse(text), false));
  return { vars: kept.vars, own };
}

// Whether a variable in its wire form is one that calls may share: a primitive, a kept value, or
// a list or object of those.
function sameForAll(x) {
  if (x === null || typeof x !== "object") return true;
  if (Array.isArray(x)) return x.every(sameForAll);
  const keys = Object.keys(x);
  if (keys.length !== 0 && keys[0].charCodeAt(0) === 36) return keys[0] === "$R" || keys[0] === "$u" || keys[0] === "$n";
  return keys.every((k) => sameForAll(x[k]));
}

// `njk` of a request that sends none of the template's variables, by what is called.
const NJK_WITHOUT_CTX = {
  filter: { kind: "filter", lazy: true, withheld: [] },
  shortcode: { kind: "shortcode", lazy: true, withheld: [] },
  liquid: { kind: "liquid", lazy: true, withheld: [] },
};

// Nunjucks hands a filter a `SafeString` for what `safe`, `escape` or a macro made: the class of
// the `nunjucks` the installed 11ty loads, or undefined. Looked up from 11ty's folder, since pnpm
// puts it beside 11ty and not in the site's own `node_modules`.
let safeStringClass;
function siteSafeString() {
  if (safeStringClass === undefined) {
    try {
      safeStringClass = createRequire(path.join(siteEleventy()?.dir ?? root, "brrrty-resolve.js"))("nunjucks").runtime.SafeString;
    } catch {
      // Not installed.
    }
  }
  return safeStringClass;
}

// Whether a `SafeString` is a text as far as a proof goes (`isPureFunction`): it has the methods of one
// and Nunjucks's two, and the site put none on it.
function safeStringIsPlain() {
  const proto = siteSafeString()?.prototype;
  if (proto === undefined || Object.getPrototypeOf(proto) !== String.prototype) return false;
  return Reflect.ownKeys(proto).every((key) => {
    const d = Object.getOwnPropertyDescriptor(proto, key);
    if (key === "length" || key === "constructor") return Object.hasOwn(d, "value");
    return (key === "toString" || key === "valueOf") && typeof d.value === "function" && /^function\s*\w*\s*\(\)\s*\{\s*return this\.val;?\s*\}$/.test(Function.prototype.toString.call(d.value));
  });
}

// The call that runs, and what it left running (a timer, a promise nothing waits for), where it was
// handed Maps inside its arguments' objects (`sealedMaps`): `{ fn, over }`.
const sealedCall = new AsyncLocalStorage();
const SEALED_MAP = "reads or changes a Map from JavaScript data that it was given inside other data, which Brrrty can't follow; convert it in the data file: `Object.fromEntries(map)` or `[...map]`";
// The refusal of a use such a call made of a Map once it was over, for the next `lateWrite`.
let lateMapUse = null;

// Such a call uses a Map. It goes on, with what the Map holds: the use may be in a callback nothing
// waits for, where an error would end Node, and the site's code may catch one.
function noteMapUse() {
  const call = sealedCall.getStore();
  if (call === undefined) return;
  if (call.over) lateMapUse ??= `${describeFn(call.fn)}, after it returned (in a timer, or a promise nothing waits for), ${SEALED_MAP}`;
  else refuse(SEALED_MAP);
}

// What a Map made from Brrrty's entries has of its own: the methods that say it is used. They
// are in `sealedMethods`.
const sealedProperties = (() => {
  const sealed = (method, writes) => {
    const f = function (...args) {
      if (sentMaps.has(this)) {
        noteMapUse();
        if (writes) mapWritten(this);
      }
      return method.apply(this, args);
    };
    sealedMethods.add(f);
    return f;
  };
  const all = {};
  const add = (key, writes) => {
    const method = Map.prototype[key];
    if (typeof method === "function") all[key] = { value: sealed(method, writes), writable: true, configurable: true };
  };
  for (const key of ["get", "has", "forEach", "entries", "keys", "values"]) add(key, false);
  for (const key of ["set", "delete", "clear", "getOrInsert", "getOrInsertComputed"]) add(key, true);
  // `for (const x of map)` and `entries` are one method.
  all[Symbol.iterator] = all.entries;
  all.size = { get: sealed(Object.getOwnPropertyDescriptor(Map.prototype, "size").get, false), configurable: true };
  return all;
})();

// `this.page` of a filter or shortcode is the page's own `page` in 11ty: the object the page's
// templates and the collections show. So it is handed out like any other `page`, and is the same
// object as the `page` an argument gives. What the function sets there is kept for the page's other
// calls (see `keptOnPages`). `number`: which of a pagination's pages it is. A collection item has
// another object there, so such a page has one of its own.
function pageOfThis(target, number) {
  const s = S();
  s.thisPage = null;
  const d = isObject(target) ? ownDescriptor(target, "page") : undefined;
  if (d === undefined || !("value" in d) || !isObject(d.value)) return target;
  target.page = number === undefined ? pageObject(d.value) : pagedObject(d.value);
  const page = unwrapProxy(target.page);
  if (!utilTypes.isProxy(page) && isPageObject(page)) {
    s.thisPage = page;
    s.thisPageName = `${page.inputPath}\0${number ?? ""}`;
    bringKept(keptOnPages.get(s.thisPageName), page);
  }
  return target;
}

const pagedObjects = new WeakMap();
function pagedObject(v) {
  if (targetOf.has(v) || utilTypes.isProxy(v) || !isPageObject(v)) return pageObject(v);
  handOut(v);
  let p = pagedObjects.get(v);
  if (p === undefined) {
    p = wrapSent(v, pageMembraneOf(membraneFor(v)));
    pagedObjects.set(v, p);
    targetOf.set(p, v);
  }
  return p;
}

// One call of a function by its handle. A promise of the reply only where the function gives
// something to wait for (see `runOnce`).
function callFunction(req) {
  const fn = getHandle(req.handle);
  // It crossed before a page's own too large data marked it. The config's
  // own functions aren't data.
  if (req.handle >= configHandles && uncheckable.has(fn)) return { refused: `${describeFn(fn)} is part of ${uncheckable.get(fn)}` };
  if (req.remembersDate === true) timeZoneCounts = true;
  const set = req.guard !== undefined ? guardFor(fromWire(req.guard)) : null;
  // A Nunjucks function that names `ctx` is asked for again with the variables, before it runs.
  const njk = typeof req.njk === "string" ? NJK_WITHOUT_CTX[req.njk] : req.njk;
  if (njk !== undefined && njk.lazy && readsCtx(fn, njk.kind === "liquid")) return { refused: NEEDS_CTX };
  const own_this = () => pageOfThis(fromWire(req.this), req.paged);
  const thisArg =
    req.javascriptFunctions !== undefined
      ? sharedThis(withBundleShortcodes(filterFunctions(AS_CALLED)))
      : req.opaque !== undefined
      ? opaqueThis(req.opaque)
      : njk !== undefined
        ? nunjucksThis(own_this(), req.ctx === undefined ? null : templateVars(req.ctx), set, njk)
        : req.guard !== undefined
        ? guardedThis(own_this(), set)
        : own_this();
  const args = (req.args || []).map(fn.brrrtyOpensHeld === true ? argumentUnopened : (a) => fromWire(a));
  if (Array.isArray(req.safe) && req.safe.length > 0) {
    const SafeString = siteSafeString();
    if (typeof SafeString !== "function") {
      return {
        refused:
          "Brrrty can't give a SafeString (from `safe`, `escape` or a macro) to a JavaScript filter: it can't load the site's `nunjucks` to make one",
      };
    }
    for (const i of req.safe) if (typeof args[i] === "string") args[i] = new SafeString(args[i]);
  }
  let own = null;
  if (req.own !== undefined) {
    const key = pageKeyOf(fromWire(req.own));
    if (key !== null) own = { key: `${key}\0${typeof req.ownAt === "number" ? req.ownAt : ""}`, args: null };
  }
  // `this` isn't watched, so the function's text says whether it may read the date there.
  if (mayReadPageDate(fn)) S().varKeys.add("\0page.date");
  // A refusal forgets the values that were sent, and `wroteOnto` looks for the pages in them.
  if (req.computed === true) S().onto = { own: null, sent: objects, log: [] };
  const free = touchesNoState(fn, args, req.proven === true);
  noteCallWith(req.handle, fn, args, free);
  // `open`: only in the arguments of a call that waits with a list, which this one may change.
  // `render`: only where the render has made a call with `keep` or `owned`, this one or one before.
  const link =
    typeof req.keep === "number" || typeof req.owned === "number" || Array.isArray(req.open) || typeof req.render === "number"
      ? { keep: req.keep ?? null, owned: req.owned ?? null, open: req.open ?? [], render: req.render ?? null, free }
      : null;
  // A link keeps the result for a later call, which a replay must find too.
  S().stateFree = (link === null || (link.keep === null && link.owned === null)) && free;
  // A function that touches nothing changes nothing a page was given, and keeps nothing to change.
  // A replay runs what the build ran and didn't refuse.
  const follows = !REPLAY_ROLE && !free;
  const unit = follows && typeof req.unit === "number" ? req.unit : null;
  if (follows) {
    codeRan++;
    waitersChanged();
  }
  const given = unit === null ? undefined : givenByRender.get(unit);
  if (given !== undefined) beforeOwnCall(given);
  const sealed = req.sealedMaps === true ? { fn, over: false } : null;
  if (sealed !== null) {
    if (mapChangedByTemplate) return { refused: `${describeFn(fn)} is given data with a Map that a JavaScript template changed, which Brrrty can't follow` };
    mapsSealed = true;
  }
  const run = sealed !== null ? (...a) => sealedCall.run(sealed, runOnce, ...a) : runOnce;
  const r = run(fn, thisArg, args, req.await === "orReason" ? "awaitOrReason" : req.await === "printed" ? "printed" : req.await ? "await" : "asIs", null, own, link, req.safeString ?? "keep", req.raw === true && link === null && req.follows !== true, req.follows === true);
  const waited = utilTypes.isPromise(r);
  // What it kept from a file may not be what it would have kept in another order of the calls.
  const unsettled = keepsFiles(fn) && (keptUnsure(fn) || args.some(isObject));
  if (unsettled) {
    S().stateFree = false;
    noteConfigCall(req.handle);
    // The last check may have left its calls out.
    if (configChecked !== null) uncheckedCall ??= req.handle;
  }
  if (follows) othersChanged();
  if (waited && given !== undefined) startsWait(given);
  const reply = (r) => {
    if (sealed !== null) sealed.over = true;
    // Others may have run beside it.
    if (waited && follows) codeRan++;
    if (unsettled) r = { ...r, unsettled: true };
    if (unit === null) return callReply(r);
    if (given !== undefined) {
      const who = afterOwnCall(given, fn, waited);
      if (who !== null && r.refused === undefined) {
        return callReply({ ...r, refused: changesGivenWhy(who), impure: false, changedGiven: true });
      }
    }
    // An intermediate of an expression (`keep`) never reaches the page.
    const reaches = r.refused === undefined && (link === null || link.keep === null);
    return callReply(reaches && noteGiven(unit, r.value) ? { ...r, noted: true } : r);
  };
  return waited ? r.then(reply) : reply(r);
}

// --- What each render was given, to see a function change it later. ---
//
// The page has Brrrty's copy of a list or object a function returned. Where the function keeps it
// and changes it in a later call, 11ty's page, which holds the object itself, shows the change. So
// the worker keeps what each list and object a render was given held, and compares.
//
// Comparing costs as much as the render was given, so not every call can pay for it: each call adds
// to what the render may compare (`COMPARES_PER_CALL`), and it is compared once that covers it, and
// when the render is over (`renderOver`). Until then `own` has the render's calls since.
//
// Other pages' calls may change the same objects, which 11ty makes when this page is done. With
// nothing else run since the last comparison, a change is this render's; with none of its own calls
// since, it is another's. With both, the build runs again and compares before and after every call
// (`eachCall`). A call that waits is followed there while others run (`waiters`).
//
// A change that a later call takes back before the next comparison isn't seen. A render that was
// given less than its calls cover is compared after each, so that takes a very large value.

// What a render may compare to begin with, and how much more with each call, in values held.
const COMPARES_FIRST = 20000;
const COMPARES_PER_CALL = 400;
// How many lists and objects a render's record holds on to. Past that it lets the site's code drop
// them: what nothing else holds can't be changed.
const HELD_PARTS = 100000;
const eachCall = process.env.BRRRTY_JS_GIVEN === "each";
delete process.env.BRRRTY_JS_GIVEN;

const givenByRender = new Map();
// How often the site's code was started, or went on after a wait, where it may change something.
let codeRan = 0;
// How many values were compared, and in how many goes (`BRRRTY_JS_TRACE`).
let givenCompared = 0;
let givenComparisons = 0;
let givenWalks = 0;

// Whether `v` is a list or object of the site's own making. Data Brrrty gave the worker is
// watched for writes as data.
function mayBeKept(v) {
  return v !== null && typeof v === "object" && !utilTypes.isProxy(v) && !idOf.has(v) && !frozenByUs.has(v);
}

// What the getter `get` of `o` gives, as a template would read it.
function gotten(o, get) {
  if (get === undefined) return undefined;
  try {
    return get.call(o);
  } catch {
    return undefined;
  }
}

// What `o` holds now, as a flat list, and how to compare it (see `stillHolds`).
function look(o) {
  if (Array.isArray(o)) {
    const held = [];
    for (let i = 0; i < o.length; i++) held.push(o[i]);
    return { kind: "list", held };
  }
  if (utilTypes.isDate(o)) return { kind: "other", held: [Date.prototype.getTime.call(o)] };
  const held = [];
  if (utilTypes.isMap(o)) {
    for (const [k, v] of Map.prototype.entries.call(o)) held.push(k, v);
    return { kind: "other", held };
  }
  let kind = "plain";
  for (const key of Object.keys(o)) {
    const d = Object.getOwnPropertyDescriptor(o, key);
    if ("value" in d) held.push(key, d.value);
    else {
      kind = "other";
      held.push(key, gotten(o, d.get));
    }
  }
  return { kind, held };
}

// The worker's view of an item is the item: `lentCall` may put one where the other was.
function isStill(a, b) {
  return a === b || Object.is(a, b) || Object.is(unwrapProxy(a), unwrapProxy(b));
}

// The same for what a getter gave, which may be a new object each time.
function isStillGotten(a, b) {
  return isStill(a, b) || (isObject(a) && isObject(b) && util.isDeepStrictEqual(a, b));
}

// Whether `part.o` still holds `held`. Lists, and objects without a getter, nearly all there are,
// are compared where they are.
function stillHolds({ o, kind }, held) {
  if (kind === "list") {
    if (o.length !== held.length) return false;
    for (let i = 0; i < held.length; i++) if (!isStill(o[i], held[i])) return false;
    return true;
  }
  if (kind === "plain") {
    const keys = Object.keys(o);
    if (keys.length * 2 !== held.length) return false;
    for (let i = 0; i < keys.length; i++) if (keys[i] !== held[2 * i] || !isStill(o[keys[i]], held[2 * i + 1])) return false;
    return true;
  }
  const now = look(o).held;
  return now.length === held.length && now.every((x, i) => isStillGotten(x, held[i]));
}

// What each of `values` holds now, to compare after code has run: gives a function that gives those
// that are other than they were.
function watchesGiven(values) {
  const parts = [];
  for (const o of values) {
    // A page reads an instance of a class as its text, or in JavaScript, which has the object itself.
    if (!crossesOpen(o)) parts.push({ o, text: classInstanceText(o) });
    else if (utilTypes.isDate(o) || utilTypes.isMap(o) || !objectIsFrozen(o)) parts.push({ o, ...look(o) });
  }
  const same = (part) => (part.held === undefined ? classInstanceText(part.o) === part.text : stillHolds(part, part.held));
  return () => new Set(parts.filter((part) => !same(part)).map((part) => part.o));
}

// Whether `value` is or holds one of `wanted`, by any way but through one of `closed`.
function reachesAny(value, wanted, closed = new Set()) {
  const seen = new Set();
  const todo = [value];
  while (todo.length) {
    const v = unwrapProxy(todo.pop());
    if (v === null || typeof v !== "object" || utilTypes.isProxy(v) || seen.has(v)) continue;
    if (wanted.has(v)) return true;
    seen.add(v);
    if (closed.has(v)) continue;
    if (utilTypes.isMap(v)) Map.prototype.forEach.call(v, (x, k) => todo.push(k, x));
    else if (utilTypes.isSet(v)) Set.prototype.forEach.call(v, (x) => todo.push(x));
    for (const k of Reflect.ownKeys(v)) {
      const d = ownDescriptor(v, k);
      if (d && "value" in d) todo.push(d.value);
    }
  }
  return false;
}

// The computed key whose function returned something that holds one of `wanted`, or undefined.
function computedHolding(wanted) {
  for (const [o, gave] of returned) if (reachesAny(o, wanted)) return gave.keys().next().value;
  return undefined;
}

// Results that are Brrrty's own and hold nothing the site's code has: nothing for a later call to
// change in what the page was given.
const ownResults = new WeakSet();

// Notes that the render `unit` was given `value`, with the lists and objects inside it. Whether that
// is the first there is to note, so that Brrrty says when the render is over.
function noteGiven(unit, value) {
  if (!mayBeKept(value) || ownResults.has(value)) return false;
  let given = givenByRender.get(unit);
  const first = given === undefined;
  if (first) {
    given = {
      // By list or object: what it held when the render was given it (`held`) and when it was last
      // compared (`before`). `looseParts` has those the render's record no longer holds on to.
      parts: new Map(),
      looseParts: new WeakMap(),
      loose: [],
      // How many values they hold, and how many may be compared by now.
      size: 0,
      credit: COMPARES_FIRST,
      // The render's calls since the last comparison, and `codeRan` then.
      own: { calls: [], more: false },
      made: 0,
      ranAt: codeRan,
      // Whether the call that waits is known to have changed something (`waiters`).
      changed: false,
    };
    givenByRender.set(unit, given);
  }
  const walk = ++givenWalks;
  const todo = [value];
  while (todo.length > 0) {
    const o = todo.pop();
    let part = given.parts.get(o) ?? given.looseParts.get(o);
    let held;
    if (part === undefined) {
      const { kind, held: now } = look(o);
      held = now;
      // What a frozen list or object holds stays; what is inside that may not.
      const fixed = kind !== "other" && objectIsFrozen(o);
      part = { o, kind, fixed, held, before: held, walk };
      given.parts.set(o, part);
      if (!fixed) given.size += held.length + 1;
    } else {
      if (part.walk === walk) continue;
      part.walk = walk;
      held = stillHolds(part, part.held) ? part.held : look(o).held;
    }
    for (const x of held) if (mayBeKept(x)) todo.push(x);
  }
  if (given.parts.size > HELD_PARTS) {
    for (const [o, part] of given.parts) {
      given.looseParts.set(o, part);
      if (!part.fixed) given.loose.push(new WeakRef(o));
    }
    given.parts = new Map();
  }
  return first;
}

function beforeOwnCall(given) {
  given.credit += COMPARES_PER_CALL;
  // What others changed since is noted while it is plain that they did.
  if (given.made === 0 && codeRan - 1 !== given.ranAt && comparesNow(given)) changedGiven(given, false);
}

// The function that changed what the render was given, by one of its calls, or null.
function afterOwnCall(given, fn, waited) {
  if (waited && waiters.delete(given) && given.changed) return describeFn(fn);
  given.made += waited ? 2 : 1;
  addUnchecked(given.own, () => describeFn(fn));
  return comparesNow(given) ? changedGiven(given, activeIds.size > 1) : null;
}

function comparesNow(given) {
  return eachCall || given.credit >= given.size;
}

// With `eachCall`, the renders whose call waits. What changes while another function runs is that
// one's doing, up to its own first wait. What changes otherwise may be the waiting call's, and
// is taken for that also where it is another waiting one's: the page is then refused.
const waiters = new Set();

function startsWait(given) {
  if (!eachCall) return;
  given.changed = compareGiven(given);
  waiters.add(given);
}

// Another function is about to run.
function waitersChanged() {
  for (const given of waiters) if (compareGiven(given)) given.changed = true;
}

// It ran.
function othersChanged() {
  for (const given of waiters) compareGiven(given);
}

// The function that changed what a render was given since it was last compared, by a call of this
// render, or null. `beside`: other requests are running.
function changedGiven(given, beside) {
  const { own, made } = given;
  const others = beside || codeRan - given.ranAt !== made;
  given.own = { calls: [], more: false };
  given.made = 0;
  given.ranAt = codeRan;
  if (!compareGiven(given) || made === 0) return null;
  if (others && !eachCall) {
    againEach = true;
    redo("a list or object that a page was given changes while other pages' calls run");
    return null;
  }
  return whoChanged(own, "a function this page calls");
}

// Whether what a render was given is another than it was when last compared, and than when given.
function compareGiven(given) {
  givenCompared += given.size;
  givenComparisons++;
  const moved = [];
  let changed = false;
  let size = 0;
  const compare = (part) => {
    size += part.before.length + 1;
    if (stillHolds(part, part.before)) return;
    moved.push(part);
    // `lentCall` puts a list back in the order the page was given it in.
    if (!stillHolds(part, part.held)) changed = true;
  };
  for (const part of given.parts.values()) if (!part.fixed) compare(part);
  given.loose = given.loose.filter((ref) => {
    const o = ref.deref();
    if (o !== undefined) compare(given.looseParts.get(o));
    return o !== undefined;
  });
  given.credit = Math.max(0, given.credit - given.size);
  given.size = size;
  for (const part of moved) {
    const { kind, held } = look(part.o);
    part.kind = kind;
    part.before = held;
  }
  return changed;
}

// --- What computed functions gave their pages, to see it change later. ---
//
// 11ty holds the object a computed function returned or wrote into the page's data, and renders
// after all of them have run. Brrrty has what it held when the call ended. So the worker keeps what
// that was, and compares once the build's calls and renders are over (`returnedChanged`). Which
// pages show the key, Brrrty tells.

// What counts is what each call gave a page, so that is what is kept: for each list or object, what
// it held when it was given, by the key it is under. It is held on to until then, as 11ty does: the
// site may change a value and then let go of it.
//
// Of a returned value, only it and what it holds directly are looked at: all of a large value, on
// every page, nearly doubled the worker's time. A key written into is sent whole, so all of it is.
let returned = new Map();
// The keys that are known to have changed, by the function. Nothing more is noted for them.
let returnedMoved = new Map();

// Notes all that a call of the computed function `fn` gives its page: `result`, for the key `set`,
// and the keys it wrote into (`written`, see `followOwn`). The one place for it, in the step the
// values are encoded in, so that nothing gets into a page without it.
function noteGivenToPage(fn, set, result, written) {
  noteUnder(set, fn, result, 1);
  for (const [key, value] of written) noteUnder(key, fn, value, Infinity);
}

// Notes the site's own lists and objects in `value`, down to `depth` levels inside it.
function noteUnder(key, fn, value, depth) {
  const met = new Set();
  let level = [value];
  for (let d = 0; d <= depth && level.length > 0; d++) {
    const next = [];
    for (const o of level) {
      if (returnedMoved.has(key)) return;
      if (!mayBeKept(o) || met.has(o)) continue;
      met.add(o);
      for (const x of pagesOwn.has(o) ? look(o).held : noteOneGiven(key, fn, o)) next.push(x);
    }
    level = next;
  }
}

// Notes that the page was given `o` under `key`, and what that holds, which it gives.
function noteOneGiven(key, fn, o) {
  let gave = returned.get(o);
  if (gave === undefined) returned.set(o, (gave = new Map()));
  const before = gave.get(key);
  if (before !== undefined) {
    if (stillHolds({ o, kind: before.kind }, before.held)) return before.held;
    // One of the two pages was given what the other wasn't, whatever `o` holds in the end.
    returnedMoved.set(key, fn);
    return [];
  }
  let now;
  for (const other of gave.values()) if (stillHolds({ o, kind: other.kind }, other.held)) now = other;
  now ??= look(o);
  gave.set(key, { kind: now.kind, held: now.held, fn });
  return now.held;
}

// Each computed key whose value changed since a function gave it, with why that refuses.
function returnedChanged() {
  for (const [o, gave] of returned) {
    for (const [key, { kind, held, fn }] of gave) {
      if (!returnedMoved.has(key) && !stillHolds({ o, kind }, held)) returnedMoved.set(key, fn);
    }
  }
  const why = (fn) => `${describeFn(fn)}, a computed function, gives its page a list or object that the config keeps, and changes it later: 11ty's pages show what is in it when they render, which Brrrty can't follow, so give it a copy instead (\`[...list]\`)`;
  const changed = [...returnedMoved].map(([key, fn]) => [key, why(fn)]);
  returned = new Map();
  returnedMoved = new Map();
  return { ok: changed };
}

function changesGivenWhy(who) {
  return `${who} changes a list or object that this page was given before, which the config keeps: in 11ty what the page has of it changes too, which Brrrty can't follow, so return a new value instead (to add, sort or reorder, do it on a copy: \`[...arr]\`)`;
}

// A render that was given something is over: what its last calls changed.
function renderOver(req) {
  const given = givenByRender.get(req.unit);
  givenByRender.delete(req.unit);
  const who = given === undefined || given.made === 0 ? null : changedGiven(given, activeIds.size > 1);
  return who === null ? { okText: "null" } : { refused: changesGivenWhy(who), impure: false };
}

function callReply(r) {
  const { lent, took, resorted, outdated, mixed, changedGiven, noted, unsettled } = r;
  const lists = { took, resorted, outdated, mixed, changedGiven, noted, unsettled };
  if (r.refused !== undefined) return { refused: r.refused, impure: r.impure, dropShared: r.dropShared, wrote: r.wrote, ...lists };
  // Text, and asked for as it is (`raw`).
  if (r.okText === undefined) return { rawText: r.value, ...lists };
  return r.moved ? { okText: r.okText, reordered: r.moved, ...lists } : { okText: r.okText, lent, ...lists };
}

// --- The request loop. ---

// The traps Brrrty sent for `data`, and its marks for what 11ty 2.x hides: a paginated page's key
// that computed data set over the template's is made non-enumerable (see `computed::HIDDEN_MARK`).
// Gives the keys that a new value set there would hide.
function setTraps(data, traps) {
  let under = null;
  for (const [k, why] of traps || []) {
    if (why === "\0hidden") hideKey(data, k);
    else if (why === "\0under") (under ??= new Set()).add(k);
    else trapKey(data, k, why);
  }
  return under;
}

function hideKey(data, k) {
  if (hasOwn.call(data, k)) defineProperty(data, k, { enumerable: false });
}

// A computed value, set on the page's data. `lodash.set` leaves a value that is equal where it is,
// which hides nothing.
function setOnPage(p, key, value) {
  const under = p.under?.has(key) === true;
  const held = under ? ownDescriptor(p.data, key) : undefined;
  ownPath(p.data, key);
  lodashSet(p.data, key, value);
  if (!under) return;
  const next = unwrapProxy(value);
  const old = held !== undefined && "value" in held ? unwrapProxy(held.value) : held;
  if (old !== next && !(Number.isNaN(old) && Number.isNaN(next))) hideKey(p.data, key);
}

// The steps of a page with computed data. None waits where the site's function gives nothing to
// wait for, so that `quickCall` answers them in one turn.
function pageOpen(req) {
  // (Where writes to it are followed, what is in it has to be known.)
  const data = writesFollowed ? fromWire(req.data) : argumentUnopened(req.data);
  const under = setTraps(data, req.traps);
  // The computed names the template's data doesn't have: on a
  // paginated page their values are the values themselves.
  const same = [];
  for (const key of req.defaults || []) {
    const top = key.split(".")[0];
    if (!hasOwn.call(data, top)) same.push(top);
  }
  for (const key of req.defaults || []) {
    if (lodashGet(data, key, UNDEFINED_VALUE) === UNDEFINED_VALUE) {
      if (throughList(data, key)) return { refused: `computed key \`${key}\` would be set inside a list, which Brrrty doesn't do` };
      ownPath(data, key);
      lodashSet(data, key, "");
    }
  }
  // Brrrty numbers the pages, so a replay's are the first run's.
  pages.set(req.page, { data, under, view: rootView(data, (req.defaults || []).length ? same : null) });
  return { ok: null };
}

function pageSet(req) {
  const p = getPage(req.page);
  if (throughList(p.data, req.key)) return { refused: `computed key \`${req.key}\` would be set inside a list, which Brrrty doesn't do` };
  setOnPage(p, req.key, fromWire(req.value));
  return { ok: null };
}

function pageFunction(req) {
  return req.op === "pageVars" ? pageVars(req) : pageCall(req);
}

function pageVars(req) {
  const p = getPage(req.page);
  const fn = getHandle(req.handle);
  const proxy = new ComputedDataProxy(req.keys);
  const thisArg = filtersThis(true);
  S().refusedInCall = null;
  // 11ty's proxy is around the page's data itself, and the function may keep that: where a tag may
  // write to it, it is given the data as every other call is.
  const before = S().liveRoot;
  if (writesFollowed) {
    setLiveRoot({ key: dataKeyOf(p.data), view: p.view });
    startReach(dataKeyOf(p.data));
  }
  const threw = (e) => {
    setLiveRoot(before);
    const failed = callRefusal(fn);
    if (failed) return failed;
    throw e;
  };
  const read = (vars) => {
    setLiveRoot(before);
    return callRefusal(fn) || { ok: vars.map((v) => toWellFormed(String(v))) };
  };
  let vars;
  try {
    vars = proxy.findVarsUsed((d) => fn.call(thisArg, d), p.data, writesFollowed ? p.view : p.data);
  } catch (e) {
    return threw(e);
  }
  return utilTypes.isPromise(vars) ? vars.then(read, threw) : read(vars);
}

function quickReply(req) {
  switch (req.op) {
    case "call":
      return callFunction(req);
    case "renderOver":
      return renderOver(req);
    case "pageOpen":
      return pageOpen(req);
    case "pageSet":
      return pageSet(req);
    default:
      return pageFunction(req);
  }
}

// One call of a page's function. `follower`: what follows its writes, when that isn't for the request
// to say, and `send` what takes the reply in the step the function ends in, instead of the caller
// (see `together`).
// `group`: see `startedAtOnce`.
function pageCall(req, follower = null, send = null, group = null) {
  const p = getPage(req.page);
  const handle = getHandle(req.handle);
  // A permalink function of a hooked extension's page goes to its `compileOptions.permalink` first.
  const fn = req.hook === undefined ? handle : Object.assign((data) => renderPermalinkValue(req.hook.ext, req.hook.path, handle, data), { brrrtyUserFn: handle });
  // A computed value is set where it goes; a plain permalink isn't.
  const adds = req.writes === "add";
  follower ??= req.writes === undefined ? null : adds ? pageAdds(p.data, req.set) : pageWrites(p.data, req.set);
  // A refusal or a throw leaves the worker's copies with writes Brrrty hasn't.
  const without = (reply) => {
    if (follower === null || !follower.wrote) return reply;
    dropPersistent();
    return { ...reply, dropShared: true };
  };
  const state = S();
  state.follower = follower;
  const computed = req.at === undefined ? null : { waits: false, late: req.late, returned: false, steps: null, group, readLate: false, foundDone: false };
  state.computed = computed;
  state.mine = follower === null && typeof req.set === "string" && req.mine !== undefined ? new Set(req.mine) : null;
  if (req.mine !== undefined && !p.ownNoted) {
    notePagesOwn(p.data, req.mine);
    p.ownNoted = true;
  }
  state.sets = typeof req.set === "string" ? req.set : null;
  if (computed !== null && send === null) state.onto = { own: p.data, sent: null, log: [] };
  const done = () => {
    state.follower = null;
    state.computed = null;
    state.mine = null;
    state.sets = null;
    if (computed?.steps) computed.steps.done = true;
    if (adds) follower.close();
  };
  // For the order check, a refusal because another page's function was done.
  const orLate = (reply) => {
    if (computed?.readLate) reply.readLate = true;
    if (computed?.foundDone) reply.late = true;
    return reply;
  };
  const threw = (e) => {
    done();
    if (e instanceof Stale) throw e;
    linkerCalled(fn);
    const reply = orLate(without(failedReply(e)));
    return send === null ? reply : send(reply);
  };
  const then = (r) => {
    done();
    const reply = pageCalled(req, p, fn, adds, follower, without, r);
    if (computed?.waits) reply.waits = true;
    orLate(reply);
    return send === null ? reply : send(reply);
  };
  let r;
  try {
    r = runOnce(fn, filtersThis(typeof req.set === "string"), [p.data], "await", p, null, null, "refuse", false, false, send === null ? undefined : then);
  } catch (e) {
    return threw(e);
  }
  if (!utilTypes.isPromise(r)) return then(r);
  if (computed !== null) {
    computed.returned = true;
    if ((computed.late === "steps" || computed.late === "later") && group === null) computed.steps = promiseSteps(() => {});
  }
  return r.then(send === null ? then : undefined, threw);
}

// What `pageCall` replies, given what the function gave.
function pageCalled(req, p, fn, adds, follower, without, r) {
  linkerCalled(fn, r.refused === undefined ? r.value : undefined);
  if (follower?.outOfOrder) {
    return without({
      refused: `${describeFn(fn)} can't be followed: a computed function waits for something (a timer, a file, another promise) on a site where they write onto other pages' data. 11ty runs the other pages' functions in the meantime, and Brrrty doesn't; build the list in a collection (\`addCollection\`) instead`,
      dropShared: r.dropShared,
    });
  }
  if (r.refused !== undefined) return without({ refused: r.refused, impure: r.impure, dropShared: r.dropShared });
  let writes = null;
  if (follower !== null) {
    // Worded only where it is needed: finding a function's place takes the inspector about a second
    // where many files are loaded.
    const cant = () => without({ refused: `${describeFn(fn)} puts something on another page's data that Brrrty can't follow` });
    if (!follower.settle()) return cant();
    if (returnsWritten(r.value)) {
      return without({ refused: `${describeFn(fn)} returns a list or object it wrote onto a page's data, which later pages may add to; return a copy instead` });
    }
    if (adds || req.writes === "all") {
      writes = follower.all();
      if (writes === null) return cant();
      if (writes.length === 0) writes = null;
    } else if (follower.wrote) {
      writes = [];
    }
  }
  // Whether it gave back the very list or object the key holds, which `lodash.set` then leaves.
  let kept;
  if (typeof req.set === "string") {
    const held = ownDescriptor(p.data, req.set);
    if (isObject(r.value) && held !== undefined && "value" in held && unwrapProxy(held.value) === r.value) kept = true;
    if (throughList(p.data, req.set)) return without({ refused: `computed key \`${req.set}\` would be set inside a list, which Brrrty doesn't do` });
    setOnPage(p, req.set, r.value);
    if (isObject(r.value)) noteGave(p.data, req.set, r.value);
  }
  if (r.ownWrites !== undefined) return { kept, okText: `{"$o":[["brrrty:result",${r.okText}],["brrrty:own",${r.ownWrites}]]}` };
  if (writes === null) return { okText: r.okText, kept };
  return { kept, okText: `{"$o":[["brrrty:result",${r.okText}],["brrrty:writes",${JSON.stringify(encodeValue(writes, register))}]]}` };
}

async function handle(req) {
  switch (req.op) {
    case "setArg": {
      const arg = fromWire(req.value);
      if (arg && typeof arg === "object" && arg.eleventy) deepFreeze(arg.eleventy);
      argument = arg;
      argumentText = undefined;
      return { ok: null };
    }
    case "load": {
      sentMayBeOld = false;
      itemsMayBeOld = false;
      const state = { changed: false };
      let value;
      try {
        value = await getDataValue(req.path, req.call, state);
      } catch (e) {
        throw placeSyntaxError(e, req.path);
      }
      if (state.changed) {
        return { changedArgument: true };
      }
      if (protoFile === null && (definedOnProto || !protosSame()) && protosHarmed()) {
        protoFile = relFile(req.path);
      }
      const root = rootValue(value);
      // A root too large to record whole is recorded by its surface (see `encodeTemplateData`).
      // A file loaded per template often gives the same data each time:
      // say so instead of sending it again.
      encodedLive = false;
      // Every list and object in `root`, where `rootText` went through them all.
      const parts = [];
      const text = rootText(root, req.path, parts);
      // What the module itself exports, with no getter in it, is the
      // same every time: Brrrty needn't ask again.
      const fixed = !state.called && !encodedLive ? { fixed: true } : {};
      if (state.waited) fixed.waited = state.waited;
      if (state.called && madeAnew(req.path, root, parts)) fixed.anew = true;
      const key = `${req.call ? "call" : "raw"}:${req.path}`;
      if (lastSent.get(key) === text) return { same: true, ...fixed };
      lastSent.set(key, text);
      const own = req.keep === true ? ownText(text) : undefined;
      if (own !== undefined) fixed.own = own;
      return { okText: text, ...fixed };
    }
    case "frontMatter": {
      // `---js` front matter, as 11ty 3 reads it: a block starting with `{`
      // is an object literal; any other is a script whose top-level
      // declarations (var, let, const, function, class) become the data.
      cantVouch("front matter ran as JavaScript");
      noteRan(String(req.code), `the front matter of ${String(req.inputPath)}`);
      const value = await runFrontMatter(String(req.code), req.path, String(req.inputPath));
      encodedLive = false;
      return { okText: JSON.stringify(encodeValue(value, register)) };
    }
    case "scopeOpen": {
      // A page's data, kept for the expressions of its WebC components.
      scopeData.set(req.sid, fromWire(req.data));
      return { okText: "null" };
    }
    case "scopeClose": {
      scopeData.delete(req.sid);
      scopeSetup.delete(req.sid);
      return { okText: "null" };
    }
    case "evalSetup": {
      // A component's `<script webc:setup>`, run the way @11ty/webc does: once per build (its
      // ComponentManager caches by file path), over the data of the first page that uses the
      // component, and exposing the names node-retrieve-globals finds (see setupNames).
      cantVouch("a webc:setup script ran as JavaScript");
      if (!scopeData.has(req.sid)) throw new Error("a setup script for a page that isn't open");
      const key = String(req.key);
      const code = String(req.code);
      noteRan(code, `the \`webc:setup\` script of ${req.file}`);
      const earlier = setupRuns.get(key);
      if (earlier !== undefined && earlier.code === code) {
        // A later page: 11ty gives it the first page's setup, whatever its own data says.
        // That is this page's own too when all it read is the same here (`collections`, `_data`).
        const differs = earlier.sid === req.sid ? [] : setupDiffers(earlier, scopeData.get(req.sid));
        if (differs.length > 0) return { refused: setupSharedWhy(req.file, differs) };
        scopeSetup.set(req.sid, (scopeSetup.get(req.sid) ?? new Map()).set(key, earlier));
        return { okText: "null" };
      }
      const page = scopeData.get(req.sid);
      const acorn = acornParser();
      if (acorn === null) return { refused: "Brrrty cannot read the declarations of a `webc:setup` script (no parser in this Node)" };
      let names;
      let own;
      try {
        const tree = acorn.parse(`(async function() {\n${code}\n})();`, { ecmaVersion: "latest", sourceType: "script" });
        names = setupNames(tree);
        own = setupOwn(tree);
      } catch (e) {
        return { refused: `the \`webc:setup\` script of ${req.file} failed: ${e && e.message ? e.message : e}` };
      }
      const run = { code, file: String(req.file), sid: req.sid, page, reads: new Set(), readCount: 0, declared: {} };
      const read = (k) => {
        run.reads.add(k);
        run.readCount++;
      };
      const has = (k) => page !== null && typeof page === "object" && Object.hasOwn(page, k);
      // The plugin's helpers, as an expression gets them, for the page the script runs for: what one
      // reads of `this.page` counts as read by the script.
      const helpers = withBundleShortcodes(filterFunctions(onOpenPage(() => page, (self) => self === scope, read)));
      const { scope, self } = scriptObjects(code, {
        has: (k) => k === "$data" || k === "webc" || Object.hasOwn(helpers, k) || has(k),
        get: (k) => {
          if (k === "webc") return { helpers, attributes: undefined };
          // Over the page's data, as in @11ty/webc's `getData`.
          if (k !== "$data" && Object.hasOwn(helpers, k)) return helpers[k];
          read(k);
          return k === "$data" ? page : page[k];
        },
        // Whatever the script reads that isn't its own, even if this page has no such key.
        missing: (k) => {
          read(String(k));
          return globalThis[k];
        },
      }, {
        // A `var` the script declares hoists out of the `with`: leave those names to it.
        hides: (k) => own.has(k),
        spreads: true,
        looked: (k) => {
          if (k !== "webc" && !Object.hasOwn(helpers, k)) read(String(k));
        },
      });
      const pick = names.map((n) => `if (typeof ${n} !== "undefined") __brrrtyGlobals[${JSON.stringify(n)}] = ${n};`).join("\n");
      try {
        // A top-level `return` ends the script with no data, as in webc.
        run.declared = (await new AsyncFunction("__brrrtyScope", `with (__brrrtyScope) {\n${code}\n;const __brrrtyGlobals = {};\n${pick}\nreturn __brrrtyGlobals;\n}`).call(self, scope)) ?? {};
      } catch (e) {
        if (e && e.brrrtyRefusal) return { refused: `the \`webc:setup\` script of ${req.file} reads something that ${e.brrrtyRefusal}` };
        const msg = e && typeof e === "object" && "message" in e ? String(e.message) : String(e);
        return { refused: `the \`webc:setup\` script of ${req.file} failed: ${msg}` };
      }
      setupRuns.set(key, run);
      if (!scopeSetup.has(req.sid)) scopeSetup.set(req.sid, new Map());
      scopeSetup.get(req.sid).set(key, run);
      encodedLive = false;
      return { okText: "null" };
    }
    case "evalExpr": {
      // A WebC expression: the keys of the local scope, then the page's data, are its variables
      // (sloppy mode, for `with`). A throw refuses, naming the expression.
      cantVouch("an expression ran as JavaScript");
      const code = String(req.code);
      noteRan(code, `the expression \`${code}\``);
      if (!scopeData.has(req.sid)) throw new Error("an expression for a page that isn't open");
      const page = scopeData.get(req.sid);
      const local = fromWire(req.scope);
      // The plugin's helpers: the config's filters and shortcodes (and the bundle plugin's
      // `getBundle`), callable by name and as `webc.helpers.<name>`.
      const helpers = withBundleShortcodes(filterFunctions(onOpenPage(() => page, (self) => self === scope)));
      if (local.webc && typeof local.webc === "object") local.webc.helpers = helpers;
      // The component's `webc:setup` data sits between its props (in `local`) and what was
      // injected (the `webc:for` item, in `under`).
      const setupRun = req.setup === undefined || req.setup === null ? undefined : scopeSetup.get(req.sid)?.get(String(req.setup));
      const setup = setupRun === undefined ? {} : setupRun.declared;
      const readsBefore = setupRun === undefined ? 0 : setupRun.readCount;
      const under = req.under === undefined || req.under === null ? {} : fromWire(req.under);
      const fromPage = (k) => req.pageData && page !== null && typeof page === "object" && Object.hasOwn(page, k);
      // @11ty/webc reads a variable the scope doesn't have as `undefined` (its ProxyData),
      // not a ReferenceError; JavaScript's own globals (`Math`, `JSON`) still resolve.
      // The transform's own `type` is under all the data.
      const typeJs = req.typeJs === true;
      const objects = scriptObjects(code, {
        has: (k) => k in local || k in setup || k in under || k === "$data" || k in helpers || fromPage(k) || (typeJs && k === "type"),
        get: (k) => {
          if (k in local) return local[k];
          if (k in setup) return setup[k];
          if (k in under) return under[k];
          if (k === "$data") return page;
          // A helper wins over the page's data of its name, as in @11ty/webc's `getData`.
          if (Object.hasOwn(helpers, k)) return helpers[k];
          if (fromPage(k)) return page[k];
          return k in helpers ? helpers[k] : "js";
        },
        claims: (k) => k === "page" || k === "eleventy",
        missing: (k) => {
          // plugin-webc's helpers write these two on the global object when they are called by name,
          // and 11ty's page renders take turns, so here it is the page that called one last.
          if (!req.pageData && (k === "page" || k === "eleventy")) {
            throw refuse(`is \`${k}\` in a component that isn't given it, which in 11ty is that of whichever page called a filter last, often another page; \`$data.${k}\` is this page's`);
          }
          // Only `this.<name>` gets here for one of JavaScript's own.
          return globalThis[k];
        },
      }, { spreads: typeJs });
      const { scope } = objects;
      let value;
      try {
        value = await runScript(code, objects);
      } catch (e) {
        if (e && e.brrrtyRefusal) return { refused: `the expression \`${shownScript(code)}\` reads something that ${e.brrrtyRefusal}` };
        const msg = e && typeof e === "object" && "message" in e ? String(e.message) : String(e);
        return { refused: `the expression \`${shownScript(code)}\` failed: ${msg}` };
      }
      if (setupRun !== undefined && setupRun.sid !== req.sid && setupRun.readCount > readsBefore) {
        const differs = setupDiffers(setupRun, page);
        if (differs.length > 0) return { refused: setupSharedWhy(setupRun.file, differs) };
      }
      encodedLive = false;
      return { okText: JSON.stringify(encodeValue(value, register)) };
    }
    case "frontMatterYaml": {
      // A page's YAML front matter through the config's `engines.yaml.parse`, as gray-matter
      // calls it: the block's text, then the options. A result that isn't an object is no data.
      cantVouch("front matter parsed by the config's yaml engine");
      if (typeof frontMatterYaml?.parse !== "function") throw new Error("the config sets no yaml front matter engine");
      // gray-matter hands `parse` the raw block (`file.matter`) and the options, which 11ty
      // gives the page's `filePath`; it only checks a comment-stripped, trimmed copy for blank
      // (then `{}` without a call).
      const matter = String(req.text);
      const blank = matter.replace(/^\s*#[^\n]+/gm, "").trim() === "";
      let value = blank ? {} : await frontMatterYaml.parse(matter, { ...frontMatterOptions, filePath: String(req.inputPath) });
      if (value === null || typeof value !== "object" || Array.isArray(value)) value = {};
      encodedLive = false;
      return { okText: JSON.stringify(encodeValue(value, register)) };
    }
    // Done before the request ran. The order check asks for it apart from the config's load: until that,
    // no code of the site has run, and it can be stopped at once.
    case "lookAhead":
      return { ok: null };
    case "asWritten": {
      // The replay check of a build that walks: nothing is frozen, so there
      // is nothing a file loaded as strict would help to see, nor anything
      // for the watcher, whose debugger slows the config's load.
      noStrictify = true;
      await watching;
      stopWatcher();
      return { okText: "null" };
    }
    case "configLoad": {
      keptKeys = req.kept.map((keys) => new Set(keys));
      keepsState = req.keepsState === true;
      const reply = await loadConfig(req.path, req.cli);
      lookedAt.clear();
      keepFound();
      // Every file runs as written, so the watcher has nothing to see, and its limit on errors
      // must not send the build back (see `hasBeforeWork`).
      if (beforeWork && strictified.size === 0) {
        await watching;
        stopWatcher();
      }
      rebaselineProtos();
      startTimeZone = process.env.TZ;
      encodedLive = false;
      const okText = JSON.stringify(encodeValue(reply, register));
      configHandles = handles.length;
      for (const f of reply?.functions ?? []) {
        if (typeof f?.fn === "function" && (f.kind === "filter" || f.kind === "shortcode" || f.kind === "pairedShortcode")) {
          registeredAs.set(f.fn, `the ${f.kind === "filter" ? "filter" : "shortcode"} \`${f.name}\``);
        }
        if (f?.kind?.endsWith("Runner")) ownRunners.add(f.fn);
      }
      // `BRRRTY_JS_TRACE`: say which handle is which function, so the trace's per-function lines can be read.
      if (process.env.BRRRTY_JS_TRACE && reply && Array.isArray(reply.functions)) {
        for (const f of reply.functions) {
          const h = handleOf.get(f && f.fn);
          if (h !== undefined) process.stderr.write(`note: function #${h} is ${f.kind} "${f.name}"\n`);
        }
      }
      return { okText };
    }
    case "call":
      return callFunction(req);
    case "renderOver":
      return renderOver(req);
    case "chain": {
      // A page's transforms one after another, as 11ty's `TransformsUtil.runAll` awaits them:
      // each is a call of its own (its `this`, its checks), and only the page's text between
      // two of them stays here. `at` is the last one that ran.
      const fns = req.handles.map(getHandle);
      for (const handle of req.handles) noteConfigCall(handle);
      // Decoded once, as that changes what it is given, and before the first runs: a value that
      // has to be sent again stops them all. Each gets a `this` of its own around the one page.
      const self = fromWire(req.this);
      // Each has the page with what its filters and shortcodes kept there.
      const shown = unwrapProxy(ownDescriptor(self, "page")?.value);
      if (keptByUrl.size > 0 && isObject(shown)) bringKept(keptByUrl.get(`${shown.inputPath}\0${shown.url}`), shown);
      const given = (req.args || []).map((a) => fromWire(a));
      for (let at = 0; ; at++) {
        const fn = fns[at];
        const last = at === fns.length - 1;
        let r;
        try {
          r = await runOnce(fn, { ...self }, given, "await", null, null, null, "refuse", !last || req.raw === true);
        } catch (e) {
          return { ...failedReply(e), at };
        }
        if (r.refused !== undefined) return { refused: r.refused, impure: r.impure, dropShared: r.dropShared, wrote: r.wrote, at };
        // The last one's result, or one before it that isn't text the next can be handed.
        if (r.okText !== undefined) return { okText: r.okText, at };
        if (last) return { rawText: r.value, at };
        checkAfterCall(() => describeFn(fn), fn);
        given[0] = r.value;
        given.length = Math.min(given.length, 2);
      }
    }
    case "missedFiles": {
      // The files the site's code was told aren't there since this was last asked, and how
      // often: those that are there now, as the replays find the others missing by themselves.
      // For the replay of the contents' calls (`contents`), which runs while the build goes on,
      // those that may be there by then too: all but the folders. Not when a call changed a
      // file: that replay waits for the end, and the counts with it, unless it `leaves` the files alone.
      const { wrote } = fileMisses;
      if (req.contents === true && wrote && req.leaves !== true) return { ok: null, wrote };
      // The replays start on what is asked here. One that finds a file emptied and not written yet
      // would write it too, and empty it again when it is whole.
      await filesWritten();
      // `leftOut`: the order check leaves eleventy-img's passes out. `passed`: they missed some.
      const passed = req.leftOut === true && fileMisses.images.size > 0;
      if (req.leftOut !== true) for (const [p, n] of fileMisses.images) countMiss(fileMisses.counts, p, n);
      fileMisses.images.clear();
      const missed = [...fileMisses.counts].filter(([p]) => {
        try {
          const now = fs.lstatSync(p, { throwIfNoEntry: false });
          return now === undefined ? req.contents === true : now.isFile();
        } catch {
          return false;
        }
      });
      fileMisses.counts.clear();
      fileMisses.wrote = false;
      return { ok: null, missed, passed, wrote, encoded: encodedSoFar() };
    }
    case "filesWritten": {
      await filesWritten();
      return { ok: null, made: indexesMade(), stamps: [...indexes.stamps].map(([p, at]) => [p, ...at]) };
    }
    case "hideFiles": {
      fileMisses.hide = new Map(req.missed);
      for (const [key, made] of req.encoded ?? []) encodedImages.set(key, made);
      return { ok: null };
    }
    case "leaveFiles": {
      // Turned off, whether anything tried to change one; in the build's worker, whether anything
      // changed one since this was last asked.
      const why = leaving.why ?? leaving.beside;
      leaving.on = req.on === true;
      leaving.why = null;
      return { ok: null, why };
    }
    case "callsBegin": {
      if (Array.isArray(req.checked)) {
        configChecked = new Set(req.checked);
        for (const handle of configTouched) noteConfigCall(handle);
      }
      if (Array.isArray(req.lists)) {
        listsChecked = new Map();
        for (const seen of req.lists) {
          const [call, holds] = seen.split(" ");
          if (!listsChecked.has(call)) listsChecked.set(call, new Set());
          listsChecked.get(call).add(holds);
        }
      }
      setupRuns.clear();
      // The data files are loaded: from here on the clock marks a call.
      clockPhase = "calls";
      S().clockFeed = null;
      const changed = [];
      let protos = false;
      if (!replaying) {
        // What each is now, marked as watched.
        const now = new Map();
        for (const [v, file] of loadedRoots) {
          const was = loadRecords.get(v);
          const isFlat = was instanceof FlatRecord;
          if (isFlat && was.holds()) {
            // (`quickRecord` marks all that is in it.)
            now.set(v, was);
            continue;
          }
          now.set(v, recheckRecord(v, true));
          if (!sameRecord(now.get(v), isFlat ? completeAtLoad(v, was) : was)) changed.push(relFile(file));
        }
        protos = protosHarmed();
        // Freeze where the worker can vouch for every function, and a
        // failed write will be seen; walk otherwise.
        const freezing = changed.length === 0 && !protos && unprovable === null && (await watching);
        if (freezing) {
          quickRecords = new Map([...loadedRoots.keys()].map((v) => [v, quickRecord(v, true)]));
          exportsMode = "frozen";
          plainReads = true;
        }
        for (const v of loadedRoots.keys()) {
          if (freezing && quickRecords.get(v).soft !== true) {
            // Frozen through and through: there is nothing the walk at
            // the end of the build could find changed.
            loadRecords.delete(v);
            continue;
          }
          // Freezing changes what the record says of each property.
          loadRecords.set(v, freezing ? recheckRecord(v, true) : now.get(v));
        }
        if (!freezing) {
          const take = () => (quickRecords = new Map([...loadedRoots.keys()].map((v) => [v, quickRecord(v)])));
          // It runs none of the site's code where the data has no getter:
          // it can be taken while Brrrty reads the reply.
          if (getterKeys.size === 0) afterReply = take;
          else take();
        }
      } else if (req.plain === true) {
        // As the first run read its lists and items.
        if (unprovable === null && (await watching)) plainReads = true;
        else redo("the replay check can't watch for failed writes as the build did");
      }
      // Nothing is frozen and no file runs as strict that wasn't written
      // so: there is nothing for the watcher to see, and every stop at an
      // exception costs.
      if (exportsMode !== "frozen" && !plainReads && strictified.size === 0) {
        await watching;
        noStrictify = true;
        stopWatcher();
      }
      if (process.env.BRRRTY_JS_TRACE) process.stderr.write(`note: ${strictified.size} files run as strict (${replaying ? "replay" : "worker"})\n`);
      loadHandles = handles.length;
      if (req.compares === true) noteBeforeRenders();
      beginImages();
      return { ok: null, handles: handles.length, changed, protos, protoFile, exports: exportsMode, walks: unprovable };
    }
    case "loadsChanged": {
      // The global data files have loaded: their values as 11ty's pages
      // will see them, where one file changed another's.
      const out = [];
      for (const [v, file] of loadedRoots) {
        const was = loadRecords.get(v);
        const isFlat = was instanceof FlatRecord;
        if (isFlat && was.holds()) continue;
        const now = recheckRecord(v);
        // A root that crossed before a too large one marked a function they
        // share crosses again, without it.
        if (!sameRecord(now, isFlat ? completeAtLoad(v, was) : was) || (anySurface && !surfaceRoots.has(v) && now.some((x) => uncheckable.has(x)))) {
          loadRecords.set(v, now);
          out.push({ path: file, value: v });
        }
      }
      return { okText: JSON.stringify(asData(() => encodeValue(out, register))) };
    }
    case "exportsFinal": {
      if (overScopes.length > 0) await findKept();
      if (process.env.BRRRTY_JS_TRACE && !replaying && scopesEnded > 0) {
        process.stderr.write(`note: ${looks} garbage collections to look for lists that ${scopesEnded} renders left\n`);
      }
      if (process.env.BRRRTY_JS_TRACE && !replaying) {
        if (pageSteps.atOnce + pageSteps.waited > 0) process.stderr.write(`note: ${pageSteps.atOnce} steps of pages with computed data were answered at once, ${pageSteps.waited} waited\n`);
        if (provenCalls > 0) process.stderr.write(`note: ${provenCalls} calls of proven functions were answered at once\n`);
        if (rawReplies > 0) process.stderr.write(`note: ${rawReplies} results came back as they are\n`);
        process.stderr.write(`note: the data files' values were walked ${walkedCount} times for ${calledCount} calls\n`);
        process.stderr.write(`note: complete records of values went over ${recordedParts} lists and objects\n`);
        if (callsSince > 0) process.stderr.write(`note: the walks took ${Math.round(walkMs)} ms of the ${Math.round(rawNow() - callsSince)} ms since the first call\n`);
        process.stderr.write(`note: the built-in prototypes were compared ${comparedCount} times for ${calledCount} calls\n`);
        if (callsSince > 0) {
          const us = (ms) => Math.ceil(ms * 1000);
          process.stderr.write(`note: comparing them took ${us(compareMs)} us, ${us(longestCompare)} us at most at once, of the ${us(rawNow() - callsSince)} us since the first call\n`);
        }
        process.stderr.write(`note: ${refusalCount} reads were refused and their calls repeated\n`);
        process.stderr.write(`note: ${heldRead} large values of other pages were read\n`);
        process.stderr.write(`note: the site's functions read ${readMeter.n} properties of the site's data\n`);
        process.stderr.write(`note: ${lastData.again} of them were the \`data\` of the item whose \`data\` was read last\n`);
        if (givenComparisons > 0) process.stderr.write(`note: what pages were given was compared: ${givenCompared} values in ${givenComparisons} goes\n`);
        if (navigationHits > 0) process.stderr.write(`note: eleventyNavigation gave what it gave before for ${navigationHits} calls\n`);
      }
      checkWatcher();
      // The watcher must still be there: one more write it has to see.
      if (watcher !== null && again === null && (exportsMode === "frozen" || strictified.size > 0)) {
        const before = Atomics.load(watcher.flags, 0);
        try {
          WATCHED_SAMPLE.a = 2;
        } catch {
          // As it should.
        }
        if (Atomics.load(watcher.flags, 0) !== before + 1) {
          redo("the thread that watches for failed writes stopped");
        } else {
          watcher.seen = before + 1;
          watcher.strictSeen = Atomics.load(watcher.flags, 2);
        }
      }
      if (nodeModule.wrap("X") !== WRAP_SAMPLE && (exportsMode === "frozen" || strictified.size > 0)) {
        redo("the site's code changes how Node wraps CommonJS modules");
      }
      if (again !== null) return askAgain();
      {
        const late = lateWrite();
        if (late) return { refused: late.refused, impure: true };
        if (handedMapChanged()) {
          return { refused: "a function that was given data with a Map changes the Map after it returns, which 11ty's pages then show; Brrrty can't follow that", impure: true };
        }
      }
      if (strayFilter !== null) return { refused: strayFilter, impure: true };
      checkTimeZone(() => "the site's code");
      checkJson(() => "the site's code");
      checkLuxon(() => "the site's code", true);
      if (exportChange === null && quickRecords !== null) walkData(false);
      if (exportChange !== null) return { refused: exportChange, impure: true };
      if (quickRecords === null) return { ok: imagesHeld() };
      // What that walk can't see.
      for (const [v, file] of loadedRoots) {
        if (!loadRecords.has(v)) continue;
        if (!rootUnchanged(v)) {
          return {
            refused: `a function from the data changes the data ${relFile(file)} gives (a property it defines, or one with a symbol key), which 11ty's templates then show changed; Brrrty's templates show the data as it loaded, so the pages would differ`,
            impure: true,
          };
        }
      }
      if (protosHarmed()) {
        return { refused: protosChanged(uncompared.calls.length ? whoChanged(uncompared, "a function the pages call") : "a function from the data"), impure: true };
      }
      if (addedMembers.size === 0) return { ok: imagesHeld() };
      // Rust has the text of the templates it loaded and the files the site's code did; what else
      // ran is here.
      for (const [name, label] of addedMembers) {
        const ran = ranTexts.find((t) => usesName(t.text, name));
        if (ran) return { refused: addedMemberUsed(label, ran.where, name), impure: true };
        const used = virtualTemplates.find((t) => usesName(t.content, name));
        if (used) return { refused: addedMemberUsed(label, `the virtual template ${used.inputPath}`, name), impure: true };
      }
      return { okText: JSON.stringify(encodeValue({ images: imagesHeld(), added: [...addedMembers] }, register)) };
    }
    case "isPure":
      if (req.settle === true) {
        settleCode();
        return { ok: null };
      }
      if (req.safeStrings === true) return { ok: safeStringIsPlain() };
      if (req.print === true || req.datedPrint === true) return { ok: printOf(getHandle(req.handle), req.datedPrint === true) };
      if (req.onlyJson === true) return { ok: onlyGivesJson(getHandle(req.handle)) };
      if (req.tree === true) return { ok: plainTree(getHandle(req.handle)) };
      if (req.transform !== true && isDeclaredPure(getHandle(req.handle))) return { ok: "declared" };
      // A transform is asked about for the order check, by the function under Brrrty's wrapper.
      if (req.ofCtx === true) return { ok: readsOfCtx(getHandle(req.handle)) };
      if (req.ofThis === true) {
        const reads = repeatable(getHandle(req.handle));
        // (An object crosses as its entries.)
        return { ok: reads === null || Array.isArray(reads) ? reads : { $o: Object.entries(reads) } };
      }
      // A transform runs once a page: there are no calls to save, and the check runs it again.
      if (req.transform === true) {
        const own = getHandle(req.handle).brrrtyUserFn ?? getHandle(req.handle);
        return { ok: isPureFunction(own) === true && !keepsFiles(own) };
      }
      if (isPureFunction(getHandle(req.handle), req.prove === true) === UNPROVEN) return { ok: UNPROVEN };
      if (takesDates(getHandle(req.handle))) return { ok: "dates" };
      if (looksUpVariable(getHandle(req.handle))) return { ok: "lookup" };
      return { ok: isPureFunction(getHandle(req.handle)) };
    case "startsApart":
      return { okText: JSON.stringify(await startsApart(req.handles)) };
    case "describe":
      return { ok: describeFn(getHandle(req.handle)) };
    case "placeOf":
      return { ok: placeText(refusers[req.refuser]) };
    case "feedCalls": {
      globalFeed = new Map(Object.entries(req.values || {}).map(([kind, list]) => [kind, feedOf(list)]));
      return { ok: null };
    }
    case "feedClock": {
      // A replay check's worker: it compares replies; the first run
      // already watched the data files' values.
      replaying = true;
      S().clockFeed = feedOf(req.values || []);
      return { ok: null };
    }
    case "pageOpen":
      return pageOpen(req);
    case "pageVars":
    case "pageCall":
      return pageFunction(req);
    case "together":
      return together(req);
    // One of Brrrty's own templates looked at a property a call set on an item.
    case "dropSeen": {
      dropSeen(req.why);
      return { okText: "null" };
    }
    case "noted":
      return { ok: await notedNow(req.of) };
    case "unsureAfter":
      return { ok: unsureAfter(req.of) };
    case "unsteadyLists":
      return { ok: withUnsteadyLists(req.renders) };
    case "returnedChanged":
      return returnedChanged();
    case "keptListsChange": {
      const lists = listsOfCalls();
      const changed = reliedChanged();
      const relied = changed && `the file ${relFile(changed)} changed after a function had read and kept it`;
      const unchecked = needsCheckFor() ?? (configChecked === null ? undefined : relied);
      // The pages' calls are over: what the `eleventy.after` handlers run is no page's.
      configChecked = null;
      uncheckedCall = null;
      listsChecked = null;
      otherList = null;
      return {
        ok: keptListChanged() || withUnsteadyLists(req.renders).length > 0,
        unchecked,
        relied,
        called: [...configCalled],
        lists,
      };
    }
    case "pageSet":
      return pageSet(req);
    case "templateSetup": {
      filterNames = (req.filters || []).map(String);
      templateSetupDone = true;
      builtInPathPrefix = String(req.pathPrefix ?? "/");
      hostFilters = null; // a config-time `getFilter` call may have cached the table before this
      nodeFilters = new Map((req.node || []).map(([n, h]) => [String(n), getHandle(h)]));
      setTwins((req.twins || []).map(String), String(req.pathPrefix ?? "/"));
      bundleThis = new Set((req.bundles || []).map(String));
      bundleGets = customConfig?.getShortcodes?.() ?? {};
      return { ok: null };
    }
    case "markdownSetup":
      try {
        getHandle(req.handle).library();
      } catch {
        // Each page that renders Markdown says so.
      }
      return { ok: null };
    case "templateLoad":
      return loadTemplate(req);
    case "preload": {
      // The replay check: run the module code of these templates and data
      // files now, in this order (each handed the clock and random values
      // it read the first time), as 11ty runs each when its file finishes
      // loading. Their loads then take what this made.
      const consumed = [];
      for (const item of req.items || []) {
        const saved = S().clockFeed;
        const feed = feedOf(Array.isArray(item.feed) ? item.feed : []);
        S().clockFeed = feed;
        try {
          if (item.kind === "template" && item.custom !== undefined) {
            // A custom template's file is not a module: its load makes it, unless it aliases
            // `11ty.js`: then the file is a module, run now like any template's.
            if (isJsAlias(customExtensions.get(item.custom))) {
              const p = makeTemplate(item.path);
              p.catch(() => {});
              aliasMades.set(item.path, p);
              try {
                await p;
              } catch {
                // Its load reports it.
              }
            }
          } else if (item.kind === "template") {
            try {
              preloaded.set(item.path, { made: await makeTemplate(item.path) });
            } catch (e) {
              preloaded.set(item.path, { error: e });
            }
          } else if (fs.existsSync(item.path)) {
            try {
              await dynamicImportAbsolutePath(item.path, dataType(item.path));
            } catch {
              // Its load reports it.
            }
          }
        } finally {
          consumed.push(feed.taken);
          S().clockFeed = saved;
        }
      }
      return { ok: null, consumed };
    }
    case "render": {
      const t = templates[req.template];
      if (!t) throw new Error(`no template ${req.template}`);
      const data = fromWire(req.data);
      setTraps(data, req.traps);
      const first = req.first === undefined ? undefined : fromWire(req.first);
      return renderTemplate(t, data, first, req.follows === true, req.left);
    }
    case "renderString": {
      // An `eleventyComputed` string of a custom extension's page: its `compile`, once per
      // extension, file and string.
      // `file`: it is a file of that extension, for `renderFile`.
      const key = JSON.stringify([req.ext, req.path, req.content, req.off === true, req.permalink === true, req.file === true]);
      let t = customStrings.get(key);
      if (!t) {
        const inst = req.permalink === true ? customPermalinkInstance(req.ext, req.path, req.off === true ? false : req.content) : customInstance(req.ext, req.path, req.content, false, req.file === true);
        t = { inst, layout: false, pageSet: false };
        customStrings.set(key, t);
      }
      S().slot = stringSlot(t);
      const data = fromWire(req.data);
      for (const [k, why] of req.traps || []) trapKey(data, k, why);
      // A copy of the data (`{ ...d }`) reads every key and never looks inside, so
      // `collections` refuses on use, not on the key read.
      const held = Object.getOwnPropertyDescriptor(data, "collections");
      if (held && held.get && trapWhys.has(held.get)) trapOnUse(data, "collections", trapWhys.get(held.get));
      return renderTemplate(t, data, undefined);
    }
    case "resetDefs":
      // The replay check: a call changed a kept value, so Brrrty sends
      // every definition again.
      dropPersistent();
      return { ok: null };
    case "reads":
      return { ok: allReads() };
    case "loaded":
      return { ok: allLoaded() };
    case "info":
      return { ok: { loadHooks } };
    default:
      return { protocol: `unknown request ${JSON.stringify(req.op)}` };
  }
}

// The lines read and not yet run, from `nextLine` on, and how many they are.
let lines = [];
let nextLine = 0;
let queued = 0;
// Whether a line is running, or the next one's turn is set.
let running = false;

//
// Requests start in the order they came. A page's step in the calls phase (a function of the
// data, a render) runs beside the others: 11ty renders every page at once, so a function that
// awaits real work (an image written to disk) overlaps across pages there, and one worker that
// ran them one after another would be slower than 11ty. Such a request keeps its own state
// (`freshState`), and the next starts when it first waits. The requests that change what
// they read (a load, a definition of shared values, the end of the calls) wait for those
// running to finish first. `isPure` and `placeOf` change nothing and read only a function's source,
// and Brrrty holds every page's calls until they are answered, so they don't wait either.
//
// A reply goes out as soon as its request is done, whatever came before it: Brrrty finds whose
// it is by its id, and a page waiting for a quick call must not wait for the images of another.
// The requests of one ticket run one after another, so their replies are in order.
const OVERLAPS = new Set(["call", "chain", "pageCall", "pageVars", "render", "renderString", "pageOpen", "pageSet", "pageClose", "isPure", "placeOf", "renderOver"]);
// Quick, no reply, and they leave what a running call reads alone: they don't wait.
const LIGHT = new Set(["def", "held", "own", "link", "content"]);
// The replay check runs the calls one after another, so each reads the clock and random values
// the first run gave it.
const SERIAL = REPLAY_ROLE;
const flying = new Set();
// The steps of pages answered in the turn they were read, and those that ran beside other requests,
// behind a chain of promises (`BRRRTY_JS_TRACE`).
const pageSteps = { atOnce: 0, waited: 0 };
// The last overlapped request of each ticket.
const tickets = new Map();

function flush() {
  // Whatever the requests so far left unsent (they had no reply, or threw).
  if (queued === 0 && held.length) out("");
}

function handleLine(line) {
  queued += 1;
  lines.push(line);
  if (running) return;
  running = true;
  realNextTick(runNext);
}

// A line that brings a value to hold as text: the text isn't read.
const HELD_LINE = /^\{"op":"held","key":(\d+),"v":/;

// The replay check needs nothing more (`Worker::over`): the lines not yet run are left out. What
// runs goes on to its end, as it may be writing a file.
function leaveOut() {
  lines = [];
  nextLine = 0;
  queued = 0;
}

// The replay check sends its requests ahead of their replies. Those that never wait would run one
// after another without a look at stdin, where Brrrty may say that they are of no use any more. So
// from time to time Node takes a turn between two of them, as the build's own does after each.
const TURN_MS = 20;
let turnedAt = 0;
function turnIsDue() {
  return REPLAY_ROLE && rawNow() - turnedAt > TURN_MS;
}
function takeTurn() {
  realSetImmediate(() => {
    turnedAt = rawNow();
    runNext();
  });
}

// Runs the next line. Each has a turn of its own, after everything the one before it left ready
// to run has run: a request that runs beside others has then started.
function runNext() {
  if (nextLine === lines.length) {
    lines = [];
    nextLine = 0;
    running = false;
    return;
  }
  if (turnIsDue()) {
    takeTurn();
    return;
  }
  lastData.item = null;
  const line = lines[nextLine];
  lines[nextLine++] = undefined;
  queued -= 1;
  let req;
  try {
    const held = HELD_LINE.exec(line);
    req = held === null ? JSON.parse(line) : { op: "held", key: +held[1], text: line.slice(held[0].length, -1) };
  } catch {
    // Left undefined: handleRequest says so.
  }
  if (isQuick(req)) {
    quickCall(req, () => realNextTick(runNext));
    return;
  }
  // It may wait on something, and what is held with it.
  armHeld();
  runLine(req).then(() => realNextTick(runNext));
}

// The requests Brrrty sent together (one ticket) run one after another, as a later one
// may read what an earlier one set; so do the ones that name no ticket.
// A page's steps do too, whichever ticket they came in.
function orderKeys(req) {
  return req.page === undefined ? [req.t ?? null] : [req.t ?? null, `page ${req.page}`];
}

// Lets `p`, a request that waits, run beside the ones after it.
function fly(keys, p) {
  const flight = p
    .catch((e) => process.stderr.write(`brrrty worker: ${(e && e.stack) || e}\n`))
    .finally(() => {
      flying.delete(flight);
      for (const k of keys) if (tickets.get(k) === flight) tickets.delete(k);
      flush();
    });
  for (const k of keys) tickets.set(k, flight);
  flying.add(flight);
}

async function runLine(req) {
  const op = req !== null && typeof req === "object" ? req.op : undefined;
  if (!SERIAL && clockPhase === "calls" && OVERLAPS.has(op) && again === null) {
    if (PAGE_STEPS.has(op)) pageSteps.waited++;
    const keys = orderKeys(req);
    fly(keys, handleRequest(req, Promise.all(keys.map((k) => tickets.get(k)))));
    flush();
    return;
  }
  try {
    if (!LIGHT.has(op)) await Promise.all([...flying]);
    await handleRequest(req);
  } finally {
    flush();
  }
}

// A page's call of a filter or shortcode, or a step of a page with computed data, with nothing of
// its ticket or its page before it to wait for.
const QUICK = new Set(["call", "renderOver", "pageCall", "pageVars", "pageOpen", "pageSet"]);
function isQuick(req) {
  return (
    !SERIAL && clockPhase === "calls" && again === null && ownTimers !== Infinity && defProblem === null &&
    req !== null && typeof req === "object" && QUICK.has(req.op) && !tickets.has(req.t ?? null) &&
    (req.page === undefined || (!tickets.has(`page ${req.page}`) && (req.t === undefined || req.t !== brokenTicket) && !lookIsDue()))
  );
}

// Calls `then` once every promise step ready to run has, and those they lead to: a tick set from a
// promise step comes after all of them, where one set from a tick would come before.
function drained(then) {
  Promise.resolve().then(() => realNextTick(then));
}

// `handleRequest` for such a request, without a wait where the function gives nothing to wait for:
// most calls take less time than the promises around them did. `next` starts the next line.
//
// 11ty doesn't wait for a filter, but awaits each function of a page's data: what one leaves ready
// to run has run before its reply is looked at, and before the next.
function quickCall(req, next) {
  if (!PAGE_STEPS.has(req.op)) {
    quickly(() => startQuick(req)?.());
    next();
    return;
  }
  pageSteps.atOnce++;
  let end;
  quickly(() => (end = startQuick(req)));
  drained(() => {
    quickly(() => end?.());
    next();
  });
}

function quickly(run) {
  quick = true;
  try {
    run();
  } catch (e) {
    process.stderr.write(`brrrty worker: ${(e && e.stack) || e}\n`);
  } finally {
    quick = false;
    flush();
  }
}

// By function that may read the clock, how many more of its calls through `provenCall` did than didn't.
const clockReads = new WeakMap();
const MOST_CLOCK_READS = 8;

// How many calls `provenCall` answered (`BRRRTY_JS_TRACE`).
let provenCalls = 0;
// Thrown where a proven function gives a function.
const NOT_PLAIN = new Error("gives a function");
const refuseFunctions = () => {
  throw NOT_PLAIN;
};

// Answers a call of a function proven to use only its arguments (`isPureFunction`), which Brrrty
// says are plain values. Such a call reads and changes nothing else, so nothing has to be looked at
// before or after it, which for a small function costs many times what it does itself. False where
// that isn't all there is to it, or the function throws: it is then called as any other, which for
// such a function is the same as if this call had not been.
function provenCall(req) {
  if (req.computed === true || writesFollowed) return false;
  if (req.t !== undefined && req.t === staleTicket) return false;
  // What something left running did is found before the next call.
  if (baseState.wrote || baseState.writes.size > 0 || baseState.touchedDates.size > 0 || lateMapUse !== null) return false;
  const fn = handles[req.handle];
  if (isPureFunction(fn) !== true || keepsFiles(fn)) return false;
  // `callFunction` says this of one whose text has the word `this`, if only in a comment. The order
  // check may make the call there.
  if (mayReadPageDate(fn)) return false;
  // No order check makes the call again.
  const once = req.madeOnce === true;
  const args = [];
  let shared = false;
  for (const a of req.args) {
    if (a === null || typeof a !== "object") {
      args.push(a);
      continue;
    }
    // Made for this call, and a function proven for dates neither changes nor keeps it.
    if (once && !sentMayBeOld && typeof a.$d === "number" && takesDates(fn)) {
      args.push(new Date(a.$d));
      shared = true;
      continue;
    }
    // One sent with the call itself is read in place, and couldn't be read again.
    const v = typeof a.$R === "number" ? objectAt(a.$R) : undefined;
    if (v === undefined || !readsArgumentsOnly(fn)) return false;
    args.push(v);
    shared = true;
  }
  // (Each is made for this call. Brrrty asked `safeStringIsPlain`.)
  for (const i of req.safe ?? []) {
    if (typeof args[i] !== "string") return false;
    args[i] = new (siteSafeString())(args[i]);
    shared = true;
  }
  const timed = mayReadClock.has(fn);
  // (The reads of a load are noted elsewhere.)
  if (timed && (clockPhase !== "calls" || req.feed !== undefined || req.now !== undefined)) return false;
  // One that mostly reads it. The order check has to see every read, which takes the ordinary way.
  const tellsTime = timed && clockReads.get(fn) > MOST_CLOCK_READS;
  if (tellsTime && !once) return false;
  if (req.remembersDate === true) timeZoneCounts = true;
  noteCallWith(req.handle, fn, args, !shared);
  let text;
  let clock = null;
  if (timed) baseState.callClock = [];
  try {
    const given = timed && !tellsTime ? withWholeDates(() => fn.apply(undefined, args)) : fn.apply(undefined, args);
    const keep = (req.safeString ?? "keep") === "keep";
    // (As `runOnce` has it cross.)
    const safe = req.safeString === "refuse" ? undefined : safeStringText(given);
    // (`new SafeString(1)` is one without a text.)
    if (safe === undefined && given instanceof String) return false;
    if (safe === undefined) text = JSON.stringify(encodeValue(given, refuseFunctions, false, keep));
    else {
      const sent = encodeValue(safe, refuseFunctions);
      if (typeof sent !== "string") return false;
      text = JSON.stringify(keep ? { $s: sent } : sent);
    }
  } catch {
    return false;
  } finally {
    if (timed) {
      const reads = baseState.callClock;
      baseState.callClock = [];
      const more = (clockReads.get(fn) ?? 0) + (reads.length > 0 ? 1 : -1);
      clockReads.set(fn, Math.min(Math.max(0, more), MOST_CLOCK_READS + 1));
      if (reads.length > 0) {
        // It gives the time now. The order check makes such a call again with every time it read, and
        // `withWholeDates` left some out: made the ordinary way, it reads them all.
        if (!tellsTime) return false;
        // Brrrty doesn't remember the answer of a call that says it read the clock.
        clock = reads;
      }
    }
  }
  provenCalls++;
  frame(shared || clock !== null ? "r" : "s", req.id, { okText: text }, clock);
  checkTimeZone(() => describeFn(fn));
  return true;
}

// Runs the request. What ends it, or nothing when it ends by itself later.
function startQuick(req) {
  if (req.atOnce === true && provenCall(req)) return undefined;
  if (req.t !== undefined && req.t === staleTicket) {
    frame("r", req.id, { stale: true }, null);
    return undefined;
  }
  const run = beginRequest(req, true);
  let reply;
  try {
    reply = requestContext.run({ id: req.id, op: req.op, template: req.template, s: run.s }, () => quickReply(req));
  } catch (e) {
    reply = threwReply(req, e);
  }
  if (!utilTypes.isPromise(reply)) return () => endRequest(req, run, reply);
  quick = false;
  armHeld();
  fly(orderKeys(req), endLater(req, run, reply));
  return undefined;
}

async function endLater(req, run, reply) {
  try {
    reply = await untilSentBack(req, () => reply);
  } catch (e) {
    reply = threwReply(req, e);
  }
  endRequest(req, run, reply);
}

// 11ty's process lives until what a plugin started (an image written after the transform
// returned) has finished, so the build's last word waits for the same: no timer, file
// operation, immediate or image of sharp's still pending. Bounded, so a plugin that never stops
// can't hold the build.
const count = (kind) => process.getActiveResourcesInfo().filter((r) => r === kind).length;
// The timers the worker keeps for itself.
let ownTimers = Infinity;
async function settled() {
  const pending = new Set(["Immediate", "FSReqCallback", "FSReqPromise", "FSReqWrap"]);
  const until = Date.now() + 15000;
  // The wait's own timer is still listed while its callback runs.
  for (let own = ownTimers; ; own = ownTimers + 1) {
    const busy =
      encoding.now > 0 || count("Timeout") > own || process.getActiveResourcesInfo().some((r) => pending.has(r));
    if (!busy || Date.now() > until) return;
    await new Promise((r) => realSetTimeout(r, 10));
  }
}

// The reply of a request whose code threw `e`.
function failedReply(e) {
  if (e && e.brrrtyRefusal) return { refused: `a function ${e.brrrtyRefusal}` };
  if (e && e.brrrtyInvalid) return { invalid: toWellFormed(String(e.message)) };
  return { thrown: thrown(e) };
}

// `after`: what a request that runs beside others waits for; left out for one that runs alone.
async function handleRequest(req, after) {
  const overlapped = after !== undefined;
  if (overlapped) await after;
  if (ownTimers === Infinity) ownTimers = count("Timeout");
  {
    if (req === undefined) {
      frame("r", null, { protocol: "a request that isn't JSON" });
      return;
    }
    if (req.op === "bye") {
      await settled();
      lastWords.due = true;
      process.exit(0);
    }
    if (req.op === "def") {
      define(req);
      return;
    }
    if (req.op === "held") {
      heldTexts.set(req.key, req.text);
      return;
    }
    if (req.op === "own") {
      defineOwn(req);
      return;
    }
    if (req.op === "link") {
      setLinks(req);
      return;
    }
    if (req.op === "content") {
      fillContent(req);
      return;
    }
    if (req.op === "pageClose") {
      // Nothing to say: Brrrty doesn't wait for it.
      pages.delete(req.page);
      return;
    }
    if (again !== null) {
      // Nothing more is of use: Brrrty runs the build again, walking.
      frame("r", req.id, askAgain(), null);
      return;
    }
    if (req.t !== undefined && req.t === staleTicket) {
      frame("r", req.id, { stale: true }, null);
      return;
    }
    if (req.t !== undefined && req.t === brokenTicket && PAGE_STEPS.has(req.op)) {
      // A step of this page before it failed: 11ty stops the page there,
      // so the functions after it don't run.
      frame("r", req.id, { after: true }, null);
      return;
    }
    // While the watcher starts.
    // A worker started walking has nothing to look for.
    if (req.op === "configLoad" && process.env.BRRRTY_JS_TRACE) process.stderr.write(`note: Node and the worker were ready in ${Math.round(rawNow())} ms\n`);
    if ((req.op === "configLoad" || req.op === "lookAhead") && !walkOnly && !lookedAhead) {
      lookedAhead = true;
      const started = rawNow();
      lookAhead(req.path);
      if (process.env.BRRRTY_JS_TRACE) process.stderr.write(`note: looked ahead of the config in ${Math.round(rawNow() - started)} ms, ${parsedCount} parses\n`);
    }
    // Site code runs from here on: the watcher is up first, or isn't
    // coming.
    if (req.op === "load" || req.op === "configLoad" || req.op === "templateLoad" || req.op === "preload") await watching;
    let reply;
    const run = beginRequest(req, overlapped);
    try {
      if (defProblem !== null) {
        reply = { protocol: defProblem };
      } else {
        reply = await untilSentBack(req, () => requestContext.run({ id: req.id, op: req.op, template: req.template, s: run.s }, () => handle(req)));
      }
    } catch (e) {
      reply = threwReply(req, e);
    }
    if (again === null && lookIsDue()) await findKept();
    endRequest(req, run, reply);
    if (req.op === "configLoad" && req.keep && keepCompiled !== null) {
      const started = rawNow();
      keepCompiled();
      keepCompiled = null;
      if (process.env.BRRRTY_JS_TRACE) process.stderr.write(`note: what Node compiled was kept in ${Math.round(rawNow() - started)} ms\n`);
    }
  }
}

// The reply of a request that threw `e`, wherever it did.
function threwReply(req, e) {
  if (!(e instanceof Stale)) return failedReply(e);
  if (req.t !== undefined) staleTicket = req.t;
  return { stale: true };
}

// The state a request runs with, set up for it; `endRequest` ends it.
function beginRequest(req, overlapped) {
  // Computed data, transforms and the like run the site's code too (a call says so itself).
  if (req.op !== "call" && req.op !== "renderOver") codeRan++;
  // A call's clock and random reads, recorded, or handed back on a replay.
  const calling = clockPhase === "calls";
  const s = overlapped ? freshState() : baseState;
  if (calling) {
    s.callClock = [];
    s.clockFeed = Array.isArray(req.feed) ? feedOf(req.feed) : null;
    s.stoppedNow = typeof req.now === "number" ? req.now : null;
    s.stoppedReads = 0;
  }
  // A load's own reads, recorded with its reply, and handed back to it
  // alone when the replay check sends them.
  const loadStart = clockRecord.length;
  if (!calling) clockSeal = loadStart;
  const savedFeed = s.clockFeed;
  if (!calling && Array.isArray(req.feed)) s.clockFeed = feedOf(req.feed);
  s.turn = ++turns;
  s.inFunction = false;
  s.mentionedMade = false;
  s.unproven = req.unproven === true;
  s.highlighted = null;
  s.stateFree = false;
  s.imagePass = false;
  s.imageOnly = false;
  s.imageMisses = null;
  s.slot = undefined;
  s.pageOwner = null;
  s.reached = new WeakSet();
  s.gone = Array.isArray(req.gone) ? new Set(req.gone) : null;
  if (sentMayBeOld) {
    s.handed = new WeakSet();
    s.refusedInCall = null;
  }
  activeIds.add(req.id);
  return { s, calling, overlapped, loadStart, savedFeed, sent: false };
}

// Sends the reply of a request and looks at what it left.
const gaveValue = (reply) => reply.okText !== undefined || reply.rawText !== undefined;

// Brrrty waits for it, so whatever fails before the reply is sent is the reply.
function endRequest(req, run, reply) {
  try {
    finishRequest(req, run, reply);
  } catch (e) {
    if (run.sent) throw e;
    frame("r", req.id, { protocol: `it failed at the end of \`${req.op}\`: ${(e && e.stack) || e}` }, null);
  }
}

function finishRequest(req, run, reply) {
  const { s, calling, overlapped, loadStart, savedFeed } = run;
  if (req.op !== "call" && req.op !== "renderOver") codeRan++;
  if (watcher !== null) checkWatcher();
  checkStackHook();
  if (again !== null) reply = askAgain();
  else if ((uncheckedCall !== null || otherList !== null) && calling) reply.unchecked = needsCheckFor();
  const { lost, onto } = s;
  s.lost = null;
  s.onto = null;
  const changed = lost?.changedLists?.();
  if (changed?.length) reply.changedLists = changed;
  reply = tellWrites(reply, lost, onto);
  if (lost !== null && lost.log.length && !gaveValue(reply)) {
    // The writes are on the worker's items, and Brrrty hasn't them: it sends the items again.
    refusedChange();
    dropPersistent();
    reply.dropShared = true;
    if (!lost.withheld) itemsMayBeOld = true;
  }
  if (req.t !== undefined && PAGE_STEPS.has(req.op) && (reply.thrown !== undefined || reply.refused !== undefined || reply.invalid !== undefined)) {
    brokenTicket = req.t;
  }
  // A replay runs no refused call, so its values lack nothing and it has no such refusal to compare.
  if (reply.refused !== undefined && s.refusedInCall === READS_KEPT) reply.readsKept = true;
  if (s.unproven) reply.unproven = true;
  if (s.highlighted !== null && (s.highlighted.loaded || s.highlighted.asked || s.highlighted.needs !== undefined || s.highlighted.steps !== undefined)) reply.highlighted = s.highlighted;
  let clock = null;
  if (calling) {
    s.clockFeed = null;
    s.stoppedNow = null;
    clock = s.callClock;
    s.callClock = [];
  } else {
    if (Array.isArray(req.feed)) s.clockFeed = savedFeed;
    if (clockRecord.length > loadStart && req.op !== "callsBegin") clock = clockRecord.slice(loadStart);
    clockSeal = clockRecord.length;
  }
  activeIds.delete(req.id);
  if (s.refuser !== null) {
    if (reply.refused !== undefined) reply.refuser = s.refuser;
    s.refuser = null;
  }
  const { contentTraps, runner } = s;
  s.contentTraps = [];
  s.runner = false;
  if (s.itemReadIds.size || s.itemTrapIds.size) {
    const caught = new Map();
    for (const { id, caughtBy } of contentTraps) if (caughtBy !== null) caught.set(id, caughtBy);
    // A read that went on to throw has 11ty stop the page, whatever another one caught.
    for (const { id, caughtBy } of contentTraps) if (caughtBy === null) caught.delete(id);
    if (caught.size) reply.caught = [...caught];
    if (runner && contentTraps.length) reply.runner = true;
    if (s.itemReadIds.size) reply.itemReads = [...s.itemReadIds];
    if (s.itemTrapIds.size) reply.itemTraps = [...s.itemTrapIds];
    s.itemReadIds.clear();
    s.itemTrapIds.clear();
  }
  if (s.itemKeys.size) {
    reply.itemKeys = [...s.itemKeys].filter((k) => typeof k === "string");
    s.itemKeys.clear();
  }
  if (s.varKeys.size) {
    reply.varKeys = [...s.varKeys].filter((k) => typeof k === "string");
    s.varKeys.clear();
  }
  if (newlyKept.length) {
    // A replay's too: it makes the calls in 11ty's order, where one may read what the build's own
    // calls hadn't kept yet.
    reply.keptWrites = newlyKept;
    newlyKept = [];
  }
  if (newlyHeld.length) {
    if (!REPLAY_ROLE) reply.held = newlyHeld;
    newlyHeld = [];
  }
  if (newlyDropped.length) {
    if (!REPLAY_ROLE) reply.itemWrites = newlyDropped;
    newlyDropped = [];
  }
  if (newlyKeptOnPage.length) {
    if (!REPLAY_ROLE) reply.pageWrites = newlyKeptOnPage;
    newlyKeptOnPage = [];
  }
  // Only a plain result: what the proof says is about the function's own text, not a throw, a
  // refusal, or a clock, random value or item the call turned out to read.
  const stateFree = s.stateFree && gaveValue(reply) && !clock?.length && reply.itemReads === undefined && reply.itemTraps === undefined;
  // Its queue reads the clock for a rate limit eleventy-img doesn't set: nothing it prints
  // follows the time.
  const imageOnly = s.imageOnly && gaveValue(reply) && reply.itemReads === undefined && reply.itemTraps === undefined;
  const kind = s.mentionedMade ? "f" : stateFree ? "s" : imageOnly ? "i" : "r";
  if (s.imageMisses !== null) {
    for (const p of s.imageMisses) countMiss(kind === "i" ? fileMisses.images : fileMisses.counts, p);
    s.imageMisses = null;
  }
  run.sent = true;
  frame(kind, req.id, reply, clock, req.op === "pageCall" ? req.handle : s.slot);
  if (afterReply !== null) {
    const after = afterReply;
    afterReply = null;
    after();
  }
  if (calling) checkImageOptions();
  // What the call changed, checked once its reply is on its way.
  // `together` isn't here: only a replay is sent it, and a replay doesn't look at the data.
  if (calling && (req.op === "call" || req.op === "pageCall" || req.op === "pageVars")) {
    const fn = typeof req.handle === "number" ? handles[req.handle] : undefined;
    checkAfterCall(() => (typeof fn === "function" ? describeFn(fn) : "a function from the data"), fn);
  }
  if (calling && req.op === "chain") {
    const fn = handles[req.handles[reply.at ?? 0]];
    checkAfterCall(() => describeFn(fn), fn);
  }
  if (calling && req.op === "renderString") {
    checkAfterCall(() => "a custom extension's compile", req.ext);
  }
  if (calling && req.op === "render") {
    checkAfterCall(() => (templates[req.template] ? describeRender(templates[req.template].inst) : "a JavaScript template"), templates[req.template]);
  }
  s.reached = new WeakSet();
  // What the request left running writes to the base state from here on.
  if (overlapped) {
    s.closed = true;
    if (s.wrote) baseState.wrote = true;
    for (const t of s.writes) baseState.writes.add(t);
    for (const [d, t] of s.touchedDates) if (!baseState.touchedDates.has(d)) baseState.touchedDates.set(d, t);
    for (const m of s.touchedMaps) baseState.touchedMaps.add(m);
  }
}

recordImageBuiltIns();
noteBuiltIns();

// Requests are lines of JSON on stdin. A definition can be many megabytes
// long, so the pieces of a line are kept as they come and joined once.
{
  let pieces = [];
  process.stdin.on("data", (chunk) => {
    heard++;
    if (!allWaiting(isGivenUp)) holdOn();
    let from = 0;
    for (;;) {
      const nl = chunk.indexOf(10, from);
      if (nl === -1) break;
      const tail = chunk.subarray(from, nl);
      const line = pieces.length ? Buffer.concat([...pieces, tail]).toString("utf8") : tail.toString("utf8");
      pieces = [];
      from = nl + 1;
      // An answer is for a request that is running: it doesn't queue.
      if (line.startsWith('{"op":"answer",')) takeLaterAnswer(line);
      else if (line === '{"op":"over"}') leaveOut();
      else if (line.length) handleLine(line);
    }
    if (from < chunk.length) pieces.push(from === 0 ? chunk : chunk.subarray(from));
  });
  process.stdin.on("end", () => settled().then(() => process.exit(0)));
}
