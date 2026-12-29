"""Writes THIRD_PARTY_LICENSES.txt: the license of every crate in the program.

Run it again when Cargo.lock changes. Only for development; the program does
not use Python.
"""
import json, pathlib, re, subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
FILES = re.compile(r"^(licen[sc]e|copying|copyright|notice|unlicense)", re.I)
RULE = "=" * 78


def cargo(*arguments):
    return subprocess.run(["cargo", *arguments], cwd=ROOT, check=True, capture_output=True, text=True, encoding="utf-8").stdout


def texts(folder):
    """The license files of a crate, also those in a folder of licenses."""
    folders = [folder] + [folder / name for name in ("LICENSES", "licenses", "LICENSE") if (folder / name).is_dir()]
    seen = {}
    for place in folders:
        for file in sorted(place.iterdir()):
            wanted = FILES.match(file.name) or (place != folder and file.suffix in (".txt", ".md", ""))
            if file.is_file() and wanted and file.suffix not in (".rs", ".toml", ".html", ".json"):
                text = file.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
                seen["\n".join(line.rstrip() for line in text.split("\n"))] = None
    return list(seen)


tree = cargo("tree", "--locked", "-p", "desktop-ui", "-e", "normal", "--target", "all", "--prefix", "none", "-f", "{p}")
used = {tuple(line.split()[:2]) for line in tree.splitlines() if line}
packages = [p for p in json.loads(cargo("metadata", "--locked", "--format-version", "1"))["packages"]
            if p["source"] and (p["name"], "v" + p["version"]) in used]
packages.sort(key=lambda p: (p["name"], p["version"]))

groups, bare = {}, []
for package in packages:
    found = texts(pathlib.Path(package["manifest_path"]).parent)
    if not found:
        bare.append(package)
    for text in found:
        groups.setdefault(text, []).append(f'{package["name"]} {package["version"]}')

out = ["Licenses of the Rust crates in GPhotosUnlimitedDesktop", "",
       "Written by scripts/licenses.py. Where a crate offers a choice that includes",
       "Apache-2.0 or MIT, that is the one used. The source of every crate, as used and",
       "unmodified, is at https://crates.io/crates/<name>/<version>.", "", RULE, "Crates", RULE, ""]
out += [f'{p["name"]} {p["version"]}: {p["license"] or "see its text"}' for p in packages]
out += ["", RULE, "Crates that ship no license text", RULE, "",
        "Their authors declare the license named here; its text is in this file.", ""]
for p in bare:
    out.append(f'{p["name"]} {p["version"]}: {p["license"]}; {re.sub(r" *<[^>]*>", "", ", ".join(p["authors"])) or p["repository"] or ""}')
for text, names in sorted(groups.items(), key=lambda item: item[1][0]):
    out += ["", RULE, *names, RULE, "", text]
(ROOT / "THIRD_PARTY_LICENSES.txt").write_text("\n".join(out) + "\n", encoding="utf-8", newline="\n")
print(f"{len(packages)} crates, {len(groups)} texts, {len(bare)} without a text")
