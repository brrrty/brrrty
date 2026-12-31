import { RenderPlugin } from "@11ty/eleventy";
export default (c) => {
  c.addPlugin(RenderPlugin);
  return { dir: { input: "src" } };
};
