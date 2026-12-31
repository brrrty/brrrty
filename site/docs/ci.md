---
title: Faster deploys on CI
order: 1.7
summary: Keep Brrrty's cache folder between CI builds on GitHub Actions, Netlify, Vercel or Cloudflare Pages, so a content edit skips the order check.
description: Cache setup for Brrrty on GitHub Actions, Netlify, Vercel and Cloudflare Pages.
lead: A site whose JavaScript runs in Node is checked on its first build, which takes longer than 11ty's on many sites. A build after a content edit leaves the check out, if it finds the record the last check left. On CI that means keeping one folder between builds.
---

This page is for sites with `config.set_js_config("node")` or `config.set_js_data("node")` in `brrrty.config.rhai`. A config ported to Rhai, with no other JavaScript, has no order check and nothing to cache.

You need Brrrty 0.2.215 or later. Earlier releases run the check on every CI build, whatever you cache.

The record is in `brrrty/` in your cache folder: `~/.cache` on Linux, or `XDG_CACHE_HOME` where that is set. [Configuration](/docs/configuration/#javascript-data) says what counts as a content edit.

## GitHub Actions

Add this step to your build job, before the build:

```yaml
- uses: actions/cache@v6
  with:
    path: ~/.cache/brrrty
    key: brrrty-${{ runner.os }}-${{ github.run_id }}
    restore-keys: brrrty-${{ runner.os }}-
```

The key is new in every run, so each run saves what it leaves, and `restore-keys` restores the latest one. A new branch starts from the default branch's cache.

## Netlify

Netlify keeps what a [build plugin](https://docs.netlify.com/extend/develop-and-share/develop-build-plugins/) asks it to. Add a local plugin of three files to your repository.

`plugins/brrrty-cache/manifest.yml`:

```yaml
name: brrrty-cache
```

`plugins/brrrty-cache/package.json`:

```json
{ "type": "module" }
```

`plugins/brrrty-cache/index.js`:

```js
import os from "node:os";
import path from "node:path";

const folder = path.join(os.homedir(), ".cache", "brrrty");

export const onPreBuild = async ({ utils }) => {
  await utils.cache.restore(folder);
};
export const onPostBuild = async ({ utils }) => {
  await utils.cache.save(folder);
};
```

Then add to `netlify.toml`:

```toml
[[plugins]]
package = "./plugins/brrrty-cache"
```

This follows Netlify's docs for [its cache functions](https://github.com/netlify/build/blob/main/packages/cache-utils/README.md). We haven't tried it on Netlify.

## Vercel

Vercel [keeps `.cache` in your repository](https://vercel.com/docs/deployments/troubleshoot-a-build#what-is-cached) when the project's Framework Preset is Eleventy. Keep that preset, and override its Build Command with:

```sh
XDG_CACHE_HOME="$PWD/.cache" npm run build
```

Keep `_site` as the Output Directory. Vercel keeps a cache for each branch, and a new branch starts from production's. We haven't tried this on Vercel.

## Cloudflare Pages

Cloudflare Pages [keeps `.cache`](https://developers.cloudflare.com/pages/configuration/build-caching/) for a project it detects as Eleventy, once you turn on **Settings > Build > Build cache**. Set the build command to:

```sh
XDG_CACHE_HOME="$PWD/.cache" npm run build
```

The cache is removed seven days after it was last read. We haven't tried this on Cloudflare Pages, and it is about Pages, not Workers Builds.

If your site is in a subfolder of the repository, check where the host looks for `.cache`.

## Check that it works

A build that leaves the check out says so:

```
The order check was skipped: only content changed since the order check last passed (`--order-check` runs it).
```

The first build after you set this up, and the first after you update Brrrty or Node or change code or templates, still checks. If a content edit doesn't skip it, set `BRRRTY_JS_TRACE=1` for one build and look for `the order check can't be skipped`, which says why. It also prints much else.

The check runs again if:

- the project is built in another folder than last time;
- the site's code writes a file into the project that isn't committed or in `.cache`, and it isn't there on a fresh clone, or comes out different;
- an environment variable that starts with `ELEVENTY_` or `BRRRTY_`, or `NODE_ENV`, `NODE_OPTIONS`, `NODE_PATH` or `TZ`, differs from one build to the next.

## What to expect

Measured on GitHub's `ubuntu-latest` runners on 2026-12-31: each job cloned the site into the folder the job before it used, installed it again, restored the cache, added a line to one page and built. Medians of five builds, from [this run](https://github.com/brrrty/corpus/actions/runs/52990971204):

| Site | 11ty | Brrrty, no cache | Restored with `actions/cache` | Restored into `.cache` |
|---|---|---|---|---|
| [datainkio/portfolio-frontend](https://github.com/datainkio/portfolio-frontend), 686 files | 3.4 s | 5.7 s | 2.8 s | 2.8 s |
| [DFE-Digital/bat-design-history](https://github.com/DFE-Digital/bat-design-history), 7,417 files | 6.2 s | 20.1 s | 5.2 s | 5.1 s |

The `.cache` column is the command for Vercel and Cloudflare Pages, run on a GitHub runner, not on those hosts.
