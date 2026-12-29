module.exports = (c) => {
  c.addPlugin(c.resolvePlugin("@11ty/eleventy/html-base-plugin"));
  c.addTransform("page", function (content) {
    return content + `<!--${this.page.url} ${this.page.inputPath}-->`;
  });
  c.addTransform("context", async function (content, outputPath) {
    return content.replace("<p>", "<p class=\"t\">") + `<!--${this.url} ${this.inputPath} ${this.outputPath === outputPath} ${outputPath.split("/").pop()} ${typeof this.baseHref} ${this.baseHref}-->`;
  });
  return { dir: { input: "src" } };
};
