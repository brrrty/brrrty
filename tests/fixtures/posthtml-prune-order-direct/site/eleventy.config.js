export default function (eleventyConfig) {
  eleventyConfig.addBundle("css");
  // Records whether an empty <style> is still in the tree when this plugin runs.
  eleventyConfig.htmlTransformer.addPosthtmlPlugin("html", () => (tree) => {
    let styles = 0;
    tree.match({ tag: "style" }, (node) => { styles++; return node; });
    tree.match({ tag: "body" }, (node) => { node.content.push(`styles-seen:${styles}`); return node; });
    return tree;
  });
  return { dir: { input: "src" } };
}
