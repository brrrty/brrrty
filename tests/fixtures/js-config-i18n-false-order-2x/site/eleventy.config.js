const { EleventyI18nPlugin } = require("@11ty/eleventy");
module.exports = function (c) {
  c.addPlugin(EleventyI18nPlugin, { defaultLanguage: "en", errorMode: "allow-fallback" });
  c.addFilter("j", (v) => JSON.stringify(v === undefined ? "undef" : v));
  return { dir: { input: "src" } };
};
