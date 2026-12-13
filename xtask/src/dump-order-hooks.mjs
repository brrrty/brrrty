// Module hook for dump-order.cjs: 11ty's `Sortable.add` also appends the
// item's input path and date to ORDER_OUT.
export async function load(url, context, nextLoad) {
  const result = await nextLoad(url, context);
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
