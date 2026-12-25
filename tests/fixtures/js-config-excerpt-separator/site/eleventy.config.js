module.exports = function (c) {
  c.setFrontMatterParsingOptions({ excerpt: true, excerpt_separator: "<!-- more -->", excerpt_alias: "description" });
};
