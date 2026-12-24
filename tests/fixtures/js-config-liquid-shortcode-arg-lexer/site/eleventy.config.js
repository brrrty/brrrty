export default function (eleventyConfig) {
  eleventyConfig.addShortcode("one", (p) => String(p));
  eleventyConfig.addShortcode("all", (...a) => a.map((x) => String(x)).join("|"));
  return { dir: { input: "src" } };
}
