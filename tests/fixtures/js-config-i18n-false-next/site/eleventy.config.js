import { EleventyI18nPlugin } from "@11ty/eleventy";
export default function (c) {
  c.addPlugin(EleventyI18nPlugin, { defaultLanguage: "en", errorMode: "allow-fallback" });
  c.addFilter("j", (v) => JSON.stringify(v === undefined ? "undef" : v));
  return { dir: { input: "src" } };
}
