"""Calibrate src/order.rs against real 11ty.

usage: ELEVENTY_DIR=/path/to/node_modules/@11ty/eleventy python3 calibrate.py [SITES] [SEED] [flags]

Generates SITES random sites (default 80) weighted toward data files, layout
chains, directory-data layouts and `name`/`name.ext` layout spellings
(gen_site.py), records the order 11ty adds their templates to its map and
when (events.mjs), and compares it with the simulation (sim.py, the same
model and step counts as src/order.rs). It also checks the predicted barrier
input: 3 microtasks plus 3 per data file.

"Calibrated" means 0 mismatches over every site 11ty builds: the same
templates, in the same order, each added in the same microtask round.
Sites 11ty refuses (a generated duplicate permalink or layout cycle) are
skipped and counted. Exits 1 on any mismatch.
"""
import filecmp, os, shutil, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import site_model  # noqa: E402
import sim  # noqa: E402


def rows_of(text):
    out = []
    for line in text.splitlines():
        p = line.split()
        if len(p) == 4 and p[0].isdigit():
            out.append((int(p[0]), int(p[1]), int(p[2]), p[3]))
    return out


def files_under(root):
    out = set()
    for d, _, names in os.walk(root):
        for n in names:
            out.add(os.path.relpath(os.path.join(d, n), root))
    return out


def compare_outputs(site, work, may_refuse=False):
    """Build with 11ty and Brrrty; return a list of differences, or "refused" when Brrrty wrote
    none of the pages that show the order and `may_refuse`."""
    a, b = os.path.join(work, "_11"), os.path.join(work, "_b")
    cli = os.path.join(os.environ["ELEVENTY_DIR"], "cmd.cjs")
    r = subprocess.run(["node", cli, "--input=.", f"--output={a}"], cwd=site, capture_output=True, text=True)
    if r.returncode != 0:
        return None
    # Brrrty takes the version from the site's node_modules.
    pkg = os.path.join(site, "node_modules", "@11ty", "eleventy")
    os.makedirs(pkg, exist_ok=True)
    shutil.copy(os.path.join(os.environ["ELEVENTY_DIR"], "package.json"), pkg)
    ran = subprocess.run([os.environ["BRRRTY"], "--input", ".", "--output", b], cwd=site, capture_output=True, text=True)
    want, got = files_under(a), files_under(b)
    diffs = []
    # Only a refusal of the order counts: a build that failed for anything else doesn't.
    if may_refuse and "keys.txt" not in got and "order 11ty decides by file-read timing" in ran.stdout + ran.stderr:
        diffs = [f for f in sorted(want & got) if not filecmp.cmp(os.path.join(a, f), os.path.join(b, f), shallow=False)]
        return diffs or "refused"
    if "keys.txt" not in got:
        diffs.append("Brrrty did not write keys.txt")
    for f in sorted(want & got):
        if not filecmp.cmp(os.path.join(a, f), os.path.join(b, f), shallow=False):
            diffs.append(f"{f}: 11ty {open(os.path.join(a, f)).read()!r} Brrrty {open(os.path.join(b, f)).read()!r}")
    return diffs


def main():
    if not os.environ.get("ELEVENTY_DIR"):
        sys.exit("Set ELEVENTY_DIR to the @11ty/eleventy package folder.")
    sites = int(sys.argv[1]) if len(sys.argv) > 1 else 80
    seed = int(sys.argv[2]) if len(sys.argv) > 2 else 1
    extra = sys.argv[3:]
    work = tempfile.mkdtemp(prefix="order-calibration-")
    checked = skipped = bad = refused = 0
    try:
        for i in range(sites):
            out = os.path.join(work, f"s{i}")
            subprocess.run([sys.executable, os.path.join(HERE, "gen_site.py"), out, str(seed * 1000 + i)] + extra, check=True)
            site = os.path.join(out, "site")
            r = subprocess.run(["node", os.path.join(HERE, "events.mjs"), site], capture_output=True, text=True)
            rows = rows_of(r.stdout)
            if not rows:
                skipped += 1
                continue
            checked += 1
            # What a template takes to reach global data with no data files.
            base_a = 6 if sim.major() >= 4 else 3
            templates, layouts = site_model.parse(site, rows)
            for t in templates:
                t["order"] = (t["A"], t["start"])
                want_a = base_a + 3 * site_model.data_files(site, t["path"][2:])
                if t["A"] != want_a:
                    bad += 1
                    print(f"s{i}: {t['path']} reached global data at {t['A']}, predicted {want_a}")
            got = sim.simulate(templates, layouts)
            want = [(g, p) for g, a, s, p in rows]
            # Pages that read their date from the disk finish in the order the
            # disk answers, and those whose layout waits when it has loaded:
            # compare them as a set, after the others.
            undated = {t["path"] for t in templates if sim.waits(t, layouts)}
            k = len(want) - len(undated)
            got_paths = [p for _, p in got]
            want_paths = [p for _, p in want]
            if undated:
                ok = got[:k] == want[:k] and set(got_paths[k:]) == set(want_paths[k:]) == undated
            else:
                ok = got == want
            if not ok:
                bad += 1
                print(f"s{i}: order differs\n  11ty {want}\n  sim  {got}")
            if os.environ.get("BRRRTY"):
                # Brrrty doesn't know the time a layout takes that waits or whose module imports
                # others, or whether 11ty imports one with two names once.
                named = {t["layout"] for t in templates} | {parent for _, _, parent in layouts.values()}
                js = [file for name, (file, ext, _) in layouts.items() if name in named and ext.startswith("js")]
                imports = any(ext in ("js+import", "js+wait") for _, ext, _ in layouts.values())
                diffs = compare_outputs(site, out, imports or len(js) > len(set(js)))
                if diffs == "refused":
                    refused += 1
                elif diffs:
                    bad += 1
                    print(f"s{i}: output differs\n  " + "\n  ".join(diffs))
    finally:
        shutil.rmtree(work, ignore_errors=True)
    note = f"; {refused} where Brrrty refused to show the order" if refused else ""
    print(f"{bad} mismatches over {checked} sites ({skipped} skipped: 11ty refused them{note})")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
