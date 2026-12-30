import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { check, interfaces } from './check-release.mjs';

const repo = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', '..');

const PAGE = `## Interfaces

### Commands and flags

| Command | Flags |
|---|---|
| \`build\` | \`--input\` \`--strict\` |
| \`init\` | \`--yes\` |

### Exit codes

| Code | Meaning | Held by |
|---|---|---|
| 0 | It worked. | \`a::b\` |
| 1 | It failed. | \`a::c\` |

### Config functions

Held by \`x.rs::y\`: \`config.add_filter\`, \`config.ignores.add\`.

### JSON output

The fields of \`brrrty doctor --json\`, held by \`x.rs::y\`.

- \`report\`: \`schema\`, \`verdict\`
- \`pages\`: \`total\`

## Supported versions

- **11ty:** 3.1.8. Also 2.0.1.
- **Node:** Node 18 or later. The output promise is for the current releases of Node 22 and 24, which CI uses.
- **Platforms:** \`linux-x64\`, \`darwin-arm64\`.
`;

const STABILITY = `const CONFIG: &str = r##"
config.add_filter("a", |v| v);
config.set_template_formats("md,html");
config.set_template_formats(["md", "html"]);
"##;
`;

/** A repository released as v1.2.3 by default, with `change` to make after it. */
function repository(t, version = '1.2.3') {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'release-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const git = (...args) =>
    execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@example.com', '-c', 'commit.gpgsign=false', '-c', 'tag.gpgsign=false', ...args], { cwd: root, encoding: 'utf8' });
  const write = (file, text) => {
    fs.mkdirSync(path.dirname(path.join(root, file)), { recursive: true });
    fs.writeFileSync(path.join(root, file), text);
  };
  const commit = (subject) => {
    git('add', '-A');
    git('commit', '-q', '--allow-empty', '-m', subject);
  };
  const setVersion = (v) => write('crates/brrrty/Cargo.toml', `[package]\nname = "brrrty"\nversion = "${v}"\n`);
  git('init', '-q', '-b', 'main');
  setVersion(version);
  write('site/docs/stability.md', PAGE);
  write('crates/brrrty/tests/stability.rs', STABILITY);
  write('tests/fixtures/a/fixture.toml', '[refused]\n"old.md" = "old/index.html"\n');
  write('tests/fixtures/a/site/one.md', 'one\n');
  write('CHANGELOG.md', '# Changelog\n');
  commit('first');
  git('tag', `v${version}`);
  const release = (next, lines, date = '2027-01-01') => {
    setVersion(next);
    write('CHANGELOG.md', `# Changelog\n\n## ${next} - ${date}\n\n${lines.join('\n')}\n\n## ${version} - 2026-01-01\n\n- Removed: old news (#7).\n`);
    commit(`chore: release ${next} (#99)`);
  };
  const problems = (labelled = [], options = {}) =>
    check({ root, outputChange: (n) => labelled.includes(n), ...options });
  return { root, git, write, commit, setVersion, release, problems };
}

test('an output change needs a line marked as one', (t) => {
  const r = repository(t);
  r.commit('fix: a page (#7)');
  r.commit('Merge pull request #8 from brrrty/x');
  r.release('1.2.4', ['- Fixed a page (#7).', '- Changes output: another (#8).']);
  assert.deepEqual(r.problems([7, 8]), ['#7 is labelled output-change, and no "- Changes output: " line of 1.2.4 names it']);
  assert.deepEqual(r.problems([8]), []);
});

test('a number is not named by a longer one', (t) => {
  const r = repository(t);
  r.commit('fix: a page (#7)');
  r.release('1.2.4', ['- Changes output: a page (#70).']);
  assert.equal(r.problems([7]).length, 1);
});

test('a release needs a section, and a commit a pull request', (t) => {
  const r = repository(t);
  r.commit('fix: pushed by hand');
  r.setVersion('1.2.4');
  r.commit('chore: release 1.2.4 (#99)');
  assert.deepEqual(r.problems(), [
    'CHANGELOG.md has no section for 1.2.4',
    'no pull request number in the subject of: fix: pushed by hand',
  ]);
});

test('nothing is checked while the version is released', (t) => {
  const r = repository(t);
  r.commit('fix: a page (#7)');
  assert.deepEqual(r.problems([7]), []);
});

test('a pull request that leaves the version alone is not a release', (t) => {
  const r = repository(t);
  // Released on main, and not yet tagged.
  r.release('1.2.4', []);
  r.git('checkout', '-q', '-b', 'change');
  r.commit('fix: a page');
  assert.deepEqual(r.problems([], { base: 'main' }), []);
});

