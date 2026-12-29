# The dmg, for dmgbuild (scripts/release.sh runs it from the repository's root): what is in it and how its window is
# laid out, from packaging/installers.json. dmgbuild writes the window's .DS_Store itself, so no Finder is driven.
import json

table = json.load(open("packaging/installers.json"))["dmg"]
wide, high = table["window"]

format = "UDZO"
files = [defines["app"]]  # noqa: F821 (dmgbuild's)
symlinks = {"Applications": "/Applications"}
icon = "packaging/scute.icns"
background = "packaging/mac/background.tiff"
window_rect = (tuple(table["position"]), (wide, high + table["titlebar"]))
icon_size = table["icon"]
text_size = table["text"]
icon_locations = {name: tuple(at) for name, at in table["icons"].items()}
