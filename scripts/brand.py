#!/usr/bin/env python3
"""Draws the brand from one geometry: the mark, wordmark and README pictures (assets/brand) and the app icon
(packaging: SVG, PNG sizes, .ico, .icns) and the pictures of the dmg, the Windows setup and the msi, whose sizes,
places and words are packaging/installers.json.

Scute is skink's sister: skink's frame and colours (Tokyo Night ground, the teal-blue-violet edge), and inside it a
prompt, `>_`, whose `>` is two scutes (the overlapping plates of a skink's skin), filled with the backdrop's own
Bayer-dithered cloud field. Small icons are a drawing of their own: flat plates, no dither.

Needs fontTools and ImageMagick (with its rsvg delegate). Run it again after changing a number here; nothing it
writes is edited by hand.
"""
import json, math, struct, subprocess
from pathlib import Path
from fontTools.ttLib import TTFont
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen

ROOT = Path(__file__).resolve().parent.parent
BRAND, ICONS = ROOT / "assets/brand", ROOT / "packaging/linux/icons"
ID, NAME = "cc.skink.Scute", "scute"
# skink's: its ground, the edge's stops (data/apps/skink.svg), and its pale ink.
NIGHT, PALE = "#1A1B26", "#C0CAF5"
STOPS = [(0, (0x73, 0xDA, 0xCA)), (.55, (0x7A, 0xA2, 0xF7)), (1, (0xBB, 0x9A, 0xF7))]
GROUND, INK = "#030A22", "#8CCBFF"  # the README picture's (two_way)
# In a 256 box: the two plates (a segment and its half-width), the gap that shows which lies on top, the cursor.
PLATES = [((70, 186), (150, 128), 27), ((70, 70), (150, 128), 27)]  # lower first, the upper overlaps it
GAP, CURSOR = 8, (166, 180, 214, 202)
EDGE, CELL, BANDS = 8, 6, 14  # frame stroke, dither cell, colour steps
BAYER = [[0, 32, 8, 40, 2, 34, 10, 42], [48, 16, 56, 24, 50, 18, 58, 26], [12, 44, 4, 36, 14, 46, 6, 38],
         [60, 28, 52, 20, 62, 30, 54, 22], [3, 35, 11, 43, 1, 33, 9, 41], [51, 19, 59, 27, 49, 17, 57, 25],
         [15, 47, 7, 39, 13, 45, 5, 37], [63, 31, 55, 23, 61, 29, 53, 21]]


def pts(ps):
    return "M" + "L".join(f"{x:.2f} {y:.2f}" for x, y in ps) + "Z"


def squircle(size=256, n=5.0, steps=256, at=0.0):
    r = size / 2
    f = lambda v: math.copysign(abs(v) ** (2 / n), v)
    return pts([(at + r + r * f(math.cos(2 * math.pi * i / steps)), at + r + r * f(math.sin(2 * math.pi * i / steps)))
                for i in range(steps)])


def capsule(a, b, r, grow=0.0, steps=24):
    """A plate: the points within `r` of the segment a-b, as an outline."""
    (ax, ay), (bx, by), r = a, b, r + grow
    t = math.atan2(by - ay, bx - ax)
    arc = lambda cx, cy, t0: [(cx + r * math.cos(t0 + math.pi * i / steps), cy + r * math.sin(t0 + math.pi * i / steps))
                              for i in range(steps + 1)]
    return pts(arc(bx, by, t - math.pi / 2) + arc(ax, ay, t + math.pi / 2))


