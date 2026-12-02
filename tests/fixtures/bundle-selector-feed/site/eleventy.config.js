import { feedPlugin } from "@11ty/eleventy-plugin-rss";

export default function (eleventyConfig) {
  eleventyConfig.addBundle("css", { bundleHtmlContentFromSelector: "style", toFileDirectory: "bundle" });
  eleventyConfig.addBundle("js");
  eleventyConfig.addBundle("mjs", { toFileDirectory: "bundle" });
  eleventyConfig.addPlugin(feedPlugin, {
    type: "atom",
    outputPath: "/feed.xml",
    collection: { name: "posts" },
    metadata: {
      language: "en",
      title: "Blog",
      subtitle: "Notes",
      base: "https://example.com/blog/",
      author: { name: "A. Writer" },
    },
  });
  return { dir: { input: "src" } };
}
