---
title: Refusals
order: 5.5
summary: Why Brrrty stops instead of guessing, how to read what it says, and how to report one.
description: What a Brrrty refusal means and what to do about it.
lead: When Brrrty can't write a page exactly as 11ty would, it says so and doesn't write it.
---

## Why it stops

Brrrty's promise is byte-compatible output. A page that is nearly right is hard to notice: a feed with one date in another format, a list in another order. A build that fails is easy to notice. So where Brrrty can't reproduce something, or can't tell whether it can, it refuses the page, says why, and builds the rest. The build exits with status 1, so CI notices.

It also refuses where 11ty would stop the whole build, such as for a data file that won't parse or two pages with one permalink. `--strict` stops at the first error.

A few problems are bigger than one page. An unfinished `// TODO(brrrty)` in the config, a config method Brrrty doesn't run, or JavaScript whose results depend on the order pages are built in can change any page, so then nothing is written.

## How to read one

This page uses a filter that the config doesn't add:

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

- **The code** (`liquid-unknown-filter`) names the kind of problem.
- **The line with `×`** says what Brrrty can't do.
- **The frame** gives the file, line and column.
- **`help`**, when there is one, says what to try.

A line with `⚠` is a warning: it stops nothing.

## What to do

1. Run `npx brrrty doctor`. A build stops each page at its first problem; [`doctor`](/docs/doctor/) lists what that problem hid too, grouped by cause, with the biggest blocker first.
2. See whether it is something you can change: a filter or data file [still to port](/docs/getting-started/#1-port-the-config), a config that could [run in Node](/docs/javascript-config/), or one of the [known differences](/docs/differences/).
3. If not, report it.

## Report one

[Open an issue](https://github.com/brrrty/brrrty/issues) with:

- the whole message, and `brrrty --version`;
- the smallest site that shows it: usually the config, one template and any data it reads;
- what 11ty writes for that page.

A file that differs from 11ty's with no message at all is the most serious kind of bug. Please report those too. Leave out anything private: the tracker is public.
