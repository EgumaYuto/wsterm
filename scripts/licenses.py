#!/usr/bin/env python3
"""Write the licenses of the libraries and icons built into cabostty.

Usage: licenses.py OUTPUT TARGET...
"""

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LICENSE_FILE = re.compile(r"licen[sc]e|copying|copyright|notice", re.IGNORECASE)
# For crates without a license file: repository -> file in licenses/.
FALLBACK = {
    "github.com/AccessKit/accesskit": "accesskit.txt",
    "github.com/SSheldon/rust-dispatch": "dispatch.txt",
    "github.com/aclysma/profiling": "profiling.txt",
    "github.com/emilk/egui": "egui.txt",
    "github.com/madsmtm/objc2": "objc2.txt",
}
# What the app contains besides crates: name -> file in licenses/.
OTHERS = {"Lucide icons (ISC AND MIT)": "lucide.txt"}


def cargo(*args):
    return subprocess.run(["cargo", *args], cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True).stdout


def license_files(package):
    crate = Path(package["manifest_path"]).parent
    files = [
        path
        for path in sorted(crate.rglob("*"))
        if path.is_file()
        and path.relative_to(crate).parts[0] not in ("tests", "examples", "benches")
        and path.suffix not in (".rs", ".py", ".toml")
        and LICENSE_FILE.search(path.name)
    ]
    if package["name"] == "epaint_default_fonts":
        files = sorted((crate / "fonts").glob("*.txt"))
    if not files:
        repository = re.sub(r"^https?://", "", package["repository"] or "")
        files = [ROOT / "licenses" / name for prefix, name in FALLBACK.items() if repository.startswith(prefix)]
    return files


def main():
    output, *targets = sys.argv[1:]
    used = set()
    for target in targets:
        tree = cargo("tree", "--locked", "-e", "normal", "--target", target, "--prefix", "none", "--format", "{p}")
        used |= {tuple(line.split()[:2]) for line in tree.splitlines() if line}
    packages = [
        package
        for package in json.loads(cargo("metadata", "--locked", "--format-version", "1"))["packages"]
        if (package["name"], "v" + package["version"]) in used and package["name"] != "cabostty"
    ]

    texts = {}  # Many crates share a text, so list each one once.
    missing = []
    for package in packages:
        name = f"{package['name']} {package['version']} ({package['license']})"
        files = license_files(package)
        if not files:
            missing.append(name)
        for path in files:
            text = path.read_text(encoding="utf-8", errors="replace").strip()
            texts.setdefault(text, []).append(name)
    for name, file in OTHERS.items():
        texts.setdefault((ROOT / "licenses" / file).read_text(encoding="utf-8").strip(), []).append(name)
    if missing:
        sys.exit("No license text for: " + ", ".join(missing) + "\nSee licenses/README.md.")

    rule = "=" * 80
    with open(output, "w", encoding="utf-8") as out:
        out.write("cabostty contains the libraries and icons below, under these licenses.\n")
        out.write("See rust-standard-library.html for the Rust standard library.\n")
        for text, names in texts.items():
            out.write(f"\n{rule}\n" + "\n".join(dict.fromkeys(names)) + f"\n{rule}\n\n{text}\n")
    print(f"{output}: {len(packages)} libraries, {len(texts)} license texts")


main()
