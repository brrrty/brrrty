module.exports = {
  data: {
    slug: Buffer.from("link"),
    permalink: (data) => `/${data.slug.toString()}/`,
    eleventyComputed: { size: (data) => data.slug.length },
  },
  render: ({ slug, size }) => `${slug.length} ${size}`,
};
