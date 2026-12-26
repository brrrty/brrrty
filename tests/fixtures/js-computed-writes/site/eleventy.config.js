module.exports = function (c) {
  // Every page adds itself to each post's `backlinks`.
  c.addGlobalData("eleventyComputed.links", () => (data) => {
    for (const p of data.collections.post ?? []) {
      p.data.backlinks ??= [];
      if (!p.data.backlinks.includes(data.page.url)) p.data.backlinks.push(data.page.url);
    }
    return [];
  });
  // A page adds itself to the `mentions` of the pages it names, found in `collections.all`.
  c.addGlobalData("eleventyComputed.outbound", () => async (data) => {
    const out = [];
    for (const to of data.linksTo ?? []) {
      const found = (data.collections.all ?? []).find((p) => p.url === to);
      if (!found) continue;
      found.data.mentions ??= [];
      if (!found.data.mentions.some((m) => m.url === data.page.url)) {
        found.data.mentions.push({ url: data.page.url, title: data.title });
      }
      out.push(to);
    }
    return out;
  });
  return { dir: { input: "src" } };
};
