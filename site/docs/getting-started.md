---
title: Getting started
order: 1
summary: Set up Brrrty with npx brrrty init, finish the config, build, serve, and check the output against 11ty's.
description: Install Brrrty and move an existing 11ty site over to it.
lead: Start from your existing 11ty site. Your templates, Markdown, layouts and data stay as they are. You add one file, <code>brrrty.config.rhai</code>, which runs your JavaScript in your own Node or holds a port of it.
---

## Set it up

With npm, on macOS or Linux (arm64 or x64), in your site's folder:

```sh
npx brrrty init
```

`brrrty init` shows what it will change as a diff and asks before writing anything. It changes two files:

- **`package.json`**: adds `brrrty` to `devDependencies`, and sets the scripts `"build": "brrrty build"` and `"start": "brrrty serve"`. A `build` or `start` script that is just an 11ty command (`eleventy` or `npx @11ty/eleventy`, with its flags) is kept as `build:11ty` or `start:11ty`, so you can still build with 11ty to compare. Any other script is left alone, and `init` says what to change instead: in `npm run css && eleventy`, which step to swap. The rest of the file keeps its formatting.
- **`brrrty.config.rhai`**: written from your 11ty config, which `init` reads without running it. Folders, template engines, passthrough copies and ignores with plain paths, layout aliases, and the syntax highlighting and RSS plugins with plain options are ported (the RSS plugin's filters alone, `addPlugin(pluginRss)`, when the site installs version 3 of it). Everything else, such as filters, collections, shortcodes and transforms, is left to your own Node: `init` writes `config.set_js_config("node");` and quotes each part it left in a `// Left out:` comment (see [Node or Rhai](/docs/javascript-config/)). What Node can't do either gets a `// TODO(brrrty):` line that quotes your JavaScript and links to the docs. So does anything `init` can't be sure 11ty runs as written, such as code after a `return`. `init` follows the config object where it goes: into helper functions it's handed to, in the same file or in your own modules (`require("./config/filters")`, `import setup from "./config/setup.js"`), into your own plugins (`addPlugin(require("./plugin.js"))`, which 11ty runs after the config function, as `init` ports them), and through loops over a plain list or object, or over a module's exports (`Object.keys(filters).forEach(...)`, `for (const [name, fn] of Object.entries(filters))`). A TODO for something a loop adds quotes where that thing is written, in whichever file. A value is only ported when nothing changes it later (a `push`, an assignment, being handed to another function). An `if` that uses the config object (`if (process.env.ELEVENTY_ENV === "production") { ... }`) is one TODO that names its condition and quotes it whole, as are the rest of a helper after a possible early `return`, and a loop over something `init` can't read. When code could change a setting where `init` can't follow it, such as a package's function that gets the config object, or an `if` that sets a folder, the whole file is one `// TODO(brrrty-file):` and nothing is ported, since a wrong port would be worse than none. Code in your modules that runs as soon as they load gets a TODO too, and so does a helper of theirs that a TODO's code uses. A value worked out on the way (a helper's arguments, a plugin's options, a default parameter, a loop's list) that uses the config object refuses the whole file; one that runs other code gets a TODO on its statement. Settings for 11ty's watcher and dev server, and `dataTemplateEngine`, which 11ty 3 doesn't read, change nothing 11ty writes, so they are only noted as left out. A `// Ported from:` line in the header records your 11ty config's name and a hash of it, so Brrrty can warn when it changes later, and an `// Also ported from:` line does the same for each of your modules `init` read with it. `init` also reads the 11ty command in your `build` script (or, without one, the other scripts that run 11ty): `--input` (a folder) and `--output` become `dir.input` and `dir.output`, as they win over the config in 11ty; `--config=file.js` makes `init` port that file instead; and any other flag that changes what 11ty writes, such as `--pathprefix` or `--formats`, gets a `// TODO(brrrty):` that quotes the script. It reads `eleventy`, `npx eleventy`, `npx @11ty/eleventy`, `pnpm exec eleventy`, `yarn eleventy`, `bunx`, `npm exec` and `node .../@11ty/eleventy/cmd.cjs`, with redirections and `( ... )` around them. A script that mentions 11ty some other way (inside `concurrently`, after a `cd`, run twice), and one that runs a file that imports `@11ty/eleventy` (11ty's JavaScript API, found as Node finds the file, and through the site's own modules it loads), gets a `// TODO(brrrty):` instead, since Brrrty can't tell what it passes. So does a `build` script that doesn't run 11ty at all while `@11ty/eleventy` is a dependency. It reads deploy configs the same way, since they run the build too (Netlify's command overrides `package.json`'s): `netlify.toml`'s `[build]` and `[context.production]` `command`, `vercel.json`'s `buildCommand`, the `run:` steps of `.github/workflows/*.yml`, and the `script:` lists of `.gitlab-ci.yml`. In the CI files, a line that mentions 11ty but isn't read as a command (a YAML anchor, a `!reference`, a flow-style step) is a TODO naming the line, while comments and `name:` lines are ignored. One that runs `npm run build` adds nothing new; one whose flags differ from the build script's is a TODO naming both. A run that only adds `--output` or `--dryrun`, such as `npm run build:11ty -- --output=_site-11ty` to compare with Brrrty's output, is a comparison run and doesn't count. That holds when it's in CI or a script other than `build`, and the real build is Brrrty's: `brrrty build` as the `build` script, or a `brrrty build` step in the same CI job. Netlify's and Vercel's commands are always the build. Otherwise two 11ty runs that write to different folders, such as `build: "eleventy"` and a GitLab Pages job with `--output=public`, get a TODO naming both outputs: set `dir.output` to the one you deploy, then delete the line. A file that starts 11ty's command line (`cmd.cjs`, `npx @11ty/eleventy`) through `child_process` is read the same way, from its string literals: an argument array passed straight to the call, or a `const` array (or one inside a `const` list of objects a loop spawns) used only as a whole spawn argument (`spawnSync(tool.cmd, tool.args)`). Anything else (a path built with `path.join`, an array pushed to, a command joined with `+`) gets a TODO. Environment settings in front of the 11ty command (`ELEVENTY_ENV=prod TZ=Asia/Tokyo eleventy`) carry over into `brrrty build`, so your config and data files read the same values. `start` keeps the settings of its own command, and gets `build`'s `TZ` if it sets none. A preload in `NODE_OPTIONS` isn't carried. A `TZ` that Brrrty's build wouldn't get (from a deploy command, a CI job's variables, or a spawn's `env:`), a preload (`node -r`, `--import`, `NODE_OPTIONS`) and a spawn's `cwd:` get a TODO. Other commands in the same script (`sass … && eleventy`) run in their own process and can't change 11ty's, so they're fine, and `init` keeps them in order when it replaces the 11ty step with `brrrty build`. A shell builtin whose effect 11ty's step inherits does get a TODO. That's a change of folder (`cd`, `pushd`), a change to a variable that can change what 11ty writes (`TZ`, the locale, `PATH`, `NODE_OPTIONS`, or one your 11ty config reads through `process.env`, through `export`, `unset`, a bare `NAME=value` or `set -a`), or something Brrrty can't follow (`source`, `exec`, a function, an `eval` of these). So does a `$(…)` or `$VARIABLE` in the 11ty step. In CI, the same applies to every earlier line of the job that runs 11ty, plus a `working-directory:`. A JavaScript file that spawns 11ty is read only when it leaves `process.env`, the folder and node's flags alone, and passes options Brrrty knows (`stdio`, `encoding`, `shell: false`, an `env` that only adds `ELEVENTY_*` variables). A `.npmrc` with `node-options` gets a TODO too.

