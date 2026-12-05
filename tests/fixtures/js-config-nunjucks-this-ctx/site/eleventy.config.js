module.exports = function (eleventyConfig) {
  eleventyConfig.addShortcode("v", function (k) {
    return k + "=" + String(this.ctx[k]);
  });
  eleventyConfig.addPairedShortcode("pv", function (body, k) {
    return body + "@" + k + "=" + String(this.ctx[k]);
  });
  eleventyConfig.addFilter("fv", function (s, k) {
    return s + ":" + k + "=" + String(this.getVariables()[k]) + "/" + String(this.ctx[k]);
  });
  return { dir: { input: "src" } };
};
