module.exports = function (eleventyConfig) {
  // Each gets `url` as the page had it, and `urlStem` of what the one before gave.
  eleventyConfig.addUrlTransform((page) => {
    if (page.url.endsWith(".html")) {
      return page.url.slice(0, -1 * ".html".length);
    }
  });
  eleventyConfig.addUrlTransform(({ url, urlStem }) => {
    if (url.startsWith("/docs/")) return `${urlStem}!${url}`;
    if (url === "/nothing/") return null;
    if (url === "/empty/") return "";
    if (url === "/again/") return "/moved/index.html";
  });
  eleventyConfig.addHandlebarsHelper("rev", (x) => x);
  eleventyConfig.addHandlebarsShortcode("one", () => "");
  eleventyConfig.addPairedHandlebarsShortcode("two", (x) => x);
  return { dir: { input: "src" } };
};
