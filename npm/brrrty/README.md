# Brrrty

**Eleventy, but make it go brrr.**

Brrrty is a fast, independent static site generator written in Rust that builds your existing 11ty site with byte-compatible output. Three Rs, like "go brrr".

Try it on a copy of your site first; `npx brrrty doctor --verify` compares every file with your 11ty build. See the [repository](https://github.com/brrrty/brrrty) for benchmarks and [the docs](https://brrrty.com/docs/) for what works.

## Install

In your 11ty site's folder:

```sh
npx brrrty init
```

`brrrty init` adds `brrrty` to `devDependencies`, sets the `build` and `start` scripts, and writes `brrrty.config.rhai` from your 11ty config. What it can't port to Rhai it leaves to your own Node ([Node or Rhai](https://brrrty.com/docs/javascript-config/)); what neither can do gets a `// TODO(brrrty):`, and Brrrty builds no pages until those are dealt with. It shows the changes as a diff and asks first. Then run `npm install` and `npm run build`. See [Getting started](https://brrrty.com/docs/getting-started/).

To set it up by hand instead:

```sh
npm install --save-dev brrrty
```

Then point your scripts at it:

```json
"scripts": {
  "build": "brrrty build",
  "start": "brrrty serve"
}
```

Or run it once with `npx brrrty build`.

## How it is installed

This package is a small launcher. The Brrrty binary comes prebuilt in a package for your platform, which npm picks from this package's optional dependencies:

| Platform | Package |
|---|---|
| macOS, Apple Silicon | `@brrrty/darwin-arm64` |
| macOS, Intel | `@brrrty/darwin-x64` |
| Linux, arm64 | `@brrrty/linux-arm64-musl` |
| Linux, x64 | `@brrrty/linux-x64-musl` |

The Linux binaries are static, so they run on Alpine and on glibc distributions alike. Nothing is downloaded or compiled at install time and there are no install scripts, so `npm ci --ignore-scripts` works. Installs that skip optional dependencies (`--omit=optional`) leave the binary out, and `brrrty` says so when it runs.

On other platforms, build Brrrty from source with `cargo install brrrty`.

The launcher passes arguments, input and output through unchanged and exits with the binary's exit status. Ctrl-C, Ctrl-\\ and SIGTERM reach the binary, so `brrrty serve` stops cleanly under `npm run` and `npx`, and if the launcher itself is killed, `brrrty serve` stops on its own. Ctrl-Z suspends npm and the launcher but not `brrrty serve`, which keeps serving until you resume and stop it.

## License

MIT
