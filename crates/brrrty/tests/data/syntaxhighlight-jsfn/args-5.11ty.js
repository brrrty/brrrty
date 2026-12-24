module.exports = class {
  render() {
    const code = "  let a = 1;\r\nlet b;\nlet c;\n  ";
    return [
      this.highlight("js", code),
      this.highlight("js", code, "0", "1"),
      this.highlight("js", code, "", "1"),
      this.highlight("js", code, 0, 1),
      this.highlight("js", code, "1-2", undefined, "0"),
      this.highlight("js", code, ["0", "2"]),
      this.highlight("js", code, "0 1 2"),
      this.highlight("text", "<b> & </b>"),
      this.highlight("nope", "<b> & </b>"),
      this.highlight("diff-js", "+let a;\n-let b;"),
      this.highlight("njk", "{{ a }}"),
      typeof this.highlight,
    ].join("\n----\n");
  }
};
