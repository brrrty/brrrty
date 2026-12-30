const S = Symbol("s");
const R = Symbol.for("r");
const o = { a: 1, in: { b: 2 } };
// As eleventy-img does: each result has a hidden property, and all share an object in it.
const shared = { src: "first" };
const image = (url) => Object.defineProperty({ jpeg: [{ url }] }, "meta", { value: { attrs: shared } });
const images = { one: image("/1.jpg"), two: image("/2.jpg") };
function mark(v) {
  o[R] = v;
  o.in[S] = { v };
  images.one[S] = v;
  return "";
}
function hide(v) {
  shared.src = v;
  Object.defineProperty(o, "hid", { value: v, configurable: true });
  Object.defineProperty(o.in, "hid", { value: v, configurable: true });
  return "";
}
module.exports = { o, images, mark, hide };
