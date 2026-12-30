"""Read a generated site the way sim.py needs it (input folder = the site):
each template's layout as written (front matter, else directory data), and
each layout file's path in `_includes`, language and parent as written."""
import json, os, re


def front(path):
    text = open(path).read()
    if re.search(r"\.11ty\.[cm]?js$", path):
        m = re.search(r'layout: "([^"]+)"', text)
        return {"layout": m[1]} if m else {}
    m = re.match(r"---\n(.*?)\n---", text, re.S)
    out = {}
    if m:
        for line in m.group(1).splitlines():
            if ":" in line:
                k, v = line.split(":", 1)
                out[k.strip()] = v.strip()
    return out


def engine(site, name):
    """The extension whose engine 11ty uses for a file, as its
    `EleventyExtensionMap.getExtensionEntry` finds it: the first that ends the
    name, built-in ones first, then the config's in the order it added them."""
    if re.search(r"\.11ty\.[cm]?js$", name):
        # `js+wait`: it waits for a timer or a file. `js+import`: its module imports another.
        text = open(os.path.join(site, "_includes", name)).read()
        if "await " in text or "slow.mjs" in text:
            return "js+wait"
        return "js+import" if re.search(r"^import ", text, re.M) else "js"
    config = os.path.join(site, "eleventy.config.js")
    added = re.findall(r'addExtension\("([^"]+)"', open(config).read()) if os.path.exists(config) else []
    for ext in ["md", "html", "njk", "liquid"] + added:
        if name.lower().endswith("." + ext):
            return ext
    raise ValueError(f"no engine for {name}")


def parse(site, ticks_rows, share=True):
    def inst(spelled):
        return spelled.split(".")[0] if share else spelled
    layouts = {}
    inc = os.path.join(site, "_includes")
    if os.path.isdir(inc):
        for f in os.listdir(inc):
            name, ext = f.split(".", 1)[0], engine(site, f)
            par = front(os.path.join(inc, f)).get("layout")
            layouts[f] = (f, ext, par)
            layouts.setdefault(name, (f, ext, par))
    templates = []
    for gen, a, start, path in ticks_rows:
        rel = path[2:]
        d, base = os.path.split(rel)
        ext = engine(site, base)
        lay = front(os.path.join(site, rel)).get("layout")
        parts = d.split("/") if d else []
        if lay is None:
            for k in range(len(parts), 0, -1):
                dd = "/".join(parts[:k])
                for sfx in (".11tydata.json", ".json"):
                    p = os.path.join(site, dd, parts[k - 1] + sfx)
                    if os.path.exists(p):
                        v = json.load(open(p)).get("layout")
                        if v and lay is None:
                            lay = v
        if ext == "scss":
            lay = None  # gen_site's `useLayouts: false`
        templates.append({"path": path, "ext": ext, "A": a, "start": start,
                          "layout": lay, "date": page_date(front(os.path.join(site, rel)), path)})
    return templates, layouts


def data_files(site, rel):
    """The JSON template and directory data files 11ty reads for `rel`."""
    d, base = os.path.split(rel)
    stem = base[: -len(engine(site, base)) - 1]
    n = sum(os.path.exists(os.path.join(site, d, stem + sfx)) for sfx in (".11tydata.json", ".json"))
    parts = d.split("/") if d else []
    for k in range(1, len(parts) + 1):
        dd = "/".join(parts[:k])
        n += sum(os.path.exists(os.path.join(site, dd, parts[k - 1] + sfx)) for sfx in (".11tydata.json", ".json"))
    return n


def page_date(front_matter, input_path):
    """Where 11ty's getMappedDate finds the date: "known" (in the data, else a
    YYYY-MM-DD anywhere in the input path), "file" (the file's times) or
    "git"."""
    d = front_matter.get("date", "").lower()
    if d:
        if d in ("git last modified", "git created"):
            return "git"
        return "file" if d in ("last modified", "created") else "known"
    return "known" if re.search(r"\d{4}-\d{2}-\d{2}", input_path) else "file"
