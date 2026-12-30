module.exports = (c) => {
  c.addFilter("later", async (s) => s + "!");
  c.addAsyncShortcode("asc", async (s) => "(" + s + ")");
  c.addPairedAsyncShortcode("pasc", async (b) => "{" + b + "}");
  c.addPairedShortcode("wrap", (b) => "{" + b + "}");
  c.addShortcode("plain", (s) => "<" + s + ">");
  return { dir: { input: "src" } };
};
