module.exports = class {
  data() { return { title: "J2", templateEngineOverride: "11ty.js,md", permalink: "/js-{{ title }}/index.html" }; }
  render(d) { return `# ${d.title} {{ title }}\n\n*${this.page.url}* ${this.slugify("A b")}`; }
};
