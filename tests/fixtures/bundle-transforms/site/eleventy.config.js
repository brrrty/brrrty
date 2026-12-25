export default function (eleventyConfig) {
  eleventyConfig.addBundle("css", {
    toFileDirectory: "assets",
    transforms: [
      async function (content) {
        await new Promise((resolve) => setTimeout(resolve, 5));
        const buckets = Array.isArray(this.buckets) ? `[${this.buckets.join("+")}]` : this.buckets;
        return `/* ${this.type} ${this.page.url} ${buckets} */\n${content}`;
      },
      function (content) {
        return content.replace(/red/g, "blue");
      },
    ],
  });
  eleventyConfig.addBundle("js", { transforms: [(content) => content || undefined] });
}
