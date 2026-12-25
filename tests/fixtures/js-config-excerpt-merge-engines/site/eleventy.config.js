module.exports = function (c) {
  c.setFrontMatterParsingOptions({ engines: { yaml: { parse: () => ({ which: "first" }) } } });
  c.setFrontMatterParsingOptions({ excerpt: true, engines: { yaml: () => ({ which: "second" }) } });
};
