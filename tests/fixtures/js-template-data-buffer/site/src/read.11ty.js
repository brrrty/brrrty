const fs = require("node:fs");
const path = require("node:path");

module.exports = class {
  async data() {
    const css = await fs.promises.readFile(path.join(__dirname, "style.txt"));
    return { css, nested: { again: css, bytes: Buffer.from([0, 255, 128]) }, list: [css] };
  }

  render({ css, nested, list }) {
    return [
      Buffer.isBuffer(css),
      css.length,
      css,
      nested.again === css,
      list[0] === css,
      nested.bytes.toString("base64"),
    ].join("\n");
  }
};
