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

  // statsSync was removed in eleventy-img 7.0: statsOnly reports the files without writing them.
  eleventyConfig.addAsyncShortcode("imageCount", async function (src) {
    let stats = await Image(path.join("src", src), {
      widths: [32, "auto"],
      formats: ["webp", "auto"],
      outputDir: path.join(eleventyConfig.directories.output, "img/"),
      urlPath: "/img/",
      statsOnly: true,
    });
    return String(stats.webp.length + stats.png.length);
  });
  eleventyConfig.addAsyncFilter("imageUrls", async function (src) {
    let stats = await Image(path.join("src", src), {
      widths: [32],
      formats: ["webp"],
      outputDir: path.join(eleventyConfig.directories.output, "img/"),
      urlPath: "/img/",
      statsOnly: true,
    });
    return stats.webp.map((f) => f.url).join(",");
  });

  return { dir: { input: "src" } };
}
