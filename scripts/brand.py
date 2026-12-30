#!/usr/bin/env python3
"""Draws the brand from one geometry: the mark, wordmark and README pictures (assets/brand) and the app icon
(packaging: SVG, PNG sizes, .ico, .icns) and the pictures of the dmg, the Windows setup and the msi, whose sizes,
places and words are packaging/installers.json.

Scute is skink's sister: skink's frame and colours (Tokyo Night ground, the teal-blue-violet edge), and inside it a
prompt, `>_`, whose `>` is two scutes (the overlapping plates of a skink's skin), smooth, the upper one casting a tight
shadow on the lower. One drawing for every size. Its colours are slots: `COOK` keeps them open, and the app fills them
from the theme in use (crates/app/src/icon.rs).

Needs fontTools, ImageMagick and librsvg's rsvg-convert. Run it again after changing a number here; nothing it
writes is edited by hand.
"""
import json, math, struct, subprocess
from pathlib import Path
from fontTools.ttLib import TTFont
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen

ROOT = Path(__file__).resolve().parent.parent
BRAND, ICONS = ROOT / "assets/brand", ROOT / "packaging/linux/icons"
ID, NAME, COOK = "cc.skink.Scute", "scute", "scute-cook.svg"
# skink's: its ground, the edge's stops (data/apps/skink.svg), and its pale ink.
NIGHT, PALE = "#1A1B26", "#C0CAF5"
STOPS = [(0, (0x73, 0xDA, 0xCA)), (.55, (0x7A, 0xA2, 0xF7)), (1, (0xBB, 0x9A, 0xF7))]
GROUND, INK = "#030A22", "#8CCBFF"  # the README picture's (two_way)
# In a 256 box: the two plates (a segment and its half-width), the gap that shows which lies on top, the cursor.
PLATES = [((70, 186), (150, 128), 27), ((70, 70), (150, 128), 27)]  # lower first, the upper overlaps it
GAP, CURSOR = 8, (166, 180, 214, 202)
EDGE = 4  # the frame's stroke
# How deep the lower plate lies under the upper one: the ground over it, and the shadow's strength and reach.
DEEP, SHADE, REACH = .24, .5, 20
# The icon's slots: the ground from top to bottom, the plates' and the edge's three stops, the cursor.
COLOURS = {"top": "#272A3F", "bottom": "#14151F", "first": "#73DACA", "second": "#7AA2F7", "third": "#BB9AF7",
           "cursor": PALE}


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


def colour(t):
    t = max(0.0, min(1.0, t))
    (t0, c0), (t1, c1) = next((STOPS[i], STOPS[i + 1]) for i in range(len(STOPS) - 1) if t <= STOPS[i + 1][0])
    k = (t - t0) / (t1 - t0)
    return "#" + "".join(f"{round(x + (y - x) * k):02X}" for x, y in zip(c0, c1))


def fades(name, ends, stops):
    """A gradient between two points of the 256 box; a stop is where, its colour and how solid it is."""
    (x1, y1), (x2, y2) = ends
    return (f'<linearGradient id="{name}" gradientUnits="userSpaceOnUse" x1="{x1:.1f}" y1="{y1:.1f}" x2="{x2:.1f}" y2="{y2:.1f}">'
            + "".join(f'<stop offset="{t}" stop-color="{c}" stop-opacity="{o}"/>' for t, c, o in stops) + "</linearGradient>")


def art(frame=True):
    """The icon in a 256 box, as SVG with its colours as `{slots}`; `frame` off gives the bare mark. Plain shapes and
    gradients only, no filter or mask, so every system's own SVG reader draws it the same."""
    lower, (a, b, r) = PLATES
    # Straight away from the upper plate's lower edge: where its shadow falls.
    (ax, ay), (bx, by) = a, b
    long = math.hypot(bx - ax, by - ay)
    away = (-(by - ay) / long, (bx - ax) / long)
    edge = [((ax + bx) / 2 + away[0] * d, (ay + by) / 2 + away[1] * d) for d in (r, r + REACH)]
    three = [(0, "{first}", 1), (.55, "{second}", 1), (1, "{third}", 1)]
    out = "<defs>" + fades("plate", ((50, 44), (190, 214)), three) + fades(
        "shade", edge, [(0, "#000000", SHADE), (.4, "#000000", SHADE * .3), (1, "#000000", 0)])
    if frame:
        out += (fades("edge", ((0, 0), (256, 256)), three)
                + fades("ground", ((0, 0), (0, 256)), [(0, "{top}", 1), (1, "{bottom}", 1)]))
    out += "</defs>"
    if frame:
        out += (f'<path d="{squircle()}" fill="url(#edge)"/>'
                f'<path d="{squircle(256 - 2 * EDGE, at=EDGE)}" fill="url(#ground)"/>')
    under = capsule(*lower)
    x0, y0, x1, y1 = CURSOR
    return out + (f'<path d="{under}" fill="url(#plate)"/><path d="{under}" fill="{{bottom}}" fill-opacity="{DEEP}"/>'
                  f'<path d="{under}" fill="url(#shade)"/><path d="{capsule(a, b, r)}" fill="url(#plate)"/>'
                  f'<rect x="{x0}" y="{y0}" width="{x1 - x0}" height="{y1 - y0}" rx="{(y1 - y0) / 2}" fill="{{cursor}}"/>')


