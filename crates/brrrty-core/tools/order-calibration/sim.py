"""FIFO microtask simulation of 11ty 3.1.8, or 4.x, loading template data (exact
structure from TemplateMap/Template/TemplateLayout/TemplateEngineManager).
The model and step counts are those of src/order.rs; keep them in step.

A process is a generator, run like an async function: spawning it runs it
at once up to its first yield. It yields
  ("hop", n)   continue n microtasks later
  ("await", p) await shared promise p itself: resume at settle + 1, or now + 1
  ("use", p)   await shared promise p through one async wrapper: resume at
               settle + 2 if p is pending, or now + 3 if it has settled
and its own promise settles when it returns.
"""
from collections import deque
import json
import os
import subprocess

def major():
    """The installed 11ty's major version (ELEVENTY_DIR)."""
    d = os.environ.get("ELEVENTY_DIR")
    if not d:
        return 3
    with open(os.path.join(d, "package.json")) as f:
        return int(json.load(f)["version"].split(".")[0])


def node_major():
    """The major of the `node` that runs 11ty here."""
    out = subprocess.run(["node", "--version"], capture_output=True, text=True, check=True)
    return int(out.stdout.lstrip("v").split(".")[0])


NODE_22 = major() == 3 and node_major() == 22

# Microtasks: engine load per language; how much sooner an engine only a layout
# asks for loads; engine -> layout.getData() call; engine -> end
# with no layout; layout data -> end; what reading a file's dates adds (None: it
# waits for the disk, so the page comes last). Same as `Timing` in src/order.rs.
if major() >= 4:
    # Node 24; on Node 26 every engine takes 10.
    E = {"liquid": 12, "html": 23, "njk": 27, "md": 27, "js": 25}
    JS_FM_AFTER, JS_FILE, JS_IMPORT = 29, 11, 2
    LATE_SAVING, T_LAYOUT, T_PLAIN, T_AFTER, FILE_DATE = 2, 13, 27, 14, 2
elif NODE_22:
    E = {"liquid": 11, "html": 27, "njk": 24, "md": 44, "js": 33}
    JS_FM_AFTER, JS_FILE, JS_IMPORT = 32, 14, 8
    LATE_SAVING, T_LAYOUT, T_PLAIN, T_AFTER, FILE_DATE = 0, 13, 19, 6, None
else:
    E = {"liquid": 10, "html": 17, "njk": 17, "md": 25, "js": 21}
    JS_FM_AFTER, JS_FILE, JS_IMPORT = 29, 11, 2
    LATE_SAVING, T_LAYOUT, T_PLAIN, T_AFTER, FILE_DATE = 0, 13, 19, 6, None
# `import("./Custom.js")`, which the engines of all config extensions share
# (`gen_site.py ext`), and how much sooner a page of an extension with
# `useLayouts: false` is added: `Timing` in src/order.rs. EXT_COST tries others.
EXT_COST = int(os.environ.get("EXT_COST", "21" if major() >= 4 else "25" if NODE_22 else "15"))
NO_LAYOUTS = 1 if major() >= 4 else 0
# A layout file's engine -> its front matter: FRONT_MATTER in src/order.rs.
FM_AFTER = 10
JS_TO_IMPORT = 6
# More steps than all else takes: a layout that waits for a timer or a file (`js+wait`) loads later.
OUTSIDE = 5000
# The same for a JavaScript layout (JS_FM_AFTER, `js_front_matter` there), and what a module it
# imports adds (JS_IMPORT). Brrrty doesn't count on the latter: it depends on what that imports.


class Promise:
    __slots__ = ("done", "subs")

    def __init__(self):
        self.done = False
        self.subs = []


class Sim:
    def __init__(self):
        self.q = deque()
        self.now = 0

    def later(self, n, fn):
        """run fn n microtasks from now (n >= 1), as a chain of jobs."""
        if n == 1:
            self.q.append((self.now + 1, fn))
        else:
            self.q.append((self.now + 1, lambda: self.later(n - 1, fn)))

    def spawn(self, g):
        p = Promise()
        self.advance(g, p)
        return p

    def advance(self, g, p):
        try:
            ins = next(g)
        except StopIteration:
            p.done = True
            subs, p.subs = p.subs, []
            for fn in subs:
                self.q.append((self.now + 1, fn))
            return
        if ins[0] == "hop":
            self.later(ins[1], lambda: self.advance(g, p))
        else:
            sp = ins[1]
            resume = lambda: self.advance(g, p)
            if ins[0] == "await":
                # a promise awaited as it is: resume one microtask after it settles
                if sp.done:
                    self.later(1, resume)
                else:
                    sp.subs.append(resume)
                return
            # thenable job one microtask later subscribes the wrapper
            def thenable():
                if sp.done:
                    # reaction job, then the wrapper settles, then resume
                    self.later(2, resume)
                else:
                    # reaction when sp settles (+1), wrapper settles, resume (+1)
                    sp.subs.append(lambda: self.later(1, resume))
            self.later(1, thenable)

    def run(self):
        while self.q:
            gen, fn = self.q.popleft()
            self.now = gen
            fn()


