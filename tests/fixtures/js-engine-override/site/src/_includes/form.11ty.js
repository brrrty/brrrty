module.exports = {
  data: { layout: "base.njk", templateEngineOverride: "11ty.js,md" },
  render: (d) => `<main>${d.content}</main>`,
};