def mark(frame=True):
    """The icon's drawing in the brand's own colours."""
    out = art(frame)
    for slot, c in COLOURS.items():
        out = out.replace("{" + slot + "}", c)
    return out


def svg(w, h, style, body):
    style = f"<style>{style}{CALM}</style>" if style else ""
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}">'
            f"{style}{body}</svg>\n")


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
    drawn = subprocess.run(["rsvg-convert"], input=page.encode(), stdout=subprocess.PIPE, check=True).stdout
    subprocess.run(["magick", "png:-", "-strip", *how, str(out)], input=drawn, check=True)


def png(path, size, body, fill=1.0):
    """The SVG drawn at the size it is shown, the art filling `fill` of it, see-through around it."""
    side = 256 / fill
    raster(f"png32:{path}", f"{(256 - side) / 2:.3f} {(256 - side) / 2:.3f} {side:.3f} {side:.3f}", size, size, body)


def main():
    BRAND.mkdir(parents=True, exist_ok=True)
    big = mark()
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
    (BRAND / COOK).write_text(svg(256, 256, "", art()))
    shots = {}
    for s in (16, 24, 32, 48, 64, 128, 256, 512, 1024):
        out = ICONS / f"{s}x{s}" / f"{ID}.png" if s < 1024 else BRAND / "icon-1024.png"
        out.parent.mkdir(parents=True, exist_ok=True)
        png(out, s, big)
        shots[s] = out
    subprocess.run(["magick", *[str(shots[s]) for s in (16, 24, 32, 48, 64, 256)], str(ROOT / f"packaging/{NAME}.ico")],
                   check=True)
    kinds = [(b"icp4", 16), (b"icp5", 32), (b"icp6", 64), (b"ic07", 128), (b"ic08", 256), (b"ic09", 512), (b"ic10", 1024)]
    mac = {}
    for _, s in kinds:
        mac[s] = BRAND / f".mac-{s}.png"
        png(mac[s], s, big, MAC)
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


def ground(wide, high):
    """The icon's ground, with a soft light of the edge's first and last colours in two corners."""
    f, c = TABLE["glow"], COLOURS
    light = lambda name, x, y, of: (
        f'<radialGradient id="{name}" gradientUnits="userSpaceOnUse" cx="{x}" cy="{y}" r="{f["reach"] * max(wide, high):.1f}">'
        f'<stop offset="0" stop-color="{of}" stop-opacity="{f["opacity"]}"/><stop offset="1" stop-color="{of}" stop-opacity="0"/>'
        f'</radialGradient>')
    fill = lambda name: f'<rect width="{wide}" height="{high}" fill="url(#{name})"/>'
    return (f'<defs>{fades("sheet", ((0, 0), (0, high)), [(0, c["top"], 1), (1, c["bottom"], 1)])}'
            f'{light("dawn", 0, 0, c["first"])}{light("dusk", wide, high, c["third"])}</defs>'
            + fill("sheet") + fill("dawn") + fill("dusk"))


def placed(x, y, size, body):
    return f'<svg x="{x}" y="{y}" width="{size}" height="{size}" viewBox="0 0 256 256">{body}</svg>'


def dmg_picture():
    """The dmg window's ground, a plate under each name, and the arrow."""
    d = TABLE["dmg"]
    (wide, high), (w, _) = d["picture"], d["window"]
    label, arrow = d["label"], d["arrow"]
    body = ground(wide, high)
    lw, lh = label["size"]
    for x, y in (d["icons"][name] for name in label["names"]):
        body += (f'<rect x="{x - lw / 2}" y="{y + label["drop"] - lh / 2}" width="{lw}" height="{lh}" rx="{lh / 2}"'
                 f' fill="{both_ways(colour(x / w))}"/>')
    a, b, y, head = arrow["from"], arrow["to"], arrow["y"], arrow["head"]
    return body + (f'<path d="M{a} {y}H{b}M{b - head} {y - head}L{b} {y}L{b - head} {y + head}" fill="none"'
                   f' stroke="{PALE}" stroke-width="{arrow["stroke"]}"/>')


def side(wide, high, mark_at):
    """The band beside the setup's and the msi's words: the bare mark on the ground."""
    return ground(wide, high) + placed(*mark_at, mark(frame=False))


def msi_picture(part):
    """Paper where the msi writes its black words, and our band beside them."""
    m = TABLE["msi"]
    (wide, high), band = m[part]["size"], m[part]["side"]
    drawn = {"dialog": lambda: side(band, high, m[part]["mark"]),
             "banner": lambda: f'<rect x="{wide - band}" width="{band}" height="{high}" fill="{NIGHT}"/>'
                               + placed(*m[part]["mark"], mark(frame=False))}[part]()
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
    s = TABLE["setup"]
    wide, high = s["side"]
    for scale in s["scales"]:
        raster(f"BMP3:{windows}/side-{round(scale * 100)}.bmp", f"0 0 {wide} {high}", round(wide * scale),
               round(high * scale), side(wide, high, s["mark"]), "-alpha", "off", "-type", "truecolor")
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
