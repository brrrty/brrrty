module.exports = function (c) {
  c.addTemplateFormats("css");
  c.addExtension("css", { outputFileExtension: "css", compile: async (src) => async () => src });
  return { dir: { input: "src" } };
};
