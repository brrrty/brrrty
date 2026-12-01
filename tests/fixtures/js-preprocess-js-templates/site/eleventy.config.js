module.exports = (c) => {
  c.addPreprocessor("p", "*", function (data, content) {
    if (data.probe) data.title = typeof content + ":" + (content && typeof content.render);
    if (data.empty && !content) return false;
    if (data.swap) return "swapped text";
  });
  return { dir: { input: "src" } };
};
