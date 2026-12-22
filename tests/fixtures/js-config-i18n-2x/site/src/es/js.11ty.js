module.exports = {
  render(data) {
    const links = this.locale_links(data.page.url).map((l) => l.lang + "=" + l.url);
    return data.page.lang + "|" + links.join(",") + "|" + this.locale_url("/js/", "es") + "\n";
  },
};
