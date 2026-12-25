module.exports = {
  data: {
    slug: Buffer.from("link"),
    permalink: (data) => `/${data.slug.toString()}/`,
  },
  render: ({ slug }) => `${slug.length}`,
};
