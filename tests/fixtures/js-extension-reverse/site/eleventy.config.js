// A page or layout of the `tt` extension names what it does with the data.
const titles = (list) => list.map((p) => p.data.title).join();
const does = {
  reads: (d) => titles(d.collections.post),
  reverses: (d) => titles(d.collections.post.reverse()),
  reversesLate: async (d) => {
    await new Promise((resolve) => setTimeout(resolve, 5));
    return titles(d.collections.post.reverse());
  },
  readsAround: (d) => {
    const before = titles(d.collections.post);
    d.collections.post.reverse();
    return `${before} ${titles(d.collections.post)}`;
  },
  ranks: (d) => titles(d.collections.post.sort((a, b) => a.data.rank - b.data.rank)),
  feed: (d) => d.collections.post.reverse().map((p) => `${p.data.title}:${p.content.trim()}`).join(),
  numbers: (d) => d.nums.list.reverse().join(),
  layout: (d) => `<b>${titles(d.collections.post.reverse())}</b>${d.content}`,
  plain: (d) => `<i>${d.title}</i>${d.content}`,
};

module.exports = function (eleventyConfig) {
  eleventyConfig.addTemplateFormats("tt");
  eleventyConfig.addExtension("tt", { compile: (source) => does[source.trim()] });
  eleventyConfig.addFilter("titles", titles);
  return { dir: { input: "src" } };
};
