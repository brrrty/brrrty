module.exports = function (c) {
  c.setFrontMatterParsingOptions({ excerpt: true, delimiters: "+++" });
  c.setFrontMatterParsingOptions({ delimiters: ["---"] });
  c.setFrontMatterParsingOptions({ delimiters: ["~~~"], excerpt_separator: "@@" });
};
