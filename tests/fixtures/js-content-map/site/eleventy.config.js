// Handlers of `eleventy.contentMap` that keep the maps for filters (brrrty#1460).
module.exports = function (c) {
  let maps;
  let links = {};
  let given;
  const schemaSaw = [];
  c.on("eleventy.contentMap", async function ({ urlToInputPath, inputPathToUrl }) {
    given = [urlToInputPath, inputPathToUrl];
    await null;
    maps = { urlToInputPath, inputPathToUrl };
  });
  c.once("eleventy.contentMap", (arg) => {
    const byName = {};
    for (const url in arg.urlToInputPath) {
      const { inputPath, groupNumber } = arg.urlToInputPath[url];
      (byName[`${inputPath.replace(/\/(en|es)\//, "/")}:${groupNumber}`] ||= []).push(url);
    }
    for (const urls of Object.values(byName)) for (const url of urls) links[url] = urls.filter((u) => u !== url);
    links.keys = Object.keys(arg).join();
    links.plain = [arg, arg.urlToInputPath, arg.inputPathToUrl].every((o) => Object.getPrototypeOf(o) === Object.prototype);
  });
  // The same call before the event (in a permalink) and after it.
  c.addFilter("ready", (word) => `${word}-${maps ? "yes" : "no"}`);
  c.addFilter("others", (url) => (links[url] || ["none"]).join(" "));
  c.addFilter("info", (key) => String(links[key]));
  c.addFilter("maps", () => JSON.stringify(maps, null, 1));
  c.addFilter("same", () => given[0] === maps.urlToInputPath && given[1] === maps.inputPathToUrl);
  c.addFilter("schemas", () => `${schemaSaw.length > 0} ${schemaSaw.every(Boolean)}`);
  let extensions;
  c.on("eleventy.extensionmap", (m) => { extensions = m; });
  c.addExtension("foo", { compile: (text) => () => text });
  c.addFilter("bare", (paths) => paths.map((p) => extensions.removeTemplateExtension(p)).join("|"));
  c.addGlobalData("eleventyDataSchema", () => () => void schemaSaw.push(Boolean(maps)));
  c.addCollection("late", (api) => api.getFilteredByTag("post").reverse());
  return { dir: { input: "src" } };
};
