<p align="center">
  <a href="https://brrrty.com/"><img src="https://brrrty.com/assets/brand/bertie.svg" width="168" alt="Bertie, the Brrrty tortoise, with motion lines behind him"></a>
</p>

<h1 align="center">Brrrty</h1>

<p align="center"><strong>Eleventy, but make it go brrr.</strong></p>

<p align="center">
  <a href="https://github.com/brrrty/brrrty/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/brrrty/brrrty/ci.yml?branch=main&style=flat&label=CI" alt="CI"></a>
  <a href="https://crates.io/crates/brrrty"><img src="https://img.shields.io/crates/v/brrrty?style=flat" alt="crates.io"></a>
  <a href="https://www.npmjs.com/package/brrrty"><img src="https://img.shields.io/npm/v/brrrty?style=flat" alt="npm"></a>
  <a href="https://github.com/brrrty/brrrty/actions/workflows/coverage.yml"><img src="https://img.shields.io/endpoint?url=https://raw.githubusercontent.com/brrrty/brrrty/badges/coverage.json&style=flat" alt="coverage"></a>
  <a href="https://github.com/brrrty/brrrty/blob/main/LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue?style=flat" alt="license: MIT"></a>
</p>

Brrrty is a static site generator written in Rust that builds your existing 11ty site, with byte-compatible output, in a fraction of the time. Templates, Markdown and data stay as they are. Your config can run in your own Node as it is, or be ported to a small Rhai script; `brrrty init` sets up either.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://brrrty.com/assets/readme/bench-dark.svg">
  <img src="https://brrrty.com/assets/readme/bench-light.svg" width="880" alt="Clean build of a 2,272-file blog ported to Rhai. MacBook Pro, Apple M4: Brrrty 0.85 s, 11ty 3.1.8 2.32 s, 2.7 times faster. GitLab shared runner: 1.47 s vs 3.82 s, 2.6 times. GitHub Actions runner: 1.87 s vs 4.80 s, 2.6 times. Every output file is byte-identical to 11ty's.">
</picture>

