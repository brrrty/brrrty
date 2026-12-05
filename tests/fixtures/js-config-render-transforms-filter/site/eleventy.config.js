import { IdAttributePlugin } from "@11ty/eleventy";
import pluginRss from "@11ty/eleventy-plugin-rss";

export default function (eleventyConfig) {
  eleventyConfig.addPlugin(IdAttributePlugin);
  eleventyConfig.addPlugin(pluginRss);
  eleventyConfig.addTransform("mark", function (content) {
    return this.page.outputPath.endsWith(".html") ? content + "<!--" + this.page.url + "-->" : content;
  });
  return { dir: { input: "src" } };
}