Known limits, where Brrrty can't see what 11ty runs with:
- `eval`: Brrrty reads files without running them, so code that rewrites itself through `eval` can still go unseen.
- A `TZ` set for the whole CI file (GitLab's top-level `variables:`, a GitHub workflow's `env:`), or in Netlify's or Vercel's build environment. These apply to whichever tool the job runs, so the deployed output matches once it runs Brrrty, but a local `brrrty build` needs the same `TZ`.
- Netlify's `base` setting, which moves the build into a folder.
- A TypeScript loader such as `tsx` running 11ty's command, and node's `--conditions`.
- A step that switches Node versions (`nvm use 20 && eleventy`), which can change what 11ty does.
- A build script whose 11ty step `init` can't rewrite, such as one with a redirection (`eleventy > build.log`). init leaves it as it is and says which step to replace, but nothing checks that you replace it with the same settings.
- The locale: Brrrty formats locale dates (Liquid's `%c`, `%x`, `%X`) for en-US. It marks an `LC_ALL`, `LC_MESSAGES` or `LANG` other than en_US, C or POSIX (en_GB and an empty value included) in front of the 11ty command, and warns (`locale-differs`) when it runs with one itself. A locale set elsewhere (a CI job's variables, a shell profile 11ty runs under) isn't seen. Without a `build` script or deploy command of its own, the site is taken to be built by hand with `npx @11ty/eleventy`. A `// 11ty flags from package.json:` line in the header records a hash of what `init` read there. `init` reads only files inside the site's folder, and never overwrites an existing `brrrty.config.rhai`.

