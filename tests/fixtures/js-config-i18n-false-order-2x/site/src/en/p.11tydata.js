module.exports = { items: [1, 2, 3], permalink: (d) => d.pagination.pageNumber === 0 || d.pagination.pageNumber === 2 ? false : "/en/two/" };
