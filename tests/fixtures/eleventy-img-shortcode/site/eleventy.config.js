import Image from "@11ty/eleventy-img";
import path from "node:path";

export default function (eleventyConfig) {
  eleventyConfig.addAsyncShortcode("image", async function (src, alt, sizes) {
    let input = path.join("src", src);
    let metadata = await Image(input, {
      widths: [32, "auto"],
      formats: ["webp", "auto"],
      outputDir: path.join(eleventyConfig.directories.output, "img/"),
      urlPath: "/img/",
    });
    return Image.generateHTML(metadata, { alt, sizes: sizes || "100vw" });
  });

  // Image.statsSync reports the files without waiting for them to be written.
  eleventyConfig.addShortcode("imageCount", function (src) {
    let stats = Image.statsSync(path.join("src", src), {
      widths: [32, "auto"],
      formats: ["webp", "auto"],
      outputDir: path.join(eleventyConfig.directories.output, "img/"),
      urlPath: "/img/",
    });
    return String(stats.webp.length + stats.png.length);
  });
  eleventyConfig.addFilter("imageUrls", function (src) {
    let stats = Image.statsSync(path.join("src", src), {
      widths: [32],
      formats: ["webp"],
      outputDir: path.join(eleventyConfig.directories.output, "img/"),
      urlPath: "/img/",
    });
    return stats.webp.map((f) => f.url).join(",");
  });

  return { dir: { input: "src" } };
}
