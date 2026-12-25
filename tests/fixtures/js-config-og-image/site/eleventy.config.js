import fs from "node:fs";
import ogImage from "eleventy-plugin-og-image";

export default function (eleventyConfig) {
  const font = (weight) => ({
    name: "Silkscreen",
    data: fs.readFileSync(`node_modules/@fontsource/silkscreen/files/silkscreen-latin-${weight}-normal.woff`),
    weight,
    style: "normal",
  });
  eleventyConfig.addPlugin(ogImage, {
    satoriOptions: { width: 300, height: 160, fonts: [font(400), font(700)] },
  });

  // Each of these is used inside an image's template, which 11ty itself renders.
  eleventyConfig.addFilter("shout", (s) => `${String(s).toUpperCase()}!`);
  eleventyConfig.addAsyncFilter("later", async (s) => `${s} later`);
  eleventyConfig.addShortcode("dot", (color) => `<div style="display:flex;width:20px;height:20px;background:${color}"></div>`);
  eleventyConfig.addAsyncShortcode("where", async function () {
    return this.page.url;
  });
  eleventyConfig.addAsyncShortcode("svg", async function (file) {
    const svg = await fs.promises.readFile(this.eleventy.directories.input + file, "base64");
    return `data:image/svg+xml;base64,${svg}`;
  });
  eleventyConfig.addPairedShortcode("box", (content, color) => `<div style="display:flex;color:${color}">${content}</div>`);
  eleventyConfig.addNunjucksGlobal("brand", "Garden");
  eleventyConfig.setNunjucksEnvironmentOptions({ trimBlocks: true, lstripBlocks: true });
  // A plugin of the config's own, whose names have a prefix.
  eleventyConfig.namespace("my_", () => {
    eleventyConfig.addPlugin((c) => c.addFilter("quote", (s) => `(${s})`));
  });

  return { dir: { input: "src" }, markdownTemplateEngine: "njk", htmlTemplateEngine: "njk" };
}
