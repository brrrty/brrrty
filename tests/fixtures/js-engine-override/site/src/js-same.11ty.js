module.exports = { data: { title: "J1", layout: "base.njk", templateEngineOverride: "11ty.js" }, render: (d) => `*${d.title}* {{ title }}` };
