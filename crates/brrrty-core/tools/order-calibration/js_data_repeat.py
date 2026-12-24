"""Does the order of `collections` change from build to build when two
JavaScript data files cover different templates? Builds one small site many
times with real 11ty and counts the orders `keys.txt` came out in.

    ELEVENTY_DIR=.../node_modules/@11ty/eleventy \\
      python3 js_data_repeat.py <shape> <builds> [load]

`load` keeps every core busy and reads files from the disk meanwhile.
"""

import collections
import os
import pathlib
import subprocess
import sys
import tempfile


def js(tag):
    return f'module.exports = {{ tags: "{tag}" }};\n'


# Every page has a date, so nothing else reads the disk.
def page(extra=""):
    return f"---\ndate: 2024-01-01\n{extra}---\nx\n"


SHAPES = {
    # Two folders, each with its own file.
    "siblings": {
        "src/posts/posts.11tydata.js": js("post"),
        "src/posts/a.md": page(),
        "src/posts/b.md": page(),
        "src/notes/notes.11tydata.js": js("note"),
        "src/notes/n.md": page(),
        "src/notes/o.md": page(),
    },
    # Two folders with a file each, inside a folder that has one too.
    "under-a-parent": {
        "src/blog/blog.11tydata.js": "module.exports = {};\n",
        "src/blog/posts/posts.11tydata.js": js("post"),
        "src/blog/posts/a.md": page(),
        "src/blog/posts/b.md": page(),
        "src/blog/notes/notes.11tydata.js": js("note"),
        "src/blog/notes/n.md": page(),
        "src/blog/notes/o.md": page(),
    },
    # One page's own file, and a folder's.
    "page-and-folder": {
        "src/about.11tydata.js": js("about"),
        "src/about.md": page(),
        "src/posts/posts.11tydata.js": js("post"),
        "src/posts/a.md": page(),
        "src/posts/b.md": page(),
    },
}

KEYS = (
    "---\npermalink: keys.txt\neleventyExcludeFromCollections: true\n---\n"
    "{% for k, v in collections %}{{ k }} {% endfor %}"
)

BUSY = (
    "import os,sys\n"
    "while True:\n"
    "  for r,_,fs in os.walk(sys.argv[1]):\n"
    "    for f in fs:\n"
    "      try: open(os.path.join(r,f),'rb').read()\n"
    "      except OSError: pass\n"
)


def main():
    shape, builds = sys.argv[1], int(sys.argv[2])
    load = "load" in sys.argv[3:]
    eleventy = pathlib.Path(os.environ["ELEVENTY_DIR"])
    seen = collections.Counter()
    noise = []
    with tempfile.TemporaryDirectory(prefix="js-data-repeat-") as tmp:
        work = pathlib.Path(tmp)
        for rel, text in {**SHAPES[shape], "src/keys.njk": KEYS}.items():
            path = work / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
        try:
            if load:
                noise = [
                    subprocess.Popen([sys.executable, "-I", "-c", BUSY, str(eleventy.parent.parent)])
                    for _ in range(2 * (os.cpu_count() or 1))
                ]
            for _ in range(builds):
                subprocess.run(
                    ["node", str(eleventy / "cmd.cjs"), "--input=src", "--quiet"],
                    cwd=work, check=True, stdout=subprocess.DEVNULL,
                )
                seen[(work / "_site/keys.txt").read_text().strip()] += 1
        finally:
            for p in noise:
                p.kill()
                p.wait()
    print(f"{shape}, {builds} builds, {'under load' if load else 'idle'}:")
    for order, n in seen.most_common():
        print(f"  {n:4}  {order}")


if __name__ == "__main__":
    main()