It also lists the JavaScript data files it couldn't translate to Rhai, which run in Node (step 2 below). It doesn't run `npm install`; run that next, then `npm run build`.

| Flag | What it does |
|---|---|
| `--dir <dir>` | The site's folder. Default: the current folder |
| `--yes` | Write the changes without asking |
| `--dry-run` | Show the changes and write nothing |

Without a terminal to ask in, as in CI, `init` shows the changes and writes nothing unless you pass `--yes`.

### Setting it up by hand

Instead of `init`, add the package yourself:

```sh
npm i -D brrrty
```

Then point your scripts at it in `package.json`:

```json
{
  "scripts": {
    "build": "brrrty build",
    "start": "brrrty serve"
  }
}
```

The package runs a prebuilt binary for your platform, with no install scripts and no Rust toolchain.

Nothing checks a `brrrty.config.rhai` you write yourself against your 11ty config. While one sits next to an 11ty config with no `// Ported from:` line, `build` and `doctor` warn (`config-unverified`) and give the line to add once you've checked your port covers it; from then on they warn when the 11ty config changes.

To run your 11ty config as it is, create `brrrty.config.rhai` with one line:

```rust
config.set_js_config("node");
```

Or, with Rust 1.89 or later, install Brrrty with Cargo:

```sh
cargo install brrrty
```

Check it works with `npx brrrty --version`, or `brrrty --version` after `cargo install`.

## How a project is laid out

Brrrty works from the folder you run it in, the project root, as 11ty does. It reads `brrrty.config.rhai` there, if there is one, and builds the input folder (the root itself unless the config or `--input` says otherwise) into `_site`.

```text
my-site/
  brrrty.config.rhai     Brrrty's config
  eleventy.config.js     yours, unchanged
  src/
    _data/               global data: .json, .js and .rhai
    _includes/           layouts and includes
    index.md
    posts/
```

Brrrty reads `_includes` and `_data` from the input folder, and `dir.includes`, `dir.layouts` and `dir.data` move them, as in 11ty.

## 1. Port the config

`brrrty init` ports what it can, leaves to your Node what Node can run, and leaves a `// TODO(brrrty):` line for the rest. A config with no TODOs needs nothing from this step. This section is how to finish TODOs, or to port by hand what runs in Node.

