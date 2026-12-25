module.exports = function (c) {
  c.setFrontMatterParsingOptions({ engines: { yaml: () => ({ which: "function" }) } });
  c.setFrontMatterParsingOptions({ engines: { yaml: { who: "first", parse() { return { which: "one " + this.who }; } } } });
  c.setFrontMatterParsingOptions({ excerpt: true, engines: { yaml: { parse() { return { which: "two " + this.who }; } } } });
};
