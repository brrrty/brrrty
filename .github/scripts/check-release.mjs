#!/usr/bin/env node
// Holds a release's notes to what the release does (site/docs/stability.md):
//
//   node .github/scripts/check-release.mjs [--base REF]
//
// Since the tag before this version, every pull request labelled
// `output-change` is named by a "- Changes output: " line of the version's
// CHANGELOG.md section, every interface that is gone from the stability page
// by a "- Removed: " line, and a page a fixture newly refuses needs a
// "- Newly refused: " line. From 1.0 an interface only goes in a new major
// version.
//
// Run it on the release commit. It does nothing once the version's tag is on
// another commit. `--base` is for a pull request: it does nothing unless the
// version differs from the base's, and takes the pull requests from the base.
// It needs the history and tags, and `gh` to read labels.

import { execFileSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

const PAGE = 'site/docs/stability.md';
const STABILITY = 'crates/brrrty/tests/stability.rs';
const MANIFEST = 'crates/brrrty/Cargo.toml';

/** The page's lines under one `##` or `###` heading. */
function section(page, title) {
  const lines = page.split('\n');
  const start = lines.findIndex((l) => l.startsWith('#') && l.replace(/^#+/, '').trim() === title);
  if (start < 0) return [];
  const rest = lines.slice(start + 1);
  const end = rest.findIndex((l) => l.startsWith('#'));
  return end < 0 ? rest : rest.slice(0, end);
}

const spans = (text) => text.split('`').filter((_, i) => i % 2 === 1);

/** What kind of value each argument of a `config.x(...);` call is. */
function kinds(call) {
  const args = [''];
  let depth = 0;
  let quoted = false;
  let params = false;
  for (const c of call) {
    if (c === '"') quoted = !quoted;
    else if (!quoted) {
      if (c === '|') params = !params;
      else if ('([{'.includes(c)) depth += 1;
      else if (')]}'.includes(c)) depth -= 1;
      else if (c === ',' && depth === 0 && !params) {
        args.push('');
        continue;
      }
    }
    args[args.length - 1] += c;
  }
  const kind = (a) =>
    ({ '"': 'string', '#': 'map', '[': 'array', '|': 'closure', t: 'bool', f: 'bool' })[a[0]] ?? 'number';
  return args.map((a) => kind(a.trim())).join(', ');
}

/**
 * Every interface and supported version that the page lists, by name, and each
 * form of a config function that stability.rs calls.
 */
export function interfaces(page, stability) {
  const found = new Map();
  const add = (part, names) => {
    if (names.length === 0) throw new Error(`no ${part} found: has ${PAGE} or ${STABILITY} changed its layout?`);
    for (const name of names) found.set(name.replaceAll('`', ''), part);
  };
  const rows = section(page, 'Commands and flags').filter((l) => l.startsWith('| `'));
  add('commands', rows.flatMap((row) => {
    const [command, ...flags] = spans(row);
    return [`command ${command}`, ...flags.map((f) => `flag ${command} ${f}`)];
  }));
  add('exit codes', section(page, 'Exit codes')
    .map((l) => l.match(/^\| (\d[\d, ]*?) \| (.*?) \|/))
    .filter(Boolean)
    .map(([, code, meaning]) => `exit code ${code}: ${meaning}`));
  add('config functions', spans(section(page, 'Config functions').join('\n')).filter((s) => /^config\.[\w.]+$/.test(s)));
  add('JSON fields', section(page, 'JSON output').filter((l) => l.startsWith('- ')).flatMap((bullet) => {
    const [object, ...fields] = spans(bullet);
    return fields.map((f) => `JSON field ${object}.${f}`);
  }));
  const versions = section(page, 'Supported versions').join('\n');
  add('platforms', spans(versions).filter((s) => /^(linux|darwin|win32)-/.test(s)).map((p) => `platform ${p}`));
  add('Node floor', [...versions.matchAll(/Node (\d+) or later/g)].map((m) => `Node ${m[1]}`));
  add('config calls', [...stability.matchAll(/^(config\.[\w.]+)\((.*)\);$/gm)].map(([, name, args]) => `${name}(${kinds(args)})`));
  return found;
}

/** The names in `before` that `after` lacks, without the parts of one that is gone whole. */
function removed(before, after) {
  const gone = [...before.keys()].filter((name) => !after.has(name));
  const floor = Math.min(...[...after.keys()].map((n) => Number(n.match(/^Node (\d+)$/)?.[1] ?? Infinity)));
  return gone.filter((name) => {
    const flag = name.match(/^flag (\S+) /);
    if (flag) return !gone.includes(`command ${flag[1]}`);
    const form = name.match(/^(config\.[\w.]+)\(/);
    if (form) return !gone.includes(form[1]);
    const node = name.match(/^Node (\d+)$/);
    return !node || floor > Number(node[1]);
  });
}

/** The keys under `[refused]` in a `fixture.toml`. */
function refused(toml) {
  const table = toml.split(/^(?=\[)/m).find((t) => t.startsWith('[refused]')) ?? '';
  return [...table.matchAll(/^"([^"]+)"\s*=/gm)].map((m) => m[1]);
}

const parts = (version) => version.split('.').map(Number);
const compare = (a, b) => {
  const [x, y] = [parts(a), parts(b)];
  return x[0] - y[0] || x[1] - y[1] || x[2] - y[2];
};

/**
 * What is wrong with the release at `HEAD` of the repository in `root`, one
 * line each. `outputChange` says whether a pull request has the label.
 */
export function check({ root, base, outputChange }) {
  const git = (...args) =>
    execFileSync('git', args, { cwd: root, encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'pipe'] });
  const at = (commit, file) => {
    // Listed first, so that only a file that isn't there reads as `null`.
    if (git('ls-tree', commit, '--', file) === '') return null;
    return git('show', `${commit}:${file}`);
  };
  const versionAt = (commit) => {
    const version = at(commit, MANIFEST)?.match(/^version\s*=\s*"(\d+\.\d+\.\d+)"/m)?.[1];
    if (!version) throw new Error(`no version in ${MANIFEST} at ${commit}`);
    return version;
  };

  const version = versionAt('HEAD');
  if (base && versionAt(git('merge-base', base, 'HEAD').trim()) === version) return [];
  const tags = git('tag', '--list', 'v*').split('\n').filter((t) => /^v\d+\.\d+\.\d+$/.test(t));
  if (tags.includes(`v${version}`) && git('rev-parse', `v${version}^{commit}`) !== git('rev-parse', 'HEAD')) return [];
  const previous = tags
    .map((t) => t.slice(1))
    .filter((v) => compare(v, version) < 0)
    .sort(compare)
    .at(-1);
  if (!previous) throw new Error(`no tag before ${version}: are the tags fetched?`);
  const since = `v${previous}`;

  const problems = [];
  const changelog = at('HEAD', 'CHANGELOG.md') ?? '';
  const notes = changelog.split(/^(?=## )/m).find((s) => s.split(/\s+/)[1] === version);
  if (!notes) problems.push(`CHANGELOG.md has no section for ${version}`);
  // Each bullet, with the lines indented under it.
  const bullets = (notes ?? '').replace(/\n[ \t]+/g, ' ').split('\n').filter((l) => l.startsWith('- '));
  const marked = (mark) => bullets.filter((b) => b.startsWith(`- ${mark}: `));

  const subjects = git('log', '--first-parent', '--format=%s', `${since}..${base ?? 'HEAD'}`).split('\n').filter(Boolean).reverse();
  for (const subject of subjects) {
    const number = subject.match(/^Merge pull request #(\d+) |\(#(\d+)\)$/);
    if (!number) {
      problems.push(`no pull request number in the subject of: ${subject}`);
      continue;
    }
    const pr = Number(number[1] ?? number[2]);
    if (outputChange(pr) && !marked('Changes output').some((b) => new RegExp(`#${pr}(?!\\d)`).test(b))) {
      problems.push(`#${pr} is labelled output-change, and no "- Changes output: " line of ${version} names it`);
    }
  }

  const before = at(since, PAGE);
  if (before !== null) {
    const gone = removed(
      interfaces(before, at(since, STABILITY) ?? ''),
      interfaces(at('HEAD', PAGE) ?? '', at('HEAD', STABILITY) ?? ''),
    );
    const major = parts(version)[0];
    for (const name of gone) {
      // Ending support isn't an interface: it needs saying, not a major version.
      const support = /^(platform|Node) /.test(name);
      if (!support && major >= 1 && major === parts(previous)[0]) {
        problems.push(`${name} is gone, which ${version} may not do: from 1.0 it needs a new major version`);
      } else if (!marked('Removed').some((b) => b.includes(`\`${name}\``))) {
        problems.push(`${name} is gone, and no "- Removed: " line of ${version} names \`${name}\``);
      }
    }
  }

  if (marked('Newly refused').length === 0) {
    const changed = git('diff', '--no-renames', '--name-only', '--diff-filter=M', since, 'HEAD', '--', 'tests/fixtures/*/fixture.toml');
    for (const file of changed.split('\n').filter(Boolean)) {
      const fixture = path.posix.dirname(file);
      const old = refused(at(since, file));
      for (const page of refused(at('HEAD', file))) {
        if (old.includes(page) || at(since, `${fixture}/site/${page}`) === null) continue;
        problems.push(`${fixture} newly refuses ${page}, and ${version} has no "- Newly refused: " line`);
      }
    }
  }
  return problems;
}

/** Whether pull request `number` has the label, asked of GitHub. */
function hasOutputChange(number) {
  const labels = execFileSync('gh', ['api', `repos/{owner}/{repo}/issues/${number}`, '--jq', '.labels[].name'], { encoding: 'utf8' });
  return labels.split('\n').includes('output-change');
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const { values } = parseArgs({ options: { base: { type: 'string' } } });
  const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
  const problems = check({ root, base: values.base, outputChange: hasOutputChange });
  for (const problem of problems) console.error(`check-release: ${problem}`);
  if (problems.length) {
    console.error('\nA release\'s notes name what it changes (site/docs/stability.md, "Release notes").');
    process.exit(1);
  }
  console.log('check-release: nothing to add to the release notes');
}