test('a release pull request is checked against what is on its base', (t) => {
  const r = repository(t);
  r.commit('fix: a page (#7)');
  r.git('checkout', '-q', '-b', 'release');
  r.release('1.2.4', ['- Nothing to see.']);
  assert.equal(r.problems([7], { base: 'main' }).length, 1);
});

const without = (text) => PAGE.replace(text, '');

for (const [what, page, name] of [
  ['a flag', without(' `--strict`'), 'flag build --strict'],
  ['a command', without('| `init` | `--yes` |\n'), 'command init'],
  ['an exit code', without('| 1 | It failed. | `a::c` |\n'), 'exit code 1: It failed.'],
  ['a config function', without(', `config.ignores.add`'), 'config.ignores.add'],
  ['a JSON field', without(', `verdict`'), 'JSON field report.verdict'],
  ['a platform', without(', `darwin-arm64`'), 'platform darwin-arm64'],
  ['a Node version', PAGE.replace('Node 18 or', 'Node 20 or'), 'Node 18'],
]) {
  test(`removing ${what} needs a line that says so`, (t) => {
    const r = repository(t, '0.2.3');
    r.write('site/docs/stability.md', page);
    r.commit('feat!: drop it (#7)');
    r.release('0.2.4', ['- Something else (#7).']);
    assert.deepEqual(r.problems(), [`${name} is gone, and no "- Removed: " line of 0.2.4 names \`${name}\``]);
    r.release('0.2.4', [`- Removed: \`${name}\` (#7).`]);
    assert.deepEqual(r.problems(), []);
  });
}

test('from 1.0 an interface only goes in a new major version', (t) => {
  const r = repository(t);
  r.write('site/docs/stability.md', without(' `--strict`'));
  r.commit('feat!: drop it (#7)');
  const line = ['- Removed: `flag build --strict` (#7).'];
  r.release('1.3.0', line);
  assert.deepEqual(r.problems(), ['flag build --strict is gone, which 1.3.0 may not do: from 1.0 it needs a new major version']);
  r.release('2.0.0', line);
  assert.deepEqual(r.problems(), []);
});

/** A release of `version` with `changelog` as what the tagged releases before it said. */
function announced(t, changelog, version = '1.2.3') {
  const r = repository(t, version);
  r.write('CHANGELOG.md', `# Changelog\n\n## ${version} - 2026-01-01\n\n${changelog}\n`);
  r.commit('docs: announce (#6)');
  r.git('tag', '-f', `v${version}`);
  return r;
}

for (const [what, page, name] of [
  ['a platform', without(', `darwin-arm64`'), 'platform darwin-arm64'],
  ['the oldest Node', PAGE.replace('Node 18 or', 'Node 20 or'), 'Node 18'],
  ['a Node version of the output promise', PAGE.replace('Node 22 and 24', 'Node 24'), 'output on Node 22'],
]) {
  test(`from 1.0 ${what} goes in a minor release, announced before`, (t) => {
    const lines = [`- Removed: \`${name}\` (#7).`];
    const drop = (r, version) => {
      r.write('site/docs/stability.md', page);
      r.commit('feat: drop it (#7)');
      // After the end of life of every Node version here.
      r.release(version, lines, '2028-05-01');
      return r.problems();
    };
    const early = `- Will remove: \`${name}\` (#6).`;
    assert.deepEqual(drop(announced(t, early), '1.3.0'), []);
    assert.deepEqual(drop(announced(t, early), '2.0.0'), []);
    assert.deepEqual(drop(announced(t, early), '1.2.4'), [`${name} is gone, which the patch release 1.2.4 may not do`]);
    assert.deepEqual(drop(announced(t, '- Nothing.'), '1.3.0'), [
      `${name} is gone, and no release before 1.3.0 had a "- Will remove: " line naming \`${name}\``,
    ]);
  });
}

test('an announcement in the release that drops it is too late', (t) => {
  const r = repository(t);
  r.write('site/docs/stability.md', without(', `darwin-arm64`'));
  r.commit('feat: drop it (#7)');
  r.release('1.3.0', ['- Will remove: `platform darwin-arm64`.', '- Removed: `platform darwin-arm64` (#7).']);
  assert.equal(r.problems().length, 1);
});

