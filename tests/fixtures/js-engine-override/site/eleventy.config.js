module.exports = function (c) {
  c.addTemplateFormats(["cust", "hook", "11ty.js"]);
  c.addExtension("cust", { compile: (src) => async () => `CUSTOM ${src}` });
  c.addExtension("hook", {
    compileOptions: { permalink: (link) => (typeof link === "string" ? link : () => undefined) },
    compile: (src) => async () => `HOOK ${src}`,
  });
  return { dir: { input: "src" } };
};