def waits(t, layouts):
    """Whether the page's date is read asynchronously (`t["date"]`: "known",
    "file" for the file's times, or "git"), or a layout of it waits as it loads."""
    name = t["layout"]
    while name in layouts:
        _, ext, name = layouts[name]
        if ext == "js+wait":
            return True
    date = t.get("date", "known")
    return date == "git" or (date == "file" and not FILE_DATE)


def simulate(templates, layouts, input_dir="."):
    """templates: dicts with path, ext, order (barrier order), layout (the
    spelled key, or None).
    layouts: spelled key -> (normalized key, file ext, parent spelled key or None).
    Returns [(gen, path)] in completion order."""
    sim = Sim()
    eng, fm, mp, data, custom, imported = {}, {}, {}, {}, {}, {}
    done = []
    cache = {}
    insts = []

    def join(key):
        return key if input_dir in (".", "./", "") else input_dir.rstrip("/") + "/" + key

    def get_template(spelled):
        """TemplateLayout.getTemplate with LayoutCache: an instance per new
        full key, registered under its full key and normalized key."""
        fk = join(spelled)
        if fk in cache:
            return cache[fk]
        norm, ext, parent = layouts[spelled]
        i = len(insts)
        insts.append((ext, parent, norm))
        cache[fk] = i
        cache[norm] = i
        return i

    def shared(cache, key, make):
        if key not in cache:
            cache[key] = sim.spawn(make(key))
        return cache[key]

    def eng_proc(name):
        if name in E:
            # `now` is 0 until the templates' first calls are over.
            yield ("hop", E[name] - LATE_SAVING if sim.now > 0 else E[name])
        else:
            yield ("use", shared(custom, "class", custom_class_proc))
            yield ("hop", 1)

    def custom_class_proc(_):
        yield ("hop", EXT_COST - (LATE_SAVING if sim.now > 0 else 0))

    def fm_proc(i):
        ext, _, file = insts[i]
        if not ext.startswith("js"):
            yield ("use", shared(eng, ext, eng_proc))
            yield ("hop", FM_AFTER)
            return
        yield ("use", shared(eng, "js", eng_proc))
        yield ("hop", JS_TO_IMPORT)
        # 11ty keeps the import by its URL, which has the time in it: a layout named in two ways
        # is imported once, if both ask in the same millisecond.
        yield ("await", shared(imported, file, lambda _: import_proc(ext)))
        yield ("hop", JS_FM_AFTER - JS_TO_IMPORT - JS_FILE - 1)

    def import_proc(ext):
        yield ("hop", JS_FILE + (JS_IMPORT if ext == "js+import" else OUTSIDE if ext == "js+wait" else 0))

    def map_proc(i):
        while True:
            yield ("use", shared(fm, i, fm_proc))
            yield ("hop", 1)
            parent = insts[i][1]
            if parent is None:
                return
            i = get_template(parent)

    def data_proc(key):
        yield ("use", shared(mp, key, map_proc))

    def tmpl(t):
        yield ("use", shared(eng, t["ext"], eng_proc))
        if t["layout"] is not None:
            yield ("hop", T_LAYOUT)
            yield ("use", shared(data, get_template(t["layout"]), data_proc))
            yield ("hop", T_AFTER)
        else:
            yield ("hop", T_PLAIN - (NO_LAYOUTS if t["ext"] == "scss" else 0))
        if FILE_DATE and t.get("date") == "file":
            yield ("hop", FILE_DATE)
        done.append((sim.now, t["path"]))

    for t in sorted(templates, key=lambda t: t["order"]):
        sim.spawn(tmpl(t))
    sim.run()
    # A page that waits for the disk for its date finishes after every other
    # page, in the order it asked.
    undated = {t["path"] for t in templates if waits(t, layouts)}
    return [d for d in done if d[1] not in undated] + [d for d in done if d[1] in undated]
