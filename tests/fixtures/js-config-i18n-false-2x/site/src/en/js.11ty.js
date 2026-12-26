module.exports = function (data) {
  const url = data.collections.hidden[0].url;
  return JSON.stringify([this.locale_url(url), this.locale_url(url, "es")]);
};
