module.exports = function (c) {
  // Adds each page to the `backlinks` of the pages its source names as [[slug]].
  const links = async (data) => {
    const all = data.collections.all;
    const me = all.find((p) => p.url === data.page.url);
    if (!me) return [];
    const { content } = await me.template.read();
    const out = [];
    for (const [, slug] of content.matchAll(/\[\[(.+?)\]\]/g)) {
      const to = all.find((p) => p.fileSlug === slug);
      await null;
      if (!to) continue;
      if (!to.data.backlinks) to.data.backlinks = [];
      if (to.data.backlinks.findIndex((b) => b.url === me.url) === -1) {
        to.data.backlinks.push({ url: me.url, title: me.data.title });
      }
      out.push({ slug, page: to });
    }
    return out;
  };
  c.addGlobalData("eleventyComputed.outbound", () => links);
  return { dir: { input: "src" } };
};
