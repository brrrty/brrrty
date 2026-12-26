module.exports = function (c) {
  c.addGlobalData("stamp", () => "S1");
  c.addShortcode("style", async function (name) {
    await null;
    return name + ":" + this.ctx.environments.stamp + ":" + this.ctx.environments.title + ":" + this.page.url;
  });
  c.addPairedShortcode("wrap", function (content) {
    return "[" + this.ctx.environments.title + "|" + content + "]";
  });
  c.addShortcode("vars", function (name) {
    const ctx = this.ctx;
    return [typeof ctx.environments[name], typeof ctx.get([name]), ctx.get([name]), Object.hasOwn(ctx.getAll(), name)].join(",");
  });
  c.addShortcode("has", function () {
    const e = this.ctx.environments;
    return ["title", "stamp", "page", "eleventy", "content", "collections", "layout", "a", "x"].filter((k) => e[k] !== undefined).join(",");
  });
  c.addFilter("ctxType", function (v) {
    return typeof this.ctx;
  });
  return { dir: { input: "src", output: "_site" } };
};
