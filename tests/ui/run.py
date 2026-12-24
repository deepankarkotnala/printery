#!/usr/bin/env python3
"""Runs Printery's interface in WebKit, in windows far off the screen, and drives it with the
scripts in this folder. The answers come from the app's own code (core/examples/ui_rig.rs).
Nothing is printed: print jobs only become files.

    tests/ui/run.py             every scenario, four at a time
    tests/ui/run.py printing    only those with "printing" in their name

The first line of a scenario says what it starts with. Pictures, print jobs and logs go to
target/ui-tests/<name>/. The Epson L8050 has to be set up on this Mac, but not switched on.
"""
import json
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
PROJECT = HERE.parent.parent
OUT = PROJECT / "target" / "ui-tests"
PHOTOS = OUT / "photos"
RIG = PROJECT / "target" / "release" / "examples" / "ui_rig"
WINDOW = OUT / "uirun"


def prepare():
    """Builds the rig and the window that shows the interface, and draws the photos."""
    subprocess.run(["cargo", "build", "--release", "-q", "-p", "printery-core", "--example", "ui_rig"], cwd=PROJECT, check=True)
    OUT.mkdir(parents=True, exist_ok=True)
    source = HERE / "uirun.swift"
    if not WINDOW.exists() or WINDOW.stat().st_mtime < source.stat().st_mtime:
        subprocess.run(["swiftc", "-O", "-o", str(WINDOW), str(source)], check=True)
    if not PHOTOS.exists():
        subprocess.run([str(RIG), "--photos", str(PHOTOS)], check=True)


def queue():
    names = re.findall(r"^printer (\S*L8050\S*)", subprocess.run(["lpstat", "-p"], capture_output=True, text=True).stdout, re.M)
    return names[0] if names else sys.exit("These tests need the Epson L8050 to be set up on this Mac.")


def scenarios():
    """Every start of every scenario: (name, script, what it starts with)."""
    for script in sorted(HERE.glob("*.js")):
        first = script.read_text().splitlines()[0]
        if first.startswith("//! "):
            starts = json.loads(first[4:])
            for start in starts if isinstance(starts, list) else [starts]:
                yield script.stem + (f"-{start['as']}" if "as" in start else ""), script, start


def run(name, script, start, printer):
    folder = OUT / name
    folder.mkdir(exist_ok=True)
    for old in folder.iterdir():
        old.unlink()
    photo = lambda file: {"path": str(PHOTOS / file), "fit": start.get("fit", "fit"), **start.get("photo", {})}
    settings = {
        "v": 1, "printer": None, "copies": 1,
        "userOpts": {printer: {"@media:a4": "145", "@media:4x6": "145", "EPIJ_Qual": "306", **start.get("options", {})}},
        "doc": {"mode": "photos", "paper": start.get("paper", "a4"), "layout": start.get("layout", "index"), "auto_rotate": False, "margin_mm": 3,
                "photos": [photo(f) for f in start.get("photos", [])], **start.get("doc", {})},
    }
    (folder / "prefs.json").write_text(json.dumps(settings))
    (folder / "script.js").write_text((HERE / "helpers.js").read_text() + script.read_text())
    window = [str(v) for v in start.get("window", [1320, 860])] + (["light"] if start.get("light") else [])
    rig = "mock" if start.get("mock") else str(RIG)
    done = subprocess.run([str(WINDOW), str(PROJECT / "ui"), rig, str(folder), str(folder / "script.js"), *window], capture_output=True, text=True)
    (folder / "log.txt").write_text(done.stdout + done.stderr)
    lines = done.stdout.splitlines()
    good = sum(line.startswith("ok ") for line in lines)
    passed = done.returncode == 0 and bool(lines) and lines[-1] == "ALL PASSED"
    print(f"{'ok  ' if passed else 'FAIL'} {name}: {good} checks passed", *([] if passed else [l for l in lines if not l.startswith("ok ")]), sep="\n     ", flush=True)
    return passed, good


if __name__ == "__main__":
    printer = queue()
    words = sys.argv[1:]
    prepare()
    chosen = [s for s in scenarios() if not words or any(w in s[0] for w in words)]
    with ThreadPoolExecutor(4) as four:
        results = list(four.map(lambda s: run(*s, printer), chosen))
    print(f"{sum(p for p, _ in results)} of {len(results)} scenarios passed, {sum(g for _, g in results)} checks")
    sys.exit(0 if results and all(p for p, _ in results) else 1)
