module.exports = (c) => {
  c.addTransform("t", function (content, outputPath) {
    return content + `T this.page=${this.page && this.page.outputPath} arg=${outputPath} this=${this.outputPath}\n`;
  });
  c.addFilter("keynames", (o) => Object.keys(o).join(","));
  return { dir: { input: "src" } };
};
