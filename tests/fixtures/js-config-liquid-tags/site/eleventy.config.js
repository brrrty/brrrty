const { Tokenizer, assert, evalToken, toPromise } = require("liquidjs");

module.exports = function (eleventyConfig) {
  // Writes the same text every time.
  eleventyConfig.addLiquidTag("rule", () => ({
    render: () => "<hr class=\"rule\">",
  }));

  // {% box kind %} ... {% endbox %}: parses its body itself.
  eleventyConfig.addLiquidTag("box", (liquid) => ({
    parse(token, remaining) {
      this.kind = token.args;
      this.body = [];
      while (remaining.length) {
        const next = remaining.shift();
        if (next.name === "endbox") return;
        this.body.push(liquid.parser.parseToken(next, remaining));
      }
      throw new Error(`${token.getText()} is not closed`);
    },
    *render(ctx, emitter) {
      const kind = yield this.liquid.evalValue(this.kind, ctx);
      emitter.write(`<div class="${kind}">`);
      yield this.liquid.renderer.renderTemplates(this.body, ctx, emitter);
      emitter.write("</div>");
    },
  }));

  // {% set_local name = expression | filters %}
  eleventyConfig.addLiquidTag("set_local", () => ({
    parse(token) {
      const tokenizer = new Tokenizer(token.args, this.liquid.options.operators);
      this.key = tokenizer.readIdentifier().content;
      tokenizer.skipBlank();
      assert(tokenizer.peek() === "=", () => `illegal token ${token.getText()}`);
      tokenizer.advance();
      this.value = tokenizer.remaining();
    },
    render(ctx) {
      ctx.scopes[ctx.scopes.length - 1][this.key] = this.liquid.evalValueSync(this.value, ctx);
    },
  }));

  // {% part name, object %}: renders a partial with the object's keys as variables.
  eleventyConfig.addLiquidTag("part", () => ({
    parse(token) {
      const tokenizer = new Tokenizer(token.args, this.liquid.options.operators);
      this.file = tokenizer.readValue();
      tokenizer.skipBlank();
      tokenizer.advance();
      this.object = tokenizer.readValue();
    },
    async render(ctx) {
      const file = await toPromise(evalToken(this.file, ctx));
      const object = await toPromise(evalToken(this.object, ctx));
      if (!object) return;
      ctx.push(object);
      try {
        return await this.liquid.render(await this.liquid.parseFile(file), ctx);
      } finally {
        ctx.pop();
      }
    },
  }));

  eleventyConfig.addFilter("shout", (s) => String(s).toUpperCase());
  eleventyConfig.addFilter("where_am_i", function () {
    return this.page.url;
  });
  eleventyConfig.addShortcode("badge", function (text, n) {
    return `<b data-page="${this.page.fileSlug}">${text}:${typeof n}:${n}</b>`;
  });
  eleventyConfig.addPairedShortcode("quiet", (body, note) => `<small title="${note}">${body}</small>`);

  return { dir: { input: "src" } };
};
