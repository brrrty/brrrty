---
title: The corpus
order: 6
summary: The public 11ty sites Brrrty is tested on, what is compared, and how many match.
description: How Brrrty is compared with 11ty on public sites.
lead: The corpus is a set of public 11ty sites that Brrrty builds every day, to see how it does on sites it wasn't built for. The list and the results are in <a href="https://github.com/brrrty/corpus">brrrty/corpus</a>.
---

## What is compared

Each site is pinned to one commit, listed in [`sites.toml`](https://github.com/brrrty/corpus/blob/main/sites.toml). On a GitHub Actions runner, the site is built twice:

1. with its own 11ty, with the network off;
2. with Brrrty, after `brrrty init` and no hand edits.

Every file of the two outputs is compared, byte for byte. Both builds get the same frozen clock, time zone and locale, and the same seed for JavaScript's `Math.random`. Where 11ty itself writes a file differently from one build to the next, Brrrty's has to equal one of 11ty's in every file.

A site counts as byte-identical only when every file matches: none different, missing or extra.

## Results

On 2026-12-28, with Brrrty 0.2.202 ([the run](https://github.com/brrrty/corpus/actions/runs/52311671392)):

| | Sites |
|---|---|
| Byte-identical to 11ty | 122 |
| Every page builds, some files differ | 2 |
| Some pages build | 15 |
| Config loads, every page refused | 5 |
| Config doesn't load | 2 |
| **Compared** | **146** |
| Excluded | 56 |

Across the compared sites, 101,370 of 120,968 files were byte-identical.

The newest figures are in [`progress/history.csv`](https://github.com/brrrty/corpus/blob/progress/progress/history.csv), one row per day, and in this chart:

<img src="https://raw.githubusercontent.com/brrrty/corpus/progress/progress/compat.svg" width="760" alt="Corpus compatibility: how many public 11ty sites reach each stage with Brrrty, per daily run.">

## What is excluded, and why

A site is excluded when 11ty itself doesn't build it on the runner, since there is nothing to compare with. In the run above that was 56 of the 202 sites: 11ty's build failed for 52 and ran out of time for 3, and the packages of 1 didn't install. 11ty builds with the network off, so a site that fetches from the network as it builds is among them.

## Speed

Speed is measured only on byte-identical sites, on the same runner for both tools. Runs of 2027 start every timed build from an npm script, as sites are usually built, Brrrty's through the launcher its npm package installs; the run above called both tools directly. A site's ratio is the median of Brrrty's timed builds over the median of 11ty's. In the run above, the median ratio of a first build was 1.50 on 121 sites (96 of them slower than 11ty), and of a build after a content edit 0.94 on 103 sites (40 slower). [Node or Rhai](/docs/javascript-config/#what-each-costs-in-speed) says what that means for your site.
