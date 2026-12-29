#!/usr/bin/env python3
"""Draws what the installers' windows should look like, at 100 % and 200 %, from the pictures scripts/brand.py made and
the places and words in packaging/installers.json: target/installers/{dmg,setup,msi}-{100,200}.png.

These are drawings, not screenshots: the systems' own parts (frames, buttons, the folder, their words' font) are stand-ins
in the right places. Needs what brand.py needs, and Inter for the systems' fonts.
"""
import base64, subprocess, sys
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import brand

OUT = brand.ROOT / "target/installers"
SYSTEM, SYSTEM_BOLD = (f"/usr/share/fonts/rsms-inter-fonts/Inter-{w}.ttf" for w in ("Regular", "SemiBold"))
TITLE, TEXT = "GeistPlus-SemiBold.ttf", "GeistPlus-Regular.ttf"
VERSION, FOLDER = "1.2.0", "C:\\Users\\ada\\AppData\\Local\\Scute"
GAP = 24


def said(text):
    return text.replace("{version}", VERSION)


def text(words, x, baseline, size, fill, font=SYSTEM, anchor=0.0):
    """Words as outlines; `anchor` is the share of their width left of x."""
    _, end = brand.words(font, words, 0, 0, size)
    drawn, _ = brand.words(font, words, x - end * anchor, baseline, size)
    return f'<path fill="{fill}" d="{drawn}"/>'


def picture(path, x, y, wide, high, *how):
    data = subprocess.run(["magick", str(path), *how, "png:-"], check=True, capture_output=True).stdout
    return (f'<image x="{x}" y="{y}" width="{wide}" height="{high}" preserveAspectRatio="none"'
            f' href="data:image/png;base64,{base64.b64encode(data).decode()}"/>')


def box(x, y, w, h, fill, r=0, line=None):
    edge = f' stroke="{line}"' if line else ""
    return f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{r}" fill="{fill}"{edge}/>'


def button(x, y, w, h, words, font=SYSTEM, size=12):
    return box(x + .5, y + .5, w - 1, h - 1, "#FBFBFB", 4, "#CFCFCF") + text(words, x + w / 2, y + h / 2 + size * .36, size,
                                                                             "#1A1A1A", font, .5)


def dmg(scale):
    d = brand.TABLE["dmg"]
    (wide, high), bar = d["window"], d["titlebar"]
    page = d["scales"].index(scale)
    for ground, ink in (("#F2F2F4", "#000000"), ("#2B2B2E", "#FFFFFF")):
        body = picture(f'{brand.ROOT}/packaging/mac/background.tiff[{page}]', 0, bar, *d["picture"])
        body += box(0, 0, wide, bar, ground)
        body += "".join(f'<circle cx="{16 + 20 * i}" cy="14" r="6" fill="{c}"/>'
                        for i, c in enumerate(("#FF5F57", "#FEBC2E", "#28C840")))
        body += text("Scute", wide / 2, 18.5, 13, ink, SYSTEM_BOLD, .5)
        half = d["icon"] / 2
        (ax, ay), (fx, fy) = (d["icons"][n] for n in d["label"]["names"])
        art = d["icon"] * brand.MAC
        body += brand.placed(ax - art / 2, bar + ay - art / 2, art, brand.mark(256))
        body += (f'<path d="M{fx - 54} {bar + fy - 36}q0-8 8-8h26l10 10h56q8 0 8 8v62q0 8-8 8h-92q-8 0-8-8z" fill="#4FA8E8"/>'
                 f'<path d="M{fx - 54} {bar + fy - 18}h108v54q0 8-8 8h-92q-8 0-8-8z" fill="#74C0F4"/>')
        for x, y, name in ((ax, ay, "Scute"), (fx, fy, "Applications")):
            body += text(name, x, bar + y + d["label"]["drop"] + d["text"] * .36, d["text"], ink, SYSTEM, .5)
        yield wide, bar + high, body


def setup(scale):
    s, colours = brand.TABLE["setup"], brand.TABLE["colours"]
    (wide, high), bar, places, words = s["window"], 32, s["places"], {k: said(v) for k, v in s["words"].items()}
    px, py = places["page"][:2]
    points = {k: v[1] * 96 / 72 for k, v in s["fonts"].items()}
    line = lambda place, t, colour="ink", font="text": text(
        t, px + places[place][0], bar + py + places[place][1] + points[font] * (1.05 if font == "title" else 1.1),
        points[font], colours[colour], s["fonts"][font][2])
    start = lambda found: (said(s["start"][found][0]), s["start"][found][1])
    folder = line("folder_label", words["folder_label"], "dim") + line("folder", FOLDER, "link")
    (bx, by, bw, bh), (cx, cy, cw, ch) = places["bar"], places["check"]
    track = lambda share, colour: box(px + bx, bar + py + by, bw * share, bh, colours[colour])
    check = (box(px + cx + .5, bar + py + cy + 3.5, 13, 13, "#FFFFFF", 2, "#8A8A8A")
             + line("check_label", words["remove_settings"]))
    pages = [(*start("*"), words["cancel"], folder), (*start("1"), words["cancel"], folder),
             (words["installing"], None, None, track(1, "track") + track(.6, "bar")),
             (words["installed"], words["open"], words["close"], ""),
             (words["remove_title"], words["remove"], words["cancel"], line("note", words["remove_open"], "dim") + check)]
    for title, go, leave, more in pages:
        body = box(0, 0, wide, bar + high, colours["ground"])
        body += picture(f'{brand.ROOT}/packaging/windows/side-{scale * 100}.bmp', 0, bar, *s["side"])
        body += text(words["window"], 14, 20.5, 12, "#FFFFFF")
        x = wide - 24
        body += (f'<path d="M{x} 11l10 10m0-10l-10 10M{x - 92} 16h10" stroke="#FFFFFF" fill="none"/>'
                 f'<rect x="{x - 46}" y="11" width="10" height="10" fill="none" stroke="#6B6D80"/>')
        body += line("title", title, font="title") + more
        for place, words_on in (("go", go), ("leave", leave)):
            if words_on:
                bx0, by0, bw0, bh0 = places[place]
                body += button(bx0, bar + by0, bw0, bh0, words_on, s["fonts"]["text"][2], points["text"])
        yield wide, bar + high, body


