class Stamp { constructor(ms){this.ms=ms;} valueOf(){return this.ms;} toString(){return "stamp";} }
module.exports = function (eleventyConfig) {
  eleventyConfig.addFilter("stamp", (ms) => new Stamp(ms));
  eleventyConfig.addFilter("toDate", (s) => new Date(s));
  eleventyConfig.addFilter("iso", (d) => d.toISOString());
  return { dir: { input: "src" } };
};