test('before 1.0 support ends in any release that says so', (t) => {
  const r = repository(t, '0.2.3');
  r.write('site/docs/stability.md', PAGE.replace('Node 18 or', 'Node 24 or').replace('3.1.8', '3.2.0'));
  r.commit('feat!: drop it (#7)');
  r.release('0.2.4', ['- Removed: `Node 18`.']);
  assert.deepEqual(r.problems(), []);
});

test('from 1.0 a Node version stays until its end of life', (t) => {
  const r = announced(t, '- Will remove: `Node 18`.');
  r.write('site/docs/stability.md', PAGE.replace('Node 18 or', 'Node 23 or'));
  r.commit('feat: drop it (#7)');
  // Node 18 to 21 have ended, 22 has not.
  r.release('1.3.0', ['- Removed: `Node 18`.'], '2027-04-29');
  assert.deepEqual(r.problems(), ['Node 22 is dropped before its end of life, 2027-04-30']);
  r.release('1.3.0', ['- Removed: `Node 18`.'], '2027-04-30');
  assert.deepEqual(r.problems(), []);
});

test('a Node version with no known end of life is not dropped', (t) => {
  const r = announced(t, '- Will remove: `Node 18`.');
  r.write('site/docs/stability.md', PAGE.replace('Node 18 or', 'Node 99 or'));
  r.commit('feat: drop it (#7)');
  r.release('1.3.0', ['- Removed: `Node 18`.'], '2099-01-01');
  assert.ok(r.problems().includes('Node 98 is dropped, and check-release.mjs has no end of life for it'));
});

test('from 1.0 another 11ty is a minor release that names both versions', (t) => {
  const r = repository(t);
  r.write('site/docs/stability.md', PAGE.replace('3.1.8', '3.2.0'));
  r.commit('feat: newer 11ty (#7)');
  r.release('1.2.4', ['- 11ty 3.2.0 replaces 3.1.8.']);
  assert.deepEqual(r.problems(), ['11ty goes from 3.1.8 to 3.2.0, which the patch release 1.2.4 may not do']);
  r.release('1.3.0', ['- 11ty 3.2.0 is what Brrrty matches.', '- 3.1.8 is not.']);
  assert.deepEqual(r.problems(), ['11ty goes from 3.1.8 to 3.2.0, and no line of 1.3.0 names both']);
  r.release('1.3.0', ['- Now matches 11ty 3.2.0, was 3.1.8.']);
  assert.deepEqual(r.problems(), []);
});

test('a form of a config function is an interface', (t) => {
  const r = repository(t);
  r.write('crates/brrrty/tests/stability.rs', STABILITY.replace('config.set_template_formats(["md", "html"]);\n', ''));
  r.commit('feat!: drop it (#7)');
  r.release('1.2.4', []);
  assert.match(r.problems()[0], /^config\.set_template_formats\(array\) is gone/);
});

test('a page a fixture newly refuses needs a line that says so', (t) => {
  const r = repository(t);
  r.write('tests/fixtures/a/fixture.toml', '[refused]\n"old.md" = "old/index.html"\n"one.md" = "one/index.html"\n');
  r.commit('fix: refuse it (#7)');
  r.release('1.2.4', ['- Refused one (#7).']);
  assert.deepEqual(r.problems(), ['tests/fixtures/a newly refuses one.md, and 1.2.4 has no "- Newly refused: " line']);
  r.release('1.2.4', ['- Newly refused: one (#7).']);
  assert.deepEqual(r.problems(), []);
});

test('a lower Node floor and a new page that is refused are no loss', (t) => {
  const r = repository(t);
  r.write('site/docs/stability.md', PAGE.replace('Node 18 or', 'Node 16 or'));
  r.write('tests/fixtures/a/site/new.md', 'new\n');
  r.write('tests/fixtures/a/fixture.toml', '[refused]\n"old.md" = "old/index.html"\n"new.md" = "new/index.html"\n');
  r.commit('feat: more (#7)');
  r.release('1.2.4', []);
  assert.deepEqual(r.problems(), []);
});

test("this repository's page and tests are read", () => {
  const read = (file) => fs.readFileSync(path.join(repo, file), 'utf8');
  const all = [...interfaces(read('site/docs/stability.md'), read('crates/brrrty/tests/stability.rs')).keys()];
  for (const name of ['command build', 'flag serve --port', 'config.ignores.add', 'config.set_template_formats(array)', 'JSON field location.line', 'platform linux-x64', 'output on Node 22', 'output on Node 24']) {
    assert.ok(all.includes(name), name);
  }
});
