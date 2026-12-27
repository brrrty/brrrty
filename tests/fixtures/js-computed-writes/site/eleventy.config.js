module.exports = function (c) {
  // Every page adds itself to each post's `backlinks`, and to the `mentions` of the pages it
  // names, found in `collections.all`.
  c.addGlobalData("eleventyComputed.outbound", () => async (data) => {
    for (const p of data.collections.post ?? []) {
      p.data.backlinks ??= [];
      if (!p.data.backlinks.includes(data.page.url)) p.data.backlinks.push(data.page.url);
    }
    const out = [];
    for (const to of data.linksTo ?? []) {
      const found = (data.collections.all ?? []).find((p) => p.url === to);
      if (!found) continue;
      if (!found.data.mentions) found.data.mentions = [];
      if (found.data.mentions.findIndex((m) => m.url === data.page.url) === -1) {
        found.data.mentions.push({ url: data.page.url, title: data.title });
      }
      out.push(to);
    }
    return out;
  });
  return { dir: { input: "src" } };
};
