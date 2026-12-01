import { IdAttributePlugin } from "@11ty/eleventy";
import { feedPlugin } from "@11ty/eleventy-plugin-rss";

export default function (eleventyConfig) {
  eleventyConfig.addPlugin(IdAttributePlugin);
  eleventyConfig.htmlTransformer.addPosthtmlPlugin("html", () => (tree) => {
    tree.match({ tag: "img" }, (node) => {
      node.attrs = { ...node.attrs, loading: "lazy" };
      return node;
    });
    return tree;
  });
  eleventyConfig.addTransform("mark", function (content) {
    return this.page.outputPath.endsWith(".html") ? content + "<!--" + this.page.url + "-->" : content;
  });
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
