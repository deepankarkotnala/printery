#!/usr/bin/env python3
"""Compares every question the interface asks with the commands in app/src/main.rs: their names,
their arguments, and whether they're registered. A slip there only shows when the app runs."""
import re
import sys
from pathlib import Path

PROJECT = Path(__file__).resolve().parent.parent
rust = (PROJECT / "app/src/main.rs").read_text()
script = "".join((PROJECT / "ui" / f"{name}.js").read_text() for name in ("app", "free", "edit"))


def split(text):
    """At the commas that aren't inside brackets."""
    parts, depth, part = [], 0, ""
    for c in text:
        depth += (c in "([{<") - (c in ")]}>")
        if c == "," and depth == 0:
            parts.append(part.strip())
            part = ""
        else:
            part += c
    return [p for p in [*parts, part.strip()] if p]


commands = {}
for name, arguments in re.findall(r"#\[tauri::command\(rename_all = \"snake_case\"\)\]\s*async fn (\w+)\((.*?)\) -> ", rust, re.S):
    typed = dict(a.split(": ", 1) for a in split(arguments))
    commands[name] = {n: t for n, t in typed.items() if not t.startswith(("State<", "AppHandle"))}
registered = set(re.findall(r"\w+", rust[rust.index("generate_handler![") + 18:rust.index("])\n        .run(")]))
problems = [f"{n} isn't registered" for n in commands.keys() - registered] + [f"{n} is registered but doesn't exist" for n in registered - commands.keys()]

asked = set()
for name, arguments in re.findall(r"invoke\('(\w+)'(?:, (\{.*?\}))?\)", script):
    asked.add(name)
    given = {a.split(":")[0].strip() for a in split((arguments or "{}")[1:-1])}
    known = commands.get(name)
    if known is None:
        problems.append(f"the interface asks for {name}, which doesn't exist")
    elif not {n for n, t in known.items() if not t.startswith("Option<")} <= given <= known.keys():
        problems.append(f"{name} gets {sorted(given)} instead of {sorted(known)}")
problems += [f"nothing uses {n}" for n in commands.keys() - asked]

print(*(problems or [f"ok   {len(commands)} commands, {len(asked)} of them asked for, all with the right arguments"]), sep="\n")
sys.exit(bool(problems))
