---
title: Templates
order: 3
summary: Liquid, Nunjucks, Markdown and HTML, the filters each has, layouts, data, and what Brrrty refuses.
description: Template languages, filters and shortcodes in Brrrty.
lead: Brrrty renders the template languages 11ty has built in, configured the way 11ty 3.1.8 configures them, and mixes them the way 11ty does.
---

| Files | Rendered as |
|---|---|
| `.liquid` | Liquid (LiquidJS 10.30.1, as 11ty sets it up) |
| `.njk` | Nunjucks 3.2.4, as 11ty sets it up |
| `.md` | Liquid, then Markdown. `markdownTemplateEngine` can make it Nunjucks or nothing. |
| `.html` | Liquid. `htmlTemplateEngine` can make it Nunjucks or nothing. |
| `.11ty.js`, `.11ty.cjs`, `.11ty.mjs` | JavaScript, in your own Node, with `config.set_js_data("node")` (see [JavaScript templates](#javascript-templates)); refused with `template-unsupported` without it |
| `.webc`, `.pug`, `.hbs`, `.mustache`, `.ejs`, `.haml`, `.jsx`, `.tsx`, `.mdx` | In 11ty these are templates only when the config adds them, with a plugin or `addExtension`. With the [config in Node](/docs/javascript-config/) they build as your config sets them up; without it they are skipped with a warning |

Pages, layouts and includes can be in any mix: a Markdown page in a Nunjucks layout, a Liquid layout around a Nunjucks page. `templateEngineOverride` works as in 11ty. With `11ty.js`, a text page is used as written (`11ty.js,md`: as Markdown, with no template language), and a JavaScript template renders as usual (`11ty.js,md`: then as Markdown). Markdown is a port of markdown-it, set up like 11ty's, with HTML allowed.

## What works across all of them

- **Layouts.** `layout` in front matter or data, looked up in the layouts folder (`_includes`, or `dir.layouts`/`dir.includes`) with 11ty's extension order, after `add_layout_alias` aliases. Layouts can have their own layout, and their front matter merges under the page's.
- **The data cascade.** Global data from `_data` (JSON and `.rhai`), layout data, folder and template data files, front matter and `eleventyComputed`, merged deeply in 11ty's order. Pages get `page`, `eleventy`, `pkg` and `collections`.
- **Permalinks**, including templated and computed ones.
- **Pagination** over lists and objects, with `size`, `alias`, `reverse`, `filter`, `resolve: values` and `generatePageOnEmptyData`.
- **Collections** from `tags`, `collections.all`, `eleventyExcludeFromCollections`, and the order `eleventyImport.collections` sets. `templateContent` and `content` of collection items work, including pages that read each other's content.
- **Dates** print in the machine's local time zone, as in 11ty. Set `TZ` to get the same output on every machine.

## Liquid

The tags are LiquidJS's: `assign`, `capture`, `case`, `comment`, `cycle`, `decrement`, `echo`, `for` (with `break`, `continue` and `else`), `if`, `include`, `increment`, `layout` and `block`, `liquid`, `raw`, `render`, `tablerow` and `unless`.

The filters are LiquidJS's standard set: string filters such as `append`, `capitalize`, `downcase`, `escape`, `remove`, `replace`, `split`, `strip_html`, `truncate` and `truncatewords`; array filters such as `concat`, `first`, `group_by`, `join`, `map`, `reverse`, `sort`, `sort_natural`, `uniq`, `where` and their `_exp` forms; math filters such as `plus`, `minus`, `times`, `divided_by`, `round` and `at_most`; and `date`, `default`, `json`, `url_encode` and the rest.

`{% include %}` and `{% render %}` find files in the includes folder (`_includes`, or `dir.includes`), then in the input folder. A name can't reach outside those folders through `..`, an absolute path or a symbolic link.

## Nunjucks

Autoescaping is on, and includes are looked up in the includes folder, then in the project folder, with `./` relative to the including template, as in 11ty. Expressions follow JavaScript: truthiness, `==` and `===`, `+` on strings and numbers, how `undefined` and `null` print, and the string, array, number and date methods a template calls.

`if`, `for` (with `else`, `loop` and objects), `set`, `macro`, `call` and `caller`, `import` and `from`, `include` (with `ignore missing`), `extends`, `block` and `super()`, `raw`, `verbatim`, `filter` and `switch` all work, with whitespace control. So does every built-in Nunjucks filter, with the exceptions below, and regular expression literals such as `r/\d+/g`.

## 11ty's filters

`slug`, `slugify`, `url` and `log` work in both languages. With `config.add_plugin("rss", ...)`, so do the feed plugin's filters: `htmlBaseUrl`, `addPathPrefixToFullUrl`, `eleventyFeedHasUrl`, `eleventyFeedSortByDate` and `eleventyFeedHead` everywhere, and `dateToRfc3339`, `dateToRfc822`, `getNewestCollectionItemDate`, `absoluteUrl` and `htmlToAbsoluteUrls` in Nunjucks, as in 11ty.

So do 11ty's `getCollectionItem`, `getPreviousCollectionItem`, `getNextCollectionItem`, `getCollectionItemIndex` and `inputPathToUrl`.

Filters you add in `brrrty.config.rhai`, or in a [config run in Node](/docs/javascript-config/), work in both languages.

## Shortcodes

Shortcodes and paired shortcodes from your 11ty config work when [the config runs in Node](/docs/javascript-config/). The Rhai config has no `add_shortcode` yet, so without Node a page that uses one is refused with a syntax error for the unknown tag, at its line. The syntax highlighting plugin's `{% highlight %}` works either way.

## JavaScript templates

With `config.set_js_data("node");` in `brrrty.config.rhai` (or `--js-data=node`), `.11ty.js`, `.11ty.cjs` and `.11ty.mjs` templates run in your site's own Node, as 11ty runs them, in the same Node and with the same checks as [JavaScript data](/docs/configuration/#javascript-data). The one switch turns on both.

- **Exports:** a string, a `Buffer`, a promise, a function, a class with `render` (and `data`), or an object with `render` and `data`, in CommonJS or ESM, with 11ty's rules for which wins (`"type": "module"` decides how a `default` export is read, for every extension).
- **`data`** is an object, a getter or a function (`async` too), called with the instance as `this`. It is the page's front matter: `layout`, `tags`, `pagination`, `permalink` and the rest work as in front matter, and so do functions in `permalink` and `eleventyComputed`. A permalink or computed string is used as written, not rendered, as in 11ty.
- **`render(data)`** gets the page's data, `collections` included, with the instance as `this`. `this.page` is the first page's `page`, as 11ty keeps it on a paginated template; `this.eleventy` is there too, and so are 11ty's filters and your config's: `this.slugify(title)`, `this.url("/about/")` and a filter from `brrrty.config.rhai` run Brrrty's own, the ones Liquid and Nunjucks use.
- **Layouts:** a JavaScript template can use a layout in any language, and a JavaScript file in the layouts folder can be the layout of any page. Each module loads once per build.
- **Collections:** a JavaScript template's pages are in `collections` like any other, `templateContent` included.

Refused, each naming the file (and the line, for an error your code throws):

- an export 11ty can't make a template of, or `data` that isn't an object (`js-template-invalid`); an error your code throws (`js-data-error`): 11ty stops the whole build on both;
- `render` giving a number, `null`, a boolean, an array or an object with no layout (`js-template-value`: 11ty stops the build there too). With a layout, the layout prints it as 11ty's does. `undefined` with no layout writes no file, with a warning (`js-template-empty`), where 11ty writes none and says nothing;
- calling one of 11ty's filters Brrrty doesn't have on `this` (`this.getCollectionItem(...)`, `this.getBundle(...)`), or one that fails; `this.page` in a JavaScript layout (11ty keeps whichever page renders it first, and renders layouts at the same time), a collection item's `templateContent` inside `render`, `page.rawInput` (in 11ty, the template's instance), and `templateEngineOverride` on a JavaScript template;
- a `render` that changes the data it is given (`collections.post.sort()`): 11ty's later pages would see it changed. Sort a copy (`[...collections.post].sort()`);
- a `render` whose result depends on the renders before it (a counter kept in the module): the same replay check as for data functions finds it, and nothing is written (`js-data-impure`);
- module code (or `data()`) whose result depends on the order 11ty loads the files in, such as a counter in a helper several templates import: 11ty runs each as its file finishes loading, in an order Brrrty can't know. The check loads them again in two other orders (the reverse of Brrrty's, and Brrrty's rotated by one) and compares every load and render; a page that shows a module's place among them differs in one of the two and stops the build (`js-data-impure`). A dependence that comes out the same in all three orders isn't seen.

Each JavaScript render is a call into Node, recorded for the check that replays the calls, so a site with thousands of JavaScript-rendered pages builds slower and takes more memory than the same pages in Nunjucks: 4,000 pages from one paginated JavaScript template took about 2.3 s and 170 MB, against 0.5 s and 70 MB in Nunjucks (Brrrty 0.2.203, Intel i5-8259U, 2026-12-28).

11ty adds a JavaScript template to its template map once its file has loaded, so its place there, and whatever follows from that place, depends on file-read timing. The collections themselves don't: each is sorted by date, then input path, and complete when pages render, so a sitemap or a listing page builds. What does depend on it is refused: showing the names in `collections` in 11ty's order (`{% for name, items in collections %}`, `Object.keys(collections)`), and a collection from the config built with `get_all()`. Brrrty renders a page that lists the names in several orders and builds it when the result is always the same: a list that is sorted first, or a template that makes one page per name and doesn't show a page's number or neighbours. When those pages are in the collections too, a page that reads a collection holding them (`collections.all`, say) is tried the same way, so a navigation menu builds and a sitemap that lists them in that order is refused. A config collection, a later template paginating such a collection, or a JavaScript computed function that runs after the collections is refused with them. The same goes for sites with template and directory JavaScript data.

## What is refused

Where Brrrty can't write what 11ty would, it refuses that page with a code and the reason, and builds the rest (see [Refusals](/docs/refusals/)). The ones you are most likely to meet in templates:

- **JavaScript templates and data, without `config.set_js_data("node")`.** `.11ty.js` templates, and data from a `.js` data file with no `.rhai` port. With it on, see [JavaScript templates](#javascript-templates).
- **Missing filters**, and shortcodes without the config in Node, as above.
- **Randomness.** Nunjucks' `random` filter, and a filter your config marks with `add_nondeterministic_filter`. A filter ported with `add_random_filter` builds instead, with a note; see [Random filters](/docs/configuration/#random-filters).
- **Sorting that depends on V8.** A Nunjucks `sort` or `dictsort` whose order would depend on how V8 sorts ties.
- **Async**, without the config in Node: async filters and tags, `setAsync` and `getBundle`.
- **Printing a function**, which Nunjucks prints as its JavaScript source.
- **Listing a collection item's properties**, with `for k, v in item`, `dictsort`, `dump` or similar, where 11ty prints its internal objects.
- **Options to `slug` and `slugify`**, and a time zone argument to `dateToRfc822`.
- **A `SafeString` passed to a Rhai filter**, since JavaScript would pass an object, not a string.
- **Highlighting** in a Prism language Brrrty doesn't have yet.
- **Runaway templates.** Limits on nesting, loop iterations (3,000,000 per render) and output size stop a template that would run for minutes.

Where 11ty would stop the whole build, for a broken data file, two pages with one permalink, or a loop in computed data, Brrrty refuses only the pages at fault. Pass `--strict` to stop at the first error instead.
