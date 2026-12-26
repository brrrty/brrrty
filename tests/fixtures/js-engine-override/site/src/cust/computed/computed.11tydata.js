module.exports = {
  templateEngineOverride: "md",
  eleventyComputed: { layout: () => "base.njk", permalink: (d) => (d.title ? "/by-function/" : undefined), shout: (d) => d.title.toUpperCase() },
};
