module.exports = {
  getStats(posts) {
    let n = 0;
    posts.forEach((p) => {
      p.wordCount = p.templateContent.split(/\s+/).length;
      n += p.wordCount;
    });
    return { n, first: posts[0].wordCount };
  },
  one(posts) {
    let n = 0;
    posts.forEach((p) => {
      p.wordCount = 1;
      n += p.wordCount;
    });
    return n;
  },
};