def msi(scale):
    """WiX's own pages (WixUI_InstallDir) with our two pictures; its places are in dialog units, 4/3 of a pixel."""
    m, unit, bar, ink = brand.TABLE["msi"], 4 / 3, 32, "#000000"
    wide, high = round(370 * unit), round(270 * unit)
    # At 100 % Windows may shrink a picture by leaving out pixels: the worst it can look.
    shrink = ("-sample", f'{100 * scale / m["scale"]}%')
    at = lambda place, t, size=10, font=SYSTEM: text(t, place[0] * unit, bar + place[1] * unit + size, size, ink, font)
    keys = lambda *names: "".join(button(x * unit, bar + 243 * unit, 56 * unit, 17 * unit, n, size=11)
                                  for x, n in zip((180, 236, 304), names))
    full = lambda t, y, words_on, more, *names: (
        picture(f'{brand.ROOT}/packaging/windows/{m["dialog"]["file"]}', 0, bar, *m["dialog"]["size"], *shrink)
        + at((135, 20), t, 16, SYSTEM_BOLD) + at((135, 36), "Setup Wizard", 16, SYSTEM_BOLD) + at((135, y), words_on)
        + more + keys(*names))
    inner = lambda t, sub, more, *names: (
        picture(f'{brand.ROOT}/packaging/windows/{m["banner"]["file"]}', 0, bar, *m["banner"]["size"], *shrink)
        + at((15, 6), t, 12, SYSTEM_BOLD) + at((25, 23), sub) + more + keys(*names))
    pages = [full("Welcome to the Scute", 80, "The Setup Wizard will install Scute on your computer.", "",
                  "Back", "Next", "Cancel"),
             inner("Destination Folder", "Click Next to install to the default folder or click Change to choose another.",
                   at((20, 60), "Install Scute to:") + box(20 * unit, bar + 100 * unit, 320 * unit, 18 * unit, "#FFFFFF", 0, "#8A8A8A")
                   + at((23, 103), "C:\\Program Files\\Scute") + button(20 * unit, bar + 120 * unit, 56 * unit, 17 * unit, "Change...", size=11),
                   "Back", "Next", "Cancel"),
             inner("Ready to install Scute", "", at((25, 70), "Click Install to begin the installation."),
                   "Back", "Install", "Cancel"),
             inner("Installing Scute", "", at((20, 65), "Please wait while the Setup Wizard installs Scute.")
                   + box(20 * unit, bar + 115 * unit, 330 * unit, 10 * unit, "#E6E6E6") + box(20 * unit, bar + 115 * unit, 200 * unit, 10 * unit, "#06B025"),
                   "Back", "Next", "Cancel"),
             full("Completed the Scute", 70, "Click the Finish button to exit the Setup Wizard.",
                  box(135 * unit, bar + 190 * unit, 12, 12, "#0067C0") + at((146, 189), "Launch Scute")
                  + f'<path d="M{135 * unit + 3} {bar + 190 * unit + 6}l2.5 2.5l4-5" fill="none" stroke="#FFFFFF"/>',
                  "Back", "Finish", "Cancel")]
    for body in pages:
        yield wide, bar + high, (box(0, 0, wide, bar + high, "#F0F0F0") + box(0, 0, wide, bar, "#FFFFFF")
                                 + text("Scute Setup", 14, 20.5, 12, ink) + body)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    for draw in (dmg, setup, msi):
        for scale in (1, 2):
            windows, x, sheet = list(draw(scale)), GAP, ""
            for wide, high, body in windows:
                sheet += (f'<svg x="{x}" y="{GAP}" width="{wide}" height="{high}" viewBox="0 0 {wide} {high}">'
                          f'{body}</svg>')
                x += wide + GAP
            high += 2 * GAP
            brand.raster(OUT / f"{draw.__name__}-{scale * 100}.png", f"0 0 {x} {high}", x * scale, high * scale,
                         box(0, 0, x, high, "#9AA0AE") + sheet)


if __name__ == "__main__":
    main()
