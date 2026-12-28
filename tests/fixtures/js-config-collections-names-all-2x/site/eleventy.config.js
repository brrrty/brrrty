module.exports = function (c) {
  c.addCollection("newest", (api) => api.getFilteredByGlob("**/posts/*.md").reverse());
  // 11ty makes this one twice: the second time, the pages of tag.njk are in the collections too.
  c.addCollection("all", (api) => {
    const posts = api.getFilteredByGlob("**/posts/*.md");
    posts.forEach((p, i) => {
      p.data.prevPost = posts[i - 1];
      p.data.nextPost = posts[i + 1];
    });
    return posts.reverse();
  });
};
