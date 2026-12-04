// Render every fixture with real @11ty/webc and write <out>/<fixture>/expected.html.
// Usage: node render.mjs <fixtures-dir> <out-dir>
import { readdirSync, readFileSync, writeFileSync, mkdirSync, statSync } from "node:fs";
import path from "node:path";
import { WebC } from "@11ty/webc";

const [fixtures, out] = process.argv.slice(2).map((p) => path.resolve(p));

function webcFiles(dir) {
  const found = [];
  for (const name of readdirSync(dir).sort()) {
    const file = path.join(dir, name);
    if (statSync(file).isDirectory()) found.push(...webcFiles(file));
    else if (name.endsWith(".webc")) found.push(file);
  }
  return found;
}

for (const name of readdirSync(fixtures).sort()) {
  const dir = path.join(fixtures, name);
  if (!statSync(dir).isDirectory()) continue;
  const components = {};
  try {
    for (const file of webcFiles(path.join(dir, "components"))) {
      components[path.basename(file, ".webc")] = file;
    }
  } catch {}
  const page = new WebC();
  // @11ty/eleventy-plugin-webc turns the bundler on.
  page.setBundlerMode(true);
  page.setInputPath(path.join(dir, "input.webc"));
  page.defineComponents(components);
  try {
    const { html } = await page.compile();
    mkdirSync(path.join(out, name), { recursive: true });
    writeFileSync(path.join(out, name, "expected.html"), html);
  } catch (e) {
    console.error(`${name}: ${e.message}`);
    process.exitCode = 1;
  }
}
