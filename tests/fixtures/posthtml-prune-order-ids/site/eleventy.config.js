import { IdAttributePlugin } from "@11ty/eleventy";

export default function (eleventyConfig) {
  eleventyConfig.addBundle("css");
  // Added before the IdAttributePlugin, both at priority 0: records the empty <style> and
  // whether the h1 has an id yet.
  eleventyConfig.htmlTransformer.addPosthtmlPlugin("html", () => (tree) => {
    let styles = 0, ids = 0;
    tree.match({ tag: "style" }, (node) => { styles++; return node; });
    tree.match({ tag: "h1" }, (node) => { if (node.attrs && node.attrs.id) ids++; return node; });
    tree.match({ tag: "body" }, (node) => { node.content.push(`styles-seen:${styles} ids-seen:${ids}`); return node; });
    return tree;
  });
  eleventyConfig.addPlugin(IdAttributePlugin);
  return { dir: { input: "src" } };
}
