---
title: Stability
order: 5.8
summary: What won't break from 1.0, and the test or CI job that holds each promise.
description: Brrrty's promises about output, refusals, interfaces and supported versions.
lead: What you can rely on from Brrrty 1.0, and what holds each promise. Before 1.0, any of it may change.
---

A promise is on this page only if a test or a CI job checks what it says. Test names are paths in [the repository](https://github.com/brrrty/brrrty).

## Output

For a site that builds, the files Brrrty writes are byte for byte the ones 11ty writes. A difference is a bug, and fixing one can change your output, in a patch release too.

A promise isn't a proof: [open issues](https://github.com/brrrty/brrrty/issues) include differences we know of and haven't fixed, some of them with no error.

What 11ty itself writes differently from build to build, such as a [random filter's](/docs/configuration/#random-filters) result or the current time, is outside the promise. So are the [documented differences](/docs/differences/).

Held by:

- `crates/brrrty/tests/fixtures.rs::every_fixture_matches_reference_output`, run by `ci.yml` on every push, compares each fixture's build with files from real 11ty, and `crates/brrrty/tests/init.rs::ported_fixtures_match_eleventy` does the same with the configs `brrrty init` writes, where the whole config becomes Rhai. Only identical bytes pass: `crates/brrrty/tests/fixtures.rs::a_whitespace_difference_fails_the_comparison`. `crates/brrrty/tests/stability.rs::no_fixture_is_marked_as_written_by_hand` fails on a fixture that says its files came from anywhere else.
- The daily [corpus run](/docs/corpus/), which compares public sites with their own 11ty. It fails when [a site stops being identical](#public-sites).

### The order check

The output promise has a limit on sites whose JavaScript runs in Node. 11ty builds pages in one order and Brrrty in another, so a function that keeps something from one page to the next can give a different result. Before it writes anything, Brrrty runs the site's JavaScript again in other orders, and compares the results. For some differences it builds again one page at a time, in the order it takes to be 11ty's, and writes that if it passes the check (`crates/brrrty/tests/js_templates.rs::state_kept_between_renders_follows_11tys_page_order`). Any other difference it finds is refused (`crates/brrrty/tests/js_computed_waits.rs::a_difference_that_only_one_order_shows_is_refused`).

It tries some orders, not every one, and the order it takes to be 11ty's can be wrong. So a function that shares a variable between pages, or with another function, can give a page that 11ty may not write, with no error. These do, for example:

- a computed function that [waits and caches its result, or remembers the first page](https://github.com/brrrty/brrrty/issues/1529);
- [a variable one folder's page sets and another's reads](https://github.com/brrrty/brrrty/issues/1530);
- [a filter in a computed text and a computed function](https://github.com/brrrty/brrrty/issues/1520) that share a variable;
- [two transforms](https://github.com/brrrty/brrrty/issues/1046) that share a variable.

The first two were found on sites with several folders that have their own data files; the last two need no such folders. The [open issues](https://github.com/brrrty/brrrty/issues) have others.

The check runs:

- on a site's first build (`crates/brrrty/tests/js_order_check_record.rs::a_content_edit_skips_the_check`), and so on every CI build that doesn't keep Brrrty's cache folder;
- after a change to anything but content, such as code or the config (`crates/brrrty/tests/js_order_check_record.rs::any_other_change_runs_the_check`);
- when you ask, with `--order-check` or `config.set_order_check(true)` (`crates/brrrty/tests/js_order_check_record.rs::the_flags_and_the_config_say_whether_it_runs`);
- in `brrrty doctor`, always (`crates/brrrty/tests/js_order_check_record.rs::doctor_checks_whatever_is_kept`).

A build where only content changed since the check last passed usually leaves it out, so [a content edit can go unchecked](/docs/configuration/#javascript-data) until the next check. `--no-order-check` and `config.set_order_check(false)` turn it off for builds (`crates/brrrty/tests/js_data.rs::the_order_check_can_be_skipped_and_doctor_still_runs_it`).

To stay clear of all this, work a value out from the function's arguments and the page's own data, and keep nothing between calls (`crates/brrrty/tests/js_computed_waits.rs::a_function_that_waits_and_keeps_nothing_is_built`). For a value that depends on the other pages, such as a number in a series, sort a copy of the collection by something fixed, like date and then input path, and work it out from that each time (`crates/brrrty/tests/js_computed_waits.rs::a_function_that_sorts_a_copy_of_the_collection_is_built`).

## Refusals

Brrrty [refuses](/docs/refusals/) what it can't match. A release may build what an earlier one refused.

For what the test fixtures cover, a release refuses something the one before it built only for a stated reason, such as a page that was wrong. Without one, it is a regression.

Held by `cargo xtask check-fixtures-kept`, which `ci.yml` runs on every pull request. When a page of a fixture becomes refused, a fixture's sources change, or a fixture or one of its expected files goes away, it fails until a commit message says why.

Your site may use something no fixture does, so run your build before you take a new version.

### Public sites

Each full [corpus run](/docs/corpus/) on `main` is compared with the one before. It fails, naming the site, when a site that was byte-identical isn't now, when pages that built are refused, or when such a site has no result. A site 11ty itself didn't build that day is checked again in a later run.

Held by the [corpus workflow](https://github.com/brrrty/corpus/blob/main/.github/workflows/corpus.yml) and [its tests](https://github.com/brrrty/corpus/blob/main/scripts/test_lost.py). This finds a loss after it is merged: it doesn't stop a pull request or a release, and a loss fails one run, not each one after it.

## Interfaces

From 1.0, removing or renaming anything in this section, or changing what an exit code means, needs a new major version. A release can add to it. `crates/brrrty/tests/stability.rs::every_test_and_job_the_page_names_exists` and the tests below hold these lists to the code.

### Commands and flags

Held by `crates/brrrty/tests/stability.rs::commands_and_flags_are_the_ones_listed`. `brrrty` with no command is `brrrty build`.

| Command | Flags |
|---|---|
| `build` | `--input` `--output` `--js-data` `--js-config` `--no-order-check` `--order-check` `--passthrough` `--strict` `--quiet` |
| `serve` | `--port` `--host` `--input` `--output` `--js-data` `--js-config` `--no-order-check` `--order-check` `--passthrough` `--strict` `--quiet` |
| `init` | `--dir` `--yes` `--dry-run` |
| `doctor` | `--json` `--verify` `--yes` `--input` `--output` `--js-data` `--js-config` `--passthrough` |

### Exit codes

| Code | Meaning | Held by |
|---|---|---|
| 0 | It worked. | `crates/brrrty/tests/cli.rs::builds_and_prints_summary` |
| 1 | Something is refused or failed. | `crates/brrrty/tests/cli.rs::errors_exit_1_and_show_location_and_issue_link` |
| 2 | The command was used wrongly. | `crates/brrrty/tests/doctor.rs::usage_errors_exit_2` |
| 101 | Brrrty crashed, which is a bug. | `crates/brrrty/tests/cli.rs::an_uncontained_panic_is_a_bug_report_and_101` |
| 130, 143 | `doctor --verify` was stopped by Ctrl-C or SIGTERM. | `crates/brrrty/tests/doctor.rs::ctrl_c_during_verify_stops_cleanly_at_any_moment`, `crates/brrrty/tests/doctor.rs::sigterm_during_verify_stops_cleanly_at_any_moment` |

### Config functions

The functions of the `config` object in `brrrty.config.rhai`, with the arguments [Configuration](/docs/configuration/) gives them. `crates/brrrty/tests/stability.rs::every_form_of_the_listed_config_functions_runs` calls each form, and `crates/brrrty/tests/stability.rs::every_registered_form_of_a_config_function_is_called` checks that none is left out:

`config.add_passthrough_copy`, `config.add_filter`, `config.add_random_filter`, `config.add_nondeterministic_filter`, `config.add_collection`, `config.add_global_data`, `config.add_layout_alias`, `config.add_plugin`, `config.add_template_formats`, `config.set_template_formats`, `config.set_front_matter_excerpt`, `config.set_use_gitignore`, `config.set_js_data`, `config.set_js_config`, `config.set_order_check`, `config.amend_library`, `config.ignores.add`, `config.ignores.delete`.

### Rhai helpers

The functions, methods and token fields Brrrty adds to Rhai, described in [Configuration](/docs/configuration/). `crates/brrrty/tests/stability.rs::every_form_of_the_listed_helpers_runs` calls each form, and `crates/brrrty/tests/stability.rs::every_registered_helper_is_listed` checks that none is left out. Rhai's own functions aren't Brrrty's to promise.

- Dates: `now`, `date`, `year`, `get_time`, `date_to_utc_string`, `to_locale_date_string`, `to_iso_string`, `get_full_year`, `get_month`, `get_date`, `get_day`, `get_hours`, `get_minutes`, `get_seconds`, `get_milliseconds`, `get_timezone_offset`, `luxon_format`
- JavaScript's behaviour: `to_fixed`, `to_locale_string`, `locale_compare`, `js_string`, `json_stringify`, `js_concat`, `js_div`, `js_round`, `truthy`, `js_sort`, `js_sort_by`, `random`, `null_value`
- Text: `regex_replace`, `regex_split`, `regex_test`, `url_hostname`, `markdown`, `markdown_inline`
- Files: `read_text`, `read_json`, `read_dir`, `file_exists`, `parse_csv`, `git_head`
- Arrays: `sort`, `reverse`, `slice`, `map`, `filter`, `reduce`, `to_array`
- Objects: `object`, `keys`, `values`, `entries`, `len`, `is_empty`, `contains`, `remove`
- Collection API: `get_all`, `get_all_sorted`, `get_filtered_by_tag`, `get_filtered_by_tags`, `get_filtered_by_glob`
- Markdown rules: `markdown_it`, `render`, `render_token`, `render_attrs`, `escape_html`, `attr_get`, `attr_set`, `attr_join`, `attr_index`, `attr_push`
- Tokens: `tokens.len`, `tokens.length`, `token.type`, `token.tag`, `token.content`, `token.markup`, `token.info`, `token.nesting`, `token.level`, `token.block`, `token.hidden`, `token.attrs`, `token.children`, `token.map`, `token.meta`

### JSON output

The fields of `brrrty doctor --json`, held by `crates/brrrty/tests/stability.rs::doctor_json_has_the_listed_fields`. `schema` is 1, and is raised when a field changes meaning.

- `report`: `schema`, `brrrty`, `verdict`, `builds`, `blockers`, `pages`, `groups`, `notes`, `jsData`, `jsConfig`, `verify`
- `pages`: `total`, `building`, `mayBuild`, `exact`
- `group`: `cause`, `blocker`, `mayBuild`, `title`, `help`, `pages`, `pages_exact`, `hides_pages`, `templates`, `also_blocks`, `locations`
- `location`: `path`, `line`, `column`, `message`
- `jsData`: `mode`, `source`, `node`, `files`
- `node`: `path`, `version`, `tz`
- `file`: `path`, `state`, `differsAt`
- `jsConfig`: `mode`, `file`, `functions`, `unsupported`, `error`
- `function`: `kind`, `name`, `calls`, `ms`
- `unsupported`: `method`, `file`, `line`
- `verify`: `eleventy`, `files`, `identical`, `different`, `random`, `missing`, `extra`, `eleventy_seconds`, `brrrty_seconds`, `byte_compatible`, `compared_identical`, `verdict`, `differences`, `error`
- `difference`: `path`, `outcome`, `diff`

`jsData.node` needs Node, `file.differsAt` is only on a port that differs, and `jsConfig.error` and `verify.error` only when the config or 11ty failed.

### Not covered

The wording of messages, `BRRRTY_JS_TRACE` output, what is in the cache folder, and the Rust APIs of the crates can change in any release.

## Supported versions

Changing the platforms or the Node floor below fails `crates/brrrty/tests/stability.rs::the_platforms_and_versions_are_the_codes` until this page changes with it. The same test holds the 11ty version to the one the fixtures are built with. `crates/brrrty/tests/stability.rs::ci_runs_the_oldest_node_and_rust` holds the two jobs below to the oldest versions.

- **11ty:** 3.1.8. The fixtures' expected files come from it. A few fixtures, for the places where 2.x differs, come from 2.0.1; for 2.x the output promise reaches only what they cover. The corpus builds other versions too, without a promise.
- **Node,** only needed to run your site's JavaScript: Node 18 or later (`crates/brrrty-node/src/find.rs::an_old_node_is_too_old`). The `oldest-node` job of `ci.yml` builds some fixtures with JavaScript data and config on Node 18 and compares them with 11ty's files; the rest of the suite doesn't run there. The output promise is for the current releases of Node 22 and 24, which the corpus builds with. On other versions [some ordering can differ](https://github.com/brrrty/brrrty/issues/1013).
- **Rust,** only needed for `cargo install brrrty`: Rust 1.89 or later. The `oldest-rust` job of `ci.yml` runs `cargo check` with it; the tests don't run on it.
- **Platforms:** prebuilt binaries for `linux-x64`, `linux-arm64`, `darwin-x64` and `darwin-arm64`, each started and checked by `release.yml` before it is published. The full test suite, and so the output promise, is held on Linux x64 (`ci.yml`) and on macOS on Apple silicon (`macos.yml`). A pull request waits for the Linux run; the macOS one runs on `main` after the merge, and daily.

### How support ends

From 1.0:

- A platform or a Node version on this page is dropped only in a minor or major release, never a patch, and the changelog of an earlier release says it is coming.
- A Node version is dropped no sooner than its own [end of life](https://github.com/nodejs/Release).
- Brrrty moves to a newer 11ty only in a minor or major release, whose notes name both versions.

Held by `.github/scripts/check-release.mjs` (see [Release notes](#release-notes)).

## Release notes

A release's section of [the changelog](https://github.com/brrrty/brrrty/blob/main/CHANGELOG.md), which is also its release notes, says what it changes:

- each pull request that changes the pages Brrrty writes is named by a "Changes output" line;
- an interface, platform or Node version that was listed on this page and is gone is named by a "Removed" line, and from 1.0 an interface goes only in a new major version;
- a platform or Node version that is going to be dropped is named by a "Will remove" line in an earlier release, as [How support ends](#how-support-ends) says;
- a release where a test fixture's page is newly refused has a "Newly refused" line.

Held by `.github/scripts/check-release.mjs`, which `ci.yml` runs on the pull request that changes the version and `release.yml` on the tag, before anything is published (tests: `.github/scripts/check-release.test.mjs`). Which pull requests change output is what their `output-change` label says, so one left without the label is missed.

## Not promised yet

Nothing checks these, so they aren't promises until something does:

- [the whole test suite](https://github.com/brrrty/brrrty/issues/1538) passing on the oldest Node, and the tests running on the oldest Rust.

## Speed

Speed is measured, not promised. Some sites build more slowly than with 11ty, above all on a first build that runs a lot of JavaScript.

- The daily corpus run times both tools on every byte-identical site; the latest figures are on [the corpus page](/docs/corpus/#speed).
- `bench.yml` builds a generated blog with both tools for every release ([benchmark](https://github.com/brrrty/brrrty/tree/main/bench)).
