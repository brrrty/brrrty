// Tags that write to the top level of the page's data, which its layouts then get.
const tag = (change) => () => ({
  parse(token) {
    [this.key, this.value] = token.args.split(" ");
  },
  render(ctx) {
    change(ctx.environments, this.key, this.value);
    return "";
  },
});

module.exports = function (eleventyConfig) {
  eleventyConfig.addLiquidTag("put", tag((data, key, value) => (data[key] = value)));
  eleventyConfig.addLiquidTag("put_list", tag((data, key, value) => (data[key] = [value, { deep: value }])));
  eleventyConfig.addLiquidTag("put_undefined", tag((data, key) => (data[key] = undefined)));
  eleventyConfig.addLiquidTag("remove", tag((data, key) => delete data[key]));
  eleventyConfig.addLiquidTag("hi", () => ({ render: () => "HI" }));

  return { dir: { input: "src" } };
};
