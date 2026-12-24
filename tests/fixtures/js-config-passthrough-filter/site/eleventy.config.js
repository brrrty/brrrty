module.exports = function (eleventyConfig) {
  // A folder mapped to the output root: brace list, then a negation.
  eleventyConfig.addPassthroughCopy({ "src/media": "/" }, { filter: ["**/*.{jpg,txt}", "!**/draft*"] });
  // One string; `*` stays in the folder it starts in.
  eleventyConfig.addPassthroughCopy("src/assets", { filter: "*.css" });
  // A single file is filtered by an empty relative path.
  eleventyConfig.addPassthroughCopy("src/single.txt", { filter: "**/*.txt" });
  eleventyConfig.addPassthroughCopy("src/all.txt", { filter: "**" });
  // The later call for a path replaces the earlier one.
  eleventyConfig.addPassthroughCopy("src/twice", { filter: "*.a" });
  eleventyConfig.addPassthroughCopy("src/twice", { filter: "*.b" });
  // A glob entry is filtered file by file.
  eleventyConfig.addPassthroughCopy("src/g/*.dat", { filter: "**/*.dat" });
  eleventyConfig.addPassthroughCopy("src/g/*.txt", { filter: "**" });
  // Dot files match; negation only removes what earlier patterns added.
  eleventyConfig.addPassthroughCopy("src/dots", { filter: "**/*.txt" });
  eleventyConfig.addPassthroughCopy("src/neg", { filter: ["!**/x.txt", "**/*.txt"] });
  eleventyConfig.addPassthroughCopy("src/both", { filter: ["[ab].??", "c/**", "lit.txt"] });
  return { dir: { input: "src" } };
};
