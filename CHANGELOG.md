# Changelog

## 0.2.221 - 2027-01-02

- Changes output: a `templateEngineOverride` that names a format added with `addExtension` now works, where it was refused as an unknown template language. Uses that Brrrty can't render as 11ty does, such as the override set only in a data file, are refused by name (#1163, #1821).
- Changes output: `renderFile`, `renderContent` and Liquid's `renderTemplate` now work in `permalink` and `eleventyComputed` texts, where those pages were refused (#1608, #1835).
- Changes output: a virtual page with `---js` front matter now builds, as does plain front matter there under your own YAML parser, where both were refused (#1348, #1834).
- Changes output: with 11ty 4, a `{% render %}` partial now reads `page`, `eleventy`, `buildawesome` and `collections`, where they were empty with no error. Where Brrrty lacks one of them, the page is now reported (#1452, #1831).
- Changes output: in the JavaScript config, `eleventyConfig.ignores` and `watchIgnores` now start with 11ty's default entries. Templates under `.git/` are no longer built, and deleting the `node_modules` entry now reads templates there, as in 11ty (#1215, #1825).
- Changes output: a code block inside a `markdown` fence, highlighted by your own markdown-it, now gets its language class as often as in 11ty. Where Brrrty can't tell how often that is, the page is refused, including some that were right before (#1720, #1767).
- Changes output: where an added data format's `parser` waits (a timer, a file, the network), output that shows the order 11ty adds those pages in is now refused, where it was in the wrong order with no error (#1739, #1816).
- A function of yours that throws on a page with `permalink: false` now fails the build, as in 11ty, even when no page reads that page's content (#1206, #1824).
- The build now warns `syntax-highlight-empty` where syntaxhighlight 2.0.3's Liquid `{% highlight %}` tag writes an empty block, as it does in 11ty (#1031, #1819).
- Faster builds: each Liquid partial is parsed once per build, not once for every page that uses it (#1340, #1830).
- Faster builds after an edit for configs that run in Node: what a filter proven pure gave in one build is kept in `brrrty/kept-calls` in your cache folder, so the next build need not ask Node again. Large data values are walked and sent less, and an `eleventy.after` warning no longer costs a lookup in each build (#1766, #1807, #1826, #1827, #1829, #1837).

## 0.2.220 - 2027-01-01

- Changes output: before 11ty 3, a custom extension's `compile` now also renders its pages' `permalink` when it has no `compileOptions.permalink`, so those pages no longer go to another path with no error (#1463, #1810).
- Changes output: a layout's JavaScript function that reads another page's content is now called once, as in 11ty. A function that keeps state could write a wrong page with no error. Some builds send more content to Node and may be a little slower (#1454, #1811).
- Changes output: page 2 and on of a paginated page named by its extension's `compileOptions.permalink` now go in 11ty's page-number folder (#1220, #1804).
- Changes output: a virtual template at the path of a file that `templateFormats` copies now stops the build, as in 11ty, where the file was copied with a warning (#1231, #1805).
- Changes output: the syntaxhighlight plugin added in `brrrty.config.rhai` now ignores the options your version doesn't read, and stops the build on a Prism that Brrrty has no grammars for. Version ranges in package.json resolve as npm does, and one that can't be read is now an error (#1033, #1040, #1801).
- `brrrty init` no longer writes a TODO for an unset `$npm_config_*` word passed to `eleventy` in a package.json script (#1020, #1799).
- `brrrty doctor --verify` no longer reports a false difference for sites that format the current date with `Intl.DateTimeFormat` (#1772, #1797).
- Faster builds after an edit for configs that run in Node: date filters that use Luxon, `JSON.stringify` filters and functions written as methods are answered without asking Node again. A build now stops with an error if a Luxon setting or `JSON.stringify` is changed during rendering in a way such a filter would show (#1766, #1787, #1790, #1791, #1792).
- Faster builds after an edit: less work to look ahead of the config and for refusals that are never shown (#1028, #1086, #1802, #1803).
- Faster builds for sites whose computed data describes every page (#1211, #1806).
- Less work in Node: before Node 22.15 a build no longer lists the loaded scripts where it doesn't need to, configs that add to built-in prototypes have their files read once, and loading `node:vm`, `node:v8` or `node:inspector` no longer counts as using it (#996, #1292, #1766, #1796, #1808, #1809).

## 0.2.219 - 2027-01-01

- Changes output: a code block inside a `markdown` fence has its language class once again, where since 0.2.216 it could be written twice with no error (#1779, #1780).
- Changes output: a WebC component used in a `.webc` layout now renders with its CSS and JavaScript, where it was written as an empty tag. A component there that reads a bare `page` or `eleventy`, or a filter that reads `this.page` after an `await`, is refused by name (#1763, #1771).
- Changes output: `size`, `capitalize` and `replace` with an empty pattern in Liquid now follow the LiquidJS you have installed (#233, #1777).
- Changes output: an `increment` or `decrement` tag in a `permalink` or a computed value now refuses the page, where the counter was written wrong with no error. Some pages that were right before are refused too (#1709, #1764).
- Changes output: virtual templates added with `addTemplate` now render in the order they were added (#1726, #1788).
- Changes output: a virtual template of an `11ty.js` alias now keeps its front matter block and uses its permalink as written, as in 11ty (#1725, #1768).
- Faster builds after an edit for configs that run in Node: small escape and date filters are answered without asking Node, and Brrrty looks for changed data and kept lists less often. Some changes that a site's code makes and undoes during such a build can now go unseen (#1766, #1775, #1785, #1786).
- Faster builds after an edit: a build no longer starts over or repeats the order check for what the last one already found (#1765, #1773).
- Faster builds: `brrrty build` no longer spends time freeing the pages' data before it ends (#1211, #1789).
- Faster builds where only some pages have images and transforms run: pages with images go first, so encoding overlaps the other pages (#1073, #1781).
- Faster first builds and builds after an edit for configs that run in Node: each file is parsed once before the config loads (#1086, #1782).

## 0.2.218 - 2027-01-01

- Changes output: `{% layout "file" %}` and `{% block %}` in Liquid now work as in 11ty, where pages that used them were refused (#1697, #1757).
- Changes output: a WebC page may now reverse or sort a list that other pages share, as in 11ty, where it was refused. Some pages that now build still differ from 11ty with no error: a WebC component used in a layout is written as an empty tag, without its CSS and JavaScript (#1679, #1762, #1763).
- Changes output: with a custom template engine, a page may now reorder a collection that the config filtered and sorted, where it was refused (#1679, #1752).
- Changes output: after `brrrty init`, the last `setTemplateFormats` call now wins, where a later computed one could be lost with no error. An empty list builds no pages, and `null`, `false` and `0` mean what your 11ty version says (#1706, #1716, #1759).
- Changes output: a page that reads another page's `increment` or `decrement` counter through `collections` is now refused, where it was written empty with no error (#1693, #1760).
- Changes output: on 11ty 1.x, an index page's `fileSlug` now keeps its folder's date, where it was stripped with no error (#1707, #1761).
- Changes output: with a bundle added, `.11ty.js` templates now have its paired shortcode on `this`, such as `this.css`, where it was missing (#1680, #1753).
- Changes output: templates in `.11ty.js` files that share state are now caught when the config adds the `js` extension, where they built with no error (#1686, #1755).
- Changes output: a class instance or `Set` from `addGlobalData` is no longer printed as empty text with no error. A page that reads it is refused and other pages build (#1578, #1744).
- With the i18n plugin, calling `getCollectionItem` after a JavaScript template has rendered now ends the build with an error, where Node crashed (#1689, #1756).

## 0.2.217 - 2027-01-01

- Changes output: sites that use 11ty's serverless plugin now build, where every page was refused. The function bundle and redirects aren't fully written, and Brrrty warns about it (#1648, #1749).
- Changes output: `this.page` in a filter or shortcode is now the page's own `page` object, so footnotes, counters and caches kept on it work. A write that a template or another page would show is refused, where it was lost with no error. A paginated page no longer finds a collection item by `this.page`, as in 11ty (#1117, #1633, #1745).
- Changes output: a page that prints what an async data function returns now writes `[object Promise]`, as 11ty does, where it was refused (#1649, #1748).
- Changes output: CSS and JavaScript that the WebC plugin hands to a bundle now go in entry by entry. Before, they were joined with commas, so a transform rejected the CSS or the page was written wrong with no error (#1678, #1750).
- Changes output: a collection callback that makes a map of pages with `reduce` and no initial value is now built, where it was refused (#1696, #1736).
- Changes output: a config glob with one name in braces, such as `{eats}`, and an array with extra properties that templates read are now built, where both were refused (#1674, #1735).
- Changes output: `truncate` and `truncatewords` now follow the LiquidJS you have installed, where text could differ with no error. With none installed, the newest rules apply (#1695, #1737).
- Changes output: an `addExtension` key with uppercase letters no longer compiles files that 11ty only copies (#1344, #1719).
- Changes output: ignore files and `ignores.add` now match whatever the case, as in 11ty. From 11ty 3.1.6 to 3.x, a static HTML page in a copied folder now ends up as the copy (#1672, #1733).
- Changes output: pages from a JavaScript data file that waits are no longer added in the wrong order with no error. Output that shows an order Brrrty can't know is now refused, including some that was written right before (#1498, #1731).
- Changes output: in Nunjucks before 4.0.0-alpha.9, async filters and shortcodes inside `switch` now fail or are refused, where Brrrty wrote output that 11ty doesn't (#1551, #1741).
- `brrrty doctor` no longer counts a page as blocked when it may only need a file that an `eleventy.before` handler makes. It is listed as "may build" (#1625, #1743).
- A passthrough copy of a folder that holds the output folder now warns that the output folder is left out (#1583, #1742).

## 0.2.216 - 2026-12-31

- Changes output: beside a `.11ty.js` template, more collection callbacks that use `getAll()` are now built instead of refused, where Brrrty can show they keep nothing and their result is the same in every order. One test site now has 2,553 files identical, up from 1,043. Some newly written pages differ where the site's LiquidJS is older and they use `truncate` or `truncatewords` (#1673, #1681).
- Changes output: front matter in a `markdown` code block, highlighted through your own markdown-it, now follows 11ty's page order, where it could be written wrong with no error (#1225, #1713).
- Changes output: `getBundle` and `getBundleFileUrl` now print 11ty's own placeholder, so a transform, a filter or Markdown sees the same text as in 11ty (#1493, #1727).
- Changes output: with `RenderPlugin`, a `renderContent` filter you add after it now wins in Liquid, as in 11ty, where the plugin's was used with no error (#1480, #1728).
- Changes output: a virtual template added with `addTemplate` is now compiled by its `addExtension` engine, where it was rendered as Liquid with no error (#1343, #1718).
- Changes output: `setTemplateFormats` called from a plugin, or computed beside a returned list, now gives the format list 11ty gives, where other pages were written with no error (#1222, #1708).
- Changes output: with the HTML `<base>` plugin, `renderTransforms` with a full base URL now keeps the `pathPrefix` (#1262, #1715).
- Changes output: with the i18n plugin, `locale_links` and `locale_page` now find `permalink: false` pages as 11ty does (#1228, #1714).
- Changes output: a Nunjucks filter or shortcode now has the `this` keys of the 11ty version you have installed, and `{ ...this }` builds (#1084, #1690).
- Changes output: the Liquid `*_exp` filters now follow the truthiness of the LiquidJS you have installed (#1451, #1722).
- Changes output: with LiquidJS 10.19 or older, `first` and `last` of a string now give nothing, as in 11ty (#1431, #1717).
- Changes output: what Liquid's `increment` and `decrement` write in a page is now seen by its layouts. Some pages that 11ty may render twice are now refused, including a few that were written right before (#1160, #1694).
- Changes output: a Liquid partial named with `./` or `../` is now looked for next to the file that names it (#1162, #1698).
- Changes output: from 11ty 3.1.2, every page of a pagination now gets the first page's text for an array in `eleventyComputed`, as in 11ty. Where Brrrty can't write that, the page is refused (#1178, #1705).
- Changes output: `page.filePathStem` and `page.fileSlug` now drop a top folder with a one-character name, as 11ty does (#1191, #1703).

## 0.2.215 - 2026-12-31

- The order check is now skipped on CI when the cache folder is kept, and when Brrrty runs through `npx` or an npm script, where it ran on every build. `XDG_CACHE_HOME` may now put the cache in the project's `.cache`. A new page has the setup for GitHub Actions, Netlify, Vercel and Cloudflare Pages (#1663, #1675).
- Changes output: a shortcode or filter that keeps what it reads from a file is now called once per key and left out of the order check, so builds are faster. A filter's remembered answer is no longer given for a value that lacks a key Brrrty can't supply, where the page was written with `undefined` and is now refused (#1644, #1670).
- Changes output: with `renderFile`, a plugin's `compile` that keeps its result now runs a few times, not once per page. One that counts its calls now counts them as 11ty does in most cases, where every page showed the first count (#751, #1665).
- Changes output: a loop over a collection that shows only items' URLs, dates or other plain values is now built, where a computed list on those items refused it. A filter inside a macro that changes something named like the macro's argument no longer leaves other pages with the old value (#1557, #1643).
- Changes output: `brrrty doctor` no longer counts a different number of buildable pages from run to run. A page refused for taking too many calls can now be written (#1609, #1671).
- Changes output: JavaScript now gets the filter and shortcode names of the 11ty version you have installed, where it got 3.x's on older versions (#1017, #1677).
- Changes output: a config extension that ends in another known one, such as `amp.html` or `mod.css`, now picks the engine, data file and output path 11ty picks, where pages were written wrong with no error. `a.amp.html` is now written to `/a.amp/` (#1024, #1683).
- Changes output: with the i18n plugin, `getCollectionItem` and the previous and next filters in JavaScript are now locale aware, as in 11ty. As in 11ty, calling them from computed data now fails (#1081, #1687).
- Changes output: with the i18n plugin, a language override of `0` is now no override, so `urls.map(this.locale_url)` keeps the first link's language (#1083, #1685).
- Changes output: an excerpt set inside a map that YAML aliases share now shows under every name, where it was empty with no error (#1085, #1692).
- Changes output: a bundle transform that returns a `Buffer` or `Uint8Array`, such as the one `lightningcss` gives, is now written as 11ty writes it, where the page stopped (#1499, #1676).
- Changes output: a passthrough `filter` glob with a `]` or `|` straight after a wildcard is now refused, where it copied other files than 11ty. A few globs that matched right before are refused too (#1036, #1682).

## 0.2.214 - 2026-12-31

- Changes output: in Nunjucks, a macro that changes something after an async call is now refused. 11ty makes the change once the call finishes, where Brrrty silently lost it (#1549, #1612).
- Changes output: an include or import that waits for an async filter or shortcode inside an `if` or `for` now does what your version of 11ty does. Up to 4.0.0-alpha.8 it is refused, where 11ty leaves it out and Brrrty printed it. From 4.0.0-alpha.9 it is written in full, as are macros and `set` blocks that Brrrty cut before (#1550, #1637, #1635).
- Changes output: a filter or shortcode that reads a changed computed list through a collection's items now stops the build, where the page got the old list with no error (#1561, #1641).
- Changes output: a counter or memo that Brrrty's extra calls of a collection callback change now stops the build, where pages got the wrong value with no error. This isn't checked with `--no-order-check` (#966, #1654).
- Changes output: a config function that changes a shared object through a borrowed method, such as `[].push.call(x, 1)`, is now run in page order. Before, pages could be wrong with no error (#993, #1662).
- Changes output: a later collection callback's changes now show through a getter in a collection's result, where the old value was written with no error. A getter that leaves its list in another order when read is now refused, including some that were written right before (#967, #1653).
- Changes output: with your own markdown-it, code blocks whose highlighting depends on which page renders first are now highlighted in 11ty's page order, or refused where that order isn't known (#964, #1646).
- Changes output: pages refused since 0.2.212 after a failed collection callback are written again. One test site gets 1,216 files back (#1615, #1621).
- Changes output: `brrrty init` now carries every `NAME=value` setting before the 11ty command into `build` and `start`, not only `TZ` (#985, #1661).
- Fixed a picture written with the wrong options when one file was asked for with different options at the same time (#1565, #1642).
- Faster builds where a layout prints the same large CSS or JavaScript with `renderFile` on every page: a made-up 1,100-page site takes 4.2 s where it took 19.2 s (#1657).
- Faster starts and less memory for syntax highlighting sites with large pictures or data files in the input folder (#1647).

## 0.2.213 - 2026-12-31

- Changes output: a shortcode in a Nunjucks computed text now builds, where the page was refused with "unknown block tag". A shortcode or filter in a computed text or a `permalink` now gets `this.page`. Before, such a permalink could put a page in the wrong place (#1038, #1486, #1602).
- Changes output: a computed function that writes into an object of its own page's front matter is now followed, where it was refused (#1571, #1619).
- Changes output: a page's second and later computed functions can now read other pages' data where the result doesn't depend on a value that another page's function sets. One test site is now byte-identical, all 336 files, up from 259 (#1585, #1622).
- Changes output: pages that list the names in `collections` are now written when no load order of the data files can move a name. Two test sites are now byte-identical (#1616, #1629).
- Changes output: after a content edit, a kept list that an `async` filter gives a `.11ty.js` page, permalink or computed function now brings the order check back, so it isn't written in the wrong order (#1564, #1611).
- Changes output: after a content edit, a kept number, text or object is no longer written with its old value. The order check now runs when the edit is the first to call one of the config's functions, unless that function is known to touch no state (#1566, #1610).
- Changes output: after a content edit, a config function called with a new argument no longer leaves a kept list in the old order. The first build after upgrading runs the check (#1567, #1618).
- Fixed a build that could fail with "Node was killed by signal 9" instead of starting again (#1610).
- Fixes for Node 18 and 20: a `const` that the code never reached is no longer taken for a constant (#1538, #1613).
- The stability page now says what the order check catches and what it can miss (#1533, #1605).

## 0.2.212 - 2026-12-30

- Changes output: a page's computed function can now read a key that another page's computed function sets, where 11ty has it empty. One test site now builds 4 of its 83 pages, up from none. Where 11ty has the value by then, the pages that read it are still refused (#1462, #1581).
- Changes output: `eleventy.contentMap` handlers now run, where a config with one had all of its pages refused. A handler that changes something the config already gave the pages stops the build (#1460, #1569).
- Changes output: absolute passthrough paths inside the project, such as `path.join(__dirname, ...)`, are now copied as 11ty copies them. Before, they were refused, and an absolute glob outside the project copied nothing without saying so (#1572, #1577).
- Changes output: a change to a hidden property or symbol key on data that 11ty copies into pages, as `eleventy-img` makes, no longer stops the whole site. One test site now writes 351 of its 494 files, up from none (#1461, #1570).
- Changes output: after a failed collection callback writes inside an object, earlier collections holding that object are now refused. Before, pages were silently written without the change (#1453, #1568).
- Changes output: a filter in a computed text or permalink that changes a shared list no longer leaves other pages written with the old value. They are refused (#1482, #1582).
- Changes output: after a function changed shared data and the build fails, a page that reads a list or object another function kept is now refused, where it showed the old value (#1484, #1586).
- Changes output: after a content edit, a kept list given to `.11ty.js` pages or computed functions is no longer written in the old order (#1448, #1559).
- Changes output: many Nunjucks filters, 11ty's collection item filters and JavaScript config filters now take data that holds a `Map`, where those pages were refused. A change to such a `Map` is refused, also in cases where it was silently lost before. One test site now writes 493 of its 494 files (#1573, #1580).
- Changes output: what a refused page changes after its first refused call is now taken into account, so other pages that show it are refused, where they were written with the old value (#1483, #1588).
- Changes output: a collection, or a new URL transform, date parser or data extension, added in an `eleventy.before` or `beforeBuild` handler is now refused. Before, it was silently lost (#1494, #1600).
- Changes output: after a function changed shared data and the build fails, pages that could show the change through a `require` or `import` of the data file, or through a date in a transform, are now refused, where they showed the old value (#1485, #1593).
- Changes output: in a build that fails on a collection callback, pages showing a key an earlier or later callback would have set are now refused in more cases, where they were written without it (#1513, #1603).
- Changes output: fixed a page refused with "too many calls" since 0.2.209, on a page that is tried in several orders (#1543, #1579).
- Fixed a slowdown in 0.2.211, where a build after a content edit could run the order check again for no reason. One test site goes from 5.9 s back to about 2 s (#1584, #1591).

## 0.2.211 - 2026-12-30

- Changes output: an async filter or shortcode inside a Nunjucks macro is now left out as in 11ty, where Brrrty printed it. The same applies to what follows one in a `{% set %}` block, `if` or `for`. Some uses that Brrrty can't match are now refused by name, among them a callback-style filter in these places (#1430, #1545).
- Changes output: a page is no longer written without what a failed collection callback set on an object that computed data gave two pages (#1447, #1552).
- Changes output: a page is no longer written with an item's old data after a refused collection callback replaced it. Such pages are now refused, and a deeply nested value no longer hangs the build (#1365, #1517, #1514).
- Changes output: after a failed collection callback changes a date or tags, a later collection that would be sorted or filtered by the old ones is now refused (#1366, #1521).
- Changes output: the order check now refuses a computed function that keeps a variable which only one page, or only one of three or more folders, shows. Before, the page could silently get a value 11ty doesn't have. Where the order of the pages can't be told, a function that would be the same in every order may be refused too (#1367, #1371, #1522, #1524).
- Changes output: a computed function that returns a list or object and adds to it later no longer has pages written with the old value, where 11ty shows the change. A build where a page may show such a value is now refused (#1388, #1539).
- Changes output: after a content edit, a list that a filter keeps and that only one page is given is no longer written in the old order. The order check now runs once when an edit is the first to call one of the config's functions (#1449, #1563).
- Newly refused: the uses listed above, where Brrrty could not be sure of writing what 11ty writes.
- Much faster builds where sharp makes images and the config has a Liquid tag or a shortcode that reads `this.ctx`: one test site went from 5.4 to 1.14 times 11ty's build time (#1546).
- Faster builds with sharp: a picture already made is not made again, and pages no longer wait for the last layout when that can't help. The site above now builds in 0.94 times 11ty's time (#1433, #1560).
- Faster builds with a Liquid tag added with `addLiquidTag` whose source shows no write: a 400-page test took 4.3 s where it took 7.4 s (#1398, #1542).
- Faster builds where a filter sorts pages by a key it is given (#1406, #1540).
- Slightly faster builds after a content edit: Node starts earlier and with a larger young heap (#1337, #1523).
- `cargo install brrrty` works on Rust 1.89 again, the oldest version Brrrty supports (#1376, #1541).
- The stability page now lists the Rhai helper functions and the fields of `doctor --json`'s checks, says how support for an 11ty version, Node version or platform ends, and promises that a public test site which stops being byte-identical is noticed (#1373, #1377, #1383).

## 0.2.210 - 2026-12-30

- Fixed pages silently written in the wrong order in a few builds (about 0.4% on a small fixture) after a content edit, where a list a filter keeps is sorted between two other filters (#1505, #1506).
- After a collection callback is refused or fails, pages that could show what it would have changed are now refused: a list it reordered, a key it would have set, or a collection it may have changed by reading `item.data.collections`. Before, they could be silently written with the old order or without the value. A site with a callback that Brrrty stops and that writes onto pages now loads its config and data three times before it fails (#1346, #1360, #1361, #1507, #1508, #1512).
- A filter, shortcode, template or collection callback that changes an Invalid Date now gets the page refused, where it was silently written differently from 11ty (#1364, #1515).
- Two computed functions that share a variable are now refused where the order 11ty calls them in gives another value. Before, the page was silently written with the wrong one. This needs the order check (#1363, #1516).
- A transform, filter, shortcode or other addition made in an `eleventy.config`, `eleventy.extensionmap`, `eleventy.directories` or `eleventy.before` handler is now ignored, with a warning, where 11ty ignores it. Before, it could silently change pages (#1148, #1491).
- A filter named `render` no longer replaces the render of a custom template engine (#1511).
- An image that an `eleventy.after` handler makes with sharp and writes without waiting is now written (#1511).
- Faster builds after a content edit. One test site went from about 1.3 times 11ty's build time to about level, though runs vary (#1337, #1477, #1511).
- Faster builds where filters get different values on nearly every call. One test site went from 1.37 to 1.15 times 11ty's build time without the order check (#1313, #1504).
- A large plain value from a JavaScript data file now reaches Brrrty about twice as fast, and templates rendered in Node are faster where many pages share a large list (#1161, #1314, #1500, #1503, #1509).
- With the order check, `doctor` and builds made again one page at a time use much less memory on sites with transforms: 128 MB where it was 790 MB, on a test of 300 large pages (#1329, #1502).

## 0.2.209 - 2026-12-30

- Fixed a slowdown in 0.2.208, which took about 60 ms longer per build than 0.2.207 on nearly every site. One test site loses part of what 0.2.208 had gained: its first build was 8.7% faster than with 0.2.207, and is now 3.3% faster (#1490, #1496).
- A filter that two places add under one name is now the one 11ty would use: the last one added, and in Nunjucks an async one over any sync one. Before, a page could silently get the filter of the HTML `<base>`, RSS or I18n plugin instead of yours, or the other way round (#1080, #1466, #1465).
- A page with a `.11ty.js` layout is now added to the collections where 11ty adds it. Before, `getAll()` and the keys of `collections` could silently be in another order. Where that order can't be worked out, as with two layouts that import modules, or one that waits for a timer beside undated pages, the site is now refused (#1019, #1487).
- With WebC's own bundle plugin added beside `addBundle`, pages now print the same bundle code as in 11ty, and a template's `bundle` export is dropped where 11ty drops it. Before, pages could silently differ (#1071, #1492).
- Code bundled with `bundleHtmlContentFromSelector` now goes in after the config's transforms, as in 11ty. Before, a transform could silently change it (#1147, #1489).
- A build after a content edit can now leave out the order check on a site whose data file writes a JSON, YAML, TOML, CSV or text index into the project on every build (#1316, #1472).
- Faster builds with eleventy-navigation before 1.0.4, with many scripts in `package.json` and with filters in many files. One test site went from about 1.4 to 1.08 times 11ty's build time, without the order check (#1318, #1474).
- Faster builds where filters get different values on nearly every call, when the order check is left out. One test site went from 1.45 to 1.19 times 11ty's build time (#1313, #1473).
- With the order check, a build of many long pages with a transform in the config now uses less memory: 66 MB where it was 611 MB, on a test of 3,000 pages (#1329, #1479).
- `serve` no longer starts a rebuild on Brrrty's own cache writes when the cache folder is inside an input folder, and two builds in one process no longer read each other's notes (#1375, #1478).

## 0.2.208 - 2026-12-29

- With 11ty 4.0.0-alpha.5 and later, Liquid now treats `""`, `0` and `NaN` as false, as 11ty does. Before, they were true, and pages were silently written differently. One test site is now byte-identical (#1423, #1450).
- A Liquid filter can now read the page's data from `this.context.environments`. Other members of `this.context` are refused by name. A Nunjucks function that reads data through `this.ctx` that can't cross from JavaScript is now refused, where before it could be silently given something else (#1351, #1420).
- A page that shows a later page's content and calls a function that keeps state now builds as in 11ty, where the whole site was refused (#1282, #1444).
- An `eleventy.after` handler now always runs. Where it reads something the renders changed, and the order of the renders may show in it, one warning names the handler and the variable (#1269, #1464).
- After a function's change to shared data is refused, other pages that could show the change are refused in more cases, among them a page whose `layout` it wrote and a computed function that runs later. Before, they were written with the old value (#1168, #1435).
- A page that reads beside a key a failed collection callback added deep inside an item's data is now written, not refused. One test site has its 179 missing files back. Liquid's `size`, `first`, `last`, `default`, `== empty` and `== blank` refuse the page when they would miss that key (#1386, #1446).
- With 11ty 2.x, JavaScript no longer lists a computed key set over existing data, as in 11ty. A nested computed key that a pagination's pages share is now refused where they would set different values. Before, both could be silently written differently (#1304, #1305, #1456, #1459).
- After a content edit, a list that a config filter keeps and reorders now runs the order check again, also when pages show it in a loop. Before, pages could be silently written in the wrong order (#1295, #1445).
- An order check that is stopped early can no longer leave a file empty. A build that fails or is made again can take up to about 16 s longer while it waits for those writes (#1286, #1443).
- Faster builds: images pass through posthtml plugins on more threads, the interlinker plugin makes no jsdom window for pages without links, and a filter that only uses its arguments is now remembered in a Nunjucks chain (`x | a | b`). One test site went from 1.32 to about 1.1 times 11ty's build time. Where two different images write the same file name, which one is kept may change, as it can in 11ty; Brrrty warns of each (#1268, #1312, #1437, #1455, #1467).
- Faster builds: eleventy-img no longer encodes the same picture again each time a page shows it, which brings one test site level with 11ty's build time. A filter that calls a helper or reads a `const` table of its file can now be called once per set of arguments, and loading a config that makes a function from text starts faster (#1268, #1313, #1315, #1468, #1469, #1470).

## 0.2.207 - 2026-12-29

- A JavaScript layout that calls `this.locale_url` on pages that render at once now builds when every language in the site's URLs would give the same answer. One test site is now byte-identical (#1355, #1428).
- With LiquidJS 9.42.0 to 10.9.0, a Liquid filter whose promise rejects now prints the reason, as in 11ty, instead of failing the page (#1425).
- WebC: `webc:setup` scripts can call the config's filters and shortcodes, a setup script that reads data is shared between pages that give it the same data, expressions may end in `;`, and `<script webc:type="js">` now works (#1352, #1422).
- `renderTransforms` now works without a base URL. A transform now finds the call's base at `this.baseHref`, which was always `undefined`. With a base URL, a value that isn't text is now refused, where it could be silently written as the word "undefined". One test site gets past this refusal, but its `feed.xml` is now written with wrong dates, a separate open bug (#1080, #1353, #1424).
- After a function's change to shared data is refused, other pages that could show the change are refused in more cases, among them through a collection item's date, a date changed by a template, and a macro inside a macro. Before, they were written with the old value (#1168, #1411, #1421).
- The output folder that a passthrough copy goes into is now made before pages render, so code that writes into it no longer fails with `ENOENT` in a clean build (#1280, #1419).
- An `eleventy.after` handler added by a call made while pages render now runs when the config had no build event handler. Before, it was silently never run (#1278, #1415).
- A list changed by a timer after its function returned is now waited for and refused in the order check, where it could be written without the change (#1268, #1408).
- Faster builds with the order check: menus are remembered on Node versions older than 22.15, images are hashed once, and jsdom windows and the interlinker plugin cost less to check. One test site went from about 2 to about 1.3 times 11ty's build time (#1268, #1408, #1416).

## 0.2.206 - 2026-12-29

- A function that changes a list or object it keeps, after a page was given it, now has that page refused. Before, the page was silently written with the old value, where 11ty shows the change (#1174, #1395).
- When a function's change to shared data is refused, other pages that could show the change are now refused in more cases, among them changed dates and lists from a folder's JavaScript data file. Before, they were written with the old value (#1168, #1393, #1405).
- A tag added with `addLiquidTag` may now write to an object in the page's data, where 11ty keeps the write in that page. Before, every such write was refused. One test site now builds all 628 of its files. The catch: with large data, a build with any Liquid tag can take about twice as long (#1155, #1390, #1398).
- A custom extension with a `getData` function, as eleventy-sass adds, no longer makes Brrrty refuse to list the names in `collections` when its pages are left out of the collections and have no tags, pagination or layout (#1210, #1396).
- Pages that read a very long menu beside a short one are now tried in every order, where before they were refused untried. No test site gained pages from it (#1142, #1402).
- The order check no longer encodes images made with sharp or eleventy-img a second time. One test site went from 2.57 to 1.78 times 11ty's build time (#1142, #1400).
- Menus from a list whose order 11ty doesn't fix are looped over and sorted less often, which makes such builds faster. One test site went from 3.88 to 3.18 times 11ty's build time (#1142, #1391).
- The order check now tries fewer made-up page orders for computed functions that write onto other pages. One test site went from about 2.7 to 2 times 11ty's build time. A function whose value changes only at one exact count of earlier pages can now be missed (#1268, #1401).
- A build no longer fails in the order check when a transform reads an image that eleventy-img made and a later one asks for it again (#1275, #1409).

## 0.2.205 - 2026-12-28

- A filter, shortcode or other function that returns a promise nothing can ever settle no longer makes `build` and `doctor` wait for ever. The build ends with an error (#1074, #1380).
- A computed function that keeps a variable of its own across a wait now gets the value 11ty gives it, or the page is refused. Before, it could be silently written with another value (#1246, #1350).
- A function that keeps a date it was given and changes it in a later call, or that changes `this.page.date`, is now refused. Before, the page could be silently written with another date than 11ty's (#1258, #1358).
- A page that reads what a failed collection callback had set on an item is now refused, with the callback's error named. Before, it was silently written without it (#1235, #1345).
- A collection callback can now copy an item's data (`{ ...item.data }`) when it holds a computed value that reads `collections` (#1021, #1370).
- Menus made with `getAll().filter(...)` and then sorted are now built on sites where a tag joins pages from more than 4 sets of JavaScript data files. One test site went from 2,008 to 2,213 identical files, and another from 87 to 267. The first one's build takes longer, as more of it is now rendered and tried (#1142, #1379).
- `eleventyConfig.markdownHighlighter` now holds the highlighter set before, as in 11ty, so a highlighter that wraps it works. Before, code could be silently written without highlighting (#1142, #1379).
- A JavaScript filter given a Nunjucks `SafeString` now works when `nunjucks` is only installed beside `@11ty/eleventy`, as with pnpm (#1156, #1389).
- First builds that run the order check are faster for sites with functions in the config. On 28 test sites the median went from 1.83 to 1.67 times 11ty's build time (#1322, #1385).
- Errors now name the real cause more often: a value that can't cross from JavaScript, not the function that threw on it (#1010, #1362), and a page Brrrty couldn't build, not its date, when it is missing from a collection (#1128, #1372).
- A collection callback whose `for ... of` or `for ... in` loop sets an outer variable is now tried in every page order it needs (#1256, #1357).
- There is now a page on what stays stable from 1.0: https://brrrty.com/docs/stability/ (#1321, #1378).

## 0.2.204 - 2026-12-28

- A layout added with `addTemplate` is now found and used as a layout, as in 11ty. Before, the build stopped with `layout-missing`, and a virtual template in the includes or layouts folder could be written as a page. Such a layout may hold `---js` front matter. A virtual layout in WebC, `.11ty.js` or a custom extension is refused (#1227, #1339).
- A template whose extension is in capitals (`UP.MD`) now keeps it in its URL, slug and data file names, as in 11ty. Before, it was silently written to `/UP/` instead of `/UP.MD/`. A file whose name is not valid UTF-8 no longer gets an empty name (#1229, #1342).
- Nunjucks layouts and included templates are now compiled and read once per build, not again on every page. One test site with 2,985 files went from 1.02 to 0.86 times 11ty's build time, without the order check (#1183, #1341).
- Fixed a slowdown since 0.2.200: a first build could render the whole site twice when a shortcode read something a config collection had filled in. One test site went from 3.0 to 1.65 times 11ty's build time (#1319, #1335).
- A function with a literal default for a parameter (`label = ""`) can now be called once per set of arguments instead of on every use, and so can a Nunjucks filter that only returns a template variable (`this.getVariables()[name]`), once for each value of it (#1252, #1253, #1330, #1331).
- A filter that waits in a loop on `Date.now()` no longer seems to hang the order check (#1254, #1332).
- A lockfile, `package.json` or `.env*` file that the config also copies to the output now always makes the next build run the order check when it changes. Before, it counted as content (#1283, #1333).

## 0.2.203 - 2026-12-28

- A function in the config that reads a `const` from around it holding a text, a number or the like, such as a path prefix, or that takes its argument apart (`({ slug }) =>`), can now be called once per set of arguments instead of on every use. One test site went from 3.04 to 2.36 times 11ty's build time, another from 1.60 to 1.40, both without the order check (#1272, #1311).
- Before Node 22.15, a build after only content changed can now leave out the order check too, and 11ty is no longer loaded just to see what the site changed in it. One test site on Node 20 went from 2.06 to about 1.0 times 11ty's time after a content edit; a first build is still about twice 11ty's (#1212, #1292, #1307).
- Small computed functions that only read, test, compare and join plain values of the page's data are now worked out without Node, which makes loading templates faster. One test site with 2,985 files went from about 12% of its build time spent there to about 3% (#1186, #1299).
- A template that makes one page per name in `collections`, and keeps those pages in the collections, now builds when the config adds collections. A config collection function that is given those pages is still refused. What a config collection writes onto items also reaches the pages such a template makes, where before it could be silently missing (#1218, #1308).
- Before 11ty 3, a computed value set over a key that the page's data already has, on a paginated page, is now empty in Nunjucks, as 11ty 2.x writes it. Before, Brrrty showed the value (#1202, #1306).
- A function that a template calls can now set a property of its own on the collection items it is given (`p.wordCount = ...`), where before the page was refused. It is still refused where anything else looks at that property. One test site went from 6 to 413 of 413 pages built (#1233, #1325).
- A module preloaded with `--require` or `--import` that had already called `util.promisify` on `exec`, `execFile` or `fs.exists` no longer stops the build while the config loads (#1245, #1326).

## 0.2.202 - 2026-12-28

- A filter that keeps its result between pages, followed in the same expression by a filter that sorts that result in place, no longer stops the build. Some pages with such a list are still refused, among them one that also shows another page's `templateContent`. A site with such a list is checked on every build, also after only content changed (#1204, #1266).
- `eleventy.after` handlers now get `results` as plain objects, as in 11ty. Before, a handler that sorted or changed them stopped the build. Handing the pages to the handlers is also faster: one test site with 13,866 files is now level with 11ty's build time (#1175, #1296).
- Small sites start faster. On 58 small test sites built without the order check, the median build time went from 1.03 to 0.82 times 11ty's (#1273, #1291).
- The order check now runs a site's transforms while the build's own transforms run, where it can, which makes some builds faster. One test site went from 79.6 s to 70.6 s, in one build of each (#1211, #1285).
- A build after only content changed no longer runs the order check just because a plugin wrote into the config's output folder, or the config wrote a file in `.cache` again as it was (#1211, #1294).
- Sites whose computed data puts the same large value on every page, such as a graph of the whole site or a file tree, do less work for each page. This also holds for Markdown rendered in Node and for Nunjucks filters that are sent the variables. On the one such site measured, the total time changed little (#1211, #1294, #1298, #1300).
- A function in the config is again called only once for equal large lists or objects that are built anew on every page. On a 2,000-page test site with one list, that is 8 calls instead of 2,000 (#1195, #1301).

## 0.2.201 - 2026-12-27

- `.ejs` templates with a loop or a callback can now run without ejs's `with`, which makes them much faster in Brrrty. One test site went from 1.65 to about 1.0 times 11ty's build time. One difference: an uncaught error about a property of the data now names it as `locals.title`, where 11ty says `title`, also on a page whose template catches and prints the message (#1175, #1289).
- Long builds of sites with functions in the config look less often for changes to the data files' values, which makes them faster. One test site went from about 1.2 to 1.05 times 11ty's time after a content edit. A change that a later call undoes is now a little more likely to be missed, and the error for one that is found may name several functions (#909, #1288).
- A custom template extension that changes the data files' values is now caught when another extension had already made many calls. Before, the build could miss it (#909, #1288).
- An `eleventy.before` handler now starts after the file reads and writes the config started have ended, waiting at most 1 second. Before, it could overwrite a file a plugin was still reading, and one test site got different Vite asset hashes in some runs. The order check and `eleventy.after` handlers now also wait for the site's file changes, so they no longer leave or read a file empty (#1247, #1281).
- `slugify` called from a JavaScript template now drops the same accents as Brrrty's other templates on a newer Node. A warning about a passthrough file that is not copied now names it from the project folder (#1090, #1287).

## 0.2.200 - 2026-12-27

- A build after only content changed (Markdown, data files, copied files) no longer runs the order check, if the last full check passed. On most test sites this makes such builds much faster; a first build takes as long as before. A build that fails without the check is made again with it. `--order-check` or `config.set_order_check(true)` runs it every time. This needs Node 22.15 or newer (#1271, #1274).
- Sites whose computed data puts the same large value on every page, such as a graph of the whole site or a file tree, build faster (#1211, #1267, #1277).
- A site that uses `@11ty/eleventy-img` 6, or otherwise adds an `eleventy.before` handler while pages render, is no longer built twice. As in 11ty, such a handler doesn't run in that build (#1057, #1276).
- `eleventy.after` handlers now get `outputPath` named as 11ty names it when a symlink is on the way to the output folder, or the output folder is outside the project. Before, it was an absolute path (#1090, #1279).

## 0.2.199 - 2026-12-27

- A template that a custom engine (`addExtension`) renders can now reverse or sort a list in place, and the pages 11ty renders after it get the list in its new order. Before, those pages were refused. Some are still refused, for example layouts of several pages that sort or reverse one list. A site whose engine keeps a list it was given is built twice (#1167, #1237).
- A computed function that writes onto other pages' data, as `@photogabble/eleventy-plugin-interlinker` does, now builds where the order 11ty adds the pages in is not known, including one that waits for promises. Some writes are still refused, such as two pages adding to one list where 11ty's order is not fixed. The order check now tries up to 32 orders for these sites, which makes their builds slower (#1166, #1241).
- A function in the config or a plugin that adds a member to a built-in prototype while pages render, as dart-sass does on its first compile, no longer stops the build when nothing but code naming the member could see it. Where it is still refused, the message now says which member changed (#1201, #1265).
- A Nunjucks shortcode or filter that hands `this` to a helper which reads `this.ctx` now gets the template's variables. Before, it was refused (#1200, #1264).
- Later builds of a site whose functions walk the data files' values are faster: that it does is now remembered in the user's cache folder, instead of being worked out again in every build (#1185, #1259).

## 0.2.198 - 2026-12-27

- `HtmlBasePlugin` given an empty `baseHref` is no longer refused. With the RSS plugin as well, it still is (#1199, #1260).
- Builds that make many small filter or shortcode calls are faster. One test site went from 4.3 s to 2.0 s. A function that changes a built-in prototype still stops the build, but the message may now name up to 20 calls it could have been, and a change that is made and undone between two checks is no longer seen (#1183, #1251, #1257).
- An `addCollection` callback that only filters pages and sorts them with no ties now runs 3 times, not once for each order the pages could be in (up to 19). This relies on the site's own functions in the sort key answering alike for the same page (#1184, #1250).

## 0.2.197 - 2026-12-26

- A computed function that writes onto other pages' data, as a backlinks plugin does, now builds where the order 11ty adds pages in is known and each page has only one computed value that reads `collections`. Before, every such page was refused. Some writes are still refused, for example from a function that waits (#1166, #1234).
- A JavaScript template that reads every page's content is now rendered after the other pages, not once for each page it reads. One site with such `.ejs` templates went from 97-163 s to about 26 s (#1175, #1238).
- The order check now runs while the layouts render, which makes some builds faster. A function in a layout or transform that reads what the page contents' calls left, such as a list every page adds to, is no longer refused (#1175, #1239).

## 0.2.196 - 2026-12-26

- A plugin's `_renderFunction` replacement is now used for `compileOptions.permalink`, as in 11ty. Before, `eleventy-sass` with its revision hash option stopped the build. `this.config` in `addExtension` functions now answers `in`, key listing and writes correctly or stops with an error (#1092, #1208).
- A Liquid shortcode or paired shortcode can now read `this.ctx`. Before, it got undefined, which stopped the build or, with `this.ctx?.x`, wrote a wrong page with no error (#1127, #1213).
- A property that a collection callback sets on its items, such as `item.year`, is now there for later templates and functions, as in 11ty. Before, the collection was refused (#1165, #1232).
- After `brrrty init`, a plugin's template formats and virtual templates are no longer dropped, for example a stylesheet that was never written, with no error. A virtual template in a format the project doesn't list is now skipped with a warning, as in 11ty. This includes the RSS plugin's feed when `njk` isn't listed, which Brrrty wrote before. A site that now processes more formats this way can reach a refusal it didn't before (#1196, #1203, #1224).
- A filter that remembers `Date.now()` no longer makes pages that list the names in `collections` build on one run and be refused on the next, or hang the build (#1151, #1219).
- `locale_url` given the url of a `permalink: false` page now does what 11ty does. Before, it stopped the build (#1197, #1226).
- A page built without `collections` now says why, instead of saying that 11ty stops the build at a data function (#1129, #1217).

## 0.2.195 - 2026-12-26

- A build on 0.2.193 or 0.2.194 could use all the machine's memory and be killed, when a filter was given a list of pages on a site with a lot of global data. That is fixed (#1192, #1193, #1194).
- A tag added with `eleventyConfig.addLiquidTag`, by the site's config or a plugin, now runs. Before, the whole site was refused. A page in the collections whose tag writes to its data is refused by name, as are writes to LiquidJS's `globals` (#1120, #1154).
- A template that paginates a collection can now read `collections` in its permalink and computed values, as in 11ty. Before, Liquid templates and permalinks were refused. On other pages, a read whose result depends on 11ty's template order is now refused in Nunjucks and JavaScript too: before, they could get other text than 11ty writes, with no error. `eleventyImport.collections` and `collections['all']` now follow 11ty's order on 11ty 3.0.0 and older (#1126, #1172).
- On 11ty before 3.0, any truthy `eleventyExcludeFromCollections` now excludes a page. Before, a string such as `"true,"` did not, and the page was listed, for example in a sitemap, with no error. A paginated page whose computed data sets the key now keeps its tags there, as in 11ty (#1138, #1177).
- A correct build is no longer failed because one call was slower when Brrrty's order check ran it again. The check now waits at least 2 minutes for a call before giving up (#970, #1207).
- Builds are faster. A filter that only builds dates from its argument and formats them is now called once for each distinct date, without a `brrrtyPure` mark. Remembering calls no longer copies the site's global data for every page in a list. Loading the config takes less time, also in the order check (#533, #604, #1152, #1182, #1187, #1189, #1193).
- A build now stops with an error if the site changes `process.env.TZ` while pages render and Brrrty has relied on the time zone to remember a date filter's result. Setting it at the top of the config is fine (#533, #1187).

## 0.2.194 - 2026-12-26

- A JavaScript filter that sorts or reverses a shared list in place, such as `list.sort()` on a collection or a list from a JSON data file, no longer fails every page that calls it. Where Brrrty can follow the change, pages rendered later see the new order, as in 11ty. Where it can't, those pages are still refused (#1122, #1164).
- A template can now read the fields of class instances that a Nunjucks filter returns. Before, the page failed. What only JavaScript can answer, such as calling a method, still fails the page (#1125, #1171).
- `{% asyncAll %}` now runs as in Nunjucks. Before, every page that used it was refused. An asynchronous filter or shortcode reached inside one that loops over two or more items is still refused (#1119, #1158).
- A property that a Nunjucks macro doesn't have now reads as undefined, as in 11ty. Before, the page was refused, for example where an imported macro has the same name as a data file (#1124, #1170).
- Code blocks in Kotlin, Groovy, Zig, Makefile, Pug, C++ and Dockerfile are now highlighted. Before, those pages were refused (#1123, #1169).

## 0.2.193 - 2026-12-25

- A `getAll()` collection whose pages come from several sets of JavaScript data files has no fixed order in 11ty. Brrrty refused every page that read one. A page is now tried with the orders 11ty's loading can give and written when they all come out the same, so only pages that show the order are refused, naming the collection. Some lists that shared tags can reorder are still refused (#973, #1089, #1070).
- A template that makes one page per collection name, with those pages in the collections, now builds. A page that shows their order is still refused (#1027, #1141).
- `templateEngineOverride` with `11ty.js`, and an override on a `.11ty.js` template or a file of an `addExtension` format, now does what 11ty does in most cases. `page.templateSyntax` of an `addExtension` file is now the extension's name (#1121, #1157).
- `renderTransforms` can now be called from a `.11ty.js` template and from a custom engine (#1076, #1145).
- The bundle plugin's `delayed` bundles are now swapped in before plugins' transforms run, as in 11ty. Before, a transform such as an HTML minifier never saw that code, and some pages were written without it with no error (#1062, #1144).
- A filter that renders with the site's own markdown-it now gets the library set up as 11ty sets it up, and a page that rendered before any `.md` file is no longer written as `<pre>` where 11ty writes `<p>`, with no error (#1135, #1139).
- A backslash is now escaped by `escape` only with nunjucks 3.2.4 or later, as nunjucks does. Before, a site on an older one got `&#92;` in its pages and feeds with no error (#1105, #1150).
- A permalink without a file extension is now written on sites that use 11ty 2.x or older, which allows it (#1005, #1132).
- Some sites whose config or data files can't run in strict mode were built, thrown away and built again. Brrrty now sees this before loading them and builds once (#1097, #1149).
- A build that Brrrty runs a second time now starts from the files the first run began with. Before, `eleventy-img` could find what the first run had written and give a page the wrong image height with no error (regression since 0.2.188). An `eleventy.before` handler that writes a file a page reads now builds. It was refused before. While the second run goes on, files made since the first started are moved aside, usually to your user state folder, and a build that is killed there is cleaned up by the next one (#1049, #1052).
- On 11ty 3.x with Node 22, pages now come out of `getAll()` and into collections in 11ty's order. Before, a tag list made from them could be in another order than 11ty's, with no error (#1006, #1104).
- Indented text is a code block again for a site on 11ty before 2.0, as 11ty writes it. Before, those pages were written as plain paragraphs with no error (#1008, #1103).
- `addToPage` from `getBundleManagers()` now adds its code to the page's bundle. Before, what a plugin added that way, such as `@11ty/font-awesome`'s icon sprites, was missing with no error (#1113, #1131).
- `eleventyConfig.addBundle` with the `transforms` option, and the bundle plugin's own `transforms`, now build. They were refused before (#1060, #1110).
- `page.lang` and other computed `page` values are no longer empty on a paginated page placed by an extension's `permalink` function (#1075, #1114).
- A `.11ty.js` template whose `data` holds a Buffer, such as a stylesheet read with `fs.readFile`, now builds. A page that reads it outside JavaScript is refused, naming the key (#1061, #1109).
- Two images that write one output file, because `filenameFormat` has no `id`, now get a warning naming both. 11ty doesn't keep a fixed one of them (#999, #1101).
- A filter added with `{ brrrtyPure: true }` is now called once for each distinct set of arguments, dates included, so sites that mark their filters this way can build faster (#533, #1130).
- Ctrl-C'd or killed builds no longer leave `brrrty-worker-*` folders in the temp folder. Folders left by older versions stay (#1095, #1118).
- A deleted key in a long data list that also has a gap is no longer missed when Brrrty checks whether a function changed a data file's values. That check is also cheaper (#909, #1096, #1102).

## 0.2.192 - 2026-12-25

- A plugin that renders templates with 11ty itself inside a shortcode, such as `eleventy-plugin-og-image`, now works with 11ty 3. Before, it failed with `TemplateRender must receive a TemplateConfig instance`. A template rendered this way that uses bundles, `inputPathToUrl` or the i18n filters is refused by name (#976, #1072).
- A config function's `this.eleventy` now has `directories` on 11ty 3 and later. Before, a filter or shortcode that printed it wrote `undefined` with no error (#976, #1072).
- `getFilters()` now holds 11ty's own filters and those of the i18n, HTML base, RSS and Render plugins, so engines such as `eleventy-plugin-vento` can use them. In a JavaScript layout, `this.locale_url` and other filters that read the page are now refused, because 11ty uses whichever page renders the layout first. Before, they used the page's own language with no error (#978, #1077).
- WebC helpers now get the open page's `page` and `eleventy` however they are called, components included. Their `this` no longer has the page's data, which 11ty's doesn't either (#978, #1077).
- `setFrontMatterParsingOptions` in a JavaScript config now takes gray-matter's `excerpt`, `excerpt_separator` and `excerpt_alias`, and merges repeated calls as 11ty does. Excerpts now also apply to `addExtension` formats and `addTemplate` files (#979, #1082).
- `eleventyConfig.addUrlTransform` now works as in 11ty 3.1.8. The Handlebars helper and shortcode methods, `setPugOptions` and `setEjsOptions` do nothing, as in 11ty 3, and `toLocaleDateString()` with only a `timeZone` gives the numeric date. Before, all of these were refused (#982, #1088).
- WebC sites: an empty `<script>` or `<style>` is no longer dropped when only bundle 1.x is loaded and another plugin processes the HTML. `doctor` no longer fails with `_WebC is not a constructor` (#981, #1087).

## 0.2.191 - 2026-12-25

- A config collection that Brrrty refuses but no page reads is now a warning in `build` and `doctor`, not an error, when its callback only returns a list of pages (#1058, #1064).
- A function that looks for a collection Brrrty doesn't have there is now refused. Before, it could be told the collection doesn't exist, and the page was written that way with no error (#1058, #1064, #1066).
- On 11ty 4, `collections` now follow 4.x's own order in more cases: an undated page keeps its place instead of going after dated ones. Some configs can still differ. 3.x is unchanged (#834, #1067).
- `@11ty/eleventy-plugin-bundle` 3 added with a `transform` option, or an empty `transforms`, now builds. Before, it stopped at `htmlTransformer.remove`. A non-empty `transforms` on bundle 3 is refused by name (#974, #1069).
- Builds with a JavaScript config are faster after the first one: Node's compile cache is kept in your user cache folder, never inside the project (Node 22.1 or later). Pages are unchanged (#699, #1056).
- The order check no longer encodes images again for `@11ty/eleventy-img` 6.0.0 to 6.0.4's transform, where nothing else is involved. Pages are unchanged (#751, #1055).

## 0.2.190 - 2026-12-24

- A config collection that links its pages to each other (`prevPost`/`nextPost`, or any item written onto another) now builds as 11ty does. Before, it and every page that read it were refused. A linked item, or one a function kept from a callback, is now the same object pages get. This also fixes cases where such a kept item gave wrong output with no error. A kept list is still not the list pages get (#571, #660).
- More collections that call `getAll()` now build when 11ty's order isn't fully known, as long as the result doesn't depend on it. More orders are tried, and object key order now counts: before, a page could depend on it with no error. Sites with many JavaScript templates or data folders that need this check are somewhat slower (#973, #1044).
- An `eleventy.before` handler now runs once, and a config with one no longer stops the build with "the JavaScript worker has to check the data files' values after every call" (regression since 0.2.178) (#1032, #1047).
- Builds with a JavaScript config are faster in some cases: a page's HTML is sent to Node once for all its transforms, loading lightningcss no longer loads the config twice, and files aren't rewritten as strict once that can't help. Pages are unchanged (#699, #751, #1042, #1043).

## 0.2.189 - 2026-12-24

- `addPassthroughCopy(path, { filter })` now copies only what the filter's globs match, as 11ty 3.1 does. Before, the filter was ignored with a warning, so Brrrty wrote files 11ty doesn't. A filter Brrrty can't read (a function, a regular expression and some glob forms) is now an error (#977, #997).
- A plugin that wraps `Eleventy.prototype.write`, such as `eleventy-plugin-tailwindcss` 0.3, now has its wrapper run when 11ty would run it. Before, the files it writes were missing with no error. Where 11ty may or may not run it, or Brrrty can't tell, the site is refused (#980, #1001).
- A collection callback can now move pages by writing to an item's `outputPath`, and set values on its `data`. Before, Brrrty refused such sites (#291, #1003).
- Pages that read only the plain parts of a global data file that also holds class instances now build, however large the file. A change to a Map that a data file gives is now seen: before, the old value could be written with no error (#820, #892).
- `@11ty/eleventy-plugin-syntaxhighlight` 2.0.3 with Prism 1.23.0 is now highlighted by Brrrty's own version of the plugin, for JavaScript, JSON, shell, HTML/XML, CSS, C-like languages and YAML. Other languages are refused (#573, #1037).
- `.11ty.js` templates now have the syntaxhighlight plugin's `this.highlight()`. Before, such a page failed with `this.highlight is not a function`. Front matter highlighted where it isn't known whether 11ty has loaded YAML yet is refused (#963, #1015).
- Sites that make an `@11ty/eleventy-navigation` menu from a large collection on every page build much faster. What a filter logs from a collection now shows its values instead of `[Getter/Setter]` (#735, #1016).
- JavaScript configs that only load `node:vm` are no longer loaded twice, and the order check of some other builds is faster. Pages are unchanged (#699, #1039).

## 0.2.188 - 2026-12-24

- Pages of an extension the config adds with `addExtension` (`.js` or `.scss` assets, say) now take their place in the collections in 11ty's order. Before, a site with such pages could be refused for `.11ty.js` file-read timing although it had no `.11ty.js` template. A page whose layout uses an extension whose order isn't known is still refused, and the error names the extension (#919, #920).
- WebC pages now come before Markdown pages in that order, as in 11ty. Before, they came after (#919, #920).
- A page of an extension with a dot in it now reads its own data file (`a.json` for `a.mod.css`). Before, it was built without it and no warning (#919, #920).
- Pages that list the names in `collections`, or make one page per name, now build when two `.11tydata.js` files cover different templates and their output doesn't depend on the order of the names. 11ty's order there changes between builds, so Brrrty tries several orders. A page whose output changes with the order is still refused (#975, #992).
- `@11ty/eleventy-plugin-syntaxhighlight` 2.0.3 (what `^2.0.1` installs) is now highlighted by Brrrty's own version of the plugin, as that version writes it. Before, every page was refused at `addLiquidTag`. With a Prism other than 1.29 or 1.30, or 11ty 0.x, it still runs as JavaScript, with a warning that says why (#573, #1007).
- Sites with a JavaScript config that do slow work such as image encoding build faster: one page's calls no longer wait for another's, and a feed rendered before its posts are ready no longer runs the site's transforms twice. Pages are unchanged (#604, #1009).
- `config.add_plugin("syntaxhighlight")` in `brrrty.config.rhai` now writes what the installed plugin version writes (5.x, 4.2.0 or 3.2.2). Before, it always wrote 5.0.2's HTML, so a site on 4.2.0 or 3.2.2 got different pages with no error. Another version is now a config error that names it (#961, #1014).

## 0.2.187 - 2026-12-24

- `pagination.before` can now use `this`, which 11ty sets to the site's filters and shortcodes (`this.myFilter(list)`). Before, Brrrty refused the page. A write to `this` or to anything in it is refused, because 11ty keeps it for the rest of the build. On 11ty before 2.0.0-canary.17, where `this` is the page's `pagination` object, using it is still refused (#973, #991).
- When a layout fails because it reads a collection that couldn't be built, the error now names that collection. Before, it showed the error the missing value caused in a filter (#973, #991).

## 0.2.186 - 2026-12-24

- JavaScript configs that use plugins written without "use strict" (`@11ty/eleventy-navigation`, `debug` and the like) or that require an ES module now build much faster: their values are handed over frozen instead of watched read by read. A plugin function no longer makes Brrrty load 11ty itself, which had the same slowing effect. An error thrown on the first line of such a file is reported at the right column. Pages are unchanged (#735, #995).

## 0.2.185 - 2026-12-24

- `brrrty init` now reads the 11ty command given to `netlify dev -c "…"`, and a variable set to a command's output that the config reads (`BUILD_DATE=$(date) eleventy`) is a note to give `brrrty build` the same variable. Both were blocking TODOs (#971, #986).

## 0.2.184 - 2026-12-24

- `@11ty/eleventy-plugin-syntaxhighlight` 3.2.2 (what `^3.0.1` installs) is now highlighted by Brrrty's own version of the plugin, as that version writes it: the language's class always comes first, a tag's CRLF lines keep their `\r`, and `njk` is not a language it knows. Before, every page was refused at `addLiquidTag`. With a Prism other than 1.29 or 1.30 installed it still runs as JavaScript, with a warning that says why, and so do other 3.x versions, 4.0 and 4.1 (#573, #990).

## 0.2.183 - 2026-12-24

- A JavaScript config filter that keeps state on itself or on a built-in (`count.n++` inside `function count`, `Math.floor.n++`) is now called for every use, as in 11ty. Before, Brrrty could take it for a pure function and reuse an earlier result, so pages came out wrong with no warning (#988, #983).
- The check that runs JavaScript calls again in another order now skips calls that provably neither read nor change shared state. Sites with slow, self-contained transforms build faster; a transform that calls a library is still checked as before (#751, #983).

## 0.2.182 - 2026-12-23

- JavaScript config filters that are given a large collection on every page now build much faster: where Brrrty can check every file of the config, lists and collection items are handed over frozen and read directly, and a large value is no longer searched again on each call. Pages are unchanged. A write to these values is still refused, including one from a timer or a promise nothing waits for (#735, #968).

## 0.2.181 - 2026-12-23

- `@11ty/eleventy-plugin-syntaxhighlight` 4.2.0 and 5.0.0 are now highlighted by Brrrty's own version of the plugin, each as that version writes it. Before, every page was refused at `addLiquidTag`. Versions 3.x, 4.0 and 4.1 still run as JavaScript (#573, #960).
- With 4.2.0 and 5.0.0, a `diff` block whose output depends on the order 11ty renders pages in is refused, naming the other file (#960).
- With plugin 5.0.1, `diff-` code blocks (such as `diff-js`) are written without highlighting, as 11ty does. Before, Brrrty highlighted them (#960).
- An option the installed version of the plugin doesn't read, such as `languages` before 5.0.1, is ignored, as in 11ty (#960).

## 0.2.180 - 2026-12-23

- When JavaScript config collections share a `getFilteredByGlob` list and a later one sorts or reverses it in place, the earlier collections now show the new order, as in 11ty, including lists inside a returned object. Before, this was refused, or a list inside an object silently kept its old order. Any other change to a shared list, such as a splice, is still refused, naming both collections (#637, #962).
- Each JavaScript collection callback is called once, as in 11ty, unless it asks for the order pages were added in and Brrrty can't know it (#962).

## 0.2.179 - 2026-12-23

- A JavaScript computed-data function that copies or lists a collection item's `data` (`{ ...item.data }`, `Object.entries(item.data)`) is no longer refused just because that data holds `collections`. Using the copied `collections` is still refused. A key another page computes after the collections still refuses, now with a message naming that key ("reads `graph` of another page's `data`") instead of the generic `collections` one (#956, #957).

## 0.2.178 - 2026-12-23

- `eleventyConfig.addTemplate(path, content, data)` now works in JS configs: each call adds a template with no file, after every file, with the data object merged over its front matter and the path's extension picking the template language. Before, it was skipped and its pages were missing (#953, #954).

## 0.2.177 - 2026-12-23

- On sites using 11ty before 3.0.0, a quoted YAML front matter scalar that continues onto the next line now keeps the spaces or tabs before the line break, as 11ty 1.x and 2.x do (`"one two.  ` then `three"` gives `one two.   three`). 11ty 3.0 and later strip them, and so does Brrrty for those sites (#942, #943).

## 0.2.176 - 2026-12-23

- On sites using 11ty 1.0.x, Brrrty now renders `renderData` front matter values on every page, as 11ty 1.0.x does. Before, it left them as raw template strings (for example `{{ tag }}` in a tag page title). 11ty 2.0 and later still treat `renderData` as plain data (#949, #950).
- `eleventyConfig.setServerOptions` and `setServerPassthroughCopyBehavior` are accepted as build no-ops without a warning (#948).

## 0.2.175 - 2026-12-23

- `eleventyConfig.logger` now exists in JS configs, with the ConsoleLogger methods (`log`, `info`, `warn`, `error`, `message`, `forceLog`, `logWithOptions`), writing to stderr. Plugins such as the official Vite plugin no longer fail in `eleventy.after` (#944, #946).

## 0.2.174 - 2026-12-22

- `eleventyConfig.setUseTemplateCache` no longer refuses pages: it only toggles 11ty's in-memory template compile cache, so doctor warns and the build goes on. `brrrty init` leaves the line out with a note instead of a TODO (#939, #940).

## 0.2.173 - 2026-12-22

- A site on 11ty 2.x that adds the `EleventyI18nPlugin` from `@11ty/eleventy` is no longer refused: Brrrty now emulates the 2.x plugin. `locale_url`, `locale_links`, `locale_page` and `page.lang` follow 11ty 2.0.1's rules: a page's language comes from its input path only, a paginated template is listed once per language (its first page), and a page is left out of its own `locale_links`. Before, Brrrty refused these sites (#932, #935).

## 0.2.172 - 2026-12-22

- A site on 11ty 2.x that adds the `EleventyI18nPlugin` from `@11ty/eleventy` is now refused with a message saying Brrrty only emulates the 3.x plugin, whose `locale_url`, `locale_links` and `page.lang` differ from 2.x's. Before, Brrrty ran the plugin as JavaScript and stopped on its `eleventyConfig.on("eleventy.contentMap")` call (#932, #933).

## 0.2.171 - 2026-12-22

- A filter registered with `{ brrrtyPure: true }` as the third argument of `addFilter` is not replayed by the order check, so a site can promise a filter gives the same result in any order of calls and skip the extra runs. 11ty ignores the argument (#118, #930).

## 0.2.170 - 2026-12-22

- A Markdown code block (a ```` ```markdown ```` fence or `{% highlight markdown %}`) whose content starts with front matter now builds when no page 11ty renders before it loaded YAML. Its front matter is written as text, as Prism does when Markdown is loaded before YAML. Before, Brrrty refused the page and every page that read its content (#925, #926).

## 0.2.169 - 2026-12-22

- A build that ran again twice (once to check the JavaScript data files' values after every call, then once to render pages one at a time in 11ty's order) now loads its 11ty config again for the last run. Before, a config whose code loads `node:vm` stopped the build with "did not load again for the second run of the build" (#921, #923).

## 0.2.168 - 2026-12-22

- YAML front matter whose flow sequence or mapping has its closing `]` or `}` at column 0 under a block key (for example `items: [` ... `]`) now parses, as js-yaml does, instead of being refused with `invalid indentation` (#916, #917).

## 0.2.167 - 2026-12-21

- `doctor --verify` now freezes the clock of Brrrty's Node worker at the same instant as 11ty's, so a JavaScript data file or template that prints `new Date()` or `Date.now()` matches in the comparison. Outside `--verify`, `SOURCE_DATE_EPOCH` still leaves JavaScript's clock live, as in 11ty (#909, #913).

## 0.2.166 - 2026-12-21

- Nunjucks `sort` by an attribute that is a Date on some items and missing on others (for example `data.date` when only some pages set `date`) now builds instead of being refused, in the same order as 11ty, which follows V8's sort. A sort over dates that includes an Invalid Date now follows V8's order too (#908, #911).

## 0.2.165 - 2026-12-21

- Nunjucks `sort` by an attribute that is missing on some items (strings or numbers mixed with `undefined`) now builds instead of being refused, in the same order 11ty gives: Nunjucks' comparator calls those pairs equal, so the result follows V8's sort, which Brrrty reproduces (#906, #907).

## 0.2.164 - 2026-12-21

- A JS config filter that keeps no state is now also reused for array and object arguments, and its array or object result is remembered too. A filter given a page's `tags` once cost a Node round trip per call (2,000 pages with 90 calls each took 25 s), and `new Set(...)` no longer stops the purity check. Filters that change their argument or keep state still run once per call, in order. Output is unchanged (#903, #904).

## 0.2.163 - 2026-12-21

- A passthrough file is now copied when a custom template format's `compile` (from `addExtension`) returns nothing for it, as in 11ty. Before, Brrrty treated the template as writing the same output path, dropped the copy and warned `passthrough-overrides-page`. The same goes for a `.11ty.js` template whose `render` gives `undefined` (#900, #901).

## 0.2.162 - 2026-12-21

- `!(...)` in a JS config `getFilteredByGlob` glob no longer drops a name whose rest starts with a non-ASCII character that lowercases to an ASCII letter (`İ`, U+0130, or the Kelvin sign, U+212A), so `!(i)ndex.md` now matches `İndex.md` as in 11ty. Only ASCII letters match in any case, as in the rest of the matcher (#896, #898).

## 0.2.161 - 2026-12-21

- Passthrough copy and `getFilteredByGlob` globs now read extglob negation `!(a|b)`, as 11ty does, for example `src/articles/**/*.!(md|yml)` or `src/pages/!(404)/index.njk`. As in picomatch, the group rejects a name that starts with one of the alternatives, or that equals one when the `)` ends the glob. Before, passthrough copied nothing for such a glob and didn't warn, and `getFilteredByGlob` refused it. `brrrty init` now ports these passthrough globs instead of leaving a TODO. Passthrough globs with other extglobs (`@(...)`, `+(...)`) or a `!(...)` Brrrty can't read (`*` or `/` inside it) now refuse instead of matching nothing (#894, #895).

## 0.2.160 - 2026-12-21

- A JS config filter that provably keeps no state (it uses only its own names and a few stateless built-ins) is no longer called again for the same plain arguments (strings, numbers, booleans, null); Brrrty reuses what it returned. A filter called once per link on every page cost a Node round trip each (2,000 pages x 90 links: 16.9 s before, 0.54 s after). Filters that keep state, and calls carrying a link or a SafeString, still run once per call, in order. Output is unchanged (#890, #891).

## 0.2.159 - 2026-12-21

- A markdown-it library set with `setLibrary("md", ...)` in the 11ty config now gets the page's data in `env` (`env.layout`, `env.title`, `env.tags` and so on), as in 11ty. Before, Brrrty passed only `env.page` and refused any page whose library read another key. Values that aren't plain data (functions, class instances) and `collections` still aren't passed. Reading one of them, listing `env`'s keys while one is left out, or writing to a data key refuses the page and names the key (#887, #888).

## 0.2.158 - 2026-12-21

- Text after a closing front matter fence on the same line, such as a trailing space after `--- `, now stays at the start of the body, as in 11ty. Before, Brrrty dropped the rest of that line and its line break, so the page came out shorter than 11ty's, with no warning (#883, #884).

## 0.2.157 - 2026-12-21

- With `@11ty/eleventy-plugin-syntaxhighlight`, the paired `{% highlight "js" %}...{% endhighlight %}` shortcode now works in Nunjucks, with the same output as the Liquid tag. Before, Brrrty refused the page. As in the plugin, the language and line numbers go in one string (`{% highlight "js 1,3" %}`). A missing or non-string argument fails with the plugin's TypeError, and a site shortcode named `highlight` still replaces it (#880, #881).

## 0.2.156 - 2026-12-20

- `eleventyConfig.setDateTimeZone(zone)` (11ty 4) now works. Before, Brrrty refused every page. Date strings with no offset, in front matter or in file names (`2020-06-15`, `2020-01-15T10:00:00`), are read as wall-clock time in that zone. Liquid's `date` filter prints in the zone by default, and `%Z` gives its name as configured; `setLiquidOptions({ timezoneOffset })` still wins. An unknown zone is a config error, as in 11ty. A custom `adapter` is accepted but not called (#877, #878).

## 0.2.155 - 2026-12-20

- Front matter with no closing `---` line now reads the rest of the file as front matter and gives the page an empty body, as 11ty (gray-matter) does. Before, Brrrty refused the page. If that block fails to parse (usually because the closing line was forgotten above the page text), the error now says the closing line is missing (#874, #875).

## 0.2.154 - 2026-12-20

- An 11ty.js template's `bundle` export now goes into the page's bundles, as in 11ty 3. It can be a string (every bundle), `{ css: "..." }` (by bundle name) or `{ css: { bucket: "..." } }` (by bucket). `addBundle`'s `bundleExportKey` renames the export, and `false` turns it off. Bundles from `@11ty/eleventy-plugin-bundle` 1.x ignore it, as in 11ty. Before, the export was silently dropped (#869, #872).
- The bundle paired shortcodes in `this.config.javascriptFunctions` (`css`, `js`, ...) now add their code to the page's bundle, and `addExtension` compile functions (`@11ty/eleventy-plugin-webc`'s) can reach `this.config.javascriptFunctions` (#859, #871).

## 0.2.153 - 2026-12-20

- `@11ty/eleventy-plugin-bundle` 1.0.2 to 1.0.5 now runs natively, both when the site depends on it and when another plugin brings its own copy (`@11ty/eleventy-plugin-webc` 0.11 does). It sets up the default `css`, `js` and `html` bundles like 3.x, but as in 11ty with 1.x, empty `<style>`, `<script>` and `<link rel="stylesheet">` tags are kept, not pruned. Before, the plugin refused as an untested version, or ran as JavaScript and registered no bundles. 1.0.0 and 1.0.1 still run as JavaScript with the untested-version warning (#859, #868).

## 0.2.152 - 2026-12-20

- `addPlugin` of `@11ty/eleventy-plugin-bundle` 3.x now sets up the default `css`, `js` and `html` bundles the way the plugin does. A bundle hoists duplicate buckets only when `hoistDuplicateBundlesFor` lists it, and `getBundleFileUrl` writes the bundle's file to `/bundle/<hash>.<ext>`. Before, Brrrty hoisted every default bundle and wrote the files to the output root. `addBundle` and `addPlugin(bundlePlugin)` also accept `hoistDuplicateBundlesFor` (the option `@11ty/eleventy-plugin-webc` passes) instead of refusing it (#859, #866).

## 0.2.151 - 2026-12-20

- WebC `<style>` and `<script>` code hoisted out of a page, its layout or its components now goes into the page's bundles (the default bucket and named `webc:bucket` buckets), as `@11ty/eleventy-plugin-webc` does with `css()` and `js()`. Before, Brrrty refused the page. When the config has no bundle for that code (no `addBundle("css")` or `addBundle("js")`), the page is still refused, now naming the missing bundle, instead of being written without its CSS or JS (#859, #864).

## 0.2.150 - 2026-12-20

- WebC expressions can now call the config's filters and shortcodes, as in 11ty's WebC plugin: by bare name (`shout('a')`) and as `webc.helpers.<name>`, in pages, layouts and components. That includes the bundle plugin's `getBundle` and `getBundleFileUrl`, which now also work through `this.config.javascriptFunctions`. Before, these expressions failed with `... is not a function`. Pages that bundle WebC `<style>`/`<script>` into page bundles still don't build (#859, #862).

## 0.2.149 - 2026-12-20

- `this.config.javascriptFunctions` now works in an `addExtension` `compile` or `init` function, as in 11ty: it holds the config's filters, shortcodes and paired shortcodes by name. Before, Brrrty refused every page of that extension (for example the pages of `@11ty/eleventy-plugin-webc`). WebC pages from that plugin still don't build: their expressions can't call filters or shortcodes like `getBundle` yet (#859, #860).

## 0.2.148 - 2026-12-19

- `dir.includes`, `dir.data` and `dir.layouts` set only in a JavaScript config (a returned `dir`, or `setIncludesDirectory` and the other setters) are now joined onto the input folder, as in 11ty, and checked like the Rhai config's: `/_includes` is `<input>/_includes`, and a folder that contains the input folder is refused by name. Before, Brrrty used them raw, so `/_includes` was read as a folder at the root of the disk (#855, #857).

## 0.2.147 - 2026-12-19

- A leading `/` in `dir.data`, `dir.includes` or `dir.layouts` now means a folder inside the input folder, as in 11ty, which joins these onto the input folder (`/_data` is `<input>/_data`). Before, Brrrty refused the whole build (#853, #854).

## 0.2.146 - 2026-12-19

- A page whose `addExtension` render function (or async `11ty.js` render) resolves to a Buffer now builds while the config has a transform: the page's first transform gets the Buffer itself when no layout wraps the page, and text when a layout does, as in 11ty. Before, Brrrty refused these pages whenever the config had a transform (#849, #851).

## 0.2.145 - 2026-12-19

- An `addExtension` compile function whose render function resolves to a Buffer (and an async `11ty.js` render that resolves to a Buffer) now writes that Buffer's bytes, as in 11ty. Before, Brrrty refused the page. A Buffer that isn't valid UTF-8 is refused by name. While the config has a transform, these pages are still refused, because 11ty hands the transform the Buffer itself (#847, #848, follow-up #849).

## 0.2.144 - 2026-12-19

- `existsCache` on the `eleventy.config` event argument now works in a JavaScript config, as in 11ty 3.1.x: `exists(path)`, `isDirectory(path)` and `set(path, isExist)`. Before, Brrrty refused every page that used it. `has`, `size` and `lookupCount` are still refused by name, since in 11ty they also count 11ty's own layout and data-file lookups (#843, #844).

## 0.2.143 - 2026-12-19

- `eleventyConfig.browserSyncConfig = {...}` in a JavaScript config no longer blocks `brrrty init` or the build. Only 11ty's dev server reads it, so init leaves it out with a note instead of refusing the file with `config-todo` (#838, #841).

## 0.2.142 - 2026-12-19

- `setFrontMatterParsingOptions({ delimiters })` (or `delims`) in a JavaScript config now works for pages and layouts, as in 11ty: a string or a pair of strings sets the lines that fence front matter, and one string fences both ends. Under custom delimiters a `---` block is plain page text, as gray-matter reads it. Before, Brrrty refused every page with `config-todo`. Custom delimiters together with a custom `engines.yaml` are still refused (#837, #839).

## 0.2.141 - 2026-12-19

- `eleventy.generator` now matches the installed 11ty version: `Eleventy (Build Awesome) v<version>` from 11ty 4.0.0-alpha.8 on, `Eleventy v<version>` before. `this.eleventy` in JavaScript config filters and shortcodes now reports the installed version too, instead of a fixed 3.1.8 (#833, #835).

## 0.2.140 - 2026-12-19

- A JavaScript config that adds the bundle plugin itself (`addPlugin(require("@11ty/eleventy-plugin-bundle"))`, version 3.x, no options) now gets the default `css`, `js` and `html` bundles, as in 11ty. Before, Brrrty ran the package's source as config and refused every page over `eleventyConfig.htmlTransformer.remove`, and `{% getBundle "css" %}` failed with `Invalid bundle type`. With options, or with another major version, the package still runs as before (#830, #831).

## 0.2.139 - 2026-12-18

- `eleventyConfig.addWatchTarget(...)` in a JavaScript config no longer prints a `config-unsupported` warning that pages may differ from 11ty's. It only feeds 11ty's watcher and dev server, so a build ignores it (#826, #827).

## 0.2.138 - 2026-12-18

- A global JavaScript data file that holds parts that can't cross from JavaScript to Brrrty exactly (a class instance with no `toString()`, a Set, a far-off Date) next to plain values no longer refuses every page that reads the file. A page that reads only the plain parts builds, as in 11ty. A page that prints, loops over, tests, compares, filters or reads a property of such a part is still refused with `js-data-value`, which now names where the part is and which data file it comes from. Parts that change how pages are built (`layout`, `tags`, ...), Map entries, template and directory data, and data too large to check for changes are still refused as before (#820, #822).

## 0.2.137 - 2026-12-18

- A JavaScript data value too large for Brrrty to check for changes (for example, a large graph of class instances that link to each other many times over) is now refused with a clear `js-data-value` error for the pages that read it, and other pages still build. Before, the Node worker crashed with `Fatal JavaScript invalid size error` and the build failed with `js-worker-failed`. This covers global data files, JavaScript template `data` and custom-extension data (#815, #818).

## 0.2.136 - 2026-12-18

- In Nunjucks, a function from JavaScript data compared with `==` or `!=` against a boolean or number (`{% if page.data.permalink != false %}`) now gives JavaScript's answer: a function never equals `false` or a number. Before, Brrrty refused the page with `a function can't be printed or turned into a string or number`. A function with its own `valueOf`, `toString` or `Symbol.toPrimitive` can still be called (as a `permalink` function or a template helper), but comparing or converting it still refuses, because its own conversion can't be reproduced (#805, #813).

## 0.2.135 - 2026-12-18

- With the syntax highlighting plugin added, a config's own paired `highlight` shortcode now replaces the plugin's Liquid `{% highlight %}` tag, as in 11ty. The shortcode gets the evaluated language (`'xml'` becomes `xml`), and the code fence it returns is highlighted by the Markdown highlighter. Before, the plugin's tag won and wrote `language-'xml'` with no highlighting (#804, #811).

## 0.2.134 - 2026-12-18

- In Liquid, a shortcode's unquoted arguments are now split the way 11ty's legacy argument lexer splits them: a number (`[0-9]+\.*[0-9]*`), a quoted string, or a keyword (`[a-zA-Z0-9.\-_]+`), the first rule that matches winning, and each token is then read as a LiquidJS value. So `{% shortcode 2017-05-14-x %}` passes `2017`, then `-05-14-x`, as in 11ty, instead of `undefined`. A token whose value doesn't use up the whole token (`1..5`) is refused with `expected "|" before filter`. A tag whose arguments the lexer can't read (`arr[0]`, where 11ty throws) keeps the LiquidJS reading for the whole tag (#803, #809).

## 0.2.133 - 2026-12-18

- In Liquid, a shortcode, paired shortcode or raw tag from the config now replaces a built-in tag with the same name, as LiquidJS's `registerTag` does. For example, `addPairedShortcode('comment', ...)` now runs for `{% comment %}...{% endcomment %}` instead of the built-in comment tag, and `addShortcode('echo', ...)` replaces `echo`. Before, the built-in tag won and the user's shortcode never ran (#802, #807).

## 0.2.132 - 2026-12-18

- An `addDateParsing` callback that returns an Invalid Date (for example a luxon `DateTime` that failed to parse) now becomes `page.date`, as in 11ty, instead of refusing the page. An Invalid Date is a Date object in every engine: it prints `Invalid Date`, `getTime()` gives `NaN`, and it is `null` in JSON. Collections sort a page with an Invalid Date by the input path, the way V8's TimSort does. When 11ty's add order depends on file-read timing (a `.11ty.js` template) and a page has an Invalid Date, Brrrty refuses collection reads, because that order can't be known. Nunjucks `sort` and RSS `eleventyFeedSortByDate` refuse a list with an Invalid Date, and `dateToRfc3339` raises 11ty's `RangeError: Invalid time value` (#800, #801).

## 0.2.131 - 2026-12-18

- A JS config's posthtml plugin at the default priority (0) now builds next to the bundles' pruning, as in 11ty 3.1.8. The empty bundle tags are pruned first, then the config's priority-0 plugins added before the IdAttributePlugin run, then the heading ids, then the rest. So such a plugin no longer sees an empty `<style>` or `<script>`, and a plugin added before the IdAttributePlugin doesn't see the heading ids yet. Before, Brrrty refused these pages, saying it couldn't tell which of them 11ty runs first (#791, #796).

## 0.2.130 - 2026-12-18

- A JS config's `getShortcodes()` and `getPairedShortcodes()` now list the bundle plugin's shortcodes, as in 11ty: `getBundle` and `getBundleFileUrl`, plus a paired shortcode for each `addBundle` name. So a template engine plugin that turns these lists into tags (such as eleventy-plugin-vento) can compile `{{ getBundle "css" }}`, and the bundle's code is swapped in as in 11ty. Calling a bundle's paired shortcode from a custom engine's template is refused with the bundle's name. Before, the lists were empty, and those layouts failed with a syntax error (#790, #794).
- A refusal inside a custom engine's permalink render now names the extension, not Brrrty's internal wrapper (#789, #793).

## 0.2.129 - 2026-12-17

- A custom `markdownTemplateEngine` or `htmlTemplateEngine` (from `addExtension`) whose `compile` copies its data (`{ ...data }`, `Object.assign`) now builds pages with a `permalink` or `eleventyComputed` strings. In those strings, `collections` is an object that is refused only when it is used (a property read, a key listing), not when it is copied. As in 11ty, `typeof` gives `"object"` and it is truthy. Before, Brrrty refused the page as soon as the copy touched `collections` (#786, #788).

## 0.2.128 - 2026-12-17

- A Markdown or HTML page under a custom `markdownTemplateEngine` or `htmlTemplateEngine` (from `addExtension`) now builds when it has a `permalink` or `eleventyComputed` strings, set on the page or in directory or layout data. As in 11ty, each string goes through the engine's `compile`, even a plain one with no template syntax, so an engine that changes its text changes the permalink too. Before, Brrrty refused these pages (#782, #785).

## 0.2.127 - 2026-12-17

- A bundle added with `delayed: true` (for example by `@11ty/font-awesome`) now builds. As in 11ty, its code is swapped in after the config's transforms, whatever order they were added in, so a transform sees the bundle's placeholder, not its code. Any truthy `delayed` counts, and `delayed` also wins over `bundleHtmlContentFromSelector`: the content is still moved into the bundle, but it goes in after the transforms. Before, Brrrty refused every page (#781, #783).

## 0.2.126 - 2026-12-17

- A feed entry with an element that a bundle added with `bundleHtmlContentFromSelector` moves (for example a post's own `<style>` with a `css` bundle on `style`) now builds. As in 11ty, the feed's `renderTransforms` moves that code out of the entry and into the post's bundle. So on the post's page, the post's code comes before the code its layout adds. Before, Brrrty refused the feed, and the post's page listed the bundle's code in document order (#777, #779).

## 0.2.125 - 2026-12-17

- A template that is left out of the collections (`eleventyExcludeFromCollections: true`) and fails, such as a tag-page template paginating the names in `collections` that Brrrty refuses, no longer blocks every other page that reads `collections`. It adds nothing to the collections, so they aren't missing anything. The failed template is still reported. Before, Brrrty refused all those pages, saying the collections would be missing its pages (#774, #776).

## 0.2.124 - 2026-12-17

- A config transform on a page with a bundle added with `bundleHtmlContentFromSelector` (for example a page whose layout calls `getBundle "css"`) now builds. The transform sees the bundle's code already swapped in, as in 11ty. Before, Brrrty refused the page, saying the transform would see 11ty's placeholder text (#770, #773).

## 0.2.123 - 2026-12-17

- `getFilteredByGlob` now accepts brace alternatives that are empty or contain `/`, as picomatch does. So `blog/{,**/}*.md` (this folder and every subfolder) matches both `blog/a.md` and `blog/sub/b.md`, and `{a/b,c}/x.md` works. A `..` inside braces is still refused. Before, Brrrty refused the glob and the collection failed (#769, #771).

## 0.2.122 - 2026-12-17

- In a JavaScript config, a plugin that calls `addPlugin` while it runs now runs the inner plugin at once, as 11ty does. So what the inner plugin adds (transforms, filters and so on) comes before what the outer plugin adds after that call. For example, an embed plugin's transform added through a plugin pack now runs before the pack's HTML minifier, so the embed's markup is minified as in 11ty. Before, Brrrty ran nested plugins after all the others (#755, #765).

## 0.2.121 - 2026-12-17

- A template that gives `undefined` (an `addExtension` `compile`, or an `.11ty.js` `render`) is now written with the text `undefined` when 11ty's HTML pass runs on its output, as in 11ty. That pass runs when the page's output is HTML and the bundle plugin, IdAttributePlugin or InputPath-to-URL is on, or when the config has a posthtml plugin for the output's extension. Named transforms after the pass get the text. With no such pass, nothing is written, as before. Brrrty refuses the page only if the config has an integer-named transform, because 11ty hands it a real `undefined`. Before, Brrrty wrote nothing for these pages (#754, #762).

## 0.2.120 - 2026-12-16

- In a JavaScript config, a page of an `addExtension` extension that has a `compileOptions.permalink` function no longer loses its default permalink to a global `eleventyComputed.permalink` function. 11ty passes `undefined` to the extension's function when the permalink comes from a computed function or template string, whatever that returned, so a computed `false` or string doesn't apply there. A literal computed value, or the page's own `permalink`, still reaches it. A raw `permalink: false` whose extension function returns `undefined` now writes nothing, as in 11ty. Before, Brrrty wrote nothing or stopped with "returned undefined" (#754, #759).

## 0.2.119 - 2026-12-16

- WebC: `@text`, `@html` and `@raw` on a `<style>` or `<script>` that is bundled now give the bundle its code, as in @11ty/webc 0.11.3. The prop's text goes after the tag's own content and is escaped once more, unless in raw mode; an external `src` ignores it; with `webc:keep` or `webc:raw` it is written into the tag. Before, Brrrty refused the page (#311, #757).

## 0.2.118 - 2026-12-16

- In Nunjucks, `{% renderFile %}` of a file whose `addExtension` `compile` (or the function it returns) gives `undefined` or `null` now prints `undefined` or `null`, as 11ty does (it wraps shortcode results in a `SafeString`). So a `{% css %}` bucket filled only by such a file (an empty `.scss`) writes its bundle file and `getBundleFileUrl` gives its URL, as in 11ty. Before, Brrrty printed nothing, so the bucket was empty and the page got an empty URL with no warning. Liquid still prints nothing, as in 11ty (#750, #753).

## 0.2.117 - 2026-12-16

- In a JavaScript config with the RenderPlugin, `{% renderFile %}` of a file whose extension the config registered with `addExtension` (such as `.scss`) now renders it through that extension's `compile`, with the data argument, `page` and `eleventy` passed as for other engines. When `compile` (or the function it returns) gives `undefined`, as the usual empty-file guard does, the shortcode outputs nothing, as in 11ty. Before, Brrrty refused the page with `Unknown engine` (#748, #749).

## 0.2.116 - 2026-12-16

- In a JavaScript config, an in-place sort filter applied to the result of the JavaScript filter before it in the same Nunjucks chain (`list | byYear(y) | sortDateByKey`) is no longer falsely refused when another page's sort of a shared collection was refused in the same build. That happened only in some page orders. A build that runs again one page at a time (after the replay check finds order-dependent calls) now runs the config's `eleventy.before` handlers in the worker that renders that pass. Before, the build stopped with `Node isn't running` (#742, #744).

## 0.2.115 - 2026-12-16

- In a JavaScript config, a class instance that a JavaScript filter returns (one with its own `toString()`, such as a Luxon `DateTime`) is now passed to the next JavaScript filter in a Nunjucks chain as the object itself, as in 11ty. So `new Date(obj)` in that filter uses its `valueOf()`. Before, Brrrty refused the page because only the object's text could cross. Built-in filters, property reads and loops on the instance are still refused. The replay check also no longer reports a false difference when two runs read the same collection items in a different order (#737, #741).

## 0.2.114 - 2026-12-15

- Nunjucks: 11ty's `{% setAsync "name" %}...{% endsetAsync %}` tag now works as in 11ty 3.1.8. The body is rendered (awaiting async shortcodes inside it) and stored on the page's context under the name, so it can be printed later in the page, after an `{% if %}`, and in includes; it prints escaped unless marked `safe`. Before, Brrrty refused every page that used it (#736, #739).

## 0.2.113 - 2026-12-15

- In a JavaScript config, `eleventyConfig.namespace(prefix, callback)` now works as in 11ty 3.1.8. Filters, shortcodes, paired shortcodes, transforms, preprocessors, collections, global data and Nunjucks globals registered in the callback get the prefix, and so do plugins added there. Before, Brrrty refused the whole config, so third-party plugins that namespace their filters blocked every page (#732, #733).
- WebC `<style webc:scoped>` now also prefixes rules inside `@container`, and keeps `@page`, `@counter-style`, `@starting-style`, `@property`, `@import` and `@namespace` as @11ty/webc 0.11.3 writes them (#312).

## 0.2.112 - 2026-12-15

- WebC `<style webc:scoped>` now also handles rules inside `@media`, `@supports` and `@layer` (prefixed), and copies `@keyframes` and `@font-face`, as in @11ty/webc 0.11.3. Dotted `@layer` names are refused by name instead of guessed (#312).
- WebC `<template webc:type="css:scoped">` writes its CSS prefixed with the scoped hash of the file it was written in, and drops the `<template>` tag, as in @11ty/webc 0.11.3. The other `webc:type` values (`render`, `js`, ...) are still refused, and the error now names the type. Refusals from scoped CSS now say whether the CSS came from a `<style webc:scoped>` or a css:scoped template (#312).

## 0.2.111 - 2026-12-15

- WebC `<style webc:scoped>` in components and pages: the component's root gets the hashed `w…` class (`webc:scoped="name"` sets it), and plain rules are prefixed with it, as in @11ty/webc 0.11.3. Scoped CSS that Brrrty can't write exactly as webc does (at-rules, `:not()`, `calc()`, custom properties, Raw selectors, unknown value token pairs) is refused by name instead of guessed. Pages whose components collect CSS or JS are still refused until page bundles land (#312, #374).

## 0.2.110 - 2026-12-15

- A collection item's `template` now has `fileSlugStr`, the item's file slug (the same value as `page.fileSlug`), as in 11ty. Before, Brrrty refused any page that read it (#715, #716).

## 0.2.109 - 2026-12-15

- In a JavaScript config, `eleventyConfig.getFilter("slugify")` called while the config loads now always returns 11ty's own `slugify`, as in 11ty. Before, on Node versions that can't `require` the ESM-only `@sindresorhus/slugify` (before 22.12), Brrrty returned `undefined`, and a collection that called it failed along with every page reading it (#712, #713).

## 0.2.108 - 2026-12-15

- `brrrty init` no longer gives up on a package.json script like `BUILD_DATE=$(date ...) eleventy` (a leading env var set by a command substitution, with no flags or only `--serve`). Before it left a TODO and Brrrty built nothing; substitutions in arguments or in sensitive variables such as `TZ` still get the TODO (#709, #710).

## 0.2.107 - 2026-12-15

- A JavaScript config collection is now refused for a page Brrrty can't date only when its own reads (`getAll`, a tag, a glob) would include that page. Before, any such page made every JS collection, and every page reading one, refuse with a wrong 'date can't read' reason, so a site with one failing collection lost most of its pages (#705, #706).

## 0.2.106 - 2026-12-15

- In a JavaScript config, `eleventyConfig.getFilter(name)` called while the config loads now returns 11ty's own filter for `url`, `slug`, `log`, `inputPathToUrl`, `renderTransforms` and the collection-item filters, as in 11ty. A plugin can capture it once and call it at render time, and it stays 11ty's own even if the config later adds a filter with the same name. Before, Brrrty returned `undefined` (#696, #703).

## 0.2.105 - 2026-12-14

- On a site that installs 11ty older than 3.0, layouts now also get the child's content as `layoutContent`, and before 2.0 as `_layoutContent` too. As in those versions, these keys win over page data with the same name. 3.x is unchanged. Before, Brrrty left them empty, so layouts that used them wrote no body (#695, #701).

## 0.2.104 - 2026-12-14

- A JS filter can now read `template.frontMatter` of a collection item: `data` is the page's own front matter (before the data cascade or computed data) and `content` is the body after it, as in 11ty 0.11 and 2.x. Before, Brrrty refused the page. Other members of `template`, and `template.read().data`, are still refused (#690, #698).

## 0.2.103 - 2026-12-14

- A filter or shortcode that calls a helper with `eleventyConfig` as `this` (as `@11ty/eleventy-navigation` does for `eleventyNavigationToHtml`) now finds 11ty's `url` filter. `"getFilter" in eleventyConfig` is now true, and `eleventyConfig.getFilter("url")` returns 11ty's url filter at render time. Before, the plugin failed with `Could not find a url filter`. `key in eleventyConfig` now agrees with `eleventyConfig[key]` for every member Brrrty models, and a filter's own `this` has no `getFilter`, as in 11ty (#689, #694).

## 0.2.102 - 2026-12-14

- When a passthrough copy and a template write the same output path, Brrrty now keeps the rendered template instead of the raw copy. 11ty writes both and the result depends on timing; keeping the template matches what 11ty gives on real sites, where the template is slower to render. The `passthrough-overrides-page` warning now says the copy was skipped (#581, #691).

## 0.2.101 - 2026-12-14

- A config transform that returns a Buffer (as `@minify-html/node` does) now works: the page gets the Buffer's bytes, and the next transform gets a Buffer, as in 11ty. It was refused before. A Buffer that isn't valid UTF-8 is still refused, with a message that says so (#682, #686).

## 0.2.100 - 2026-12-14

- A regular expression in a template with `\-` outside a character class (for example `r/([0-9][0-9]\-)/g` in Nunjucks) now matches a literal hyphen, as in JavaScript. It was refused before. With the `u` flag it is still refused, as JavaScript rejects it there too (#681, #683).

## 0.2.99 - 2026-12-14

- Directory and template data files in a format added with `addDataExtension` (for example `index.11tydata.yaml` next to a page, or `posts/posts.yaml`) are now read with the config's parser and merged like other local data files. Before, Brrrty only read them in the data folder and refused these pages. When an added format and a built-in one set the same key, the winner follows 11ty's order: `.11tydata.<added>` beats `.json`, and the format registered last wins (#676, #679).

## 0.2.98 - 2026-12-14

- HtmlBasePlugin now works under a `pathPrefix` other than `/`. Root-relative URLs in HTML pages get the prefix (`href`, `src`, `srcset` and the rest, as in 11ty), and `htmlBaseUrl`, `transformWithHtmlBase` and `addPathPrefixToFullUrl` use it. Before, a site with a `pathPrefix` and this plugin was refused. A `baseHref` that isn't the `pathPrefix` is still refused (#675, #677).

## 0.2.97 - 2026-12-14

- `date.toLocaleDateString("ar-EG")` in Nunjucks (no options) now renders like Node: Arabic-Indic digits with a right-to-left mark after the day and the month, for example `٥‏/٣‏/٢٠٢٤`. It was refused before. `ar-EG` with options is still refused (#672, #673).

## 0.2.96 - 2026-12-13

- When a filter or shortcode sorts or changes a collection's list in place, Brrrty refuses the page that calls it, as before. Now it also refuses every later page that reads that collection, naming the function and the collection. In 11ty those pages show the changed list; before, Brrrty wrote them with the old order and no error. Pages that read other collections are written as before (#663, #669).

## 0.2.95 - 2026-12-13

- A config collection that sorts, reverses or splices in place an array an earlier collection returned is now refused with an error naming both collections. In 11ty both collections share that array, so the earlier one changes too; Brrrty wrote its old order with no error (#661, #667).

## 0.2.94 - 2026-12-13

- A custom extension's `compileOptions.permalink` function that returns `{}` for a page with no permalink now writes nothing, as in 11ty (an object with no `build`). One that returns `""` now stops the build with an error naming the page, where 11ty crashes. Before, Brrrty wrote the default path for both (#644, #664).

## 0.2.93 - 2026-12-13

- `eleventyConfig.setLibrary("njk", env)` with a site's own `nunjucks.Environment` is now supported, as in 11ty. It was refused before. Pages, layouts, permalinks and `eleventyComputed` strings render through that environment: its loader resolves `{% include %}`/`{% extends %}`, and its options (`trimBlocks`, `lstripBlocks`, `autoescape`) and globals apply. The config's filters and function globals are added to it with 11ty's `this` (`page`, `eleventy`, `ctx`), and so are 11ty's own filters (`url`, `slug`, `slugify`, the collection item filters), which run inside Node. Nunjucks shortcodes, paired shortcodes and async filters on that environment are refused with a clear error. A site filter that reads more than 200,000 properties of the site's data in one call is refused and named (#548, #549).
- Sites on 11ty 3.0.0 and earlier (2.x, and 3.0.1 alphas 1 and 2) now add templates to collections in the order those versions use. Before, Brrrty used 11ty 3.1's order, which could reorder same-date items in `getAll()` and in collections sorted from it (#549).

## 0.2.92 - 2026-12-12

- `brrrty doctor` no longer reports `js-worker-failed` (with the internal "rendered one at a time" message) for a site that needs both the walk rerun and the serial rerun. Doctor now says the pages build, as the build does (#651, #653).

## 0.2.91 - 2026-12-12

- A JavaScript function whose result depends on the order of the pages' calls (a memoizing filter, a counter, a registry) no longer always refuses the build with `js-data-impure`. When the order check finds one, Brrrty renders the pages again one at a time, in 11ty's input path order (checked against 11ty 3.0.0 and 3.1.8). The pages get the results 11ty gives them. What still differs in that order is refused as before, for example a counter called in both a page and its layout (#174, #650).

## 0.2.90 - 2026-12-12

- The JavaScript order check no longer replays the site's markdown library (`setLibrary("md", ...)`, `amendLibrary`): each page's Markdown is rendered once, not three times. A library that keeps state across pages (for example a counter) is no longer refused with `js-data-impure`. Like any shared state, it follows Brrrty's page order (#118, #646).

## 0.2.89 - 2026-12-12

- An `addExtension` `compileOptions.permalink` function now also runs for pages of that extension with no permalink of their own (none, `null`, `false` or `""`), as in 11ty: it gets `undefined` (or `false` for `permalink: false`) and the input path. A string it returns is the page's permalink, used as is. A function it returns is called with the page's data. `undefined` keeps the default (or `false`). Before, the hook ran only for a permalink in the page's data, so these pages were written at their default paths (#640, #643).

## 0.2.88 - 2026-12-12

- `date: git Last Modified` and `date: git Created` now read the file's git history, as in 11ty: the last commit that touched the file, or the commit that first added it, in whole seconds. When git has nothing for the file (untracked, or no git), the date is the build time, as in 11ty. Before, both used the file's change or creation time (#639, #641).

## 0.2.87 - 2026-12-12

- A global `_data/eleventyComputed.js` that exports a function for a key (for example `export const date = (data) => ...`) now works, as in 11ty: the function runs as computed data for every page. Before, a function for a key Brrrty also reads while building (such as `date`) was refused with `js-data-value`. As in 11ty, a computed `date` changes `date` but not `page.date` (#632, #635).

## 0.2.86 - 2026-12-12

- `eleventyConfig.addExtension(name, { useLayouts: false, ... })` (for example a Sass extension) is now supported, as in 11ty: that extension's pages are written with no layout wrapped round them, no layout front matter joins their data, and a `layout` they get from front matter, data files or `eleventyComputed` is never looked up, so a missing one doesn't fail the build. Any falsy value turns layouts off; absent or `null` keeps them. Before, every page was refused at config load (#631, #633).

## 0.2.85 - 2026-12-12

- 11ty 2.x's `EleventyRenderPlugin` (or 3.x's `RenderPlugin`), taken from the installed `@11ty/eleventy` package and added with no options, now uses Brrrty's built-in render plugin (`renderTemplate`, `renderFile`, `renderContent`), as in 11ty. This also works when another plugin adds it. Before, the plugin's own code ran and its `addLiquidTag`/`addNunjucksTag` calls refused every page (#628, #629).

## 0.2.84 - 2026-12-12

- A plugin's `eleventyConfig.addMarkdownHighlighter(fn)` (for example `eleventy-plugin-shiki-twoslash`) now highlights fenced code in Markdown, as in 11ty: Brrrty sets `fn` as the markdown library's `highlight` option, including on a library from `setLibrary("md", ...)`. Before, every page was refused at config load (#625, #626).

## 0.2.83 - 2026-12-12

- `process.hrtime()`, `process.hrtime(prev)` and `process.hrtime.bigint()` in a JavaScript data file or config now work. Before, the first call overflowed the stack (`RangeError: Maximum call stack size exceeded`) and the pages using that data were refused (#619, #620).

## 0.2.82 - 2026-12-12

- A JS config, or a plugin it adds, that blocks on an async setup with `deasync` (for example `eleventy-plugin-shiki-twoslash`, which waits for Shiki to load) now finishes loading, as in 11ty. Brrrty now starts the config function and each plugin from a fresh macrotask, not from the continuation of an `await`. Before, `deasync`'s nested event loop couldn't settle promises from inside a microtask, so the plugin gave up and stopped the build at config load (#616, #617).

## 0.2.81 - 2026-12-12

- A function-style or class-style JavaScript template (`.11ty.js`) now has the config's shortcodes on `this`, as in 11ty: `addShortcode`, `addAsyncShortcode`, `addPairedShortcode`, and `addJavaScriptFunction`, `addJavaScriptFilter`, `addJavaScriptShortcode` and `addPairedJavaScriptShortcode`. Before, only filters were there, so `this.name(...)` stopped the build with `TypeError: this.name is not a function`. When a filter and a shortcode share a name, the last one registered wins, as in 11ty (#611, #614).

## 0.2.80 - 2026-12-11

- `structuredClone` of page data in a JavaScript template, shortcode or filter (for example, a paginated alias) now clones the data, as in 11ty. Before, Brrrty stopped the build with `DataCloneError: #<Object> could not be cloned`. This also works when the data is inside a list, an object, a `Map`, a `Set` or a class instance (#610, #612).

## 0.2.79 - 2026-12-11

- An `addExtension` engine's `compile`, `getData` and `getInstanceFromInputPath` now get the page's `inputPath` as 11ty gives it: relative to the project, with a leading `./` (`./src/styles.css`). This is the same path `compileOptions.permalink` already got. Before, they got an absolute path, so a config that compared the path (for example, to compile one entry stylesheet and skip the partials) never matched, and Brrrty silently wrote nothing where 11ty wrote the compiled file (#596, #606).

## 0.2.78 - 2026-12-11

- A JS config that installs `@11ty/eleventy-plugin-rss` 2.0.4 now gets Brrrty's own RSS plugin, with version 2's output: its feed templates (no `script`, `summary`, `icon` or `logo`, every entry, newest first) and its `dateToRfc822`, which writes the local time and the zone's short name (`CST`, `HST`) or `GMT`, as Node does for that zone at that date. Before, the plugin ran as JavaScript and Brrrty refused its `addTemplate`. The `dateToRfc822` filter in the site's own pages follows the same version, and 2.0.4 ignores `collection.sort` as it does in 11ty (#542, #603).

## 0.2.77 - 2026-12-11

- WebC expressions (`@text`, `@html`, `:attr`, `webc:if`, `webc:for`, `webc:setup` and the rest) now run whenever JavaScript data is on (`--js-data node`, `config.set_js_data("node")`, or a JS config), even in a site with no JS config or data file. This covers pages, components and layouts, including a `.webc` layout under a Markdown page. Before, Brrrty refused them unless a JavaScript file had started Node. When an expression can't run, the error now says why: JavaScript data is off (and how to turn it on), or Node can't be found. Other WebC refusals, such as `webc:scoped`, no longer tell you to turn on JavaScript data (#311, #601).

## 0.2.76 - 2026-12-11

- A class instance from a JavaScript data file whose class has its own `toString()` (a PostCSS `Result`, a luxon `DateTime`) now prints as that text, as in 11ty. Before, Brrrty refused the page. It prints in both engines, escaped or with `safe`, and inside `join`. Every other use is refused, naming the value as an object from JavaScript data that has a `toString()`: property reads, loops, `tablerow`, other filters and comparisons with other values. An instance is also refused when `String(value)` and `toString()` give different text, or when `toString()` changes between calls, because the two engines print it differently. As in JavaScript, an instance equals itself under `==` and `===`, and so does a URL a filter returned. Two paths to one instance give the same object (#513, #514).

## 0.2.75 - 2026-12-11

- A page that reads `@11ty/eleventy-img` stats with a `transform` (from `eleventyComputed`, for example) now gets the transformed image size, as on 11ty's first build into an empty output folder. Before, the replay check's extra runs found the image files the build had just written, and eleventy-img answered from those files with the untransformed size. That either refused the page with `js-data-impure` or wrote the wrong size with no warning. A replay now can't see files under the project that the build wrote. `brrrty doctor` also cleans up after itself: it removes folders that weren't there before it ran and new files directly in `.cache` and the site's output folder, and never touches a file in a folder that already existed. Plugins still see doctor's scratch folder as the output folder (#511, #512).

## 0.2.74 - 2026-12-11

- A WebC component's `<script webc:setup>` now runs. Before, Brrrty refused it. As in @11ty/webc, the names the script declares are the component's data: under its props, and over a `webc:for` item and the page's data. The script runs once per component per build. If it reads the page's data and a second page uses the component, Brrrty refuses that page, because 11ty would give it the first page's values. A script that throws is refused, naming the script and the component (#311, #499).

## 0.2.73 - 2026-12-11

- An `addExtension` engine whose `compileOptions.permalink` is a function (such as eleventy-plugin-vento's) now builds. Before, Brrrty refused the config. As in 11ty, every permalink on that engine's pages goes through the function: a front-matter string, each value of a `permalink` object, and a `permalink` function from JavaScript data. The function gets the permalink and the page's `./`-relative `inputPath`, with `this` set to the config's JavaScript functions. If it returns a function, that is called with the page's data. A string goes through the engine's `compile`. Any other result is an error, where it used to become the text `false` or `undefined` (#594, #595).

## 0.2.72 - 2026-12-11

- `htmlTemplateEngine` can now name an engine the JS config added with `addExtension` (such as Vento's `vto`). As in 11ty, each `.html` page's source runs through that engine's `compile` with the page's data, and the result is the page's content. Before, Brrrty refused the config. Under such an engine, an HTML layout and a `.html` page's `permalink` or `eleventyComputed` strings are refused with a clear error, because 11ty runs the engine on those too. A page with `templateEngineOverride` uses 11ty's own engines (#590, #592).

## 0.2.71 - 2026-12-11

- `markdownTemplateEngine` can now name an engine the JS config added with `addExtension` (such as Vento's `vto`). As in 11ty, each Markdown page's source runs through that engine's `compile` with the page's data, and the result then goes to Markdown. Before, Brrrty refused the config. Under such an engine, a Markdown layout and a Markdown page's `permalink` or `eleventyComputed` strings are refused with a clear error, because 11ty runs the engine on those too. A page with `templateEngineOverride` uses 11ty's own engines (#587, #589).

## 0.2.70 - 2026-12-11

- The JS config now has `getFilters()`, `getShortcodes()` and `getPairedShortcodes()`. As in 11ty, they return objects keyed by name that hold what `addFilter`, `addShortcode` and `addPairedShortcode` (and their async forms) registered. Engine-specific registrations are left out. Plugins that read them back, like eleventy-plugin-vento, used to stop the config with `Cannot convert undefined or null to object`, and now load. `getFilter(name)` now follows 11ty too: the universal filter first, then a JavaScript function. It no longer returns a Nunjucks- or Liquid-only filter (#585, #586).

## 0.2.69 - 2026-12-10

- A YAML (or other data) `eleventyComputed` template string that reads `collections`, or reads another computed value that does, now renders after the collections are built, in dependency order, as 11ty does. Before, Brrrty refused it. Computed values that place the page or pick its collections (`permalink`, `layout`, `tags`, `date`, `eleventyExcludeFromCollections`) are still refused. A late render gets the same refusals as any other: reading a collection item's `templateContent`, or a collection Brrrty couldn't build, stops that page instead of writing empty output (#582, #583).

## 0.2.68 - 2026-12-10

- With 11ty 2.x installed, templates that paginate `collections` or `collections.all` now run after every other template, as 11ty 2's `TemplateMap` does: the `collections` paginators first, then the `collections.all` ones, with `collections.all` set again after each group. Their `tags` are ignored. Before, a `collections.all` paginator whose tags fed back into `collections.all` could stop the build with `pagination data collections.all was not found`. 11ty 3.x ordering is unchanged (#575, #577).

## 0.2.67 - 2026-12-10

- With a JS config loaded, `addCollection("all", fn)` (and Rhai `add_collection("all", ...)`) now replaces `collections.all`, as 11ty does. Pages that read `collections.all`, paginate it, or paginate `collections` get the config's value. Before, Brrrty refused the name. An empty or bracketed name is still refused (#572, #574).

## 0.2.66 - 2026-12-10

- Front matter with a block sequence indented by a tab under a key (`tags:` then a tab-indented `- item`) now builds, reading the entries as an unindented list. 11ty 2 (js-yaml 3) builds this for a single entry. 11ty 3 (js-yaml 4) refuses any tab in indentation. Before, Brrrty refused it with `tabs disallowed within this context`. A tab before a nested mapping key is still refused (#568, #569).

## 0.2.65 - 2026-12-10

- `brrrty init` no longer writes a `TODO(brrrty)` for a CI workflow step that runs an inline heredoc script (`node <<'X' ... X`) which only mentions `@11ty/eleventy`. The heredoc body is data for its command, not shell steps; a shell's own heredoc (`sh`, `bash`, `eval`) is still read (#563, #566).

## 0.2.64 - 2026-12-10

- With a JS config loaded, `getFilteredByGlob` (and Rhai collection globs) now accept `{a,b}` alternatives, such as `content/{blog,docs}/*.md`, and match each alternative as picomatch does. Before, Brrrty refused any glob with `{`. Nested braces, ranges (`{1..3}`), single names (`{a}`) and alternatives that are empty or contain `/` are still refused (#562).

## 0.2.63 - 2026-12-10

- A collection item's `template.parsed` (Node's `path.parse` of its `inputPath`) now reads the same everywhere 11ty gives it: Nunjucks and Liquid member access (`{{ p.template.parsed.name }}`), Liquid `sort`/`where`/`find`/`group_by`/`reject` paths, and Nunjucks attribute paths. Before, only Nunjucks `sort`/`groupby` paths built; the rest were refused. Other members of `template`, and listing or dumping it, are still refused, and the help now says only `template.parsed` is supported (#556).

## 0.2.62 - 2026-12-10

- Fenced code and highlight tags in `java` and `properties` now highlight as 11ty's syntax highlight plugin does (Prism 1.30.0). Before, Brrrty refused pages with them (#554).

## 0.2.61 - 2026-12-10

- A Nunjucks `sort` or `groupby` attribute path through a collection item's `template.parsed` (for example `sort(false, true, "template.parsed.name")`) now builds, giving Node's `path.parse` of the item's `inputPath` (`root`, `dir`, `base`, `ext`, `name`) as 11ty does. Before, Brrrty refused any read of an item's `template`. Other `template` members are still refused (#553).

## 0.2.60 - 2026-12-10

- After `pagination.items.reverse()`, a page, include or layout can now read `pagination.pageNumber`, `pagination.pages.length`, `pagination.href`, `pagination.hrefs` and the page-link keys, since none of them can see the reversed items. Before, any later read of `pagination` made Brrrty refuse the page. Reads that could see the reversed items (`pagination.items`, `pagination.pages[n]`, looping over `pagination.pages`, the alias) are still refused (#550).

## 0.2.59 - 2026-12-10

- With a JS config loaded, a collection callback that calls `getAll()` now builds when 11ty's add order is unknown (two JavaScript data files that cover different templates), provided the callback's result is the same in any order, for example `getAll().filter(...).sort(by date)` with no tied dates among the pages it keeps. Before, Brrrty refused `getAll()` outright on such sites. A result that does depend on the order, like a tie in the callback's own sort or an unsorted list, is still refused (#545).
- When a Pug template changes shared data, the refusal now names that data instead of giving the generic `js-data-impure` message (#544).
- Builds with JavaScript data start the replay check's Node processes alongside the worker's and ask Node for its version once per process, which makes them faster (#538, #539, #541).

## 0.2.58 - 2026-12-09

- A `{% highlight markdown %}` tag or ```` ```markdown ```` fence whose code starts with front matter now builds when the same page loaded YAML earlier in 11ty's render order (a `{% highlight yaml %}` tag before it, or any `{% highlight yaml %}` tag before a fence, since Liquid renders before Markdown), and highlights the front matter as YAML, as 11ty does. Before, Brrrty refused it unless an earlier page loaded YAML. A Markdown block before the page's own YAML block on a page with no earlier YAML is still refused (#532).
- When a highlight tag's language comes from an include named by a variable that a pagination `alias`, a macro parameter, a `tablerow` loop or an `import` sets, the refusal again names the file the language comes from, instead of a vaguer message (#529).

## 0.2.57 - 2026-12-09

- A `{% highlight markdown %}` (or `md`) tag whose code starts with front matter now builds when a page 11ty renders earlier loaded YAML, and highlights the front matter as YAML, just as a ```` ```markdown ```` fence with the same code does. Before, Brrrty refused the tag even then. When no earlier page loads YAML, the tag is still refused, and the message now names the tag (#528).

## 0.2.56 - 2026-12-09

- A plain `{% highlight yaml %}` (or any other plain language) is no longer refused as "a variable that could name any language" in two cases. The first is a layout or include that names its file with a variable, `{% include cardname %}`, when the project's front matter and JSON give that name only plain strings. The second is an `{% include %}` tag inside a `{% highlight %}` body that only Liquid reads, where it is text. Before, either one made Brrrty treat every file as possibly read by Nunjucks, and refuse every page with a highlight tag (#522).

## 0.2.55 - 2026-12-09

- With a JS config loaded (`set_js_config("node")`), a page that paginates `collections.<name>`, where no page has that tag and the config adds no such collection, now paginates an empty collection, as 11ty does: it writes no pages, or one page with `generatePageOnEmptyData`. Pages that read `collections` build too. Before, Brrrty refused that page and every page that read `collections`, saying the config may add the collection (#521).

## 0.2.54 - 2026-12-09

- A list, Map or frozen object that JavaScript data reaches by two paths is now one value in templates, where 11ty passes it as it is: Liquid `==`, Nunjucks `===` and `uniq` see it as the same object. A plain object that 11ty copies at a path is still a separate copy there, as in 11ty. Before, Brrrty decoded each path as its own copy, so these pages could differ from 11ty with no error (#516).

## 0.2.53 - 2026-12-09

- `renderData` front matter is now rendered as 11ty before 1.0 renders it, when the project's installed `@11ty/eleventy` is 0.x. 0.5 to 0.10 render it only on pagination pages, and 0.11 and 0.12 on every page. Each string under it, in arrays and nested objects too, is rendered with the page's engine, skipping the Markdown pass. 1.0 and later still treat it as plain data. Before, Brrrty always wrote the raw strings, so pages differed from 11ty 0.x with no error (#515).
- When `brrrty doctor` compares its output with 11ty's, it now shows a text diff for differing `.atom`, `.rss`, `.xsl`, `.ics`, `.vtt`, `.csv`, `.tsv` and YAML files, instead of "binary files differ" (#506).

## 0.2.52 - 2026-12-08

- Front matter dates with hour 24 now work, as luxon's `fromISO` reads them in 11ty: `1978-11-20T24`, `T24:00` and `T24:00:00` (with or without a zone) are midnight at the start of the next day. As in luxon, every smaller unit must be zero after the fraction is cut to whole milliseconds, so `T24:00:00.0001` also works and `T24:01` or `T24:00:00.001` are still refused. Before, Brrrty refused the page with `date-invalid` (#503).

## 0.2.51 - 2026-12-08

- The HTML base filters `htmlBaseUrl` and `transformWithHtmlBase` now resolve a relative URL against the calling page's URL when no page URL argument is given, as 11ty's `this.page.url` does, in Nunjucks and Liquid. Before, Brrrty refused the page and asked for `page.url` as the third argument (#501).

## 0.2.50 - 2026-12-08

- Front matter dates with a short ISO time now work, as luxon's `fromISO` reads them in 11ty: hour only (`1978-11-20T19`), hour and minute (`T19:30`), basic forms (`T1930`, `T193015`), and offsets such as `+02` and `-0530`. A time with no zone is UTC. Before, Brrrty refused the page with `date-invalid`, along with every page that read a collection it was in (#500).

## 0.2.49 - 2026-12-08

- WebC `webc:for="(i, c) in text"` over a string now loops over it as `@11ty/webc` 0.11.3 does (a JS `for ... in`): one item per UTF-16 code unit, keyed by its index. A character outside the Basic Multilingual Plane (an emoji, for example) counts as two items, and each half is written as U+FFFD, as Node writes it. Before, the loop wrote nothing. `of` over a string is still refused (#311).

## 0.2.48 - 2026-12-08

- WebC `@attributes` now works when the build has a JS runtime, as `@11ty/webc` 0.11.3 does. `@attributes="expr"` writes the keys of the object it evaluates to over the element's attributes. A bare `@attributes` writes the component's public attributes (`webc.attributes`), so private `@prop`s stay out. A key that overwrites a private attribute stays private. `false`, `0`, `null` and `undefined` add nothing. A string or array is refused. Before, Brrrty refused every page that used `@attributes`. `webc:setup`, `webc:type`, `webc:scoped` and expressions in a project with no JS runtime are still refused (#311).

## 0.2.47 - 2026-12-08

- WebC expressions now work when the build has a JS runtime (a JS config or JS data): `@text`, `@html`, `@raw`, `:attr` and `:@prop`, `@prop` props, `webc:if`/`webc:elseif`/`webc:else` and `webc:for` (`of` and `in`). They follow `@11ty/webc` 0.11.3's data scope: page data at the top, props below it, `$data` and `webc.attributes`. A variable the scope doesn't have reads as `undefined`, as in webc. A page's data goes to the JS worker once per render. An expression that throws is refused, naming the expression and the component. Before, Brrrty refused every page with one of these. `@attributes`, `webc:setup`, `webc:type`, `webc:scoped` and expressions in a project with no JS runtime are still refused (#311).

## 0.2.46 - 2026-12-08

- In the JS config, `eleventy.before` and `eleventy.after` handlers now get 11ty's `dir`: the config's own `eleventyConfig.dir` object (the defaults plus the `dir` the config returns or exports). Before, `dir.output` followed `--output` and the set-directory calls, so a handler that wrote files to `dir.output` put them in a different folder than 11ty does, with no error. `directories` still follows `--output`, as in 11ty (#490).

## 0.2.45 - 2026-12-08

- `addExtension` with `key: "11ty.js"` (or `11ty.cjs`, `11ty.mjs`) in the JS config now works, as 11ty's custom engine aliasing its JavaScript templates does. The file runs as a JavaScript template. `compile` gets `this.defaultRenderer`, which renders it, and `compile` can be left out. The file's `data` export is its data. Files of the extension also work as layouts, and an aliased layout reading `this.page` is refused as a `.11ty.js` layout's is. A dotted custom extension (`a.11ty.jsx`) comes off whole in `fileSlug`, `filePathStem` and the default permalink. Before, Brrrty refused every page of a site that aliased the extension (#487).

## 0.2.44 - 2026-12-08

- The JS config runs 11ty's `HtmlBasePlugin` natively when its options only spell out the plugin's defaults (`baseHref: "/"`, `extensions: "html"`) under the default `pathPrefix`, including options computed by a helper function. Before, Brrrty ran the plugin's own code as config and refused every page. Any other `baseHref` still runs the real plugin and refuses (#484).

## 0.2.43 - 2026-12-08

- A Nunjucks or Liquid filter from the JS config that returns a `URL` now prints as its `href`, as `String(url)` does in 11ty (Nunjucks escapes it like any string). Before, Brrrty refused every page that used such a filter. Any other use of the URL (a property such as `.pathname`, another filter, a comparison, JSON, or passing it to a JavaScript function) is still refused, and the refusal names the URL, so the page is never written with an empty value instead (#481).
- The JS config recognises 11ty's input-path-to-URL transform by the package name it really carries (`@11ty/eleventy/inputpath-to-url-transform-plugin`) and runs it natively (#478).

## 0.2.42 - 2026-12-07

- The JS config now recognises 11ty's built-in `RenderPlugin`, `HtmlBasePlugin` and input-path-to-URL transform as they ship in 11ty 4.x (`@awesome.me/buildawesome`), and runs them natively as it already did for 3.x. 4.x renamed the plugin functions and the events they listen to, so Brrrty ran their code as config and refused every page of a site that registered them. Brrrty now matches them by the package name each plugin carries plus their code, not by function or event names. `brrrty init` also ports these plugins when they're imported from `@awesome.me/buildawesome` (#471).

## 0.2.41 - 2026-12-07

- `eleventyConfig.setLiquidOptions({ cache: true })` (or `false`) in the JS config is now accepted. LiquidJS's `cache` option only memoises parsed templates, so it changes no output. Before, Brrrty refused every page of a site that set it. Other options that change output are still refused, by name (#470).

## 0.2.40 - 2026-12-07

- `pagination.before` now runs. With JavaScript data on, a `before` function in `---js` front matter is called as 11ty calls it, `before(items, data)`, after the target is read (as a list, or an object's keys or values) and before `reverse` and `filter`; Brrrty paginates what it returns. A result that isn't a list is an error. Before, Brrrty ignored the function and paginated the unprocessed data, which wrote the wrong pages with no error, or collided on one output path (#469).

## 0.2.39 - 2026-12-07

- `eleventyConfig.setNunjucksEnvironmentOptions` in the JS config now works for `trimBlocks`, `lstripBlocks` and `autoescape` (and `dev: true`, which 11ty already sets). With `trimBlocks`, the newline right after a block tag (`%}`) is dropped. With `lstripBlocks`, spaces and tabs before a block tag at the start of a line are dropped. Both follow Nunjucks 3.2.4. Before, Brrrty refused every page of a site that called it. Any other option is still refused, by name. A later call replaces an earlier one, as in 11ty (#466).

## 0.2.38 - 2026-12-07

- `brrrty init` no longer writes a blocking `TODO` for a CI test script that never starts a process. The check for "runs a process" matched the letters `exec` inside words such as `executablePath`, so a message naming eleventy looked like an unreadable start of 11ty's command line. It now needs whole words (`exec`, `spawn`, `execa`, `zx`, ...) or a `child_process` mention (#460).

## 0.2.37 - 2026-12-07

- `Date.toLocaleDateString()` now works in Nunjucks templates for the locales `en-US`, `en` and `en-GB` (or no locale, when Node's default is en-US). It takes the options `weekday`, `year`, `month` and `day` in the combinations where Node's ICU output is settled, plus `timeZone: "UTC"`, and prints what Node 24 prints, such as `5 March` or `Tuesday, Mar 5, 2024`. Before, Brrrty refused every call. Other locales and options, en-GB short September (`Sept`) and en-GB weekday combinations are still refused (#455).

## 0.2.36 - 2026-12-07

- `brrrty init` now ports a `templateFormats` list that includes a copy extension such as `jpg` (`setTemplateFormats`, `addTemplateFormats`, or a returned `templateFormats`). Before, it left the setting out with a TODO, so the ported site copied none of those files. Names starting with `.` still get a TODO (#451).

## 0.2.35 - 2026-12-07

- An extension in `templateFormats` that is no template language (for example `jpg`, or `pug` with no `addExtension`) now has its files copied to the output as they are, to the same path minus the input folder, as 11ty does. Before, Brrrty refused the config with `` `jpg` is not a template format Brrrty builds``. This works from the Rhai config (`set_template_formats`, `add_template_formats`) and the JS config (`setTemplateFormats`, a returned `templateFormats`). Names starting with `.` are still an error (#449).

## 0.2.34 - 2026-12-06

- The `transformWithHtmlBase` filter (HTML `<base>` plugin, used by the stock base-blog feed templates) now works with a base that is a full URL, as in 11ty. It rewrites the URLs in the HTML it gets: root-relative ones are joined to the base, relative ones are resolved against the page URL in the third argument first, and absolute ones are left alone. Before, Brrrty stopped with `transformWithHtmlBase with a base other than `/` isn't supported by Brrrty yet`. A base that isn't a full URL is still refused, and so is a relative URL when no page URL is passed (#446).

## 0.2.33 - 2026-12-06

- With `set_js_config("node")`, the config object now has `getCollections()`, returning the collections the config added so far keyed by name, as 11ty does. Before, a config that called it stopped with `Cannot convert undefined or null to object` (#442).

## 0.2.32 - 2026-12-06

- The `js-data-impure` refusal now names the cause: the first call changed state the code keeps (a library that loads a language or plugin on first use, a counter, a registry), so the result follows 11ty's own page order (#434).

## 0.2.31 - 2026-12-06

- The `js-data-impure` refusal now says where the two results first differ when that is past the first 60 characters: the character position and a short window of each side, instead of two equal truncated prefixes (#434, #435).

## 0.2.30 - 2026-12-06

- `eleventy.version`, `eleventy.generator` and `process.env.ELEVENTY_VERSION` now report the 11ty version the site has installed, as 11ty does: the nearest `node_modules/@11ty/eleventy` in the project or a parent folder (hoisted workspace installs). `eleventy.version` and the generator drop prerelease and build tags (`3.0.0-alpha.6` shows as `3.0.0`), while `ELEVENTY_VERSION` keeps the version as written. Without an installed 11ty, Brrrty still reports 3.1.8. Before, every site got 3.1.8, so a page that prints `{{ eleventy.generator }}` differed from 11ty with no error (#431).

## 0.2.29 - 2026-12-06

- With `set_js_config("node")`, `eleventyComputed` strings of a custom-extension page (`addExtension` with `compile`) now run in the order 11ty uses. 11ty finds what each string reads by running the extension's `compile` on marker data, and Brrrty now does the same. Before, the order came from reading the strings as Liquid or Nunjucks, so a string that read another computed key could run before that key was set and print `undefined`. A list value in `eleventyComputed` on such a page is now refused with an error that names the key (#427).

## 0.2.28 - 2026-12-06

- With `set_js_config("node")`, `eleventyComputed` strings of a custom-extension page (`addExtension` with `compile`) now render through the extension's `compile`, as in 11ty: `compile(string, inputPath)` makes a function that gets the page's data. This includes strings inside computed arrays and objects. Before, these strings stayed as written, so a computed `permalink` such as `/people/{{ github | slugify }}/` was written literally, or two pages collided. A plain `permalink` on such a page is still used as written, as 11ty 3.x does by default (#422).

## 0.2.27 - 2026-12-06

- With `set_js_config("node")`, an `addExtension` entry's `getData` now runs, as in 11ty. A function gets the input path and returns the page's data. `true` or a list of keys reads those keys of the instance `getInstanceFromInputPath` makes. The result overrides the file's front matter and is in place before the permalink. Before, every page of such an extension was refused ("addExtension (option `getData`)") (#422).

## 0.2.26 - 2026-12-06

- With `set_js_config("node")`, a JS function that gets collection items (a filter, or an `addCollection` callback) can now call `item.template.read()`. It resolves to `{ content }`: the page's source without front matter, as it was before any `addPreprocessor` ran, as in 11ty. Before, those pages were refused ("reads `template` of a collection item"). Any other member of `template`, and `read().data` or `read().excerpt`, is still refused and named (#417).

## 0.2.25 - 2026-12-06

- 11ty's `setUseGitIgnore` is now supported. `brrrty init` ports `setUseGitIgnore(true)` or `setUseGitIgnore(false)` to `config.set_use_gitignore(...)`, and a config run with `set_js_config("node")` reads it as 11ty does (`!!value`). With `false`, files listed in `.gitignore` are built, and `.eleventyignore` is still read. Before, the call left a TODO and every page was refused (#416).

## 0.2.24 - 2026-12-06

- With `set_js_config("node")`, a markdown-it plugin that keeps its own state in `env` (markdown-it-anchor 10 sets `env.markdownItAnchor`) now works. Before, those pages were refused ("reads env.markdownItAnchor, which Brrrty doesn't pass yet"). A library that reads a key from the page's data through `env` is still refused, because Brrrty passes only `page` there (#410).

## 0.2.23 - 2026-12-06

- `brrrty init` no longer writes a `TODO(brrrty)` that blocks every page when a CI workflow step runs a helper script that uses 11ty's JavaScript API. It is now a note to check. `package.json` scripts and Netlify/Vercel build commands that use the API still get a TODO (#406).

## 0.2.22 - 2026-12-06

- With `set_js_config("node")`, a JS config filter or shortcode that returns a Nunjucks `SafeString` now works in Liquid templates too. Its text is written as is, as LiquidJS does with `String(value)` in 11ty. Before, the page was refused ("returned an object that isn't a plain object"). A `SafeString` returned from an `eleventyComputed` or permalink function is still refused, because Brrrty can't keep it marked safe (#397).

## 0.2.21 - 2026-12-06

- With `set_js_config("node")`, a JS config filter or shortcode in a Nunjucks template now gets a `SafeString` (from `safe`, `escape` or a macro) as Nunjucks's own `SafeString` object, as in 11ty. If the filter returns it, its text stays unescaped. Before, these pages were refused ("can't give a SafeString ... to the filter"). The refusal stays if the site's `nunjucks` can't be loaded, and for filters Brrrty runs in Rust or Rhai (#396).

## 0.2.20 - 2026-12-06

- With `set_js_config("node")`, a JS config filter that returns a Nunjucks `SafeString` (`new (require("nunjucks").runtime.SafeString)(...)`) now works in Nunjucks templates. Its text is written unescaped, as in 11ty. Before, the page was refused ("returned an object that isn't a plain object"). The same return from a Liquid template is still refused (#397) (#380).

## 0.2.19 - 2026-12-05

- With `set_js_config("node")`, an async Nunjucks filter (`addNunjucksAsyncFilter`, or `addNunjucksFilter(name, fn, true)`) can now read `this.ctx` and call `this.getVariables()`, like a sync filter. Before, these pages were refused (`js-data-impure`). Errors from these filters now name the function the site wrote, not Brrrty's wrapper (#367).

## 0.2.18 - 2026-12-05

- With `set_js_config("node")`, `eleventyConfig.on("eleventy.config" | "eleventy.extensionmap" | "eleventy.directories", ...)` handlers now run once after the config and its plugins load, in 11ty 3.1.8's order. Each handler gets what 11ty gives it: the TemplateConfig (`userConfig`, `inputDir`, `getPathPrefix()`), the extension map (`getExtensionsFromKey`, with the built-in formats and `addExtension` entries) and the userspace `directories`. Plugins that listen for these events, such as `@11ty/eleventy-plugin-webc` and `@photogabble/eleventy-plugin-interlinker`, no longer stop the site at `config-todo`. Handlers can keep these objects and read them later. Reading a member Brrrty doesn't model throws an error naming it, at any time, so it is never a silent `undefined` (#337).

## 0.2.17 - 2026-12-05

- With `set_js_config("node")`, `eleventyConfig.resolvePlugin(name)` now works as in 11ty 3.1.8. It returns 11ty's bundled HTML base, Render, InputPath-to-URL or I18n plugin by its import path, and throws 11ty's error for any other name. Plugins that call it, such as `@11ty/eleventy-plugin-rss`, no longer stop the site at `config-todo`, and the returned plugin is run natively like the one 11ty exports. If `@11ty/eleventy` isn't installed, the HTML base plugin still resolves to Brrrty's own (#333).

## 0.2.16 - 2026-12-05

- With `set_js_config("node")`, Brrrty now loads the 11ty config that 11ty itself reads: the file the build script names with `--config`, else the default names. Before, a `--config` file outside the default names was never loaded, so its filters and shortcodes were missing. `brrrty init` now ports such sites to JS mode too, instead of leaving TODOs. JS mode with no config file to load now refuses every page (`config-todo`) instead of warning and building without the config (#332).

## 0.2.15 - 2026-12-05

- 11ty's own `renderTransforms` filter now works in a site's own Nunjucks and Liquid templates, as in 11ty's default config, not only inside the RSS plugin's built-in feeds. A feed template that calls `content | renderTransforms(page, base)` on each entry now builds instead of being refused with an unknown filter. Each entry gets the site's transforms, bundles and heading ids, then the HTML `<base>` URL step with that base. A call with no base URL, or on a site without the HTML base or RSS plugin, is still refused by name. So is `this.renderTransforms` in JavaScript templates (#330).

## 0.2.14 - 2026-12-05

- `brrrty init` now ports `markdownTemplateEngine: "webc"` and `htmlTemplateEngine: "webc"` from the 11ty config instead of leaving a TODO, so those sites build with WebC running before Markdown and in HTML pages, as in 11ty (#314).

## 0.2.13 - 2026-12-05

- `<style>`, `<script>` and `<link rel="stylesheet">` in WebC pages and components are now hoisted into buckets, as in `@11ty/webc` in bundler mode: `webc:bucket` (inherited by child components), `webc:keep`, `webc:nobundle`, external `src`/`href` files, ordering by the component graph, and a duplicate moving up to the parent bucket. In a build, a page that uses component CSS or JS is still refused, naming the construct, because Brrrty doesn't add it to the page's bundles yet. The page isn't written without its CSS. A bundled tag with no content is now removed, as in 11ty, where before it refused the page. `webc:scoped`, `webc:type` and `getCss`/`getJs` are still to come (#312).

## 0.2.12 - 2026-12-05

- With `set_js_config("node")`, a JavaScript Nunjucks shortcode or filter can read `this.ctx`, and a filter can call `this.getVariables()`, as in 11ty 3.1.8. Both give the template's variables: the page's data plus what the template set at its top level, read-only. Before, these pages were refused. A function gets the variables only if its own source mentions `ctx` or `getVariables`. One that reads `this.ctx` some other way (through a helper) is refused by name. Writing to `this.ctx`, reading a variable Brrrty can't hand over (a macro, a function or a SafeString), and the rest of Nunjucks's `Context` (`env`, `lookup`, `setVariable`, ...) are also refused by name. Async Nunjucks filters still refuse `this.ctx` (#367) (#329).

## 0.2.11 - 2026-12-05

- With `set_js_config("node")`, a page from a custom template format added with `addExtension` now has `page.outputFileExtension` set to that extension's `outputFileExtension` (for example `css`), as in 11ty, instead of always `html`. A template that filters `collections.all` on it, such as a sitemap that keeps only HTML pages, no longer picks up those pages (#344).

## 0.2.10 - 2026-12-05

- With `set_js_config("node")`, a site that sets or amends its markdown-it library (`setLibrary("md", ...)` / `amendLibrary("md", ...)`) and also adds `@11ty/eleventy-plugin-syntaxhighlight` now builds its Markdown pages instead of having them refused. As in 11ty, the plugin's highlighter is set as the library's `highlight` option before `disable("code")` and the amendments run (#341).

## 0.2.9 - 2026-12-05

- With `set_js_config("node")`, a returned `pathPrefix` no longer refuses pages that use the `inputPathToUrl` filter or transform. As in 11ty, they return the page's URL without the prefix, so those pages now build. The HTML base plugin, the RSS plugin and the i18n plugin still refuse the pages when a prefix is set (#340).

## 0.2.8 - 2026-12-05

- With `set_js_config("node")`, a `pathPrefix` returned by the config is now applied by the `url` filter in Nunjucks, Liquid and JavaScript templates, as in 11ty: root-relative paths get the prefix, while absolute URLs, relative paths and `page.url` stay as they are, and a string argument (`url("/other/")`) still overrides it. A site that reads the prefix only through `url` now builds instead of being refused. If the HTML base plugin, the RSS plugin, the `inputPathToUrl` transform or the i18n plugin would also read the prefix, the pages are still refused, now naming that plugin, because Brrrty doesn't apply the prefix there yet. A `pathPrefix` that isn't a string is refused (#340).

## 0.2.7 - 2026-12-04

- With `set_js_config("node")`, a config that returns a `pathPrefix` other than `/` (from the config function or an ESM `export const config`) now refuses every page with a `config-todo` error that names it, and `brrrty doctor` counts it as a blocker. Before, it was only a warning, and every page that used the prefix came out without it, with exit 0. Applying the prefix is still to come (#340).

## 0.2.6 - 2026-12-04

- With `set_js_config("node")`, an `addNunjucksGlobal(name, value)` whose value is a function, or an object holding functions, is now callable from Nunjucks templates and includes (`{{ greet("Bo") }}`, `{{ util.twice(21) }}`), as in 11ty 3.1.8. The function runs in Node and gets the same guards as a function from JavaScript data: a page is refused by name if the function reads Nunjucks's render context (`this.ctx`), keeps state between pages, or is printed instead of called. Before this, a function value refused every page with `config-todo` (#328).

## 0.2.5 - 2026-12-04

- With `set_js_config("node")`, `addDateParsing(callback)` callbacks now run in Node when a page's date is read, as in 11ty 3.1.8's `Template.getMappedDate`. They run in order, with `this.page` (`inputPath`, `fileSlug`, `filePathStem`, `outputFileExtension`, `templateSyntax`; no `date` yet) and the page's `date` value, or `undefined` when there is none. A truthy return replaces the value, which is then read as a string, a `Date` or a luxon `DateTime`. Preprocessors and templates see the page with its final `date`. Before this, `addDateParsing` refused every page with `config-todo`. An async callback is awaited, where 11ty refuses the date (#328).

## 0.2.4 - 2026-12-04

- With `set_js_config("node")`, `addNunjucksGlobal(name, value)` with a plain data value (string, number, array, object, `Date`) is now a Nunjucks global, as in 11ty 3.1.8: pages, includes, imported macros and Nunjucks permalinks can read it, page data and `{% set %}` hide it, and the last call for a name wins. Liquid and other engines don't see it. Before this, any `addNunjucksGlobal` refused every page with `config-todo`. A function value (or an object holding one) is still refused by name (#328).

## 0.2.3 - 2026-12-04

- With `set_js_config("node")`, a config that calls `setLibrary("md", lib)` or `amendLibrary("md", fn)` now has its Markdown rendered in Node by the site's own markdown-it, as 11ty 3.1.8 does: the instance `setLibrary` gave (else `markdownIt({ html: true })`), `disable("code")`, then each amendment once, in order. Plugins such as `markdown-it-anchor` give the same HTML as 11ty. Before this, either call refused every page with `config-todo`. Native Markdown stays the default when the config doesn't touch the library. Known limits: the library's `env` holds only `page`, and combining it with the syntax highlighting plugin or Rhai `amend_library` rules refuses each Markdown page by name. Other engines' `setLibrary` / `amendLibrary` stay refused (#327).

## 0.2.2 - 2026-12-04

- With `set_js_config("node")`, the config's `eleventyConfig.on` / `once` handlers for `beforeBuild`, `eleventy.before`, `afterBuild` and `eleventy.after` now run in Node at the points 11ty 3.1.8 emits them, with 11ty's arguments (`directories`, `dir`, `runMode`, `outputMode`, `results`, ...). The before events run before the input folder is read, so templates and data files they write are built; files the after events write into the output folder are part of the output. Before this, any `eleventyConfig.on` refused every page with `config-todo`. A throwing handler fails the build naming the event. Handlers are refused by name in `brrrty serve` and when JavaScript data is off, and events 11ty emits only in watch/serve are ignored. Other events stay refused, now by name (`on(eleventy.contentMap)`) (#326).

## 0.2.1 - 2026-12-04

- `brrrty init` no longer leaves `TODO(brrrty)` markers for config code that runs in Node. When the Rhai port can't hold the config, init writes `config.set_js_config("node")` and leaves the rest to Node: local modules, helper functions, collections, `amendLibrary` and the like each get a non-blocking note. If Node mode can't run something, the build refuses it with the exact API and line (for example `eleventy.config.js:57: eleventyConfig.setLibrary`) instead of one vague `config-todo` for the whole config. Markers stay only for what Node mode doesn't run: glob passthroughs, 11ty's own errors, flags in build scripts, and configs loaded with `--config` (#325).

## 0.2.0 - 2026-12-04

- Milestone: the first site in the compatibility corpus builds byte-identical to Eleventy 3.1.8. In the corpus run of 2026-12-03, `11ty/eleventy-base-blog` built all 15 pages, and all 21 files it writes (pages, feed, sitemap, and eleventy-img's encoded images) match Eleventy's byte for byte. Brrrty ran the site's own `eleventy.config.js` in Node (`config.set_js_config("node")`) with no changes to the site. Next (0.3.0): the same site with its config ported to Rhai, so no Node.

- With `set_js_config("node")`, `addPlugin(EleventyI18nPlugin, { defaultLanguage })` now builds instead of stopping the config with `eleventyConfig.benchmarkManager.get is not a function`. `page.lang` is the plugin's own computed data, and Brrrty runs `locale_url`, `locale_links` and `locale_page` (under the names in the plugin's `filters` option), and the locale-aware `getCollectionItem`, `getPreviousCollectionItem` and `getNextCollectionItem`, in Nunjucks, Liquid and JavaScript templates, with the plugin's `errorMode` errors (#317).
- The syntax highlighter has Prism's `powershell`, `django` (`njk`, `nunjucks`, `jinja2`), `ignore` (`gitignore`, `hgignore`, `npmignore`) and `scss` grammars, with the `django` and `jinja2` template hooks. Fences in those languages used to refuse the page with `syntax-highlight-unsupported` (#305).

## 0.1.81 - 2026-12-03

- The Liquid `date` filter now reads a `nil`, `null`, `empty` or `blank` literal as its zone argument the way LiquidJS does: as offset 0 (UTC), not as "no zone given". Before this, `nil` and `null` fell back to `timezoneOffset`, and `empty` and `blank` stopped the page with `Invalid time zone specified`. A data value that is `null` or undefined still uses the default zone (#297).

## 0.1.80 - 2026-12-03

- With `set_js_config("node")`, `setLiquidOptions({ timezoneOffset })` with a number of minutes no longer refuses every page with `config-todo`. As in LiquidJS, it is the default zone of the Liquid `date`, `date_to_xmlschema`, `date_to_rfc822`, `date_to_string` and `date_to_long_string` filters, and a zone given to the filter itself still wins. A zone name as the option is still refused, naming the option (#293).

## 0.1.79 - 2026-12-03

- An `eleventyComputed` key under `page` (such as `page.lang`, which the official i18n plugin sets) now builds. The value is set on the page's `page` object, next to `page.url`. Before this, every page was refused with `computed-unsupported`. `page.url`, `page.outputPath` and the other `page` keys 11ty sets are still refused, as in 11ty (#292).
- With `set_js_config("node")`, a function given to `addGlobalData` is now called once, as 11ty does, and its result is kept. A function that returns a computed-data function now computes per page; before this, the outer function was used instead (#292).
- With `set_js_config("node")`, a config that calls `eleventyConfig.watchIgnores.add(...)` no longer throws (#288).

## 0.1.78 - 2026-12-02

- A config's own YAML front matter parser now gets the same `opts.engines` as in 11ty: 11ty's default engines (`yaml`, `javascript`, `jsLegacy`, `node`) with the config's merged in, under gray-matter's (`yaml`, `json`, `javascript`), in their key order. `opts.engines.json` is gray-matter's (`stringify` pretty-prints with 2 spaces). Before this, `opts.engines` held only the config's engines, so a parser that read it wrote different page data, with no error. The `javascript`, `jsLegacy` and `node` engines throw a named error if called (#283).

## 0.1.77 - 2026-12-02

- A config's own YAML front matter parser (`setFrontMatterParsingOptions({ engines: { yaml } })`) is now called as gray-matter calls it: as `engine.parse(str, opts)`, so `this` is the engine object (a function engine is wrapped as `{ parse }`), and `opts` holds gray-matter's defaults (`delimiters`, `language`, `engines`) beside `filePath`. Before this, a parser that read `this` or those options wrote different page data, with no error (#277).

## 0.1.76 - 2026-12-02

- With `set_js_config("node")`, a config that calls `setFrontMatterParsingOptions({ engines: { yaml } })` with its own YAML parser (a function or `{ parse }`) no longer stops every page with `config-todo`. Page and layout YAML front matter, including on `addExtension` pages, is parsed in Node by that parser. Like gray-matter, it gets the raw block and `filePath`, and a blank or comment-only block is `{}` without a call. Brrrty never falls back to its own YAML parser for these pages: a block the engine didn't read is an error. Other options of that call (`excerpt`, other engines) are still refused with `config-todo` (#270).

## 0.1.75 - 2026-12-02

- With JS data, an `eleventyComputed` function can now read `collections`. As in 11ty's `resolveRemainingComputedData`, functions that read the collections (and the functions that read their keys) run after the collections are built. Their values reach the page, its entries in every collection, and `pagination.items`. Before this, every such page was refused with `data-unsupported`. Still refused with a clear message: a late value that sets `permalink`, `layout`, `tags`, `date` or `eleventyExcludeFromCollections`, a template-string entry that reads `collections`, and a late function that reads another page's late value through `collections`. When the collections can't be built, only the pages with a late function are refused, with the reason, and doctor still counts them (#269).

## 0.1.74 - 2026-12-02

- With `set_js_config("node")` and JS data, a config that adds to a built-in prototype (a polyfill it or a module it requires defines, such as a new `Array.prototype` method) no longer stops the build with `js-data-impure`. The prototypes are checked against how they look once the config has loaded, as 11ty's templates see them. When a data file does change a built-in prototype, the refusal now names that file (#266).

## 0.1.73 - 2026-12-01

- A `{% getBundleFileUrl %}` in a post's content, for a bundle added with `bundleHtmlContentFromSelector`, now gets the bundle file's absolute URL in the post's feed entry, as in 11ty. Before this, the entry got Brrrty's internal placeholder resolved as a relative URL, with no error (#262).

## 0.1.72 - 2026-12-01

- A `{% getBundleFileUrl %}` in a post's content now works in its feed entry the way it does in 11ty: the entry writes a bundle file with the code the post has collected so far and links it by its absolute URL. If the post's layout adds more code to that bundle later, the page gets its own file, as in 11ty. Before this, the whole feed was refused with `feed-unsupported`. Not covered yet: bundles added with `bundleHtmlContentFromSelector` (#262) (#258).

## 0.1.71 - 2026-12-01

- A `{% getBundle %}` placeholder in a post's content now gets the post's collected code in its feed entry, the way 11ty's `renderTransforms` does. Plain bundles go in before the posthtml pass, and bundles with a selector go in last. Before this, the element was left empty in the entry with no error. As in 11ty, the entry's swap hoists code that two of the post's buckets share into the default bucket before the post's layout renders, so the post's own page matches too. A `getBundleFileUrl` placeholder in an entry is refused with `feed-unsupported` for now (#258) (#255).

## 0.1.70 - 2026-12-01

- A feed entry now goes through the bundle plugin's HTML steps the way 11ty's `renderTransforms` runs them: empty `<style>`, `<script>` and `<link rel="stylesheet">` elements are removed, `eleventy:keep` and `eleventy:ignore` are stripped, and the entry's own `page` is used. Before this, these elements stayed in a feed entry with no error. An element in an entry that a bundle added with `bundleHtmlContentFromSelector` would move out is now refused with `feed-unsupported`, naming the post, instead of being written silently (#252).

## 0.1.69 - 2026-12-01

- A feed from the RSS plugin now runs each entry's content through the same transforms a written page gets, as 11ty's `renderTransforms` does: heading ids from `IdAttributePlugin`, links rewritten by `InputPathToUrlTransformPlugin`, posthtml plugins from a JS config (such as eleventy-img's `<picture>` rewrite), and the config's transforms. Each runs with the entry's own `page`, and the feed's base URL comes last. Before this, a feed on a site with config transforms was refused, and on other sites the entries missed the heading ids and other HTML changes. eleventy-base-blog's `feed.xml` is now byte-identical. Not covered yet: bundles added with `bundleHtmlContentFromSelector` (#252) (#248).

## 0.1.68 - 2026-12-01

- With `set_js_config("node")`, a JS filter in Nunjucks can now change, in place, the list or object that the filter right before it returned (`collections | getKeys | filterTagList | sortAlphabetically`, where the last one calls `.sort()`). As in 11ty, the change lands on the object itself, so a list the earlier function also keeps sees it too. Before this, every such call was refused. A list or object that Brrrty also holds is still refused: page data, global data, collections, a value a filter passes through unchanged, a variable, or anything an earlier reply already sent. Liquid chains aren't covered yet (#247).

## 0.1.67 - 2026-12-01

- With `set_js_config("node")`, a JS function from the config (a filter or shortcode) can now read `templateContent` and `content` of collection items, as in 11ty: it gets the item's rendered content (without its layout). This works from page bodies and layouts, wherever the page sorts: Brrrty renders the item's page first. Before this, every such read was refused. A page that reads its own content this way is still refused, as is a read from an `addCollection` callback, since 11ty hasn't rendered anything yet at that point. Builds where no function reads content send nothing extra (#176).

## 0.1.66 - 2026-12-01

- `addDataExtension` in a JS config (`set_js_config("node")`) now works for files in the data folder. Each file with an added extension is parsed by the config's parser in Node, as 11ty does it: the text is trimmed, a blank file is `{}`, `read: false` hands the parser the file's path, async parsers are awaited, and the added formats load before `.json` and `.js` files (the format added last loads first). Before this, the whole config was refused. A directory or template data file in an added format, and a key that has files in an added format and in another format, are refused with `data-file-invalid` instead of being skipped. Adding a built-in format (`json`, `js`, `cjs`, `mjs`) is still unsupported (#231).

## 0.1.65 - 2026-12-01

- `pagination.items.reverse()` in a Nunjucks page now works when nothing else reads the page's items. As in 11ty, the page gets its items in reverse order. Before this, every page that did this was refused. Because 11ty reverses the items in place, Brrrty still refuses (with `nunjucks-unsupported`, naming what breaks it) when anything else could see the change: the page reads `pagination` again (before or after the call), the page has a `pagination.alias`, a layout reads `pagination` or the items, or a layout isn't Nunjucks. A reverse in an include, a parent template or a macro counts too. `.reverse()` on shared data is still refused (#57).

## 0.1.64 - 2026-12-01

- With `set_js_data("node")`, a value inside a JavaScript `Map` is now treated the way 11ty treats it: as passed through unchanged, like an array's items. An object in a Map with a property Brrrty can't carry over (a non-enumerable one) is now refused with `js-data-value`, naming the property. Before this, the template printed nothing. A directory data file that returns a Map holding a function no longer trips `js-data-impure`. A Map that a filter can't take is now reported as `js-data-value`, with help to convert it (`Object.fromEntries(map)` or `[...map]`), instead of as a function (#234).

## 0.1.63 - 2026-12-01

- A JavaScript `Map` in data files (with `set_js_data("node")`) now reaches templates instead of refusing the page. Nunjucks reads `.get()`, `.has()`, `.size`, `| length`, `for k, v in map`, `is iterable`, and prints `[object Map]`. Liquid reads `.size`, loops over `[key, value]` entries, and compares a Map with `empty`. `==` on a Map is true only for the same Map. A Map passed to a filter Brrrty hasn't checked against 11ty, including inside an array, is refused rather than giving a wrong result. `json`/`dump` of a Map is `{}`, as in JavaScript (#230).

## 0.1.62 - 2026-12-01

- `brrrty serve` now rebuilds when a file changes in the data, includes or layouts folder when it lies outside the input folder (`dir.data: "../_data"`, `dir.includes: "../_inc"`). Before this, the first build was right but later edits there were never picked up (#226).

## 0.1.61 - 2026-12-01

- `dir.data` can now be a folder outside the input folder, like `../_data` next to an input folder of `content`, as in 11ty. Before this, the config was refused and no page built. A data folder that contains the input folder (`..`) is still refused, with its own message. `brrrty serve` doesn't yet rebuild when a file in such a folder changes (#226).

## 0.1.60 - 2026-12-01

- With `set_js_config("node")`, `eleventyConfig.setDataDeepMerge(true)` in the 11ty config is now accepted. It's 11ty 3's default, and Brrrty's data cascade already deep-merges. Before this, the call was reported as unsupported and every page was refused. Any other argument still refuses, including no argument, which turns deep merge off in 11ty. `brrrty init` leaves out `setDataDeepMerge(true)` with a note instead of writing a TODO.

## 0.1.59 - 2026-11-30

- With `set_js_config("node")`, `eleventyConfig.addLayoutAlias` in the 11ty config now works as it does in 11ty 3.1.8: a page whose `layout` names the alias gets the aliased layout. Before this, the call was reported as unsupported and every page was refused. If the Rhai config sets an alias with the same name (`config.add_layout_alias`), the Rhai one wins. In js mode, `brrrty init` now leaves the call to the JS config instead of copying it into the Rhai file.

## 0.1.58 - 2026-11-30

- With `set_js_config("node")`, preprocessors added with `eleventyConfig.addPreprocessor` now run on JavaScript (`.11ty.js`) templates too, as in 11ty 3.1.8. Before this, such a page was refused. A preprocessor gets the page's data and the template's instance as `content`. Returning `false` skips the page, data it sets is what `render` reads, and a string it returns becomes the page's whole output and its `page.rawInput`. If it returns any other value for a JavaScript template (an object, a function, a Buffer), the build stops with an error that names the preprocessor. Before this, that replacement would have been lost.

## 0.1.57 - 2026-11-30

- With `set_js_config("node")`, a site whose data files hold a lot (thousands of entries) and whose pages call config functions many times no longer spends most of its build checking that those functions leave the data alone. The check now runs for a share of the build's time instead of after every call, and the check at the end of the build still stops the build if a function changed the data. A local 400-page site with a 2200-entry data file went from 47 s to 2.2 s. When the change is found late, the error names the functions called since the last check.

## 0.1.56 - 2026-11-30

- With `set_js_config("node")`, a config function that returns collection items (a filter that sorts, slices or filters a whole collection) now sends them back to Brrrty by reference instead of copying each item's merged data. A site with thousands of pages no longer runs out of memory in such a call: the Node worker for one 2200-page site stayed under 0.75 GB, down from about 15 GB. An item a function returns is now the collection's own item, as in 11ty 3.1.8, so a template can read its `templateContent`. Before this, that read was refused.

## 0.1.55 - 2026-11-30

- A page that lists the names in `collections` (`collections | getKeys`, or `{% for c in collections %}`) now builds when the site's `.11tydata.js` files form one chain: a single file, or files that nest (a directory's file and one in a folder inside it, or a template's own file inside a directory that has one). The names come out in the same order as in 11ty 3.1.8. Before this, any `.11tydata.js` file made Brrrty refuse such a page. Two `.11tydata.js` files that cover different templates are still refused, because 11ty's order then changes from build to build. The error now names both files and says how to fix it.

## 0.1.54 - 2026-11-30

- With `set_js_data("node")`, `import` in `---js` front matter now resolves the way 11ty does, using Node's own loader from the project root. Packages imported by name from the project's `node_modules` (`import { DateTime } from "luxon"`) now work, including `exports` (conditions, subpaths and patterns), `main`, CommonJS packages, `#imports` from the root `package.json`, self-reference by the project's own package name, absolute paths and `file:` URLs. A missing package now stops the build at the page's own file and the import's line. Before this, a by-name import failed with an error that named a temporary worker file.

## 0.1.53 - 2026-11-30

- With `set_js_data("node")`, `---js` front matter now runs, as in 11ty 3.1.8. Top-level `var`, `let`, `const`, `function` and `class` declarations become the page's data (destructuring and top-level `await` work), and a block that starts with `{` is read as one object literal. `page.inputPath` is available, as in 11ty. Top-level `import` works, and a relative specifier resolves from the project root, as in 11ty. `---javascript` is read too. Layouts can use `---js` front matter, and a layout named only inside a `---js` block is found. An error thrown in the block names the file and its own line. `export` is refused with a plain error. With JS data off, these pages are still refused, and the help now names the switch. Importing a package by name (`import { DateTime } from "luxon"`) doesn't resolve yet.

## 0.1.52 - 2026-11-30

- `---json` front matter is now parsed, as in 11ty 3. Invalid JSON stops the build with `front-matter-invalid` at its line. A front matter block whose opening line names a language now counts as front matter even with a space after the dashes (`--- js`) or with no closing `---`, which makes it run to the end of the file, as gray-matter does. Before this, `---json` was refused, and those two forms were written into the page as body text. `---js` is still refused.

## 0.1.51 - 2026-11-30

- Front matter whose opening line names a language (`---js`, `---json`, anything but `---yaml`/`---yml`) is now refused with `front-matter-unsupported`, naming the file and the language, and doctor counts those pages as blocked. Before this, the block was written into the page as body text and the template saw none of its data, with no error. `---yaml` front matter is parsed as YAML, as in 11ty. Running `---js` and parsing `---json` are still to come.
- With `set_js_config("node")`, `eleventyConfig.addCollection` now runs, with 11ty's collection API: `getAll`, `getAllSorted`, `getFilteredByTag`, `getFilteredByTags`, `getFilteredByGlob` (a glob or an array, from the project root: `*`, `?` and `**`; other glob syntax is refused by name) and `getSortedByDate`. When two pages from different templates share a date and 11ty's add order depends on file-read timing, `getSortedByDate` refuses. A duplicate collection name stops the build with 11ty's error. Before this, every page of a config with `addCollection` was refused.
- With `set_js_config("node")`, a config function may return a collection item's data, as eleventy-navigation's `findNavigationEntries` does. Before this, it was refused with "returns something that reads `collections`".
- Sites using `@11ty/eleventy-img`'s transform plugin now build and match 11ty 3.1.8 byte for byte. A plugin that loads a native addon no longer makes every page fail with `js-data-impure`, and `--input`/`--output` now reach `eleventyConfig.directories`, where they override the config as in 11ty. A rerun whose config registers its functions in a different order stops the build instead of calling the wrong function.
- Clearer errors: a page that reads a failed JS-config collection through a filter such as `join` names the collection instead of failing with a `TypeError`, and reading `templateContent` of an item a function returned now says what was read.

## 0.1.50 - 2026-11-30

- With `set_js_config("node")`, a filter or shortcode from the JS config can be handed the whole `collections` object, as in 11ty. Reading one collection, listing the names, and reading a name that isn't a collection (`undefined`, as in 11ty) all work. The same collection item is the same object on every call. A config that adds a collection with `addCollection` still refuses every page. Before this, such a call was refused with "passes the whole `collections` object to a function, which Brrrty doesn't do yet".
- 11ty's `getCollectionItem`, `getPreviousCollectionItem`, `getNextCollectionItem` and `getCollectionItemIndex`, called from a JavaScript template as `this.getNextCollectionItem(collection)`, now run, as in 11ty 3.1.8. Before this, they were refused with "reads `template` of a collection item".

## 0.1.49 - 2026-11-29

- 11ty's built-in `getCollectionItem`, `getPreviousCollectionItem`, `getNextCollectionItem` and `getCollectionItemIndex` filters now work in Liquid and Nunjucks, as in 11ty 3.1.8. The current page is the collection item with the same `inputPath` and the same `outputPath` or `url`, so paginated pages are told apart. A page passed as the argument is used instead. At either end of the collection, or for a page not in it, the result is `undefined`. Before this, pages using these filters were refused with `filter not found`. JavaScript templates that pass a collection to them are still refused.

## 0.1.48 - 2026-11-29

- With `set_js_config("node")`, `eleventyConfig.addExtension(name, { compile, ... })` together with `addTemplateFormats(name)` now builds files of that extension, as 11ty's custom engine does. `compile(content, inputPath)` runs once per file in Node and returns the render function, which gets the page's data. `init` runs once per extension before the first compile. `outputFileExtension` sets the default permalink (`<dir>/<name>.<ext>`, with no `index/` folder). Front matter and layouts work. A `compile` that returns `undefined` skips the file (the Sass partial idiom). One that returns anything else that isn't a function stops the build with 11ty's message. In `compile` and `init`, `this.config` gives `dir`, `pathPrefix` and `directories`, and refuses other keys instead of returning `undefined`. The `key` alias, `getData`, `read: false`, `useLayouts: false`, a function `compileOptions.permalink` and overriding a built-in format are refused by name. Before this, a site that registered `scss` or `css` this way was refused with "`scss` is not a template format Brrrty builds". `webc` is not covered yet.

## 0.1.47 - 2026-11-29

- With `set_js_config("node")`, when the config function returns something that is not a plain object (a class instance, an array) and the file also has `export const config = {...}`, the export alone is used, as 11ty's `Merge` does. Before this, Brrrty merged the export into the returned value's own keys, so a `dir` on a returned class instance changed the input folder.

## 0.1.46 - 2026-11-29

- With `set_js_config("node")`, a Nunjucks async filter (`eleventyConfig.addNunjucksAsyncFilter(name, fn)`, or `addNunjucksFilter(name, fn, true)`) now gets a Node-style `callback(err, result)` as its last argument, as in 11ty, and the page gets `result`. A filter that also returns a promise still waits for its callback when it takes one. `callback(err)` stops the build naming the filter and the message. Before this, such a filter got no callback and the build stopped with `TypeError: callback is not a function` (`js-worker-failed`).

## 0.1.45 - 2026-11-29

- A JS config that adds `@11ty/eleventy-plugin-syntaxhighlight` or an `@11ty/eleventy-plugin-rss` feed, together with the `brrrty.config.rhai` that `brrrty init` ported from it, loads again. The JS config's call replaces the ported Rhai one, so the options 11ty reads are the ones used. Before this, such a config was refused with `addPlugin(syntaxhighlight, ...) is called twice` or `Virtual template conflict`. Two identical feeds in the JS config are still refused with `Virtual template conflict`, as in 11ty.

## 0.1.44 - 2026-11-29

- With `set_js_data("node")`, a page's `eleventyDataSchema` function now runs in Node, as 11ty's `TemplateMap.runDataSchemas` does: once for each page (every pagination page and `permalink: false` pages too), after computed data and before any content renders, with the page's data. It is awaited and what it returns is ignored. A throw stops the build with `Error in the data schema for: <page> (via \`eleventyDataSchema\`)` and the message. The usual `_data/eleventyDataSchema.js` that exports a function returning the schema works, as does a schema set in a directory data file or front matter. A schema that reads `collections` or changes the data it is given is refused. Before this, every page that used `eleventyDataSchema` was refused.

## 0.1.43 - 2026-11-29

- `addBundle` options from the JS config: `toFileDirectory` with `{% getBundleFileUrl "css" %}` (Nunjucks and Liquid) writes the bundle to `<toFileDirectory>/<hash>.<ext>` under the output folder and prints its URL, with the hash 11ty uses (the first 10 characters of the base64url SHA-256). No code means no file and an empty URL. `brrrty serve` puts these files in the output folder too. `bundleHtmlContentFromSelector` moves the content of matching elements (`tag`, `tag[attr]`, `tag[attr=value]`, comma-separated) into the bundle and swaps it in after the transforms, as 11ty's delayed stage does. `eleventy:ignore` elements are left in place. `outputFileExtension` and `hoist` are read too. A `toFileDirectory` with a leading slash, an unreadable selector and other options are refused by name. Before this, any `addBundle` call with options refused every page.

## 0.1.42 - 2026-11-29

- With `set_js_config("node")`, `eleventyConfig.addPreprocessor(name, extensions, fn)` now runs in Node, as 11ty's `Template.runPreprocessors` does: each preprocessor whose extensions match the page (`"*"` is all) is called with `this.inputPath` and `(data, content)` before the page renders, with `data.page` holding the keys 11ty has set by then (`inputPath`, `fileSlug`, `filePathStem`, `outputFileExtension`, `templateSyntax`, `date`). Returning `false` skips the page (it isn't written and isn't in any collection), returning a string replaces its content, and changes to `data` such as `data.title` stay. `ELEVENTY_RUN_MODE` is `build` or `serve` as in 11ty. A preprocessor that throws refuses its page, naming it. One that changes `layout`, `templateEngineOverride` or `page` on a page it keeps, or runs on a JavaScript template, is refused. Before this, any `addPreprocessor` call refused every page.

## 0.1.41 - 2026-11-29

- With `set_js_config("node")`, posthtml plugins the JS config adds with `eleventyConfig.htmlTransformer.addPosthtmlPlugin(extensions, plugin, options)` now run in Node, with the site's own `posthtml`, on each page whose output extension they name. They run in 11ty's order (highest `priority` first, ties in the order added) together with Brrrty's own heading ids, bundle pruning and link rewriting, and get the context 11ty gives (`url`, `inputPath`, `outputPath`, `page`, `pluginOptions`). A plugin that throws is reported at the page, with its file and line. A page where a config plugin would run between two of Brrrty's own is refused, with the cause named. `enabled`, `addUrlTransform`, `remove` and `setPosthtmlProcessOptions` are still refused. Before this, any `addPosthtmlPlugin` call was a config TODO that refused every page.

## 0.1.40 - 2026-11-29

- Passthrough copy now takes a glob with a target. `config.add_passthrough_copy(#{ "src/posts/**/*.png": "img" })` copies each match into `_site/img/` by its file name alone, flattening its folders, as 11ty does. Two matches with the same file name are a `passthrough-collision` error, as in 11ty. A target outside the output folder is `output-escapes`. `brrrty init` ports these object-form globs now. Negated globs stay refused, and the error now names them as negated. Before this, a glob with a target was refused with "a glob with a target, which Brrrty doesn't copy yet".

## 0.1.39 - 2026-11-29

- `addBundle`: a non-default bucket printed two or more times on a page (`{% getBundle "css", "a" %}` twice) now moves its code into the `default` bucket, as 11ty's hoisting does, so those calls print nothing and `{% getBundle "css" %}` prints it. `{% getBundle "css", "" %}` now reads the `default` bucket. Before this, both printed different code than 11ty, with no error.

## 0.1.38 - 2026-11-29

- Liquid pages (and Markdown pages, which 11ty preprocesses with Liquid) now support `addBundle`: `{% css %}...{% endcss %}` (any bundle's name, with an optional bucket) collects code, and `{% getBundle "css" %}` prints it, sharing each page's bundles with its Nunjucks layouts and includes, as in 11ty. Before this, such a page was refused with "bundles are Nunjucks-only for now".

## 0.1.37 - 2026-11-29

- `brrrty init` with `set_js_config("node")` no longer writes a TODO for a filter whose body calls a `setX`/`addX` method (`x.setHours(0)`) on its own values. Only calls at the config statement's top level count as config calls.

## 0.1.36 - 2026-11-29

- `toUTCString()` and `toGMTString()` on a date in a Nunjucks template now print the RFC 7231 form in UTC (`Wed, 02 Sep 2026 00:00:00 GMT`), as they do in 11ty. Before this, such a page was refused with `nunjucks-unsupported`.

## 0.1.35 - 2026-11-29

- Front matter dates with a basic ISO 8601 offset (`2026-09-02T21:00:00-0500`, `+0200`, `+02`) now parse, as they do in 11ty. Before this, such a page was refused with `date-invalid`.

## 0.1.34 - 2026-11-29

- With `set_js_config("node")`, `addPlugin` of `@11ty/eleventy-plugin-rss` (`feedPlugin`, or the default export for the filters) at version 3, or `@11ty/eleventy-plugin-syntaxhighlight` at 5.0.x, now uses Brrrty's own version of the plugin, read from the options under 11ty's names. Before this, they ran as JavaScript: the feed's virtual template was reported unsupported and the Markdown highlighter was not applied. At any other version, with options Brrrty can't read as data (a function, `init`), with an option its own version doesn't read, or when syntaxhighlight is added a second time, the plugin still runs as JS. A `config-unsupported` warning then names the version, the option, or the repeated call.

## 0.1.33 - 2026-11-28

- With `set_js_config("node")`, a Nunjucks shortcode (plain, paired or async) that returns a `Date`, or an array holding one, now prints it in the process's local time zone, as `Date#toString()` does in 11ty. Before this, it printed in UTC (`Thu Jan 01 1970 00:00:00 GMT+0000 (Coordinated Universal Time)`), while filters and Liquid shortcodes already printed local time.

## 0.1.32 - 2026-11-28

- With `set_js_config("node")`, an ESM `export const config = {...}` now merges into the config function's return value the way 11ty's `Merge` does. Arrays concatenate (so `templateFormats: ["md"]` in the export adds to a returned `["njk"]` instead of replacing it), an `override:` key prefix replaces instead of merging, at any depth, null-prototype objects merge like plain objects, and a returned plain object is kept when the export's value for that key isn't a plain object (for example `dir: undefined`). Before this, the export replaced arrays and kept `override:` keys as they were, so some pages were silently not built.

## 0.1.31 - 2026-11-28

- With `set_js_config("node")`, a config that loads `eleventyImageTransformPlugin` no longer fails to load with `is not compatible with this version of Eleventy`. The plugin checks that `eleventyConfig.htmlTransformer` has `addPosthtmlPlugin`, which now answers true. Its HTML transform is still not run, so the pages that need it are refused by name.

## 0.1.30 - 2026-11-28

- Pagination over the whole `collections` object (`pagination: { data: collections }`) now builds, one page per collection name, as in 11ty. Tag collections come in template order, then config collections, then `all`, and `pagination.filter` drops names as usual. It's refused, naming the cause, wherever listing every collection is refused: an 11ty config file that isn't ported to brrrty.config.rhai yet, a config collection that failed or was left out because of an undated page, or a site where 11ty's collection order depends on file-read timing. Before this, the page was refused with `pagination over the whole collections object isn't supported yet`.

## 0.1.29 - 2026-11-28

- `setFrontMatterParsingOptions` excerpts are now supported as `config.set_front_matter_excerpt(#{ separator, alias })`. The text before the separator (default `---`) is set under the alias (default `page.excerpt`), and when the content starts with it the separator line leaves the content, as in 11ty. A page's own `excerpt_separator` front matter is used to find it. Layouts get the same, and a layout's excerpt is layout data, so a page without its own sees the layout's. `brrrty init` ports `setFrontMatterParsingOptions({ excerpt: true, ... })` with string `excerpt_separator` and `excerpt_alias`. Before this, `init` left a TODO.
- With `set_js_config("node")`, `eleventyConfig.getFilter` now returns filters added with `addFilter` and 11ty's built-in `slugify`. Before this, a plugin that called it (for example `@11ty/eleventy-plugin-rss`'s feed plugin) threw `slugifyFilter is not a function` and the config failed to load.

## 0.1.28 - 2026-11-28

- With `set_js_config("node")`, plugins added with `addPlugin` can now read `eleventyConfig.dir` and `eleventyConfig.directories` while they run, as in 11ty. `dir` is the defaults merged with the config's returned and exported `dir`. `directories` gives normalized `./x/` paths with the set-directory calls applied too, and `directories.layouts` stays `undefined` unless a layouts dir is set. Before this, a plugin that read `eleventyConfig.dir.output` (for example) threw `Cannot read properties of undefined`, and the config failed to load.

## 0.1.27 - 2026-11-28

- 11ty's built-in `RenderPlugin` is now supported as `config.add_plugin("render")`. It adds the paired `renderTemplate` tag, the `renderFile` shortcode and the `renderContent` filter in Liquid and Nunjucks. The nested template sees only the data it is given, plus the caller's `page` and `eleventy`, as in 11ty. `brrrty init` ports `addPlugin(RenderPlugin)` with no options, and a JS config's own `RenderPlugin` runs natively. Before this, `init` left a TODO and the site built no pages. Plugin options (`tagName`, `tagNameFile`, `filterName`, `accessGlobalData`) are refused by name. `this.renderTemplate` in `.11ty.js` templates and `renderFile` of a `.11ty.js` file are not supported yet.

## 0.1.26 - 2026-11-28

- A quoted front matter value (`"..."` or `'...'`) whose continuation line is indented less than its key, down to column 0, now builds, as in 11ty (js-yaml only warns). The line break folds to a space as usual. Before this, the page was refused with `invalid indentation in quoted scalar`. This works at any depth: top level, under a nested key, or in a list item.

## 0.1.25 - 2026-11-28

- `brrrty init` no longer refuses a `package.json` build script that runs 11ty and then a helper script that starts 11ty again (say with another environment). The script's own plain 11ty command defines the build, and the config gets a note about the second run. A helper that runs 11ty before the plain command still blocks.

## 0.1.24 - 2026-11-28

- With `set_js_data("node")`, a JavaScript directory data file that exports a function returning `eleventyComputed` functions (`module.exports = () => ({ eleventyComputed: { permalink: (d) => ... } })`) now builds, as in 11ty. Before this, each call's functions were new closures, so Brrrty wrongly refused the file as returning different data for different templates (`js-data-impure`). A file whose plain values differ between calls is still refused.

## 0.1.23 - 2026-11-28

- A filter added with `addFilter` or `addAsyncFilter` in a JS config now runs when a `.11ty.js` template calls `this.f(...)`, as in 11ty. Before this, it was refused by name. As in 11ty's `augmentFunction`, a filter taken off `this` and called detached (`const { f } = this; f()`) still sees `this.page` and `this.eleventy`. A plugin or Rhai filter of the same name still wins. A config filter that throws now fails the build with its own error.

## 0.1.22 - 2026-11-28

- With bundles on (`addBundle`), a page whose output still holds a `getBundle` placeholder (from the page or its layout) is now refused by name when the JS config has an integer-named transform (`addTransform("0", ...)`). In 11ty such a transform sees the bundle plugin's `/*__EleventyBundle:get:...*/` text, which Brrrty doesn't print yet. Before this, the page was written and could differ from 11ty with no error. Pages without a `getBundle` call build as before.

## 0.1.21 - 2026-11-28

- A transform added in a JS config with an integer-like name (`addTransform("0", ...)`) now runs before the bundle plugin's swap and 11ty's HTML transformer (`IdAttributePlugin`, `InputPathToUrlTransformPlugin`), as in 11ty, where such names sort first. Before this, it ran after them.

## 0.1.20 - 2026-11-28

- 11ty's `inputPathToUrl` filter, which 11ty adds to every site, is now available in Liquid, Nunjucks and on JavaScript templates' `this`. It turns a template's source path (from the input folder, or relative to the page calling it) into that template's first URL, keeping its `?query` and `#hash`. A full URL is returned as it is, and a path that isn't a template's source file is an error, as in 11ty. A config's own filter of the same name still replaces it.

## 0.1.19 - 2026-11-28

- With `config.add_plugin("htmlbase")` (or 11ty's `HtmlBasePlugin` run natively under `set_js_config("node")`), the `transformWithHtmlBase` filter is now available in Liquid, Nunjucks and on JavaScript templates' `this`. With the default base `/` it returns its content unchanged, as in 11ty. Any other base is refused by name.
- A filter added with `addFilter` in a JS config and called as `this.f()` from a `.11ty.js` template is now refused by name. Before this, it failed with `this.f is not a function` and was misreported as an order-dependent data file.

## 0.1.18 - 2026-11-27

- With `config.add_plugin("htmlbase")` (or 11ty's `HtmlBasePlugin` run natively under `set_js_config("node")`), JavaScript templates (`.11ty.js`) now get `this.htmlBaseUrl` and `this.addPathPrefixToFullUrl`, as in 11ty. Before this, they were only there when the RSS plugin was on, and a template that called them threw.

## 0.1.17 - 2026-11-27

- 11ty's `InputPathToUrlTransformPlugin` is now supported as `config.add_plugin("inputpathtourl")`, and `brrrty init` ports `addPlugin(InputPathToUrlTransformPlugin)` without options to it. With `set_js_config("node")`, 11ty's own plugin added without options runs natively. On pages written to `.html`, a link that names a template's source file (`href="posts/a.md"`, `../b.njk#top`) becomes the URL of that template's first page, keeping its `?query` and `#hash`, as in 11ty. Absolute URLs, fragments and paths that aren't templates are left as written. A link with a malformed `%` escape, or one named like a JavaScript object property (`constructor`), is refused with the link and the cause. The plugin's `extensions` option is refused by name. `transformWithHtmlBase` and the `inputPathToUrl` filter aren't supported yet.

## 0.1.16 - 2026-11-27

- With `set_js_config("node")`, `addPlugin(IdAttributePlugin)` and `addPlugin(HtmlBasePlugin)` from `@11ty/eleventy` with no options now run as Brrrty's native `idattribute` and `htmlbase` plugins. Before this, the plugins' `htmlTransformer` calls were recorded as unsupported and every page was refused. With options, a function of the same name that isn't 11ty's, or (for `HtmlBasePlugin`) a `pathPrefix` other than `/`, the plugin runs as before and the build still refuses. `transformWithHtmlBase` and `InputPathToUrlTransformPlugin` aren't supported yet.

## 0.1.15 - 2026-11-27

- 11ty's `IdAttributePlugin` is now supported as `config.add_plugin("idattribute")`, and `brrrty init` ports `addPlugin(IdAttributePlugin)` without options to it. Headings without an `id` get one from their text (`slugify`, numbered when repeated) on pages written to `.html`, and those pages are printed the way 11ty's HTML transformer prints them. Its options are refused by name. `InputPathToUrlTransformPlugin` isn't supported yet.

## 0.1.14 - 2026-11-27

- With `set_js_config("node")`, plugins added with `addPlugin` now run after 11ty's config merge, as in 11ty. They see `eleventyConfig.pathPrefix` set to the config's `pathPrefix` (default `/`). Before this, it was `undefined`, so `HtmlBasePlugin` threw ``The `baseHref` option is required`` and the whole config failed to load.

## 0.1.13 - 2026-11-27

- 11ty's `HtmlBasePlugin` (also exported as `EleventyHtmlBasePlugin`) is now supported as `config.add_plugin("htmlbase")`, and `brrrty init` ports `addPlugin(HtmlBasePlugin)` to it instead of leaving a TODO. Brrrty's `pathPrefix` is always `/`, so, as in 11ty, the plugin rewrites no URL in a page. It adds the `htmlBaseUrl` and `addPathPrefixToFullUrl` filters to Liquid and Nunjucks. The `baseHref` and `extensions` options are refused by name. 11ty's `IdAttributePlugin` and `InputPathToUrlTransformPlugin` aren't supported yet.

## 0.1.12 - 2026-11-27

- Passthrough copy now takes globs. `config.add_passthrough_copy("src/posts/**/*.{png,jpg}")` copies every matching file to its path minus the input folder, as in 11ty: braces, `**` and `?` work, matching ignores case and includes dotfiles, and a glob that matches nothing is fine. Before this, Brrrty refused the glob. `brrrty init` ports plain glob strings now; negated globs and extglob groups (`@(a|b)`) keep their TODO. A glob with a target (`#{ "src/**/*.png": "img" }`) is still refused, and the error says so.

## 0.1.11 - 2026-11-27

- With `set_js_config("node")`, 11ty's bundle plugin works in Nunjucks. `addBundle(name)` adds the `{% name %}...{% endname %}` paired tag, and `{% getBundle "name" %}` prints what the page collected, code added after the call included. Entries are trimmed, empty ones dropped, kept once each and joined with a newline; buckets can be comma lists, as in 11ty. Once any bundle is added, every `.html` page goes through the same pass as 11ty's html transformer, before the config's transforms. That pass drops an empty `<style>`, a `<script>` with no text and no `src`, and a `<link rel="stylesheet">` with no `href` (`eleventy:keep` keeps one), and re-serializes the page as 11ty does (`<br/>` becomes `<br>`, `disabled` becomes `disabled=""`). Still refused by name: `addBundle` with options, `getBundleFileUrl`, and bundle tags in Liquid.

## 0.1.10 - 2026-11-27

- `eleventyComputed` can now set `layout`. Brrrty used to refuse every page whose computed data set it. Now each page renders with the layout named in its final data, as in 11ty. The computed value may read other computed values, and the layout it names may have a layout of its own. A computed `layout` that is empty or `null` means no layout. The layout's front matter data still comes from the layout named before computing, as in 11ty. A computed layout that names a missing layout, or isn't a name, fails only that page.

## 0.1.9 - 2026-11-27

- `brrrty init` now writes `config.set_js_config("node")` when the 11ty config has something it can't port to Rhai. It no longer leaves blocking TODOs, or gives up on the whole config, for what the JS config runs: filters, shortcodes, transforms, plugins, passthrough copy, ignores, template formats, global data, and the folders and engines the config returns. What Rhai can port is still ported and wins. Collections, preprocessors, events, `amendLibrary` and the like keep their TODOs. At build time, any config method the JS config doesn't run now refuses every page, wherever it's called (a plugin or helper in `node_modules` included). The exceptions are the ones that never change output (watch targets, dev server options, quiet mode, linters), which stay warnings. `brrrty doctor` (text and `--json`) gains a `jsConfig` section: the mode, the config file, each JS function with its kind, name, calls and time (hottest first), and each unsupported method with file and line. When the config throws, `doctor --json` still reports, with the error as the blocker.

## 0.1.8 - 2026-11-26

- `dir.includes` and `dir.layouts` can now lead out of the input folder with leading `..` parts (like `../src`), resolved against the input folder as in 11ty. Before this, Brrrty refused such a site before building anything. A `..` path that leads back into the input folder (`../pages/_includes`) names the same folder as the plain one, so its files are never built as pages, and `eleventy.directories` shows the resolved folders. An absolute path, a `..` after a folder name, and a folder that contains the input folder are still refused, and so is `dir.data` outside the input folder.

## 0.1.7 - 2026-11-26

- With `set_js_config("node")`, plugins added in the 11ty config with `addPlugin` (a function, or an object with `configFunction`) now run, as in 11ty: after the config function returns, in the order added, or at once with `{ immediate: true }`. The filters, passthrough copies and transforms a plugin adds take effect, and a plugin's transforms run after the config's own. Before this, a plugin's transforms were dropped without a message. Brrrty's own stand-ins for the RSS and syntax highlight plugins are not part of this yet.

## 0.1.6 - 2026-11-26

- With `set_js_config("node")`, transforms added in the 11ty config (`addTransform`) now run in Node on every page Brrrty writes, after layouts. They run in 11ty's order: names that look like integers first, then the order they were added, and a name added again keeps its place. Each one gets 11ty's `this` (`inputPath`, `outputPath`, `url`, `page`) and `(content, outputPath)`, and async ones are awaited. A transform that throws or doesn't return text refuses that page, naming the transform and the config file. While the config has transforms, RSS feeds are refused: 11ty also runs the transforms on each feed entry (`renderTransforms`), which Brrrty doesn't do yet. Before this, Brrrty ignored these transforms without saying so.

## 0.1.5 - 2026-11-25

- With `set_js_config("node")`, shortcodes added in the 11ty config (`addShortcode`, `addPairedShortcode`, `addAsyncShortcode`, `addPairedAsyncShortcode`, and the Nunjucks- and Liquid-only forms) now run in Node from Nunjucks and Liquid templates. Nunjucks parses arguments like 11ty, with keyword arguments as a last object. Liquid uses 11ty's argument parsing, with values separated by commas or spaces. A paired shortcode gets its rendered body as the first argument. Return values print as 11ty prints them, including falsy and non-string returns. A shortcode that throws refuses its page, naming the shortcode and the config file and line. Shortcodes that read `this.ctx`/`this.env` refuse, as filters do.

## 0.1.4 - 2026-11-25

- With `set_js_config("node")`, filters added in the 11ty config (`addFilter`, `addAsyncFilter`, `addNunjucksFilter`, `addNunjucksAsyncFilter`, `addLiquidFilter`) now run in Node from Nunjucks and Liquid templates. Async filters are awaited. Inside a filter, `this` has `page` and `eleventy` (with `env.runMode` set to `serve` under `brrrty serve`). Engine-specific filters register only in their own engine, and a Rhai `add_filter` with the same name wins. A filter that throws refuses its page, naming the filter and its file and line. A filter that reads `this.ctx`/`this.env` (Nunjucks) or `this.context`/`this.liquid` (Liquid), or gets a `safe` string, refuses its page with a message naming the filter. Unless `--js-data` or `set_js_data` says otherwise, the Node that loaded the config runs JavaScript data files too.

## 0.1.3 - 2026-11-24

- `config.set_js_config("node")` (or `--js-config=node` on `build`, `serve` and `doctor`; off by default) runs the site's 11ty config file in Node against a recording `eleventyConfig`. Brrrty then applies passthrough copy, ignores, template formats, global data, `dir` and the template engines from it, along with what the config returns and an ESM `export const config`. Lines in `brrrty.config.rhai` win for the same setting. Config files are found in 11ty's order, `.eleventy.js` first. Brrrty doesn't call config-defined filters, shortcodes and transforms yet. Any method it skips gets a warning with the file and line, any returned key it skips gets a warning naming the file, and `brrrty doctor` lists them all.

## 0.1.2 - 2026-11-24

- Brrrty reads `templateFormats` from a config's returned object, plus `config.set_template_formats` and `config.add_template_formats`, and builds only the formats listed, as 11ty does. A file in a format that isn't listed is neither rendered nor copied. As in 11ty, the set call wins over the returned key, an empty string means the defaults, and names are lowercased. A layout named without an extension is looked up in the listed formats, in the listed order. A format Brrrty doesn't build (such as `css` or `webc`) is refused with a config error instead of being ignored. `brrrty init` ports all three instead of leaving a TODO.

## 0.1.1 - 2026-11-23

- A config can name its global data folder with `dir.data` (a folder inside the input folder, like `_includes`). Brrrty reads global data from it, doesn't build it as pages, and sets `eleventy.directories.data` to it. `brrrty init` ports the setting instead of leaving a TODO.

## 0.1.0 - 2026-11-22

The first milestone: the author's own 11ty sites, a blog and data-driven sites with thousands of pages, run on Brrrty with output byte-identical to 11ty's. From here, each minor version tracks how much of a public corpus of 11ty 3.x sites Brrrty builds identically with no hand edits; 1.0 is about 80% of it.

- `brrrty init` gives a `config.htmlTransformer` call (such as `addPosthtmlPlugin`) its own TODO instead of giving up the whole config. Brrrty doesn't run posthtml plugins; the rest of the config still ports.

## 0.0.30 - 2026-11-21

- `brrrty init` ports the rest of a config file whose `addPlugin` call takes its options from a `const` bound to a plain object (it used to give up the whole file). Options that run code, or hold `immediate`, still give it up.

## 0.0.29 - 2026-11-21

- When `brrrty init` can't port a whole config file, its message (and `brrrty doctor`'s `config-todo` blocker) now says which statement stopped it: the file, the line and the code, instead of only naming the config object.

## 0.0.28 - 2026-11-19

- `brrrty build --no-order-check` (and `serve`), or `config.set_order_check(false)`, builds without the order check: the site's JavaScript runs once, and Brrrty does not run it again in other orders to check that no page depends on the order pages are built in. The build says so in one line. The check stays on by default, and `brrrty doctor` always runs it.
- A build in which a function changes the data it is given always ends with that problem. Now and then it ended with "JavaScript data stopped: ... definition N: no kept value M" instead, when another page's request reached Node just before Brrrty heard of the change.

## 0.0.27 - 2026-11-19

- The Linux musl builds (the ones npm installs on Linux) use mimalloc instead of musl's own allocator, which is slow under threads. A 1,070-page site with JavaScript templates builds in 3.03 s instead of 3.26 s; the pages are the same. The glibc and macOS builds are unchanged.

## 0.0.26 - 2026-11-19

- JavaScript data, functions in it and JavaScript templates (`--js-data=node`) build much faster, with the same pages and the same refusals. A 1,070-page site built from `.11ty.js` templates over 15 MB of data went from 31.2 s to 2.6 s (11ty 3.1.8: 2.2 s) and from 3.9 GB to 0.4 GB of memory; 2,000 Nunjucks pages calling data functions beside a 30,000-item JavaScript list went from 130 s to 1.7 s (11ty: 1.5 s); 4,000 pages from one paginated `.11ty.js` went from 62 s to 2.5 s (11ty: 4.0 s). What changed:
  - A list or object that pages share crosses to Node once per build and is referred to after that; before, each request carried the page's data again. Which object is which stays as in 11ty: a JavaScript template or a computed data function sees its page's own copy of each plain object in the data, lists that every page shares, and a paginated page's data as 11ty wraps it (see "Differences from 11ty" for what `===` still answers differently).
  - The two extra Nodes of the replay check start with the first call and load the data while the build goes on, are sent each shared value as it is defined, and run the build's requests again by their recorded text, sent ahead of the replies. The check compares the same replies in the same two orders as before.
  - The render threads send their requests without waiting for each other's replies, and a page's computed data goes in three round trips instead of one per function.
  - Where every function that can run is in strict mode, the values the data files gave are frozen while pages call functions, instead of walked after every call. A build that tries to change one (the attempt throws, and Brrrty sees every error Node throws, caught or not) runs once more with the walk, which decides as before. ES modules and CommonJS files that start with `"use strict"` are strict; a CommonJS file that doesn't is loaded as strict when that changes nothing in it without an error, and an error only strict mode throws sends the build back too. Other sloppy CommonJS, `eval`, `new Function`, `vm`, native addons and Node before 22.15 keep the walk, and so does a site that throws more than 500 errors while its pages are built, or throws in 100 requests in a row (watching an error costs more than throwing it). A stack trace the site's code reads has the file's own columns, and `Error.prepareStackTrace`, `Function.prototype.toString` and the other built-ins Brrrty stands in for look and print as Node's own. See "Differences from 11ty".
  - A template or directory data file whose export isn't a function is asked for once, however many templates it applies to.
  - Data that is already in JavaScript key order stays one shared value when a template's data is put in that order (an object with a number-like key was copied for every template), and a value found in order isn't looked through again for the next template.
- `Object.isFrozen(eleventy)` and `Object.isFrozen(pkg)` are `true` in a JavaScript template or data function, as in 11ty, and two templates never share a list from a JSON directory data file or a `tags` list (11ty reads the file again, and cleans `tags` anew, for each template).
- A computed data function after one that throws no longer runs for that page, as in 11ty.
- `BRRRTY_JS_TRACE=1` says on stderr whether a build froze or walks the data files' values (and why), how many requests and bytes went to Node, and how long the replay check took after the build's own calls. `BRRRTY_JS_EXPORTS=walk` asks for the walk.

## 0.0.25 - 2026-11-19

- `config.add_random_filter(name, fn)` ports a filter that uses `Math.random`, such as a shuffle: inside it, `random()` gives a number in [0, 1), as `Math.random()` does. 11ty writes such a page differently on every build, so any result is one 11ty could have written: each page that calls the filter builds, with one `random-output` note saying 11ty writes it differently on every build. A page that shows a random page's output gets the note too: one that reads its content (`templateContent`, also through another page), and, when a random filter gives a page's data (its permalink or computed data), every page that reads `collections` (conservatively, as Brrrty doesn't track which items it reads). `brrrty doctor` lists the notes and counts the pages as building. `--verify` doesn't compare a random page's file, pairs the files a random permalink puts at different paths, and then says how many files it compared instead of "byte-compatible". A random filter called on `this` from a JavaScript template, permalink or computed function works too; the replay check is handed the filter's first answers. `random()` anywhere else (the script's top level, global data, a collection, a filter added with `add_filter`) is still an error, now naming `add_random_filter`.
- `BRRRTY_RANDOM_SEED` (Brrrty's own; 11ty has no seed) seeds random filters: each page draws from its own stream, so every build with the same seed and the same Brrrty version writes the same pages.
- `config.add_nondeterministic_filter(name)` still refuses the pages that use the filter, and its error now points to `add_random_filter`.

## 0.0.24 - 2026-11-18

- JavaScript templates: with `config.set_js_data("node")` (or `--js-data=node`), `.11ty.js`, `.11ty.cjs` and `.11ty.mjs` templates run in the site's own Node, in the same worker as JavaScript data, and their pages match 11ty 3.1.8 byte for byte. Every export 11ty takes works (a string, `Buffer` or promise; a function; a class with `render` and `data`; an object), in CommonJS and ESM projects, by a port of 11ty's own `_getInstance`, including its quirks (in a CommonJS project, an `.mjs` with `export default` and `export const data` renders empty, as in 11ty). `data` (an object, a getter, an async function) is the page's front matter; `render(data)` gets the page's data, `collections` included, with `this` as 11ty builds it: `this.page` is the first page's on every page of a paginated template, as in 11ty, and `this.slugify`, `this.url`, `this.log` and your config's filters run Brrrty's own filters (the worker asks Brrrty over a pipe of its own and waits; the replay check is handed the same answers). Permalink and computed strings are used as written, as 11ty's JavaScript engine uses them. A JavaScript template can use any layout, and a `.11ty.js` file in the layouts folder can be the layout of any page. Three new fixtures, built by 11ty 3.1.8 on node:22 and node:24, match byte for byte. Without the switch, a JavaScript template is refused as before, now naming it.
- What a JavaScript template does that Brrrty can't follow refuses its page, naming the file (and the line, for an error the code throws): an export 11ty can't make a template of, or `data` that isn't an object (`js-template-invalid`, where 11ty stops the build); `render` giving a number, `null`, an array or an object with no layout (`js-template-value`; 11ty stops the build there too, and with a layout Brrrty prints it as 11ty does); calling one of 11ty's filters Brrrty doesn't have on `this` (`getCollectionItem`, `getBundle`), or one that fails; `this.page` in a JavaScript layout; changing the data `render` is given; `templateEngineOverride` on a JavaScript template; `page.rawInput`. `render` giving `undefined` writes no file, with a `js-template-empty` warning (11ty says nothing). A render is a call: the replay check, the check of the data files' values after each call, and the recorded clock cover it.
- Collections on a site with JavaScript templates, or with template and directory JavaScript data that runs, now build. 11ty adds those templates to its template map once their files load, so that order is file-read timing, but each collection is sorted by date and input path and complete either way. Only what follows that order is refused: listing the names in `collections`, and a config collection built with `get_all()`. Before, every page that read `collections` on such a site was refused. Template and directory JavaScript data that doesn't run (JavaScript off) still refuses them, since it may set `tags`.
- 11ty runs each JavaScript template's and template or directory data file's module code as its file finishes loading, in an order of its own. The replay check now loads them again in two other orders (the reverse, and the build's order rotated by one) and compares every load and call, so a page that shows a module's place among them (a counter in a shared helper) stops the build (`js-data-impure`) instead of following Brrrty's order. A dependence that comes out the same in all three orders goes unseen. Template and directory data files therefore run twice more, even when no page calls a function.
- Only the JavaScript layouts a page's data names first (front matter, else template and directory data, else global data), and the layouts those name, are imported, as in 11ty; an unused or overridden one never runs.
- A permalink function that gives `false` (or `{ build: false }`) for any page of a paginated template now writes none of its pages, as 11ty does, with a `permalink-false-page` warning (11ty says nothing); this also fixes `.11tydata.js` permalink functions, which wrote the other pages. A computed permalink that does it is refused (11ty writes `false` as a path and stops).
- A computed or permalink function's `this` is 11ty's filters, which run Brrrty's own (`permalink(d) { return \`/${this.slugify(d.title)}/\` }`), for templates and data files; `this.tmpl` is refused. Before, any read of `this` there refused the page.
- When the collections can't be built, a JavaScript template or layout that reads `collections` is refused with the reason, where it read `undefined` before. A paginated page's data lists `pagination` first, as 11ty's does (`Object.keys(data)` in JavaScript). A filter a render calls from a timer that outlives it stops the build naming that template.
- A build with many JavaScript-rendered pages keeps its record of calls as text: 4,000 pages from one paginated template went from 1.04 GB to 605 MB.
- A paginated template whose `pagination.alias` is `layout` (each page its own layout, which 11ty follows) is refused, naming the alias; before, every page was written with the template's one layout, or none.
- `fileSlug`, `filePathStem`, the default permalink and the template's own data file (`c.11tydata.json` for `c.11ty.js`) of a JavaScript template take off the whole `.11ty.js`, as 11ty does.
- `brrrty init` writes `config.set_js_data("node");` when the site has JavaScript templates, listing them.
- For contributors: the Docker fixture refresh installs 11ty with `--ignore-scripts`.
- `brrrty doctor` counts a page refused because template or folder JavaScript data doesn't run (JavaScript off) as a blocker, with its fix: turn JavaScript data on, or port those files to `.11tydata.rhai` or `.11tydata.json`. Before, it was filed under "Waiting on the blockers above", so the verdict could read "0 blockers".

## 0.0.23 - 2026-11-18

- Fixed: a global JavaScript data file that changes another file's value while it loads (`require("./a").list.push(2)`) now changes what pages see, as in 11ty; before, pages showed the value as first loaded, with no warning (in 0.0.22 too). A template or directory data file that does it stops the build (`js-data-impure`), since what 11ty's pages see then depends on its load order.
- With JavaScript data on, functions in the data run. A function under `eleventyComputed` (nested and `async` too) runs on the page's data in 11ty's dependency order, found the way 11ty finds it: by running each function once on 11ty's proxy data, which also sets computed keys not set yet to `""`. A `permalink` function, plain or computed, places the page as 11ty does. A Nunjucks template calls a function with arguments (`{{ fmt.money(1234.5) }}`, `{{ i18n.en.label(name) }}`), and Liquid calls one it reads (`{{ site.year }}`) and awaits it, as LiquidJS does. Before, every page that used such a function was refused. The js-data-computed fixture, built by 11ty 3.1.8 on node:22 and node:24, matches byte for byte, and Brrrty's port of 11ty's computed data proxy gives 11ty's own results on 200 generated functions.
- What a function does that Brrrty can't follow refuses the page with the new `js-data-function` problem, naming the function's file and line: reading `this` where 11ty passes its own filters or template scope, reading a key Brrrty can't supply, changing the data it is given, returning a promise to Nunjucks or a value that can't cross, or being printed instead of called. Each call runs once, as in 11ty. Before writing anything, Brrrty loads the data again in two fresh Nodes (handed the clock and random values the first load read) and runs every page's calls again, in reverse page order and in name order; when a result differs, the function keeps state that follows the order of calls, and nothing is written (`js-data-impure`). Caches pass. The current time and random values a call reads (`Date`, `Intl` formatting with no date, `performance.now()`, `process.hrtime()`, `Math.random()`, `crypto`) are the call's own, as under 11ty, and the replays are handed the same values, so luxon's `fromISO` builds. A function that changes a list or object a data file exports (`all.sort()`, `styles.push()`, a property it sets or defines, a getter's value, a built-in prototype) stops the build, as 11ty's templates would show the change. A value saved from the first call that read the clock replays as it was. A function compared with `==`, `===`, `in` or `contains` is itself, as in 11ty; reading its `name` or `length`, or handing it to a filter other than `dump`, `json` and `default`, refuses the page.
- A JavaScript data value holding a function now crosses when templates only call it or leave it out: `dump` and `json` leave a function out as JSON does (the js-data-cjs-default `class` page and the js-data-values `function` page now build, matching 11ty).
- The lists and objects global data gives every page are sent to Node once per build and kept there, so a function's calls don't each copy the site's data (a 3,000-key strings object called 1,500 times: 20.7 s to 0.5 s). Pages share global data objects instead of copying them for each page, which Brrrty's values make safe; in Node, a computed key set inside one gets a copy for that page, as 11ty's merge gives each page its own copy.

## 0.0.22 - 2026-11-18

- JavaScript data also refuses a `Proxy`, an array with properties of its own (`list.total = 5`) and a `Date` with properties of its own, which templates could read but wouldn't cross. A data function that changes the argument 11ty hands it stops the build with `js-worker-failed`, since 11ty merges that object into every page's data. Files opened with `fs.open` or listed with `fs.glob` are watched by `serve` too. `brrrty init` never translates a data file that shares its name with another (`site.js` and `site.mjs`, which one `site.rhai` would replace together) or uses `__proto__`. Doctor says how a port differs: `key order`, `keys`, `length` or `value`.
- Docs: JavaScript data in the configuration page (the opt-in, which Node, what crosses, logging, errors, `serve`, security), in getting started, in the differences from 11ty, and in PORTING.md (checking a port with doctor).
- `brrrty doctor` starts with a JavaScript data section when the site has JavaScript data files: whether it's on and what turned it on, the Node and its time zone data (with a note when that isn't Brrrty's 2026b), and each file's state: runs in Node, throws, ported (its `.rhai` is identical, so delete the `.js`, or differs at a path, compared by running both), translatable by `init`, or waiting. Off, it says how many templates wait on the files and names both fixes. With JavaScript data on, doctor says on stderr that it runs the files before it does. `--json` has the same as `jsData`.
- `brrrty init` sorts the site's JavaScript data files into three groups and says which is which. A file whose export is a literal (`module.exports = { ... }`, `export default [...]`, or a function that only returns one) is translated to a `.rhai` file beside it, never over an existing one, when a Rhai map keeps its key order; delete the `.js` once `brrrty doctor` says the port is identical. A file that only reads files, parses JSON or CSV, joins paths, makes dates or compares strings is listed with the Brrrty helpers that would port it. Anything else (other packages, `fetch`, `process.env`, `child_process`) needs Node. When any file is left in JavaScript, `init` writes `config.set_js_data("node");` with a comment listing them, so they keep running in the site's own Node.
- With template or directory JavaScript data, a page that reads `collections` stays refused, and now says why in 11ty's terms: 11ty orders those pages by file-read timing, so its own collections change order from one build to the next (measured: 5 of 30 generated sites gave two orders over 20 runs of 11ty 3.1.8). Global JavaScript data files don't affect the order.
- `brrrty serve` runs JavaScript data again, in a fresh Node, on every rebuild, so nothing a data file computed survives a change. Every file the data read or loaded inside the project is watched, wherever it is (a CSV outside the input folder, a helper module, a package under `node_modules`), and so is `package-lock.json`. On Node older than 22.15, which can't report the ES modules it loads, any change under `node_modules` or to any project `.js`, `.cjs` or `.mjs` file counts. No Node outlives a build.
- A JavaScript data file that throws is reported where the error happened, with the source line and a caret: the first stack frame inside the project and outside `node_modules` (so an error inside a package is shown where your file calls it, and one in your own helper module in that module, naming the data file being loaded), or the line of a `SyntaxError`, for CommonJS and ES modules alike. The help lists the stack's frames, with project paths relative. A thrown non-Error value reads `Uncaught "x"`.
- With JavaScript data on, template and directory data files (`x.11tydata.js`, `posts/posts.11tydata.mjs`) run too. As in 11ty, a file exporting a function is called once for every template it applies to; when two calls give different data (a counter, a random value, the time), 11ty's result would depend on the order it loads templates, so the pages that use the file are refused with `js-data-impure`, naming two of them. A file that gives something other than an object is ignored, as 11ty ignores it, with a `js-data-not-object` warning (11ty says nothing). `tags` is cleaned as for JSON files.
- With JavaScript data on, every `_data/*.js`, `.cjs` and `.mjs` file runs in Node, one at a time in 11ty's order, and its value takes the place 11ty gives it. An exported function is called (and awaited) with what 11ty hands it: the config's global data and `eleventy`, frozen. A page that reads a key whose value can't cross exactly (a `Map`, a luxon `DateTime`, a function read as a value, ...) is refused with `js-data-value`, naming the file and the path inside it (`data.posts[3].date`); other pages build. A file that throws is `js-data-error` and refuses the pages that read its key; one that exits Node stops the build with `js-worker-failed`. A `.rhai` port beside a file still replaces it. With JavaScript data on and no Node, `js-data-node-missing` says what was tried and the pages that need the data are refused, as before. The hint on a refused page now names both fixes: `config.set_js_data("node")`, or a Rhai port.
- `config.set_js_data("node")` in `brrrty.config.rhai` turns on JavaScript data files, run in the site's own Node; `config.set_js_data("off")`, or no call, keeps them off, as before. Any other value is `config-js-data-invalid`, at its line. `--js-data=node` or `--js-data=off` on `build`, `serve` and `doctor` overrides the config for one run. The Node is `BRRRTY_NODE` when set, else `node` on `PATH`, version 18 or later. The npm package's launcher sets `BRRRTY_NODE` to the Node running it, unless it is set already.
- `brrrty-node` runs the data in one Node process per build, started with the worker module passed on the command line (nothing is written to disk). Requests go one at a time, in build order; replies come back in framed messages on a pipe of their own, and the site's own logging (`console.log`, `process.stdout.write`, and the output of processes a data file starts) goes to stderr, where Brrrty passes it through. A process a data file leaves running is stopped with the build unless it started a session of its own, and data nested more than 1000 levels deep is refused. A data file that takes more than 10 seconds gets a note naming it (then every 30 seconds) and is waited for, as 11ty waits. A Node that exits or writes something else to its output stops the build, with its exit status and the last 20 lines of its stderr. The worker records every file the data's code reads or loads.
- New crate `brrrty-node`: runs a site's JavaScript data files in the site's own Node. Its value encoding carries plain objects (in JavaScript key order), arrays, strings, numbers (`-0`, `NaN` and infinities included), `null`, `undefined` and `Date`s exactly, keeps functions as handles, and refuses everything else (a `Map`, a class instance such as a luxon `DateTime`, a `BigInt`, an invalid `Date`, a circular reference, a getter that changes between reads) naming the value's path.
- For contributors: `cargo xtask fixtures-refresh --docker <name>` builds a fixture's reference output with 11ty 3.1.8 inside Docker, once per `--image` (`node:22` and `node:24` by default), with no network, and keeps it only when every image gives the same bytes.

## 0.0.21 - 2026-11-18

- `brrrty init` follows the config object instead of giving up on the whole file when it goes somewhere else. It follows helper functions it's handed to, in the config file or in the site's own modules (`require("./x")`, `import`), local plugins (`addPlugin(require("./plugin.js"))`, `addPlugin(localFunction, options)`), which it ports after the config function as 11ty runs them, and loops (`forEach`, `for ... of`, `for ... in`) over literal lists and objects or over a module's exports (`Object.keys(filters).forEach(...)`, `Object.entries(namespace)`). What they set is ported where it can be; a filter or shortcode a loop adds gets a TODO that quotes its definition, in whichever file. An `if` that uses the config object is one TODO naming its condition, rather than a refusal of the whole file; one that sets a folder or template engine still refuses it. The rest of a helper after a possible early `return`, and a loop over something `init` can't read, are one TODO each. A value is ported only when nothing changes it afterwards (`push`, an assignment, being handed to a function). Code in a module that runs when it loads is a TODO, and so is a module's helper that a TODO's code calls. Each module read is recorded on an `// Also ported from:` line with its hash, and `build` and `doctor` warn (`config-stale`) when it changes. A package's function handed the config object still makes the whole file one TODO, as it could change any setting. So does a value worked out on the way that uses the config object: a helper's argument, a plugin's options, a default parameter or a loop's list (`h(c, c.setInputDirectory("x"))`). Such a value that runs other code (`h(c, fs.rmSync(...))`) gets a TODO on its statement, and a loop over it is one TODO. Taking one part of a list or object (`[fs.rmSync(...), "a"][1]`, `{ x: run(), y: "a" }.y`), or a key repeated after code, counts as running that code. Top-level code in the config file that runs when it loads is a TODO that says so, and a declaration's TODO no longer suggests dropping it. Modules that require each other aren't followed into each other, as one of them sees the other half loaded.
- A config that adds the `rss` plugin (feed or filters) is refused when the site installs a version of `@11ty/eleventy-plugin-rss` other than 3 (from `package-lock.json`, `node_modules` or `package.json`), as its output could differ. `brrrty init` records the version it saw on a `// RSS plugin: 3.1.0` line, and `build` and `doctor` warn (`config-stale`) when it changes.
- A feed's `input_path` is refused inside the configured includes or layouts folder, rather than inside `_includes` whatever the config says. The syntax highlighting plugin's grammar check and `brrrty serve`'s stylesheet-only reload use the configured folders too.
- `brrrty init` ports `addPlugin(pluginRss)` (the RSS plugin's default export, or `rssPlugin`) to `config.add_plugin("rss", #{ feed: false })` when the site installs version 3 of the plugin (from `package-lock.json`, the installed package or `package.json`). Version 2's `dateToRfc822` writes the time zone differently, so for version 2, or an unknown version, it stays a TODO that says why. `require("@11ty/eleventy-plugin-rss")` of version 3 gets a TODO saying 11ty stops there: the plugin is an ES module, so `require()` gives its namespace, which 11ty refuses.
- `brrrty init` ports `addLayoutAlias`, `dir.includes` and `dir.layouts` (and `setIncludesDirectory`, `setLayoutsDirectory`), now that builds read them. A plugin that sets a folder gets a TODO, as 11ty stops there.
- `dir.includes` and `dir.layouts` can name folders other than `_includes` inside the input folder, as in 11ty: includes and layouts are looked up there, the folders aren't built as pages (and `_includes` is, when it's no longer the includes folder), and `eleventy.directories` shows them. `config.add_layout_alias(name, file)` is 11ty's `addLayoutAlias`. Both were refused before. `dir.data` still has to be `_data`. The layouts-dir fixture is built by real 11ty and matches byte for byte.
- `brrrty init` reads a `/` inside a template literal's `${}` (`` `${s.replace(/x/g, "")}` ``, `` `${a / b}` ``) and non-ASCII characters inside a regular expression (`/[éà]/`). Each made it give up on the whole config before. A `/` it can't tell apart (a regular expression or a division) is still never guessed.
- `brrrty init` ports a CommonJS config that sets `module.exports.config = { ... }` after `module.exports = function ...`, as 11ty reads it. It gave up on the whole file, saying the file mixed `module.exports` with `export`. That message is now only for a file that really does.
- `config.add_plugin("rss", #{ feed: false })` adds the RSS plugin's filters without a feed: `dateToRfc3339`, `dateToRfc822`, `getNewestCollectionItemDate`, `absoluteUrl` and `htmlToAbsoluteUrls` in Nunjucks, and `htmlBaseUrl`, `addPathPrefixToFullUrl` and the `eleventyFeed*` filters everywhere. It is 11ty's `addPlugin(pluginRss)`, the plugin's default export, for a site with a feed template of its own. Before, the filters came only with a feed.

## 0.0.20 - 2026-11-18

- Brrrty formats locale dates (Liquid's `%c`, `%x` and `%X`, which use `toLocaleString()`) for en-US. Two things now get a TODO in front of the 11ty command, since init didn't carry them and carrying the locale wouldn't help:
  - an `LC_ALL`, `LC_MESSAGES` or `LANG` that doesn't make Node's default locale exactly en-US. That includes en_GB (`15/03/2024`), en_CA, en_AU and an empty value, which Node reads as `und` (`%B` gives `M03`);
  - a `NODE_PATH`.
- `brrrty build`, `doctor` and `serve` warn (`locale-differs`) when any of `LC_ALL`, `LC_MESSAGES` and `LANG` is set (empty counts) to something other than en_US, C or POSIX, since 11ty run there would format dates for it. `LC_TIME` and `LANGUAGE` don't set Node's default locale and are ignored.
- A script that runs 11ty gets a TODO when another step changes shell state that 11ty's step would inherit:
  - its folder: `cd` (other than to `.`), `pushd`, `popd`;
  - an environment variable that can change what 11ty writes, through `export`, `unset`, `declare`/`typeset`/`readonly`/`local`, a bare `NAME=value`, or `set -a`. Those variables are `TZ`, the locale (`LANG`, `LC_*`), `PATH`, `NODE_PATH`, `NODE_OPTIONS`, any variable the 11ty config reads through `process.env`, and any name computed at run time;
  - anything past reading: `source`, `.`, `exec`, `alias`, `shopt`, `hash -p`, a shell function, a command named by a variable, or an `eval` of any of these.

  Builtins that change nothing 11ty sees don't count: `set -e`, `umask`, `ulimit`, `trap`, or exporting a variable nothing reads. So does an 11ty step with `$(…)`, backticks or a `$VARIABLE` in it, and one run through `node` with an option other than a preload (`--env-file`, `--max-old-space-size`, `-C`). Other commands run in their own process and can't change 11ty's, so `sass … && eleventy`, `tailwindcss … && eleventy`, `node scripts/prep.js && eleventy` and the like are read as before. The same builtins on an earlier line of a CI job that runs 11ty, or a `working-directory:` other than `.`, get a TODO too. A JavaScript file that spawns 11ty is read only when:
  - it never writes `process.env`, calls `process.chdir`, or uses `fork`/`execArgv`;
  - each spawn's options are absent or an inline object with known keys: `stdio`, `encoding`, `shell: false`, or an `env` that only adds `ELEVENTY_*` to `...process.env`.

  A `.npmrc` `node-options` setting gets a TODO in a site that runs 11ty.
- `brrrty init` keeps a build script's `TZ` when it rewrites it, in `brrrty build` and in `brrrty serve`. It now rewrites a script with other commands beside 11ty too. It replaces only the 11ty step and keeps the rest in order, so `sass a b && eleventy` becomes `sass a b && brrrty build`. `"build": "TZ=Asia/Tokyo eleventy"` becomes `"TZ=Asia/Tokyo brrrty build"`, through `cross-env` when the original used it; `env TZ=…` is read too. Only `TZ` is carried, since Brrrty isn't Node. In 0.0.19 the `TZ` was dropped, so the dates on the pages could differ from 11ty's with no warning. A `TZ` that Brrrty's build doesn't get is a TODO: one in a deploy command, a CI job's `variables:` or `env:`, or a JavaScript spawn's `env:` (anything but `ELEVENTY_*` variables). A comparison run counts as one only when its Brrrty build has the same `TZ`.
- A preload runs code inside 11ty: `node -r`, `--require`, `--import`, `--loader`, `NODE_OPTIONS`, or `--require` in a JavaScript run list. It's now a TODO that names the file, except in a comparison run, which is never ported. So is a JavaScript spawn whose `cwd:` isn't the site's folder.
- A run of 11ty that only adds `--output` or `--dryrun` to the build's flags, such as `npm run build:11ty -- --output=_site-11ty` in CI to compare with Brrrty's output, is a comparison run. It's no longer a conflict, and it gets no TODO; before, it refused every page. This needs two things. The run must be in a CI file or a package.json script other than `build`; Netlify's and Vercel's commands are always the deploy build. The real build must also be Brrrty's: `"build": "brrrty build"`, a Brrrty build in the same CI job, or a Brrrty build in the same script (`brrrty build && eleventy --output=_site-11ty`). `brrrty init` decides this from `package.json` as it was before init set `build` to `brrrty build`. With Brrrty as the build, a comparison run's other flags are the ones 11ty builds with. Otherwise `--output` counts like any other flag. A CI-only 11ty build's `--output` (`public` for GitLab Pages) is ported. Two 11ty runs that differ only in their output, such as a `build: "eleventy"` script and a GitLab Pages job with `--output=public`, give a TODO that names both outputs and both places, and asks you to set `dir.output` to the one you deploy.
- A file a script runs that starts 11ty's command line (`execFileSync("node", ["node_modules/@11ty/eleventy/cmd.cjs", ...])`, `spawn("npx", ["@11ty/eleventy", ...])`, `execSync("npx @11ty/eleventy ...")`) no longer counts as using 11ty's JavaScript API. Its arguments are read from the file's string literals and handled like a script's, but only from an array passed straight to the call, or from a `const` array that is never changed afterwards. That includes an array inside a `const` list of objects that a loop spawns, such as `const tools = [{ cmd, args: [...] }]` with `spawnSync(tool.cmd, tool.args)`, but only when the list is looped over (or destructured into element names) and each element's `args` is passed whole as `spawnSync(tool.cmd, tool.args)`, or as `spawnSync(cmd, args)` with names the loop destructures. Any other use of the list or its `args` gets a TODO: an alias, a spread into a new array, `forEach`, or passing it to another function. Other properties, such as `tool.name` and `tool.times.push(...)`, may be read and written. A `const` argument array is likewise trusted only when every use passes it whole to a process call. A check such as `fs.existsSync("node_modules/.bin/eleventy")` isn't a spawn. An output folder set at run time (`` `--output=${OUT}` ``) is named that way in messages. When the program or the arguments come from anything else, the TODO says that the file starts 11ty's command line with arguments Brrrty couldn't read. That covers `path.join(...)`, an array that is pushed to, and a command joined with `+`.
- Messages name where the flags come from: `.gitlab-ci.yml, line 8 → ci/compare.mjs`, `package.json, scripts.build`, `netlify.toml, [build] command`. They no longer say "package.json's scripts" for flags package.json doesn't pass.
- A `// 11ty flags from package.json:` hash recorded by 0.0.19 stays valid: Brrrty also accepts the hash 0.0.19 would compute, so these changes raise no `config-stale` warning on their own.

## 0.0.19 - 2026-11-17

- `brrrty build` and `brrrty doctor` no longer treat a config `brrrty init` couldn't fully port as if it were ported. `init` now marks each statement it couldn't port with `// TODO(brrrty):`, and a config it couldn't port at all with `// TODO(brrrty-file):`. While one is left, every page is refused with `config-todo`, which names the lines, and nothing is written or copied; `doctor` lists it first, as a blocker of every page, and its verdict can't say the pages build. Before, Brrrty built with what was ported (11ty's default folders, when nothing was) and doctor said the pages would build, though an unported transform, Markdown library, template format or folder made them differ from 11ty's. Delete a marker once you've ported it, or decided it changes nothing Brrrty writes. A config written by an older `init` counts its `// TODO:` lines (with the `// See https://...` line under them) the same way.
- `brrrty init` records the 11ty config it read on a `// Ported from: eleventy.config.js sha256:...` line, and `build` and `doctor` warn (`config-stale`) when that file changes afterwards, giving the new hash to put there once the change is ported.
- `brrrty init` notes settings for 11ty's watcher and dev server (`addWatchTarget`, `setServerOptions`, `setQuietMode` and the like) as left out instead of as TODOs: they change nothing 11ty writes. One whose arguments run code is still a TODO, and so is an import or `require` of the site's own files (or a bare `import "x"`), whose code runs when 11ty loads the config.
- `brrrty init` reads the flags `package.json`'s build script passes to 11ty, which win over the config: `--input` (a folder) and `--output` become `dir.input` and `dir.output`, `--config=file.js` is the file ported, and `--pathprefix`, `--formats`, `--to`, `--dryrun`, `--incremental` and unknown arguments are TODOs that quote the script. It ignored them, so a site built with `eleventy --input=src` was built from the wrong folder with no warning.
- With an 11ty config next to a `brrrty.config.rhai` that has no `// Ported from:` line (one written by hand, or before the 11ty config was added), `build` and `doctor` warn (`config-unverified`) and give the line to add. `config-stale` also warns when 11ty would read another file than the one recorded (a rename to `.mjs`, or a new `.eleventy.js`), and the hash ignores line endings and a BOM.
- `brrrty init` reads the 11ty command however a script spells it: `npx eleventy`, `pnpm exec eleventy`, `yarn eleventy`, `bunx`, `npm exec`, `node .../@11ty/eleventy/cmd.cjs`, with redirections (`> log.txt`, `2>&1`) and subshells. A script that mentions 11ty in a way it can't read, and one that runs a file that imports `@11ty/eleventy`, gets a TODO naming the script instead of nothing. It records a hash of what the scripts pass to 11ty (`// 11ty flags from package.json:`), and `build` and `doctor` warn (`config-stale`) when that changes, when `--config` changes which file 11ty reads, or when 11ty reads no config file any more. `--config=` (no file) no longer warns that the default config is unverified, and a hand port of a config only `--config` names does. `bun run eleventy` is read; a file a script runs is found as Node finds it (`scripts/b` is `scripts/b.js`, a folder its `index`), run directly through its shebang, and followed through the site's own modules it loads, to see whether it uses 11ty's JavaScript API; and a site's own `build` script that doesn't run 11ty while `@11ty/eleventy` is a dependency is a TODO. Deploy configs are read the same way: `netlify.toml` `[build]` and `[context.production]` `command`, `vercel.json` `buildCommand`, GitHub Actions `run:` steps and GitLab CI `script:` lists; where they and the build script disagree on flags it is a TODO, and a change to any of them is `config-stale`. In CI files, a command continued on the next line and a quoted key are read, and any other line that mentions 11ty but isn't read as a command (an anchor, a `!reference`, a flow-style step) is a TODO naming the line; comments and `name:` lines don't count. Flag order no longer counts as a change, and an absolute `--config` path inside the site is that file. Once `@11ty/eleventy` is no longer a dependency and no 11ty config is left, the site has moved off 11ty and the checks say nothing.
- `brrrty doctor`'s text report shows each warning's help. `brrrty serve` shows a page naming `config-todo` while markers are left, instead of a bare 404. TODO markers match in any case and spacing (`// todo (brrrty):`), and after `//!`, `/*` or code.

## 0.0.18 - 2026-11-17

- A `config.add_*` or `config.ignores` call while pages render (from a filter, a collection or a global data function handed `config`) is ignored, as 11ty ignores it, and now comes with a warning (`config-late-call`), once for each place in the script that makes one.
- markdown-it renderer rules in Rhai. `config.amend_library("md", |md| ...)` is 11ty's `amendLibrary`, and its rules apply to every `.md` page and Markdown layout; `markdown_it(options)` makes an instance for data files and filters, rendered with `md.render(s)`. A rule is `md.renderer.rules.link_open = |tokens, idx, options, env, renderer| ...`, with tokens' `attr_get`, `attr_set`, `attr_join`, `attr_index`, `attr_push` and fields, `renderer.render_token`, `renderer.render_attrs` and `escape_html`; markdown-it's own rules (`md.renderer.rules.text`, `image`, ...) can be read and wrapped. Rules run for inline tokens, which Brrrty gives exactly as markdown-it does (checked against markdown-it 14.3.3 and 15.0.3 on generated inputs, with and without rules). A rule for a block token, reading `env` on 11ty's library, changing the token list or the options, or returning something that isn't a string is an error that names it, and a page whose rule fails is refused with `markdown-rule-failed`. `config.set_library` is an error that says it isn't ported. Rules can only be set while the config or a data file loads: changing one from a filter, a collection or a rule is an error, so output never depends on the order pages render in (an instance a filter makes for itself can still get rules). A token's type can't become a block type, and `md.render` takes only a string, as markdown-it's does. `render_token` follows markdown-it 14.3.3 on 11ty's library and 15.0.3 on `markdown_it()` instances.

## 0.0.17 - 2026-11-17

- `markdown(s, options)` in Rhai is `markdownIt({ html, linkify, typographer })` with `md.linkify.set({ fuzzyLink })`: `markdown(s, #{ linkify: true, typographer: true, fuzzy_link: true })`. Linkify is linkify-it 6.1.0, run on its own patterns, and the typographer is markdown-it 15's replacements and smart quotes; both match markdown-it on 40,000 generated inputs with each set of options. A paragraph with a run of 1,000 or more characters and no space (with linkify), and a quote right next to an image whose label can't be found in the source (with the typographer), are errors instead of guesses. Unknown options are errors.
- Markdown links normalize as markdown-it's do: a host outside ASCII is punycoded (`[x](http://é.com)` links to `http://xn--9ca.com`), an autolink's text is decoded (`<http://x.y/%C3%A9>` shows `http://x.y/é`), and a URL is parsed with mdurl first (`HTTP://~:8080` gives `HTTP://:8080~`). Brrrty only percent-encoded them.
- Markdown emphasis next to a symbol follows markdown-it: `_a_😀` is `<em>a</em>😀`, in 11ty's Markdown and in `markdown()`. Each instance uses its own markdown-it's Unicode tables (uc.micro 2.1.0 for 11ty's 14.3.3, 3.0.0 for 15).
- Code spans follow each markdown-it version's rule: in ``[a`b`c` `` the first two backticks are a code span, as in markdown-it. A backslash before a space leaves the space to the line break after it, so `a\` then a space at the end of a line gives `a\` and a soft break.
- Strikethrough follows markdown-it with three or more `~` in a row: `~~a~~~` is `<s>a</s>~` and `a ~~~~---~~` is `a ~~<s>---</s>`. Emphasis or strikethrough across a CRLF line break inside a list item or a blockquote no longer panics in a debug build (it refused the page with `markdown-render-failed`).
- Emphasis and strikethrough are paired as markdown-it pairs them (its delimiter list, `balance_pairs`, and post-processing). The port's own matching left some markers literal: `*Set `DEBUG` in settings_* then _restart_.` now has `<em>restart</em>`, and `*b~~*~~x~~` has `<s>x</s>`.
- In 11ty's Markdown, link URLs encode an IPv6 host's brackets, as markdown-it 14.3.3 does (`[x](http://[::1]:8080/)` links to `http://%5B::1%5D:8080/`); `markdown()` keeps them, as 15 does.
- Image `alt` text is markdown-it's: entities, escapes, line breaks, autolinks and inline HTML count, and code spans count in 15 but not in 11ty's 14.3.3 (`![Output of `ls -la`](a.png)` has `alt="Output of "` on an 11ty page). An image's label is parsed as its own text, as markdown-it does.
- A `<pre>`, `<script>`, `<style>`, `<textarea>` or comment in a list item keeps everything up to its closing tag across a blank line, as in markdown-it; Brrrty ended it at the blank line and wrote the rest as paragraphs.
- In a tight list item, a fence, an indented code block or an HTML block right after the item's text follows it with no line break, as markdown-it writes it. A last line of only spaces with no newline after it is ignored, as markdown-it ignores it.
- Tables follow markdown-it's `table` rule: a one-column table (`| Name |` then `---`), a header with an escaped `\|`, and the lines that end a table.
- `markdown(s, options)` with `linkify` or `typographer` no longer refuses a tight list item that holds a block (a fence, a heading, a quote).
- Markdown that Brrrty's parser is known to read differently from markdown-it is refused (an 11ty page with `markdown-render-failed`, a `markdown()` call with an error) instead of written: a reference definition whose destination ends in `\`, a list marker alone on a blockquote's lazy line, a table right after a blockquote's paragraph, a code span or inline HTML across an indented lazy line in a blockquote, and a tab after a blockquote's `>` where the parser counts its columns differently (in HTML blocks, fenced and indented code, and nested list items). The checks look at the parsed blocks, so code blocks, HTML blocks and link titles are never refused. PORTING.md lists them.
- In 11ty's Markdown, inline HTML follows markdown-it 14.3.3: `<!-->`, `<!--->` and a comment with `--` inside are HTML, and after a comment, processing instruction, declaration or CDATA section that is never closed, no more are taken in the same paragraph. A fence or HTML block that runs to the end of a file with no final newline no longer gets one added.

## 0.0.16 - 2026-11-17

- In `brrrty.config.rhai`, a constant number inside `${...}` prints as JavaScript prints it, as a variable already did: `${10.0}` and `const PER_PAGE = 10.0; `${PER_PAGE}`` give `10`, not `10.0`, and `${1e21}` gives `1e+21`. Rhai's optimizer folded constants into the string with Rhai's own number formatting; it is now off for config and data scripts.
- Rhai scripts get JavaScript's number formatting and string order, each checked against Node: `to_fixed(n, digits)` is V8's `toFixed`, rounding the number's exact value with ties away from zero (`to_fixed(1.005, 2)` is `"1.00"`, `to_fixed(2.5, 0)` is `"3"`); `to_locale_string(n)` is `toLocaleString('en-US')` (`1,234.568`); `locale_compare(a, b)` is `localeCompare` with the `en-US` locale. Other locales and options are refused by name, and so are Han characters, which Node sorts by radical and stroke count.
- Rhai scripts can build local dates as `new Date(y, m, d, h, mi, s, ms)` does: `date(2026, 4, 10)`, with `get_full_year()`, `get_month()`, `get_date()`, `get_day()`, `get_hours()`, `get_minutes()`, `get_seconds()`, `get_milliseconds()`, `get_timezone_offset()` and `to_iso_string()`.
- `random()` in a Rhai script is an error that explains why: a random value can never match 11ty's output. `config.add_nondeterministic_filter(name)` stays the way to stand in for a filter that shuffles.
- In Nunjucks templates, a number's `toLocaleString()` and a string's `localeCompare()` run as in Node with the `en-US` locale; another locale or options refuse the page.
- With no locale argument, `toLocaleString()` and `localeCompare()` (and `to_locale_string`, `locale_compare`) run only when Node's default locale would be `en-US`: the first of `LC_ALL`, `LC_MESSAGES` and `LANG` that is one Node maps to `en-US` (`en_US`, `C` or `POSIX`, with any codeset and no `@modifier`), or none is set. Otherwise they refuse, naming the variable.
- Local time uses the tz database Node 26 ships (2026b), built into Brrrty, instead of the computer's: with newer data on the machine (2026c makes Alberta UTC-6 from November 2026), local dates in a changed zone were an hour off. Luxon's `luxon_format` uses the same data, so zones with daylight saving work after 2099 instead of being refused.
- The local zone is found as Node's ICU finds it: `TZ`, else where `/etc/localtime` links to, else (a copied `/etc/localtime`, as in many Docker images) the zone file under `/usr/share/zoneinfo` with the same bytes, else UTC when there is none. A `TZ` that names no zone in the bundled data (a typo, a trailing space, a POSIX rule), a broken link, or a copy that matches no zone file stops the build with `tz-invalid`, where Node would quietly use UTC or guess.
- `String(n)` now prints the even digits when a number is exactly halfway between two shortest forms, as V8 does: `9302184022144.5625` prints `9302184022144.562`, not `...563`. Numbers in templates and Rhai print this way too.
- Local dates past the year 250,000 or before -250,000 use the time zone's offset (they used UTC's), so their hours and days match Node out to the end of JavaScript's date range.

## 0.0.15 - 2026-11-17

- Data files and the config can read files in the project: `read_text(path)` is `fs.readFileSync(path, 'utf8')`, `read_json(path)` is `JSON.parse` of it, `read_dir(path)` and `read_dir(path, #{ recursive: true })` are `fs.readdirSync` in Node's order, `file_exists(path)` is `fs.existsSync`, and `parse_csv(text, options)` is csv-parse 7.0.3's `parse`, quirks and error messages included, for the options `columns`, `delimiter`, `bom`, `trim`, `ltrim`, `rtrim`, `skip_empty_lines` and `relax_column_count`. Other csv-parse options are refused by name.
- Paths are relative to the project folder and can't leave it: an absolute path and a `..` are refused, and every path is opened through a handle on the project folder one component at a time (cap-std), so a symlink that leads outside is refused even if it is swapped in mid-build. Recursive listings enter symlinked folders as Node 26 does, refusing one that leads outside or loops. Only regular files are read (a FIFO is refused, not waited on), a file over 16 MiB is refused unread, and nothing writes.
- `brrrty serve` rebuilds when a file a script read changes, appears or goes away, including outside the input folder and under `node_modules`, when a folder a script listed gains or loses a file, and when a symlink on the way to a read is retargeted.
## 0.0.14 - 2026-11-17

- `brrrty doctor` lists everything that keeps pages from building, without writing anything. A build stops each page at its first problem; doctor keeps going and lists them all: every filter that a page's template, its layouts, the includes they name literally, its `permalink` and its `eleventyComputed` use that isn't defined (in every branch), every JavaScript data file they read, a page's own problem that a layout Brrrty can't render hid, and template languages Brrrty doesn't run. Problems are grouped by cause, with the pages and templates each one refuses, every file and line, and a fix. A page refused only because it shows the content of a refused page is listed under that page's blockers ("also blocks N pages that use its content"). A cause that stops a template's pagination before it makes its pages comes first, and every count that includes such a template says "at least". Unknown tags (shortcodes) are listed one per file, as the build reports them. The verdict reads `N of M pages will build; K blockers, grouped below.` `--json` prints the same as one object. Exit status 0 when every page builds, 1 when something is refused, 2 for usage errors.
- `brrrty doctor --verify` also builds the site with the project's own 11ty (`node_modules/@11ty/eleventy`) and with Brrrty, in the system temp folder, at one frozen time (`SOURCE_DATE_EPOCH`, or now), and compares every file with `brrrty-compat`. It prints the byte-identical, different, missing and extra counts, the first diffs, both timings and a line to paste: `Your site is byte-compatible on Brrrty: 2,272 files, 0.89 s vs 2.39 s`. It runs the site's JavaScript through 11ty, so it says so first, asks on a terminal and needs `--yes` off one. When Node or 11ty is missing, it says how to install it. Ctrl-C or SIGTERM stops 11ty and everything it started, removes the temporary folders and exits 130 or 143.

## 0.0.13 - 2026-11-17

- `brrrty init` sets up an existing 11ty site in one step: `npx brrrty init`. It adds `brrrty` to `devDependencies` at its own version and sets the `build` and `start` scripts to `brrrty build` and `brrrty serve`. Scripts that are just an 11ty command (`eleventy` or `npx @11ty/eleventy`, with flags) are kept as `build:11ty` and `start:11ty`; any other script is left alone, with a note saying what to change, down to which step of a script like `npm run css && eleventy` to swap. The rest of `package.json` keeps its indentation, line endings, key order and byte order mark, and the edit is checked to change nothing else.
- `brrrty init` also writes `brrrty.config.rhai` from `eleventy.config.js` (`.mjs`, `.cjs` or `.eleventy.js`), reading it without running it. Folders, `markdownTemplateEngine` and `htmlTemplateEngine`, passthrough copies and ignores with literal paths, and the syntax highlighting and RSS feed plugins with literal options are ported. Every other statement gets a `// TODO:` that quotes the JavaScript with its line numbers and links to the docs, and so does anything it can't be sure runs as written (code after a `return`, a name declared twice); a file it can't be sure of becomes a single TODO and no setting is ported: one that exports twice, has `return` before a line break, passes the config object to code it can't port (a helper, an `if`, a loop), or has a `/` that could be read as either a regular expression or division. It reads only regular files inside the site's folder, up to 1 MiB. It lists JavaScript data files that still need a `.rhai` port, and prints the next steps. It never overwrites `brrrty.config.rhai`, writes only `package.json` and `brrrty.config.rhai` in the site's folder (each atomically, and never through a symlink that leads outside it), and doesn't run `npm install`.
- `brrrty init` shows its changes as a diff and asks before writing. `--yes` skips asking, `--dry-run` writes nothing, and without a terminal to ask in it writes nothing unless given `--yes`. `--dir` points it at another folder. A folder that isn't an 11ty site exits with status 2.
- A bare `brrrty` in an 11ty site without `brrrty.config.rhai` prints a one-line hint to run `npx brrrty init` before building as before.

## 0.0.12 - 2026-11-17

- npm releases are published with npm trusted publishing: the release workflow proves its identity to npm through GitHub's OIDC token, so no npm token is stored in the repository.

## 0.0.11 - 2026-11-17

- With the syntax highlighting plugin, a page highlighted in a language that another page could change (a `rust` fence, say) is no longer refused because of `{% highlight %}` text that no template language reads. The check that runs before the build used to count such tags in every file, and treated any file mentioning `njk` as Nunjucks, so a Markdown changelog quoting `{% highlight js 1,3 %}` in inline code, with `markdownTemplateEngine: false`, refused every `rust` page. It now decides what reads each file the way the build does (its extension, its front matter's `templateEngineOverride`, and `markdownTemplateEngine` and `htmlTemplateEngine`, `false` included) and counts a tag only where Liquid or Nunjucks reads it and the plugin gives that language the tag. Where that can't be known before the build (data that could set the override, a file a template could include, from an include tag or a `{% liquid %}` tag's statements (nested ones too), or name as its layout, data files and `_includes`), it still counts the tag, so a page that 11ty would highlight differently is never written.
- A `{% highlight %}` tag with a line break after `{%` or inside its arguments, and a `highlight` statement in a `{% liquid %}` tag, count in that check too, as 11ty runs them. It used to be missed, and when the page with it was refused before reaching it, a page after it could be written with a grammar 11ty had changed.
- `date: Last Modified` is the file's change time (`ctime`), as in 11ty, not its modification time. They differ after anything that sets the modification time back or leaves it alone while changing the file's metadata, such as `touch -m`, a restore that keeps times, or `chmod`.
- When a `_data` file fails, its error now prints before the problems of the pages it stops, which say to fix the error "reported above". Before, a page whose path sorted before the data file (`src/About.md` before `src/_data/site.json`) printed first.
- The build summary says `Wrote 1 file` and `copied 1 file`, not `1 files`.

## 0.0.10 - 2026-11-17

- Brrrty is on npm: `npm install --save-dev brrrty`, then `brrrty build` in your scripts. The `brrrty` package is a small launcher that runs a prebuilt binary from `@brrrty/darwin-arm64`, `@brrrty/darwin-x64`, `@brrrty/linux-arm64-musl` or `@brrrty/linux-x64-musl`, whichever npm installed for the platform. No install scripts and no Rust toolchain needed. The Linux binaries are static, so they run on Alpine and glibc distributions alike. Arguments, output and exit codes pass through unchanged, and Ctrl-C under `npm run` or `npx` stops `brrrty serve` cleanly with exit 0. Ctrl-\\ and every other terminating signal Node can catch are passed on too, and `brrrty serve` stops cleanly by itself if the launcher is killed outright, so it never stays behind holding its port.
- Each release attaches binaries for those four platforms, with SHA-256 sums, to its GitHub release.
- Every npm package and release tarball carries NOTICE, with the copyright and license notices of the projects Brrrty ports code and data from, next to LICENSE.
- On Linux, a page without a `date` is dated by its file's creation time whatever the C library, as 11ty does. The static musl build used to fall back to the modification time, so a page edited after it was created got a different date (and a different place in date-sorted collections) than in 11ty. Where the creation time is missing, Brrrty now does what 11ty does there too: a file system that doesn't record it dates the page (and `date: Last Modified`) by the build time, and a system where `statx` is unavailable uses the file's change time.

## 0.0.9 - 2026-11-17

- A build into an empty or new output folder is about 20% faster on macOS. On APFS, many threads creating files under the same folders fight over folder locks, so pages and passthrough files are now written by 4 threads of their own, and passthrough files are copied in parallel on every system. Passthrough copies whose destinations overlap (a file and a folder mapped to one path, or names that differ only by case or Unicode normalization on macOS) still run one at a time in walk order, so the output and the problems reported are the same as before.
- Passthrough copies keep their source's access and modification times on every system, as 11ty's copy does, so rsync and other deploy tools that compare times no longer re-upload every passthrough file after a build on Linux. On macOS, copies already kept them. Rendered pages get the time they are written, as in 11ty.

## 0.0.8 - 2026-11-17

`brrrty serve`:

- `brrrty serve` builds the site, serves it, and rebuilds on every change, as `eleventy --serve` does. It takes `--port` (8080, moving up to 10 ports on when it is taken), `--host` (`localhost`), `--input`, `--output`, `--passthrough`, `--quiet` and `--strict`. It prints `Server at <url>`, `File changed: <path>` and `Watching…` as 11ty does.
- Live reload: pages get a script that patches in an edit to the page's own template, swaps an edited stylesheet, and reloads for anything else, and logs build errors in the browser console, as 11ty's dev server does.
- The output folder is kept up to date after every build, from the build's own list of what it wrote, so an unchanged file is never read again. Passthrough sources reached through a symlink are copied again on every edit. Builds are made in `<output>/.brrrty-serve/`, which is never served and is removed on exit; `brrrty build` removes one a killed session left behind.
- A running session holds a lock on `<output>/.brrrty-serve/` (an OS file lock, with its process id in the file). `brrrty build` into the same output folder leaves it alone and prints a `serve-staging-in-use` note, and a second `brrrty serve` there refuses to start. The OS releases the lock when the process ends, so a killed session's folder is still cleaned up.
- When no build ever fills the output folder (the first build failed, as under `--strict`), a folder the session created is removed on exit, as 11ty leaves none.
- Ctrl-C stops cleanly and exits 0, with the last good build in the output folder and the port released. A second Ctrl-C quits at once. SIGTERM stops the same way and then ends by the signal.
- `eleventy.env.runMode` is `"serve"` while serving.

Where `brrrty serve` differs from `eleventy --serve`:

- It listens on `localhost` only, unless `--host` says otherwise, and on that address answers only requests whose `Host` names this machine.
- It never serves a file outside the output folder: `..` in any encoding and symlinks that point outside get a 404, and malformed URLs a 400.
- A build with errors in some pages is still served, and its pages that built are written to the output folder, as `brrrty build` writes them. A page whose template has an error keeps the version last served (the rebuild says how many were kept), and the error shows in the browser console; a page that never built is a 404. A first build with errors keeps the server running. `--strict` serves no build with an error and exits with status 1 when the first build has one, as 11ty does.
- Any change under the input folder, a deleted file included, starts a rebuild.
- The live-reload socket refuses pages from other sites.
- Paths under `/.brrrty/` (`reload-client.js`, `morphdom.js`, `live`) are reserved while serving, as `/.11ty/` is in 11ty.
- `--quiet` prints only the `Server at` line, errors and warnings; 11ty's also prints the `Wrote` line, `Watching…` and changed files.
- An added file is reported as `File changed:` (11ty: `File added:`), and a changed file outside the project folder by its full path. When the port is taken, the `Server at` line adds `(port N was in use)`.
- `setServerOptions` and `serverPassthroughCopyBehavior` have no equivalent.

Building Brrrty now needs Rust 1.89 or later.

## 0.0.7 - 2026-11-17

Nunjucks:

- `.njk` templates are built, with a Nunjucks 3.2.4 engine configured as 11ty 3.1.8 configures it: autoescaping on, `_includes` then the project folder as include roots, and `./` names relative to the including template. This replaces the refusal for `.njk` files.
- Pages, layouts and includes can be Nunjucks, in any mix with Liquid and Markdown: a `.md` page in an `.njk` layout, and the reverse. An include of any file, such as `.js` or `.css`, is rendered as Nunjucks, as in 11ty; one without tags comes out byte for byte. Permalinks and computed data in `.njk` pages are Nunjucks, and `markdownTemplateEngine` and `htmlTemplateEngine` can be `"njk"`.
- Expressions follow JavaScript: truthiness, `==` and `===`, `+` on strings and numbers, how `undefined` and `null` print, and the string, array, number and date methods a template calls. `if`, `for` (with `else`, `loop` and objects), `set`, `macro`, `call` and `caller`, `import` and `from`, `include` (with `ignore missing`), `extends`, `block` and `super()`, `raw`, `verbatim`, `filter` and `switch` work, with whitespace control (`{%-`, `-%}`).
- Every Nunjucks built-in filter, 11ty's filters, the RSS plugin's filters and the config's Rhai filters run in Nunjucks. A `SafeString` stays safe through filters and macros as it does in Nunjucks.
- Regular expression literals (`r/.../gi`) work with `replace`, `replaceAll`, `split`, `test`, the `replace` filter and printing. They match as JavaScript's do, with the same rules as `regex_replace` in scripts.
- What Brrrty can't reproduce exactly is refused with the reason, never approximated: a method with no exact emulation, `random`, a `sort` or `dictsort` whose order would depend on V8's sort, async filters and tags, 11ty's `setAsync`, `getBundle` and `getBundleFileUrl`, printing a function (Nunjucks prints its JavaScript source), the syntax highlighting plugin's Nunjucks `{% highlight %}` shortcode, a `SafeString` passed to a config (Rhai) filter or to an RSS filter that every engine has (JavaScript would pass an object, not a string), options to `slug` and `slugify`, and a time zone argument to `dateToRfc822`.
- The engine has the Liquid engine's safety limits: nesting depth, loop and output size, and a parser that never backtracks. A crash in it refuses the page instead of stopping the build.
- A render may run 3,000,000 loop iterations in all, across nested loops, includes and macros, so nested loops are stopped in seconds.
- A filter that lists a collection item's properties (`urlencode`, `dictsort`, `list`, `dump`) is refused, as `for k, v in item` is: 11ty prints its `template` object and content there. Counting or testing the names in `collections` (`length`, `in`, `dictsort`) is refused when the site has an 11ty config that may add collections.

Config:

- `git_head()` gives the commit `git rev-parse HEAD` prints, for a config or data script that ports `execSync("git rev-parse HEAD")`. It reads the repository's files (`HEAD`, loose refs, `packed-refs`, and a linked worktree's `.git` file and `commondir`) from the project folder up, and starts no process. Outside a repository it is an error, which `try`/`catch` can turn into a default.
- A script filter that lists the names in `collections` (`keys()`, `len()`, `contains()`, `for k in`) under an 11ty config, or changes a collection item, is refused.
- `map`, `filter` and `reduce` with an anonymous function run about twice as fast, and `regex_split` with a pattern without groups is faster.
- The regular expression matcher behind `regex_replace`, `regex_split` and `regex_test` moved to `brrrty-jsregex`, where Nunjucks uses it too.

CLI:

- `brrrty build 2>&1 | head -1` no longer aborts with exit code 134 when the pipe closes: printing stops and the build's own exit code stands.

Syntax highlighting:

- Markdown front matter inside a fence is written highlighted as YAML when a page 11ty renders before it loaded YAML, and refused, as before, when none does. Brrrty replays the order 11ty renders pages' content in.
- The scan for languages that change grammars counts a Nunjucks `{% highlight %}` whose argument isn't one string, and any `{% highlight` whose arguments start on the next line, as any language.

## 0.0.6 - 2026-11-17

Syntax highlighting:

- Brrrty now highlights code the way `@11ty/eleventy-plugin-syntaxhighlight` does. Fenced code blocks in Markdown, the `{% highlight %}` Liquid tag and the plugin's options (`lineSeparator`, `errorOnInvalidLanguage`, `alwaysWrapLineHighlights`, `preAttributes`, `codeAttributes`, `trim`, `languages`, `templateFormats`) give the same HTML, byte for byte. `config.add_plugin("syntaxhighlight")` takes them as a map. This replaces the refusal for pages with a fenced code block or a `{% highlight %}` tag.
- It is a port of Prism 1.30.0 itself: the grammars' 464 distinct regular expressions are translated to Rust regular expressions that match as JavaScript's do, and Prism's tokenizer, hooks and line highlighting (`` ```js/1-2,4 ``, `{% highlight js 1,3 %}`) and `diff-` languages run as they do in Node.
- Brrrty has the grammars of 28 of Prism's 297 languages, the ones the test sites use: `bash` (`sh`, `shell`), `c`, `clike`, `css`, `diff`, `go`, `ini`, `javascript` (`js`), `json` (`webmanifest`), `jsx`, `less`, `liquid`, `lua`, `markdown` (`md`), `markup` (`html`, `xml`, `svg`, `mathml`, `ssml`, `atom`, `rss`), `markup-templating`, `nginx`, `perl`, `php`, `python` (`py`), `r`, `ruby` (`rb`), `rust`, `sql`, `toml`, `typescript` (`ts`), `vim` and `yaml` (`yml`), plus Prism's `plain` (`plaintext`, `txt`).
- A name that isn't a Prism language or alias, such as `conf`, `zsh`, `console`, `terraform` or `JS`, is written as the plugin writes it: the code as it is, with a `language-x` class. So is `text`. With `errorOnInvalidLanguage`, such a name other than `text` fails the page with `syntax-highlight-failed`, where 11ty stops the build.
- Highlighting is never approximated. A page whose highlighting Brrrty can't reproduce exactly is refused with the reason in a `syntax-highlight-unsupported` problem:
  - a fence or `{% highlight %}` in one of the other 269 Prism languages, such as `java`, `kotlin`, `swift`, `cpp`, `csharp`, `scss`, `graphql`, `docker` or `shell-session`, or `njk`, which the plugin highlights as `django`;
  - a page highlighting with a grammar that a language on another page changes. In 11ty, loading `regex`, `css-extras`, `js-extras`, `js-templates`, `jsdoc`, `javadoclike`, `phpdoc` or `php-extras` (among 21 such languages) changes the grammars of `javascript`, `css`, `php`, `markup` and what is built on them for every page rendered after. Brrrty scans every file under the input folder before it builds, Nunjucks pages and pages it refuses for other reasons included, and refuses the pages those grammars would highlight, naming the file and line that loads the language. A language that reaches the highlighter only as pages render, such as a fence built from data, is caught too: every page renders before any is written, and if one meets such a language the build is redone refusing what it changes. The list comes from Prism's `components.json` and from loading each language in Node;
  - a pattern that would backtrack more than a budget allows (on hostile input, reaching the budget can take a few seconds), and Markdown with a fenced block or front matter inside a fence, which 11ty highlights differently depending on the order it rendered pages in.

  `syntax-highlight-failed` is for where the plugin itself throws, in a fence or a `{% highlight %}` tag.
- Fixed: with the `code` rule off, Markdown still stops treating lines indented 4 or more spaces as continuing a list item, as markdown-it does.
- Building is faster for pages with code in languages with long keyword lists, such as SQL: translating a case-insensitive pattern no longer reads Prism's whole case table for every letter.

## 0.0.5 - 2026-11-16

Config written in Rhai:

- `brrrty.config.rhai` at the project root is Brrrty's version of `eleventy.config.js`. When it exists, Brrrty reads it and ignores the JavaScript config. It sets `dir`, passthrough copy, `ignores`, global data, filters, collections and plugins. `PORTING.md` in `brrrty-config` shows how to port a JavaScript config, call by call.
- Filters (`config.add_filter`) get their arguments the way 11ty passes them to a JavaScript filter, keyword arguments included. A filter that fails refuses only the page that used it, where 11ty stops the build.
- Collections (`config.add_collection`) get 11ty's collection API: `get_all`, `get_all_sorted`, `get_filtered_by_tag`, `get_filtered_by_tags` and `get_filtered_by_glob`, with 11ty's glob matching. Items are read-only.
- Helpers for what JavaScript does differently from Rhai: `object()` keeps keys in the order they were added, `truthy`, `js_string`, `js_concat`, `js_div`, `js_round`, `js_sort`, `js_sort_by`, `json_stringify`, and arrays get JavaScript's `sort`, `reverse` and `slice`. Sorting runs V8's own TimSort, so even a comparator that isn't a consistent ordering, such as `|a, b| a.date > b.date`, gives the order Node gives, at any length. `regex_replace`, `regex_split` and `regex_test` take JavaScript patterns.
- `luxon_format(date, format, zone)` formats dates as Luxon does, and `markdown(s)` and `markdown_inline(s)` render as `markdownIt()` does.
- Data files can be Rhai scripts: `_data/name.rhai`, `page.11tydata.rhai` and `folder.11tydata.rhai`. A script's last expression, or its `fn data(global)`, is the data. A `.rhai` file replaces a JavaScript data file of the same name, with a note saying so.
- Two global data files for one key (`a.json` and `a.rhai`) merge, as in 11ty.
- `config.add_plugin("rss", #{ ... })` is 11ty's RSS feed plugin: Atom, RSS and JSON feeds, with its filters for Liquid.
- `config.add_plugin("syntaxhighlight")` marks a site that uses 11ty's syntax highlighting plugin. Brrrty can't highlight yet, so pages with a fenced code block that names a language, or a `{% highlight %}` tag, are refused instead of written without highlighting.
- `SOURCE_DATE_EPOCH` sets the time for Rhai's `now()` and for Liquid's `'now'` and `'today'`.
- Scripts are limited in operations, time, call depth and size (what `object()`s hold included), and can't capture variables in closures or read the real clock through Rhai's `timestamp()`, so a script can't hang the build or give different output from one run to the next. Errors point at the script's file, line and column.
- A filter written in Rhai that would be given a Liquid `nil`, `null`, `empty`, `blank` or `forloop` refuses its page: 11ty passes LiquidJS's own objects for those, and no script value acts the same.

Regular expressions in scripts accept only what means the same in JavaScript and Rust. Text with emoji or other characters outside the BMP works with patterns where no match can stop between the two halves of such a character, such as `(<([^>]+)>)` or `\s+`. A pattern that could, or a repeated group that can match nothing, such as `(a*)?`, is refused with the reason.

A Markdown render that crashes refuses its page with `markdown-render-failed` instead of stopping the build. A crash while running a script is a problem too: `config-error` at the config's top level, `data-rhai-error` in a data file, and a refused page in a filter or collection.

A feed whose HTML nests elements more than 2000 deep is refused with `feed-failed`, where it used to crash Brrrty (11ty's posthtml runs out of stack a little deeper and stops the build).

Fenced code blocks whose language is only characters JavaScript's `trim` keeps, such as U+0085, count as naming a language, as in markdown-it.

New errors:

- `config-syntax`, `config-error`, `config-invalid`, `config-limit`, `config-unreadable` and `config-unsupported`: a problem in `brrrty.config.rhai`, with its line and column.
- `data-rhai-syntax`, `data-rhai-error` and `data-rhai-limit`: a problem in a `.rhai` data file. Only the pages that use its data are refused.
- `data-rhai-shadows-js` (a note): a `.rhai` data file replaces a JavaScript one.
- `syntax-highlight-unsupported`: a page needs syntax highlighting.
- `feed-failed` and `feed-unsupported`: a feed that can't be built, or one Brrrty doesn't support yet, such as an unknown option or a feed path that is also a file.
- `passthrough-unsupported`: a passthrough copy Brrrty can't do yet, such as a glob.
- `source-date-epoch-invalid`: `SOURCE_DATE_EPOCH` isn't a whole number of seconds.
- `markdown-render-failed`: Markdown rendering crashed on a page.

## 0.0.4 - 2026-11-16

Data, permalinks, pagination and collections:

- JSON data files in `_data` load as 11ty loads them, including folders of data files and symbolic links. JavaScript data files (`.js`, `.cjs`, `.mjs`) don't run yet: only the pages that use their data are refused.
- Template and directory data files (`page.json`, `page.11tydata.json`, `folder/folder.json` and the like) apply to their pages, and the whole data cascade merges deeply in 11ty's order: global data, layouts, data files, then front matter.
- `eleventyComputed` values are rendered in 11ty's dependency order.
- Permalinks can be Liquid templates, and `permalink` can be computed.
- `pagination` works over lists and objects, with `size`, `alias`, `reverse`, `filter`, `resolve: values` and `generatePageOnEmptyData`. Any `size` 11ty accepts works, such as `'3'` or `[2]`.
- `collections` are built from `tags`, with `collections.all`, `eleventyExcludeFromCollections` and `addAllPagesToCollections`, in 11ty's order, including the order `eleventyImport.collections` sets. Pages can paginate a collection.
- `templateContent` and `content` of collection items work, including pages that read each other's content, rendered in the order 11ty renders them.
- Nunjucks templates and pages under a Nunjucks layout are collection items. Their own pages aren't written yet, but pages that list them build.
- Front matter YAML reads values the way 11ty's YAML loader does: dates, `0123` as 123, `.inf`, and numbers too large for JavaScript stay strings.
- A file named like its folder (`posts/posts.md`) is written as the folder's `index.html`, as in 11ty.
- A `date` left empty, `""`, `0` or `false` counts as no date, as in 11ty: the page takes the date in its path, or its file's date. `Last Modified` and `Created` match in any case.
- `json` and `inspect` of collection items stop at once with a problem, as 11ty does, instead of working through every item first.

Where 11ty stops the whole build, Brrrty refuses only the page or data file at fault and builds the rest: a bad data file, pagination over missing data, two pages with one permalink, a `templateContent` circle, or a computed data loop. A page whose date Brrrty can't read is refused with the pages that read a collection it is in; other collections still work.

Front matter whose YAML aliases (`*name`) expand to more than a million values is refused as `front-matter-invalid`, at the alias that goes over, instead of taking the build down.

New errors:

- `data-file-invalid`: a data file that can't be read or parsed.
- `data-js-unsupported`: a page uses data from a JavaScript data file, which Brrrty can't run yet. Pages that don't use it still build.
- `computed-cycle` and `computed-unsupported`: computed values that depend on each other in a loop, or a computed key Brrrty can't set yet, such as `layout`.
- `pagination-invalid` and `pagination-unsupported`: pagination 11ty can't build, or that Brrrty can't follow yet.
- `content-cycle` and `content-unavailable`: a page reads `templateContent` in a circle, or content that 11ty wouldn't have rendered yet.
- `tags-invalid`: `tags` that are neither a string nor a list.
- `permalink-unsupported`: `permalinkBypassOutputDir`, which would write outside the output folder.

Removed:

- The `permalink-templated` error. Templated permalinks now render.

## 0.0.3 - 2026-11-15

Liquid templates and layouts:

- `.liquid`, `.md` and `.html` pages render through Liquid, as 11ty does by default. `.md` pages then go through Markdown. The Liquid engine matches LiquidJS as 11ty configures it, filters included, plus 11ty's `slug`, `slugify`, `url` and `log`.
- `{% include %}` and `{% render %}` find files in `_includes`, then in the input folder. A name can't lead outside those folders, through `..`, an absolute path or a symbolic link.
- The front matter `layout` key works: layouts are looked up in `_includes` with 11ty's extension order, can have their own `layout`, and their front matter merges under the page's. `.md` layouts run Markdown too.
- Pages get 11ty's `page`, `eleventy` and `pkg` data, and `templateEngineOverride` is honored.
- Markdown is rendered by a port of markdown-it, configured like 11ty's.
- Dates print in the machine's local time zone, as in 11ty, and `TZ` is honored. Set `TZ` to get the same output on every machine.

New errors:

- `liquid-syntax`, `liquid-unknown-filter`, `liquid-render` and `liquid-limit`: a Liquid problem, reported in the file it comes from (the page, a layout or an include) at that file's line and column. The rest of the site still builds.
- `layout-missing`, `layout-cycle`, `layout-invalid` and `layout-unsupported`: a layout that can't be found, a chain of layouts that loops (reported once, naming every layout in the loop), a layout that isn't a template file, and a Nunjucks or JavaScript layout.
- `data-unsupported`: a page uses something Brrrty doesn't read yet, such as `_data` files, template and directory data files, or `collections`. The page is not written, instead of being written without that data.
- `data-reserved`: data sets a name 11ty sets itself, such as `content` or `page.url`.
- `template-engine-override-invalid` and `template-engine-unsupported`: a `templateEngineOverride` that isn't valid, or that names Nunjucks.

Removed:

- The `template-syntax-unsupported` error. Template syntax in `.md` and `.html` pages now renders.

## 0.0.2 - 2026-11-15

Behavior change:

- Ignore files now follow 11ty's rules. Each line in `.gitignore`, `.eleventyignore` and `<input>/.eleventyignore` is a path from that file's own folder, not a gitignore pattern that matches at any depth. So a root `.gitignore` line `drafts` ignores `./drafts` but not `src/drafts`. A new `ignore-line-anchored` warning points at lines that would have matched under the old rules, with the full path to write instead.

Changes:

- `<input>/.eleventyignore` is now read.
- Symlinked files and folders in the input folder are followed and built at the link's path.
- Page dates and slugs come from the whole path, like 11ty: a date in a folder name counts, and `index` takes its slug from its folder. An impossible path date like `2026-13-45` is a `date-invalid` error for that page, and the rest of the site still builds.
- Permalinks with no file extension are allowed when the page sets `eleventyAllowMissingExtension` to a truthy value, and for `_redirects`, `.htaccess` and `_headers`.
- Two passthrough sources that copy to the same output file are now a `passthrough-collision` error.
- An input folder outside the project root, through `--input ../x` or a symlink, now builds and honors its `.eleventyignore`.
- Problem paths are shown relative to the project root.

New warnings:

- `ignore-line-anchored`: an ignore line matches nothing where it is anchored, but would have matched pages as a gitignore pattern.
- `ignore-line-invalid`: an ignore line is not a valid pattern, so it is skipped and the build goes on.
- `template-plugin-only`: files such as `.webc`, `.pug` or `.mdx` are skipped because they are templates only when a plugin adds them.
- `symlink-loop` and `symlink-broken`: a link that points back into its own folder, or at a missing file, is skipped.

## 0.0.1 - 2026-11-15

First release: builds plain Markdown and HTML sites the way 11ty does. Templates coming next.
