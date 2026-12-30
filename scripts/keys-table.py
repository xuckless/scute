#!/usr/bin/env python3
"""Rewrites the keys table in README.md from data/ui.json (`keys` for the keys, `actions` for the names).
   scripts/keys-table.py          update README.md
   scripts/keys-table.py --check  exit 1 when README.md is out of date (for CI)"""
import json, pathlib, sys

root = pathlib.Path(__file__).resolve().parent.parent
ui = json.loads((root / "data/ui.json").read_text())
settings = json.loads((root / "data/settings.json").read_text())
group = {action: name for name, actions in settings["groups"] for action in actions}
START, END = "<!-- keys:start -->", "<!-- keys:end -->"

rows = ["| Key | Does |", "|---|---|"]
for action, keys in ui["keys"].items():
    label = ui["actions"].get(action, {}).get("label") or action
    # A name with a dot works only in a panel that shows that kind.
    if "." in action:
        label = f"{group[action]}: {label[0].lower()}{label[1:]}"
    # A binding per system shows the one Linux and Windows read (`else`).
    if isinstance(keys, dict):
        keys = keys["else"]
    keys = [keys] if isinstance(keys, str) else keys
    # Unbound there: nothing to press.
    if any(keys):
        rows.append(f"| {', '.join(keys)} | {label} |")
table = "\n".join(rows)

readme = root / "README.md"
text = readme.read_text()
head, rest = text.split(START, 1)
_, tail = rest.split(END, 1)
new = f"{head}{START}\n{table}\n{END}{tail}"
if "--check" in sys.argv:
    sys.exit(0 if new == text else 1)
readme.write_text(new)
