// Reads `ctx` for a function whose own source doesn't name it (brrrty#1200).
const read = (self, k) => k + "=" + String(self.ctx[k]);
module.exports = function (eleventyConfig) {
  eleventyConfig.addShortcode("hv", function (k) {
    return read(this, k);
  });
  eleventyConfig.addPairedShortcode("hpv", function (body, k) {
    return body + "@" + read(this, k);
  });
  eleventyConfig.addFilter("hfv", function (s, k) {
    return s + ":" + read(this, k);
  });
  eleventyConfig.addShortcode("bv", function (k) {
    return k + "=" + String(this["c" + "tx"][k]);
  });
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
