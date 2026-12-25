module.exports = {
  data: {
    pagination: { data: "items", size: 1, alias: "item" },
    items: ["a", "b"],
    head: Buffer.from("head"),
    permalink: (data) => `/paged/${data.pagination.pageNumber}/`,
  },
  render(data) {
    return `${Buffer.isBuffer(data.head)} ${data.head} ${data.item}`;
  },
};
