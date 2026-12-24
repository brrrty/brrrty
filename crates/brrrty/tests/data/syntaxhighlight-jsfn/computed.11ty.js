module.exports = {
  data: { eleventyComputed: { shown: function () { return this.highlight("css", "a{}"); } } },
  render: (d) => d.shown,
};
