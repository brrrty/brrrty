---
title: Node or Rhai
order: 1.2
summary: The two ways to run your config, what each needs and costs, and how to go from one to the other.
description: Run your 11ty config in Node as it is, or port it to Rhai.
lead: Brrrty can run your 11ty config in your own Node, as it is, or you can port it to Rhai, which Brrrty runs itself. Both give the same output. They differ in what they need and how fast they build.
---

## The two ways

Either way, Brrrty reads a small file at the project root, `brrrty.config.rhai`. 11ty keeps reading `eleventy.config.js`, so both tools keep working on the same site.

**In Node, as it is.** The whole file can be one line:

```rust
config.set_js_config("node");
```

Brrrty then loads your 11ty config in your Node, and its filters, shortcodes, collections, transforms, events and plugins run there. `config.set_js_config("node")` turns [JavaScript data](/docs/configuration/#javascript-data) on too.

**Ported to Rhai.** The same calls, in [Rhai](https://rhai.rs), a small scripting language:

```rust
config.add_passthrough_copy("src/images");
config.add_filter("shout", |s| s.to_upper() + "!");
config.add_collection("posts", |api|
    api.get_filtered_by_glob("./src/posts/*.md").reverse());

#{ dir: #{ input: "src" } }
```

`npx brrrty init` picks for you. It ports what it can to Rhai, and when something is left that Node can run, it writes `config.set_js_config("node")` and leaves that part to Node, with a `// Left out:` comment quoting it.

The two mix: in one file, what is written in Rhai wins over what the JavaScript config sets under the same name.

## What each needs

| | In Node | In Rhai |
|---|---|---|
| Node | 18 or later, and your site's packages installed | Not for the config. JavaScript data files and templates still need it unless you port them too. |
| Your code | Unchanged | Filters, collections and data written again in Rhai |
| Plugins | 11ty plugins run. A few have a version built into Brrrty that runs instead. | `rss`, `syntaxhighlight`, `htmlbase`, `idattribute`, `inputpathtourl` and `render` |
| Shortcodes | Yes | Not yet |

A config method Brrrty doesn't run yet stops the whole build from writing pages, with the method, file and line, rather than being skipped. Methods that only change watching or the dev server are left out with a warning.

## What each costs in speed

A site whose JavaScript runs in Node pays for two things: calls between Brrrty and Node, and the **order check**. Brrrty builds pages in a different order than 11ty, so before writing anything it runs the site's JavaScript again in other orders and compares. A build where only content changed since the check last passed leaves it out (see [JavaScript data](/docs/configuration/#javascript-data) for what counts as content, and what that risks).

Measured on the public sites in [the corpus](/docs/corpus/) that run their config in Node and come out byte-identical, on 2026-12-28 with Brrrty 0.2.202 ([the run](https://github.com/brrrty/corpus/actions/runs/52311671392)):

| Build | Sites timed | Median time against 11ty's | Slower than 11ty |
|---|---|---|---|
| First build, with the order check | 116 | 1.58 times | 95 |
| After a one-line content edit | 101 | 0.94 times | 40 |

So in Node, expect a first build, or a build after a code or template change, to take longer than 11ty's on many sites, and a build after a content edit to take about as long. Measure yours with `npx brrrty doctor --verify`, which prints both times for a first build.

A config ported to Rhai, on a site with no other JavaScript, has no Node to start and no order check. The one measurement to go by is joshtronic.com, a 2,272-file blog ported to Rhai: its clean build took 0.85 s against 11ty's 2.32 s on a MacBook Pro (Apple M4), 1.47 s against 3.82 s on a GitLab shared runner, and 1.87 s against 4.80 s on a GitHub Actions runner (measured November 2026). Your site will differ.

To make a Node config faster without porting it:

- Mark filters that depend only on their arguments with [`{ brrrtyPure: true }`](/docs/configuration/#javascript-data).
- In CI, [keep Brrrty's cache folder between runs](/docs/ci/), so content-only builds can leave the order check out.
- `--no-order-check` skips the check altogether. A page that depends on build order is then written as Brrrty's order gives it, which may not be 11ty's.

## From Node to Rhai

Port one thing at a time; the rest keeps running in Node.

1. Write the Rhai version of a filter or collection that a `// Left out:` comment quotes. The [configuration reference](/docs/configuration/) lists the calls, and [Rhai is not JavaScript](/docs/configuration/#rhai-is-not-javascript) the differences that bite.
2. Run `npx brrrty doctor --verify` to check that every file still matches.
3. Once the JavaScript config does nothing the Rhai file doesn't, delete `config.set_js_config("node");`.
4. Port [JavaScript data files](/docs/getting-started/#2-javascript-data-files) the same way, if you want the build to need no Node.

Shortcodes and plugins Brrrty has no version of can't be ported yet. A site that uses them stays in Node.

## From Rhai to Node

Add `config.set_js_config("node");` and delete the Rhai lines you want your JavaScript to take over, since Rhai wins where both set the same thing. `--js-config=off` on `brrrty build`, `serve` or `doctor` shows, for one run, what builds without it.
