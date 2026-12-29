// Tags that write to an object in the page's data, given by its dotted path.
const tag = (change) => () => ({
  parse(token) {
    [this.path, this.key, this.value] = token.args.split(" ");
  },
  render(ctx) {
    change(ctx.getSync(this.path.split(".")), this.key, this.value);
    return "";
  },
});

module.exports = function (eleventyConfig) {
  eleventyConfig.addLiquidTag("put", tag((object, key, value) => (object[key] = value)));
  eleventyConfig.addLiquidTag("put_new", tag((object, key, value) => (object[key] = { in: [value] })));
  eleventyConfig.addLiquidTag("remove", tag((object, key) => delete object[key]));

  // Renders its body with the object as the innermost scope.
  eleventyConfig.addLiquidTag("with", (liquid) => ({
    parse(token, rest) {
      this.path = token.args.trim();
      this.body = [];
      const stream = liquid.parser
        .parseStream(rest)
        .on("template", (t) => this.body.push(t))
        .on("tag:endwith", () => stream.stop());
      stream.start();
    },
    *render(ctx, emitter) {
      ctx.push(ctx.getSync(this.path.split(".")));
      yield this.liquid.renderer.renderTemplates(this.body, ctx, emitter);
      ctx.pop();
    },
  }));
  // Sets a variable in the innermost scope, where `assign` sets it in the outermost.
  eleventyConfig.addLiquidTag("local", () => ({
    parse(token) {
      [this.key, this.value] = token.args.split(" ");
    },
    render(ctx) {
      ctx.scopes[ctx.scopes.length - 1][this.key] = this.value;
      return "";
    },
  }));

  return { dir: { input: "src" } };
};