def near(p, a, b):
    (px, py), (ax, ay), (bx, by) = p, a, b
    dx, dy = bx - ax, by - ay
    k = max(0.0, min(1.0, ((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)))
    return math.hypot(px - ax - k * dx, py - ay - k * dy)


def colour(t):
    t = max(0.0, min(1.0, t))
    (t0, c0), (t1, c1) = next((STOPS[i], STOPS[i + 1]) for i in range(len(STOPS) - 1) if t <= STOPS[i + 1][0])
    k = (t - t0) / (t1 - t0)
    return "#" + "".join(f"{round(x + (y - x) * k):02X}" for x, y in zip(c0, c1))


def cloud(x, y):
    """The backdrop's field, in small: a warped sum of waves, 0..1."""
    u, v = x / 256, y / 256
    u, v = u + .18 * math.sin(5.1 * v + 1.3), v + .18 * math.sin(4.3 * u + .4)
    return .5 + .25 * math.sin(6.3 * u + 2.1 * v) + .25 * math.sin(3.7 * v - 4.9 * u + 1.7)


def dither(density, wide=256, high=256, cell=CELL, span=512):
    """Bayer cells where `density(x, y)` beats the threshold, one path per colour band along the diagonal, which runs
    from teal to violet as x + y goes from 0 to `span`."""
    bands = {}
    for j in range(high // cell + 1):
        for i in range(wide // cell + 1):
            x, y = i * cell + cell / 2, j * cell + cell / 2
            if density(x, y) > (BAYER[j % 8][i % 8] + .5) / 64:
                band = min(BANDS - 1, round((x + y) / span * (BANDS - 1)))
                bands.setdefault(band, []).append(f"M{i * cell} {j * cell}h{cell}v{cell}h-{cell}Z")
    return "".join(f'<path fill="{colour(b / (BANDS - 1))}" d="{"".join(d)}"/>' for b, d in sorted(bands.items()))


def mark(size, frame=True):
    """The icon's drawing in a 256 box, as SVG; `frame` off gives the bare mark for the wordmark."""
    small = size <= 64
    edge = ('<linearGradient id="e" x1="0" y1="0" x2="1" y2="1">'
            + "".join(f'<stop offset="{t}" stop-color="{colour(t)}"/>' for t, _ in STOPS) + "</linearGradient>")
    out = f"<defs>{edge}</defs>"
    if frame:
        out += (f'<path d="{squircle()}" fill="{NIGHT}"/>'
                f'<path d="{squircle(256 - EDGE, at=EDGE / 2)}" fill="none" stroke="url(#e)" stroke-width="{EDGE}"/>')
    plates = PLATES
    if small:
        # Flat: the plates and their gap read at 16 px where cells would not.
        for a, b, r in plates:
            out += f'<path d="{capsule(a, b, r, GAP)}" fill="{NIGHT}"/><path d="{capsule(a, b, r + 3)}" fill="url(#e)"/>'
    else:
        inside = lambda p, k: near(p, plates[k][0], plates[k][1]) <= plates[k][2]
        clear = lambda p: all(near(p, a, b) > r + GAP for a, b, r in plates)
        if frame:
            # The sheet's faint dots, kept off the plates.
            out += f'<g opacity=".28">{dither(lambda x, y: .42 * cloud(x, y) * (clear((x, y)) and (x - 128) ** 2 + (y - 128) ** 2 < 104 ** 2))}</g>'
        for k, (a, b, r) in enumerate(plates):
            # Dense toward the tip, glassier at the root; the lower plate stops where the upper one's gap starts.
            on = lambda x, y, k=k, a=a: (inside((x, y), k) and (k == 1 or near((x, y), *plates[1][:2]) > plates[1][2] + GAP)) * (
                .5 + .55 * min(1.0, math.hypot(x - a[0], y - a[1]) / 90))
            if k == 1:
                out += f'<path d="{capsule(a, b, r, GAP)}" fill="{NIGHT}"/>'
            out += dither(on) + f'<path d="{capsule(a, b, r)}" fill="none" stroke="url(#e)" stroke-width="5"/>'
    x0, y0, x1, y1 = CURSOR
    out += f'<rect x="{x0}" y="{y0}" width="{x1 - x0}" height="{y1 - y0}" rx="{(y1 - y0) / 2}" fill="{PALE}"/>'
    return out


def svg(w, h, style, body):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}">'
            f"<style>{style}{CALM}</style>{body}</svg>\n")


CALM = "@media(prefers-reduced-motion:reduce){*{animation:none!important}}"


def words(font, text, x, y, size, spacing=0.0):
    f = TTFont(ROOT / "assets/fonts" / font)
    glyphs, cmap, k = f.getGlyphSet(), f.getBestCmap(), size / f["head"].unitsPerEm
    out = []
    for c in text:
        g = cmap[ord(c)]
        pen = SVGPathPen(glyphs, ntos=lambda v: f"{v:.2f}".rstrip("0").rstrip("."))
        glyphs[g].draw(TransformPen(pen, (k, 0, 0, -k, x, y)))
        out.append(pen.getCommands())
        x += glyphs[g].width * k + spacing
    return "".join(out), x


# The Mac's icon grid: the art fills 824 of 1024 px, centred, see-through around it.
MAC = 824 / 1024


def raster(out, view, wide, high, body, *how):
    """The part `view` of the SVG drawn `wide` by `high`, written as magick's `how` and the file name say."""
    page = f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{view}" width="{wide}" height="{high}">{body}</svg>'
    subprocess.run(["magick", "-background", "none", "svg:-", "-strip", *how, str(out)], input=page.encode(), check=True)


def png(path, size, body, fill=1.0):
    """The SVG drawn at the size it is shown, the art filling `fill` of it, see-through around it."""
    side = 256 / fill
    raster(f"png32:{path}", f"{(256 - side) / 2:.3f} {(256 - side) / 2:.3f} {side:.3f} {side:.3f}", size, size, body)


def main():
    BRAND.mkdir(parents=True, exist_ok=True)
    big = mark(256)
    (BRAND / f"{NAME}.svg").write_text(svg(256, 256, "", big))
    text, end = words(TEXT, "Scute", 284, 178, 150)
    (BRAND / f"{NAME}-wordmark.svg").write_text(
        svg(round(end + 16), 256, ".word{fill:#1A1B26}@media(prefers-color-scheme:dark){.word{fill:#E6EAFF}}",
            f'{big}<path class="word" d="{text}"/>'))
    # One ink, for the app to tint (settings): the plates, the gap cut out of the lower one, and the cursor.
    (lower, upper), (x0, y0, x1, y1) = PLATES, CURSOR
    (BRAND / f"{NAME}-one-colour.svg").write_text(svg(256, 256, "", (
        f'<defs><mask id="gap"><rect width="256" height="256" fill="#fff"/>'
        f'<path d="{capsule(*upper, GAP)}" fill="#000"/></mask></defs><g fill="#000">'
        f'<path mask="url(#gap)" d="{capsule(*lower)}"/><path d="{capsule(*upper)}"/>'
        f'<rect x="{x0}" y="{y0}" width="{x1 - x0}" height="{y1 - y0}" rx="{(y1 - y0) / 2}"/></g>')))
    two_way()
    (ICONS / f"{ID}.svg").write_text(svg(256, 256, "", big))
    shots = {}
    for s in (16, 24, 32, 48, 64, 128, 256, 512, 1024):
        out = ICONS / f"{s}x{s}" / f"{ID}.png" if s < 1024 else BRAND / "icon-1024.png"
        out.parent.mkdir(parents=True, exist_ok=True)
        png(out, s, mark(s))
        shots[s] = out
    subprocess.run(["magick", *[str(shots[s]) for s in (16, 24, 32, 48, 64, 256)], str(ROOT / f"packaging/{NAME}.ico")],
                   check=True)
    kinds = [(b"icp4", 16), (b"icp5", 32), (b"icp6", 64), (b"ic07", 128), (b"ic08", 256), (b"ic09", 512), (b"ic10", 1024)]
    mac = {}
    for _, s in kinds:
        mac[s] = BRAND / f".mac-{s}.png"
        png(mac[s], s, mark(round(s * MAC)), MAC)
    parts = b"".join(k + struct.pack(">I", 8 + len(d)) + d for k, d in ((k, mac[s].read_bytes()) for k, s in kinds))
    for f in mac.values():
        f.unlink()
    (ROOT / f"packaging/{NAME}.icns").write_bytes(b"icns" + struct.pack(">I", 8 + len(parts)) + parts)
    installers()


def luminance(hexed):
    channel = lambda v: v / 12.92 if v <= .04045 else ((v + .055) / 1.055) ** 2.4
    return sum(k * channel(int(hexed[i:i + 2], 16) / 255) for k, i in ((.2126, 1), (.7152, 3), (.0722, 5)))


def both_ways(hexed):
    """The colour, darkened until black and white text both read on it at 4.5:1 or better: Finder writes an icon's name
    in black in a light Mac and in white in a dark one, and a picture can't know which."""
    parts = [int(hexed[i:i + 2], 16) for i in (1, 3, 5)]
    return next(c for c in ("#" + "".join(f"{round(p * k / 255):02X}" for p in parts) for k in range(255, 0, -1))
                if luminance(c) <= .183)


def ground(wide, high, density, span):
    """Night with the backdrop's field on it, in cells that land on whole pixels at every quarter of a scale."""
    f = TABLE["field"]
    return (f'<rect width="{wide}" height="{high}" fill="{NIGHT}"/>'
            f'<g opacity="{f["opacity"]}">{dither(density, wide, high, f["cell"], span)}</g>')


def placed(x, y, size, body):
    return f'<svg x="{x}" y="{y}" width="{size}" height="{size}" viewBox="0 0 256 256">{body}</svg>'


def dmg_picture():
    """The dmg window's ground: the field, thin where the icons are, a plate under each name, and the arrow."""
    d = TABLE["dmg"]
    (wide, high), (w, h) = d["picture"], d["window"]
    label, arrow = d["label"], d["arrow"]
    away = lambda x, y: min(1.0, max(0.0, math.hypot((x - w / 2) / (w * .52), (y - arrow["y"]) / (h * .5)) - .72))
    body = ground(wide, high, lambda x, y: .85 * cloud(x * .8, y * .8) * away(x, y), w + h)
    lw, lh = label["size"]
    for x, y in (d["icons"][name] for name in label["names"]):
        body += (f'<rect x="{x - lw / 2}" y="{y + label["drop"] - lh / 2}" width="{lw}" height="{lh}" rx="{lh / 2}"'
                 f' fill="{both_ways(colour(x / w))}"/>')
    a, b, y, head = arrow["from"], arrow["to"], arrow["y"], arrow["head"]
    return body + (f'<path d="M{a} {y}H{b}M{b - head} {y - head}L{b} {y}L{b - head} {y + head}" fill="none"'
                   f' stroke="{PALE}" stroke-width="{arrow["stroke"]}"/>')


def side(wide, high, mark_at):
    """The band beside the setup's and the msi's words: the bare mark on the same cells as the field around it."""
    x0, y0, size = mark_at
    k = size / 256
    clear = lambda x, y: all(near(((x - x0) / k, (y - y0) / k), a, b) > r + GAP * 2 for a, b, r in PLATES)
    field = lambda x, y: cloud(x, y) * clear(x, y) * min(1.0, abs(y - high / 2) / (high / 2)) * (1 - x / wide)
    return ground(wide, high, field, wide + high) + placed(x0, y0, size, mark(256, frame=False))


def msi_picture(part):
    """Paper where the msi writes its black words, and our band beside them."""
    m = TABLE["msi"]
    (wide, high), band = m[part]["size"], m[part]["side"]
    drawn = {"dialog": lambda: side(band, high, m[part]["mark"]),
             "banner": lambda: f'<rect x="{wide - band}" width="{band}" height="{high}" fill="{NIGHT}"/>'
                               + placed(*m[part]["mark"], mark(64, frame=False))}[part]()
    return f'<rect width="{wide}" height="{high}" fill="{m["paper"]}"/>{drawn}'


def installers():
    mac, windows = ROOT / "packaging/mac", ROOT / "packaging/windows"
    for d in (mac, windows):
        d.mkdir(parents=True, exist_ok=True)
    # One TIFF with a picture per scale, each saying its density: what Finder takes the sharp one from.
    d = TABLE["dmg"]
    wide, high = d["picture"]
    pages = []
    for s in d["scales"]:
        pages.append(mac / f".background-{s}.tiff")
        raster(pages[-1], f"0 0 {wide} {high}", wide * s, high * s, dmg_picture(), "-alpha", "off", "-units",
               "PixelsPerInch", "-density", str(72 * s))
    subprocess.run(["magick", *map(str, pages), "-compress", "LZW", str(mac / "background.tiff")], check=True)
    for p in pages:
        p.unlink()
    bmp = ("-alpha", "off", "-colors", "256", "+dither", "-type", "palette", "-compress", "none")
    s = TABLE["setup"]
    wide, high = s["side"]
    for scale in s["scales"]:
        raster(f"BMP3:{windows}/side-{round(scale * 100)}.bmp", f"0 0 {wide} {high}", round(wide * scale),
               round(high * scale), side(wide, high, s["mark"]), *bmp)
    m = TABLE["msi"]
    for part in ("dialog", "banner"):
        wide, high = m[part]["size"]
        raster(f"BMP3:{windows}/{m[part]['file']}", f"0 0 {wide} {high}", wide * m["scale"], high * m["scale"],
               msi_picture(part), "-alpha", "off", "-type", "truecolor")
    # A byte order mark, so makensis reads the words as UTF-8.
    (windows / "setup.nsh").write_text(setup_words(s), encoding="utf-8-sig", newline="\n")


def setup_words(s):
    """The setup's half of packaging/installers.json as NSIS: a define per word and colour, a macro per place."""
    said = lambda text: text.replace("{version}", "${VERSION}")
    out = ["; Written by scripts/brand.py from packaging/installers.json; change it there.",
           '!define ART "${__FILEDIR__}"']
    out += [f'!define COLOUR_{k.upper()} "{v[1:]}"' for k, v in TABLE["colours"].items()]
    out += [f'!define WORD_{k.upper()} "{said(v)}"' for k, v in s["words"].items()]
    out += [f"!define WINDOW_{k} {v}" for k, v in zip(("WIDE", "HIGH"), s["window"])]
    for k, (family, points, name) in s["fonts"].items():
        out += [f'!define FONT_{k.upper()} "{family}"', f"!define FONT_{k.upper()}_POINTS {points}",
                f'!define FONT_{k.upper()}_FILE "{name}"']
    for k, at in s["places"].items():
        out += [f"!macro At_{k} window", f"  !insertmacro Place ${{window}} {' '.join(map(str, at))}", "!macroend"]
    out += ["; What the first page says and does, by how this version compares with the one here (* when none is).",
            "!macro StartWords found title go", "  ${Select} ${found}"]
    for k, (title, go) in sorted(s["start"].items(), reverse=True):
        out += [f'    ${{Case}} "{k}"' if k != "*" else "    ${CaseElse}", f'      StrCpy ${{title}} "{said(title)}"',
                f'      StrCpy ${{go}} "{go}"']
    out += ["  ${EndSelect}", "!macroend", "; The side picture drawn for this display's scale, or the next one below.",
            "!macro SidePicture"]
    for i, scale in enumerate(sorted(s["scales"], reverse=True)):
        last = i == len(s["scales"]) - 1
        out += ["  ${Else}" if last else f"  ${{{'ElseIf' if i else 'If'}}} $Dpi >= {round(96 * scale)}",
                f'    File "/oname=$PLUGINSDIR\\side.bmp" "${{ART}}\\side-{round(scale * 100)}.bmp"']
    return "\n".join(out + ["  ${EndIf}", "!macroend"]) + "\n"


def two_way():
    """The product in one picture: the film's playhead moves and the command that made it is rewritten."""
    steps, hold = [8, 24, 40, 16], 25
    x0, size = 48, 26
    line, x = words(MONO, "scee film.mp4 --at 0:", x0 + 32, 78, size)
    prompt, _ = words(MONO, ">", x0, 78, size)
    style, body = "", ""
    for i, s in enumerate(steps):
        d, end = words(MONO, f"{s:02}", x, 78, size)
        a, b = i * hold, (i + 1) * hold
        frames = (f"{a}%,{b - .01}%{{opacity:1}}{b}%,100%{{opacity:0}}" if i == 0 else
                  f"0%,{a - .01}%{{opacity:0}}{a}%,{b - .01}%{{opacity:1}}" + (f"{b}%,100%{{opacity:0}}" if b < 100 else "100%{opacity:1}"))
        style += f"@keyframes n{i}{{{frames}}}.n{i}{{opacity:{int(i == 0)};animation:n{i} 8s infinite}}"
        body += f'<path class="n{i}" fill="{INK}" d="{d}"/>'
    left, wide = 48, 624
    at = lambda s: wide * s / 48
    keys = "".join(f"{i * hold}%,{i * hold + hold - 5}%{{transform:translateX({at(s):.1f}px)}}" for i, s in enumerate(steps))
    grow = "".join(f"{i * hold}%,{i * hold + hold - 5}%{{transform:scaleX({s / 48:.4f})}}" for i, s in enumerate(steps))
    sun = "".join(f"{i * hold}%,{i * hold + hold - 5}%{{transform:translate({at(s) * .8:.0f}px,{-90 * math.sin(math.pi * s / 48):.0f}px)}}"
                  for i, s in enumerate(steps))
    end = lambda t: f"100%{{transform:{t}}}"
    ease = "8s cubic-bezier(.4,0,.2,1) infinite"
    style += (f"@keyframes knob{{{keys}{end(f'translateX({at(steps[0]):.1f}px)')}}}"
              f"@keyframes fill{{{grow}{end(f'scaleX({steps[0] / 48:.4f})')}}}"
              f"@keyframes sun{{{sun}{end(f'translate({at(steps[0]) * .8:.0f}px,{-90 * math.sin(math.pi * steps[0] / 48):.0f}px)')}}}"
              f".knob{{transform:translateX({at(steps[0]):.1f}px);animation:knob {ease}}}"
              f".fill{{transform-origin:{left}px 0;transform:scaleX({steps[0] / 48:.4f});animation:fill {ease}}}"
              f".sun{{transform:translate({at(steps[0]) * .8:.0f}px,{-90 * math.sin(math.pi * steps[0] / 48):.0f}px);animation:sun {ease}}}")
    scene = (f'<clipPath id="film"><rect x="{left}" y="112" width="{wide}" height="250" rx="14"/></clipPath>'
             f'<g clip-path="url(#film)"><rect x="{left}" y="112" width="{wide}" height="250" fill="#0B2A52"/>'
             f'<circle class="sun" cx="110" cy="270" r="34" fill="#FFD9A0"/>'
             f'<path d="M{left} 362V300L190 236L300 308L420 220L560 300L672 250V362Z" fill="#123F73"/>'
             f'<path d="M{left} 362V334L230 300L390 344L540 306L672 336V362Z" fill="#1B5A9C"/></g>'
             f'<rect x="{left}" y="390" width="{wide}" height="6" fill="#1A2A4A"/>'
             f'<rect class="fill" x="{left}" y="390" width="{wide}" height="6" fill="{INK}"/>'
             f'<circle class="knob" cx="{left}" cy="393" r="11" fill="#F4F8FF"/>')
    (BRAND / "two-way.svg").write_text(svg(
        720, 440, style, f'<rect width="720" height="440" rx="22" fill="{GROUND}"/><path fill="#5F7FA8" d="{prompt}"/>'
        f'<path fill="#F4F8FF" d="{line}"/>{body}{scene}'))


TABLE = json.loads((ROOT / "packaging/installers.json").read_text())
TEXT, MONO = "GeistPlus-SemiBold.ttf", "GeistMono-Regular.ttf"
if __name__ == "__main__":
    main()
