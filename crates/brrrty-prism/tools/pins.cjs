// What the generators in this folder share: the Prism and plugin versions
// Brrrty reproduces, the fence languages its grammars are made for, and
// loading Prism the way the plugin does. See README.md for upgrading.

'use strict';

const path = require('path');

// The Prism releases Brrrty has grammars for, each with the plugin it is
// dumped through. BRRRTY_PRISM picks one; the default is the newest.
const PRISM = process.env.BRRRTY_PRISM || '1.30.0';
const PLUGIN = { '1.30.0': '5.0.2', '1.23.0': '2.0.3' }[PRISM];
if (!PLUGIN) throw new Error(`no pins for prismjs ${PRISM}`);

// Every fence language on the test sites, as written in the info strings.
const FENCES_130 = [
  'shell', 'php', 'javascript', 'sql', 'bash', 'conf', 'yaml', 'typescript',
  'json', 'ruby', 'python', 'markdown', 'jql', 'ini', 'html', 'css',
  'console', 'vim', 'liquid', 'c', 'xml', 'nginx', 'config', 'text', 'perl',
  'less', 'jsx', 'go', 'zsh', 'toml', 'terraform', 'rust', 'r', 'lua', 'js',
  'fstab', 'sh', 'powershell', 'njk', 'gitignore', 'scss', 'java', 'properties',
  'kotlin', 'kt', 'kts', 'groovy', 'zig', 'makefile', 'pug', 'cpp', 'docker',
  'dockerfile',
];

// 1.23.0 is for sites locked to it: the languages highlight.rs needs no
// hook of that release for.
const FENCES_123 = ['javascript', 'js', 'json', 'bash', 'shell', 'html', 'xml', 'css', 'clike', 'markup', 'yaml'];
const FENCES = PRISM === '1.23.0' ? FENCES_123 : FENCES_130;

// 2.0 has no loader of its own: it calls Prism's `loadLanguages` for a name
// `Prism.languages` doesn't have.
function loader20(Prism, plugin, components) {
  const loadLanguages = require(require.resolve('prismjs/components/index.js', { paths: [plugin] }));
  loadLanguages.silent = true;
  const PrismLoader = (name) => {
    if (!Prism.languages[name]) loadLanguages([name]);
    return Prism.languages[name];
  };
  const ids = Object.entries(components.languages).filter(([id]) => id !== 'meta');
  const normalize = (name) =>
    components.languages[name] ? name : (ids.find(([, c]) => [].concat(c.alias || []).includes(name)) || [name])[0];
  return { PrismLoader, normalize };
}

// Prism (`require("prismjs")`: core, markup, css, clike, javascript), the
// plugin's PrismLoader and PrismNormalizeAlias, and Prism's components.json,
// from <node_modules>. Throws unless the versions are the pinned ones.
function load(nm) {
  const plugin = path.join(nm, '@11ty/eleventy-plugin-syntaxhighlight');
  const prismDir = path.dirname(require.resolve('prismjs/package.json', { paths: [plugin] }));
  const versions = {
    prism: require(path.join(prismDir, 'package.json')).version,
    plugin: require(path.join(plugin, 'package.json')).version,
  };
  if (versions.prism !== PRISM || versions.plugin !== PLUGIN) {
    throw new Error(`need prismjs ${PRISM} and the plugin ${PLUGIN}, found ${JSON.stringify(versions)}`);
  }
  const Prism = require(require.resolve('prismjs', { paths: [plugin] }));
  const components = require(path.join(prismDir, 'components.json'));
  const { PrismLoader, normalize } =
    PLUGIN === '2.0.3'
      ? loader20(Prism, plugin, components)
      : {
          PrismLoader: require(path.join(plugin, 'src/PrismLoader.js')),
          normalize: require(path.join(plugin, 'src/PrismNormalizeAlias.js')),
        };
  return { Prism, PrismLoader, normalize, components, versions, plugin };
}

module.exports = { PRISM, PLUGIN, FENCES, load };
