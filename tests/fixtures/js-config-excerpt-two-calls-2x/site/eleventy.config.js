module.exports = function (c) {
  c.setFrontMatterParsingOptions({ excerpt: true, excerpt_separator: "<!-- more -->" });
  c.setFrontMatterParsingOptions({ excerpt_alias: "description" });
};
