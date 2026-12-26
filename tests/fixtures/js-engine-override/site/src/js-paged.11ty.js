module.exports = {
  data: { items: ["a", "b"], pagination: { data: "items", size: 1 }, layout: "base.njk", templateEngineOverride: "11ty.js,md" },
  async render(d) { return `- ${d.pagination.items[0]} ${d.page.url} ${this.page.url}`; },
};
