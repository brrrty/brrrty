// Module hook for dump-order.cjs: 11ty's `Sortable.add` also appends the
// item's input path and date to ORDER_OUT.
export async function load(url, context, nextLoad) {
  const result = await nextLoad(url, context);
  if (/\/@11ty\/eleventy\/src\/TemplateCollection\.js$/.test(url) && result.source != null) {
    // A getFilteredByGlob call with several globs also logs its result: the
    // count, then every item's input path and the date it sorted by.
    const src = String(result.source);
    const m = "this._dirty = false;";
    if (!src.includes(m) || src.includes("__orderFs")) return result;
    return {
      ...result,
      source:
        'import __orderFs from "node:fs";\n' +
        src.replace(
          m,
          m +
            ' if (globs.length > 1 && process.env.ORDER_OUT) { __orderFs.appendFileSync(process.env.ORDER_OUT, "#glob " + globs.length + " globs, " + filtered.length + " items\\n" + filtered.map((i) => "#glob\\t" + i.inputPath + "\\t" + (i.date instanceof Date ? i.date.getTime() : "") + "\\t" + (i.data && i.data.page && i.data.page.date instanceof Date ? i.data.page.date.getTime() : "")).join("\\n") + "\\n"); }',
        ),
    };
  }
  if (!/\/@11ty\/eleventy\/src\/Util\/Objects\/Sortable\.js$/.test(url) || result.source == null) {
    return result;
  }
  const source = String(result.source);
  const marker = "this.items.push(item);";
  if (!source.includes(marker) || source.includes("__orderFs")) {
    return result;
  }
  const patched =
    'import __orderFs from "node:fs";\n' +
    source.replace(
      marker,
      marker +
        ' if (item && item.inputPath && process.env.ORDER_OUT) { __orderFs.appendFileSync(process.env.ORDER_OUT, item.inputPath + "\\t" + (item.date instanceof Date ? item.date.getTime() : "") + "\\n"); }',
    );
  return { ...result, source: patched };
}