Each of those lines stands for something your 11ty config does that Brrrty's doesn't yet, and any of them could change any page: a transform rewrites every page, a Markdown library changes every Markdown page, and a whole-file TODO means Brrrty doesn't even know your folders. So while one is left, `brrrty build` writes no pages and copies no files, and `brrrty doctor` lists it first, as a blocker of every page, with its line numbers (`config-todo`). Port each one, or decide it changes nothing Brrrty writes, then delete its `TODO(brrrty)` line: that is how you tell Brrrty it's done. `grep -n 'TODO(brrrty' brrrty.config.rhai` lists what's left. A config written by an older `brrrty init`, whose lines read `// TODO:` followed by a `// See https://...` line, counts the same way; your own `// TODO:` comments don't count.

After deleting markers, `brrrty doctor --verify` (or [step 5](#5-check-the-output-against-11ty)) shows whether any page differs from 11ty's.

When your 11ty config, or one of the modules on an `// Also ported from:` line, changes after `init` read it, `build` and `doctor` warn (`config-stale`), and the warning gives the new hash. So they do when 11ty would now read another file: a rename from `eleventy.config.js` to `eleventy.config.mjs`, or a `.eleventy.js` added beside it, which 11ty reads first. Port what changed, then put the line the warning gives in place of the `// Ported from:` line. The hash ignores line endings and a leading BOM, so a Windows checkout doesn't warn. When the flags `package.json`'s scripts pass to 11ty change after that (or appear, in a config with no `// 11ty flags` line), they warn too, as `config-stale`, with the line to put there once the change is ported. So they do when 11ty reads no config file any more. Their help never asks you to take ported settings out of `brrrty.config.rhai`: run `brrrty init` in a copy of the site to see the port it gives now, or check yours against 11ty's output and update the line. Once you've moved off 11ty, with `@11ty/eleventy` gone from `package.json` and no 11ty config file left, the checks stop, and the two header lines can stay or go. Deleting the `// Ported from:` line doesn't stop the checks: with an 11ty config there and no `// Ported from:` line, they warn that the port is unverified (`config-unverified`).

A port is the same calls written in [Rhai](https://rhai.rs), a small scripting language, in `brrrty.config.rhai` at the project root. Method names are 11ty's in snake_case, and `eleventyConfig` is `config`.

An 11ty config like this:

```js
module.exports = function (eleventyConfig) {
  eleventyConfig.addPassthroughCopy("src/images");
  eleventyConfig.addFilter("shout", (s) => s.toUpperCase() + "!");
  eleventyConfig.addCollection("posts", (api) =>
    api.getFilteredByGlob("./src/posts/*.md").reverse()
  );
  return { dir: { input: "src" } };
};
```

becomes:

```rust
config.add_passthrough_copy("src/images");
config.add_filter("shout", |s| s.to_upper() + "!");
config.add_collection("posts", |api| api.get_filtered_by_glob("./src/posts/*.md").reverse());

#{ dir: #{ input: "src" } }
```

The last expression is the object 11ty's config function returns. Every call is listed in the [configuration reference](/docs/configuration/).

Brrrty reads `eleventy.config.js` only when `brrrty.config.rhai` says `config.set_js_config("node")`, and it never changes it, so 11ty keeps working.

Rhai is not JavaScript, and a few things work differently: `7 / 2` is `3`, `+` won't mix strings and numbers, `if` needs a real boolean, and `#{ }` maps sort their keys. Brrrty has a helper for each of these; see [Rhai is not JavaScript](/docs/configuration/#rhai-is-not-javascript).

## 2. JavaScript data files

`brrrty init` translates data files whose value is a literal to Rhai, and turns on [JavaScript data](/docs/configuration/#javascript-data) for the rest with `config.set_js_data("node");` (`config.set_js_config("node")` turns it on too), so they run in your own Node as under 11ty. Nothing more is needed.

To drop Node from the build, port them. Write each one as a Rhai script with the same name: `_data/site.js` becomes `_data/site.rhai`, and `post.11tydata.js` becomes `post.11tydata.rhai`. The script's last expression is the data:

```rust
// _data/site.rhai, from module.exports = { title: "My site", year: new Date().getFullYear() }
#{ title: "My site", year: year(now()) }
```

When a `.rhai` file sits next to a `.js` file of the same name, Brrrty uses the `.rhai` one and prints a note. JSON data files work unchanged.

With JavaScript data off, a page that uses data from a `.js` file with no port is refused with `data-js-unsupported`; pages that don't use it still build. `brrrty doctor` checks each port against its `.js` file when Node can run both, and says when the `.js` can go.

## 3. Build

```sh
npm run build
```

That runs `brrrty build`; `brrrty` on its own does the same. It writes the site into `_site` and prints one line:

```text
Wrote 9 files, copied 6 files in 0.01 seconds (brrrty 0.2.203)
```

The flags are:

| Flag | What it does |
|---|---|
| `--input <dir>` | Folder with your source files. Default: `dir.input` from the config, or `.` |
| `--output <dir>` | Folder to write the site to. Default: `dir.output` from the config, or `_site` |
| `--passthrough <path>` | A file or folder to copy as is, relative to the current folder. Repeatable |
| `--strict` | Stop at the first error, for CI |
| `--js-data <node\|off>` | Run JavaScript data in Node, or not, whatever the config says |
| `--js-config <node\|off>` | Run your 11ty config in Node, or not, whatever the config says |
| `--order-check`, `--no-order-check` | Run the [order check](/docs/javascript-config/#what-each-costs-in-speed) on this build, or skip it |
| `--quiet` | Don't print the summary line |

Flags on the command line win over the config, as they do in 11ty.

## When a page is refused

Brrrty doesn't guess at a page. When it hits something it can't reproduce, or something 11ty would fail on, it skips that page, prints a problem with a code, the file, the line and a hint, and builds the rest of the site. Here, a page uses a filter the config doesn't add yet:

```text
Wrote 0 files, copied 0 files in 0.00 seconds (brrrty 0.2.203)
liquid-unknown-filter

  × undefined filter: shout
   ╭─[src/index.md:4:3]
 3 │ ---
 4 │ # {{ title | shout }}
   ·   ┬
   ·   ╰── here
   ╰────
  help: did you mean `shift`?

1 error, 0 warnings
```

A build with any error exits with status 1. Fix the cause, or port the missing piece, and build again.

A build reports each page's first problem only. To see everything that stands in the way at once, grouped by cause (every missing filter, every JavaScript data file to port), run `npx brrrty doctor`. See [`brrrty doctor`](/docs/doctor/) and [Refusals](/docs/refusals/).

## 4. Serve

```sh
npm start
```

`brrrty serve` builds the site, serves it at `http://localhost:8080/`, and rebuilds on every change, with live reload in the browser. See [`brrrty serve`](/docs/serve/).

## 5. Check the output against 11ty

`brrrty doctor --verify` builds with your project's own 11ty and with Brrrty, at one frozen time, compares every file, and prints the result with both timings:

```sh
npx brrrty doctor --verify
```

It runs your site's JavaScript through 11ty, so it asks first. See [`brrrty doctor`](/docs/doctor/). To do the same by hand, build with both and compare:

```sh
npx @11ty/eleventy --output=_site-11ty
npx brrrty build --output _site-brrrty
diff -r _site-11ty _site-brrrty
```

Run both on the same machine with the same `TZ`, since both print dates in local time. A page that shows the time of the build, such as a feed's `updated` date, will differ, since the two builds run at different moments.

If a file differs where 11ty built it fine, that is a bug in Brrrty. Please [open an issue](https://github.com/brrrty/brrrty/issues) with the smallest site that shows it.

## 6. Deploy

Build as you did before, with `npm run build`. If your config runs in Node, [keep Brrrty's cache folder between CI builds](/docs/ci/), so that a deploy after a content edit leaves the order check out.
