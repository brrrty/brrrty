module.exports = (c) => {
  c.addFilter("longest", (posts) => {
    for (const p of posts) p.size = p.data.title.length;
    let best = posts[0];
    for (const p of posts) if (p.size > best.size) best = p;
    return best.data.title;
  });
  c.addFilter("titles", (posts) => posts.map((p) => p.data.title).join());
  return { dir: { input: "src" } };
};
