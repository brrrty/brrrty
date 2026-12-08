// Render every fixture with real @11ty/webc and write <out>/<fixture>/expected.html.
// Usage: node render.mjs <fixtures-dir> <out-dir>
import { readdirSync, existsSync, readFileSync, writeFileSync, mkdirSync, statSync } from "node:fs";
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
  // A fixture's data.json is the page data (what the plugin passes as global data).
  const dataFile = path.join(dir, "data.json");
  const data = existsSync(dataFile) ? JSON.parse(readFileSync(dataFile, "utf8")) : {};
  try {
    const { html, css, js, buckets } = await page.compile({ data });
    mkdirSync(path.join(out, name), { recursive: true });
    writeFileSync(path.join(out, name, "expected.html"), html);
    // Fixtures that commit an expected.assets.json also pin the bundles.
    if (existsSync(path.join(dir, "expected.assets.json"))) {
      writeFileSync(
        path.join(out, name, "expected.assets.json"),
        JSON.stringify({ css, js, buckets }, null, 2) + "\n",
      );
    }
  } catch (e) {
    console.error(`${name}: ${e.message}`);
    process.exitCode = 1;
  }
}
