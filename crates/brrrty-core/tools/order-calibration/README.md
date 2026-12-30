# 11ty order calibration

`src/order.rs` reproduces the order 11ty adds templates to its template map,
which decides the order of `collections` keys, what a collection pagination
sees, and the order content renders in. It does that by simulating 11ty's
microtask queue while it loads template data, with step counts measured on
11ty itself. These tools measure them again and check the model.

Needs Node and Python 3, and an install of the 11ty version Brrrty targets.

```sh
ELEVENTY_DIR=/path/to/node_modules/@11ty/eleventy \
  python3 crates/brrrty-core/tools/order-calibration/calibrate.py 80 1
```

The arguments are the number of sites and a seed, then optional flags:

- `njk` mixes Nunjucks templates and layouts into the sites (Brrrty
  doesn't render them, but they still take their place in the order).
- `dates` gives each page its date in one of 11ty's ways: front matter, a
  `YYYY-MM-DD` in the file or folder name, `Last Modified`, `Created`, or
  none. The last three read the disk, so those pages finish after the
  others, in the order the disk answers; they are compared as a set.

```sh
ELEVENTY_DIR=... python3 crates/brrrty-core/tools/order-calibration/calibrate.py 80 12 dates njk
```

- `imports` adds `eleventyImport.collections` to front matter and
  directory data, and a few templates that paginate a collection. These
  don't move the map order, but they reorder 11ty's collections graph
  (`src/collections.rs`), which decides the keys of `collections` and the
  order content renders in. Set `BRRRTY` to a Brrrty binary to check it:
  the script then builds each site with 11ty and with Brrrty and compares
  `keys.txt` and every file both write.

```sh
ELEVENTY_DIR=... BRRRTY=target/release/brrrty \
  python3 crates/brrrty-core/tools/order-calibration/calibrate.py 100 31 imports
```

- `config` writes an `eleventy.config.js` that adds 1 to 3 collections
  (`addCollection`, over every collection API method, some reversed, some
  returning an object `{ x: items, n: count }`) and the same in
  `brrrty.config.rhai`, and has templates tagged with, paginating,
  importing, or paginating a path into (`collections.c1.x`) one. 11ty
  computes these under `[keys]`, which reorders its graph. Needs `BRRRTY`
  to check anything beyond the map order; `keys.liquid` also prints each
  config collection.

```sh
ELEVENTY_DIR=... BRRRTY=target/release/brrrty \
  python3 crates/brrrty-core/tools/order-calibration/calibrate.py 100 42 config
```

**Calibrated** means the last line reads `0 mismatches over N sites`: on
every generated site 11ty builds, the simulation gives the same templates,
in the same order, each added in the same microtask round. The script exits
1 otherwise. The last calibration (11ty 3.1.8) gave 0 mismatches over 74
sites (seed 1, 6 skipped because 11ty refused them); with `njk` 0 over 74
(seed 7) and 0 over 72 (seed 8); with `dates` 0 over 79 (seed 11); with
`dates njk` 0 over 76 (seed 12). With `BRRRTY` set: `imports` 0 over 78
(seed 31), `imports dates njk` 0 over 77 (seed 32), `imports reads` 0 over
46 (seed 33). With `config` (Plan 8): `config` 0 over 46 (seed 42),
`config imports` 0 over 41 (seed 43), `config dates njk` 0 over 47 (seed
44), `config imports reads` 0 over 25 (seed 45), `config imports dates njk` 0 over 32 (seed 46). About half the `config`
sites are skipped because 11ty refuses them with "Could not find
pagination data" (for example, a template tagged with a config
collection's name comes before `[keys]`, so a path into another config
collection isn't there yet). Brrrty refuses the same: checked on all 16
such sites among 30 (seed 42). Many `imports` sites are skipped because 11ty refuses them
("Could not find pagination data"); Brrrty refuses the same template
(checked by hand on 13 of them).

- `ext` adds pages and layouts that config `addExtension` entries compile
  (plain `compile`, no `getData`): `.txt2`, `.scss`, and `.mod.css` beside
  `.css` in either order. A collection lists `getAll()`. Needs `BRRRTY` to
  check the output. `EXT_COST` overrides the step count of the engine class
  they share.

- `jslayouts` adds JavaScript layouts (`.11ty.js`, `.cjs`, `.mjs`), some with
  a parent, some importing another module, some waiting for a timer or a
  file (a top-level `await`, or async data). Node reads the file of an
  `import()` without waiting for the disk, so those that don't wait have a
  fixed place too. One that waits comes after all else, among the pages that
  read their date from the disk (add `undated`) in any order.
  An imported module adds steps by what it imports in turn, and a layout with
  two names is imported once only if 11ty asks for both in the same
  millisecond. Brrrty refuses to show the order where either would change it:
  the last line counts those sites. Needs `BRRRTY` to check the output.

The step counts depend on Node: `order.rs` and `sim.py` hold the ones for Node
24 and, on 3.x, Node 22, where only the engine loads differ. On Node 24
the first config extension's engine takes 18 (Liquid 10), 15 of them the
import of the class all of them share, so a later one takes 4.

With `dates` and `BRRRTY` set, a site or two in 80 can differ in the output
alone: 11ty's own order then changes from build to build (undated pages, or
folders its glob answers in another order). Build such a site many times
before looking for a wrong step: seed 12's sites 32 and 48 (`dates ext`) gave
two orders in 20 builds, the commoner one Brrrty's.

These runs were on macOS. 11ty's glob doesn't sort, so on Linux its order
among templates that settle in the same round may differ; Brrrty's is the
same on both.

## 11ty 4

The same model with other step counts (`Timing` in `src/order.rs`), picked by
the version in `ELEVENTY_DIR`. 4.x also reads a file's dates synchronously, so
only the `git` dates put a page last. Calibrated on 4.0.0-alpha.12 with Node 24
on Linux (`brrrty/corpus`, the Calibrate workflow, `node=24`). Run it with that
input, and pass `costs=21` with `ext` (the input overrides the step count): the
Node default is 26, where 4.x loads every engine in 10 steps and
3.1.8's rounds come out 2 lower than on Node 24.

## Files

- `events.mjs` patches 11ty's classes in-process and prints each
  template's map order and timing. With `-v` it also prints every engine
  and layout promise call and settle: read these to find a new step count.
- `gen_site.py` writes a random site weighted toward data files, layout
  chains, directory-data layouts and `name`/`name.ext` layout spellings.
- `site_model.py` reads a generated site into the simulator's inputs.
- `sim.py` is the simulation, with the same model and constants as
  `src/order.rs`.
- `calibrate.py` runs all of the above and compares.
- `js_data_repeat.py` builds one small site with two JavaScript data files
  many times and counts the orders its `collections` came out in. On 11ty
  3.1.8 the order changed in 6 of 840 builds, idle and under load, so
  Brrrty doesn't follow one (`src/any_order.rs`).

## Upgrading the 11ty reference version

When `ELEVENTY_VERSION` in `src/build.rs` changes:

1. Rerun the calibration above against the new 11ty: plain, with `njk`,
   with `dates njk`, with `imports` and with `config` (both with `BRRRTY`
   set). If it reports
   mismatches, use `events.mjs -v` on a failing site to find the changed
   step, then update `sim.py` and `src/order.rs` together until it reports
   0 mismatches.
2. Regenerate the order fixtures: `cargo xtask fixtures-refresh order`,
   `cargo xtask fixtures-refresh order-data`, `cargo xtask
   fixtures-refresh order-dates` and `cargo xtask fixtures-refresh
   collections-config`. Then run `cargo test --workspace`.