Those are measurements from November 2026 of one blog, [joshtronic.com](https://joshtronic.com/), with its config and data ported to Rhai. A site that runs its JavaScript in Node builds differently: on the [corpus](https://brrrty.com/docs/corpus/) sites that do and come out byte-identical, the median first build took 1.58 times as long as 11ty's, and the median build after a content edit 0.94 times ([run of 2026-12-28](https://github.com/brrrty/corpus/actions/runs/52311671392), Brrrty 0.2.202). [Node or Rhai](https://brrrty.com/docs/javascript-config/) explains the difference.

## Running in production

- [brrrty.com](https://brrrty.com/) is built with Brrrty, from [`site/`](site/) in this repo.
- [joshtronic.com](https://joshtronic.com/), a 2,272-file blog, is built with Brrrty in GitLab CI on every push. It moved over from 11ty with no changes to its templates, and its output was compared file by file with 11ty's before the switch.

Try it on a copy of your site first. `brrrty doctor --verify` builds the site with both and tells you whether every file matches.

## Try it on your site

In your 11ty site's folder:

```sh
npx brrrty init      # adds brrrty to package.json, writes brrrty.config.rhai
npm install
npx brrrty doctor    # lists anything that keeps a page from building, with file and line
npm run build
```

`init` reads your 11ty config without running it, shows its changes as a diff and asks first. What it can't port to Rhai it leaves to your Node; what neither can do becomes a `// TODO(brrrty):` with the original code quoted, and Brrrty won't build pages until those are dealt with. Prebuilt binaries cover macOS (arm64, x64) and Linux (arm64, x64, static, so Alpine works). Or, anywhere Rust 1.89+ runs: `cargo install brrrty`.

## The config

`brrrty.config.rhai` can be one line, which runs your 11ty config in your own Node:

```rust
config.set_js_config("node");
```

Or it can be the config ported to [Rhai](https://rhai.rs): the same calls, in snake_case, with `config` for `eleventyConfig`:

```js
// eleventy.config.js
module.exports = function (eleventyConfig) {
  eleventyConfig.addPassthroughCopy("src/images");
  eleventyConfig.addFilter("shout", (s) => s.toUpperCase() + "!");
  eleventyConfig.addCollection("posts", (api) =>
    api.getFilteredByGlob("./src/posts/*.md").reverse()
  );
  return { dir: { input: "src" } };
};
```

```rust
// brrrty.config.rhai
config.add_passthrough_copy("src/images");
config.add_filter("shout", |s| s.to_upper() + "!");
config.add_collection("posts", |api|
    api.get_filtered_by_glob("./src/posts/*.md").reverse());

#{ dir: #{ input: "src" } }
```

Node needs no porting; Rhai needs no Node for the config and is what builds fastest. The two mix in one file.

## What it does

- **Templates:** Liquid, Nunjucks, Markdown, HTML and JavaScript (in your Node) in any mix, with 11ty's data cascade, layouts, pagination, permalinks and collections.
- **Plugins:** 11ty plugins run in your Node; RSS, syntax highlighting and a few others are also built in.
- **`brrrty serve`:** rebuilds on every change and updates open pages in place.
- **Refusals:** where Brrrty can't match 11ty exactly, it [refuses](https://brrrty.com/docs/refusals/) that page, says why with the file and line, and builds the rest, rather than guess.

The [differences from 11ty](https://brrrty.com/docs/differences/) page lists what it refuses or does differently.

## How it's checked

Output is compared byte for byte against real 11ty 3.1.8. Test fixtures get their expected output from 11ty itself, run in Docker with no network, and the suite has over 3,000 tests. Parts of 11ty and its dependencies (LiquidJS, Nunjucks, markdown-it, Prism, Luxon and others) are ported closely enough to match their output, each credited in [NOTICE](NOTICE). Brrrty was built with [Claude Code](https://claude.com/claude-code): Claude wrote the code and Josh steered, with an independent review and a file-by-file comparison against 11ty before every merge. [How it was built](https://brrrty.com/#built) has the story and what it cost.

### On sites it wasn't built for

Every day, Brrrty's `main` builds a set of public 11ty sites with no hand edits (`brrrty init`, then `brrrty build`) and compares every file with the site's own 11ty build, in [brrrty/corpus](https://github.com/brrrty/corpus). On 2026-12-28, 122 of the 146 sites that could be compared came out byte-identical ([run](https://github.com/brrrty/corpus/actions/runs/52311671392); [what is compared and excluded](https://brrrty.com/docs/corpus/)). The chart shows how far each site gets.

<img src="https://raw.githubusercontent.com/brrrty/corpus/progress/progress/compat.svg" width="760" alt="Corpus compatibility: how many public 11ty sites reach each stage with Brrrty, from config not loading to byte-identical output, per daily run. The numbers are in progress/history.csv in brrrty/corpus.">

## Docs

- [Getting started](https://brrrty.com/docs/getting-started/): setting up, porting a config, checking the output
- [Node or Rhai](https://brrrty.com/docs/javascript-config/): the two ways to run a config
- [Configuration](https://brrrty.com/docs/configuration/): everything `brrrty.config.rhai` can do
- [Templates](https://brrrty.com/docs/templates/): what each language supports
- [`brrrty doctor`](https://brrrty.com/docs/doctor/) and [`brrrty serve`](https://brrrty.com/docs/serve/)
- [Differences from 11ty](https://brrrty.com/docs/differences/), [refusals](https://brrrty.com/docs/refusals/) and [the corpus](https://brrrty.com/docs/corpus/)
- [Stability](https://brrrty.com/docs/stability/): what won't break from 1.0
- [Changelog](CHANGELOG.md)
- [Benchmark](bench/README.md): a generated 1,000-post blog you can run yourself

## The name

Brrr + Eleventy = Brrrty, as in "money printer go brrr". Three Rs. It's also a nod to Bertie, who holds the Guinness World Record for the fastest tortoise.

Brrrty exists because Eleventy is great. Thank you to Zach Leatherman and the 11ty community. MIT licensed; see [LICENSE](LICENSE) and [NOTICE](NOTICE).
