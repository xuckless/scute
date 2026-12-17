#!/usr/bin/env python3
"""Draws the brand from one geometry: the marks and README pictures (assets/brand, animated SVG that rests with
reduced motion and follows light and dark), and the app icon (packaging: SVG, PNG sizes, .ico, .icns).

Needs fontTools and ImageMagick. Run it again after changing a number here; nothing it writes is edited by hand.
"""
import io, math, struct, subprocess
from pathlib import Path
from fontTools.ttLib import TTFont
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen

ROOT = Path(__file__).resolve().parent.parent
BRAND, ICONS = ROOT / "assets/brand", ROOT / "packaging/linux/icons"
GROUND, INK, DEEP = "#030A22", "#8CCBFF", "#0B4A86"
TILT = 14
ID = "dev.seesaw.Seesaw"


def pts(ps):
    return "M" + "L".join(f"{x:.2f} {y:.2f}" for x, y in ps) + "Z"


def plank(cx, cy, half, thick, tilt=TILT):
    c, s = math.cos(math.radians(-tilt)), math.sin(math.radians(-tilt))
    return pts([(cx + x * c - y * s, cy + x * s + y * c) for x, y in
                [(-half, -thick / 2), (half, -thick / 2), (half, thick / 2), (-half, thick / 2)]])


def caret(cx, tip, foot, half, thick):
    """A prompt's chevron standing up: its outer tip at `tip`, its feet cut level at `foot`."""
    slope = half / (foot - tip)
    inner = tip + thick / math.sin(math.atan(slope))
    run = thick / math.cos(math.atan(slope))
    return pts([(cx, tip), (cx + half, foot), (cx + half - run, foot), (cx, inner), (cx - half + run, foot),
                (cx - half, foot)])


def squircle(size=256, n=5.0, steps=256):
    r = size / 2
    f = lambda v: math.copysign(abs(v) ** (2 / n), v)
    return pts([(r + r * f(math.cos(2 * math.pi * i / steps)), r + r * f(math.sin(2 * math.pi * i / steps)))
                for i in range(steps)])


ROCK = ("@keyframes rock{0%,38%{transform:rotate(0)}50%,88%{transform:rotate(%ddeg)}100%%{transform:rotate(0)}}"
        .replace("%,", "%%,").replace("0%{", "0%%{").replace("8%{", "8%%{") % (2 * TILT))
MOVE = "animation-duration:4s;animation-iteration-count:infinite;animation-timing-function:cubic-bezier(.5,0,.2,1)"


def rocking(y):
    return ROCK + f".rock{{transform-origin:128px {y}px;animation-name:rock;{MOVE}}}"


# Each mark: an idea, its shapes in a 256 box (at rest) and what moves.
# prompt: the prompt itself, >_ stood up, is the seesaw. balance: a command and a picture, one up as the other goes
# down. levels: two panes trading height, the sum always the same.
bar = lambda x, h: f"M{x} {216 - h}H{x + 72}V216H{x}Z"
MARKS = {
    "prompt": (rocking(94), f'<path class="rock" d="{plank(128, 94, 92, 24)}"/>'
                            f'<path d="{caret(128, 116, 208, 66, 24)}"/>'),
    "balance": (rocking(150), f'<g class="rock"><path d="{plank(128, 150, 96, 16)}"/>'
                              f'<path d="{plank(52.3, 130.7, 22, 44)}"/>'
                              f'<circle cx="188.9" cy="97.8" r="27"/></g>'
                              f'<path d="{pts([(128, 168), (158, 214), (98, 214)])}"/>'),
    "levels": ("@keyframes a{0%,38%{transform:scaleY(1)}50%,88%{transform:scaleY(2.2)}100%{transform:scaleY(1)}}"
               "@keyframes b{0%,38%{transform:scaleY(1)}50%,88%{transform:scaleY(.4545)}100%{transform:scaleY(1)}}"
               f".a,.b{{transform-origin:128px 216px;{MOVE}}}.a{{animation-name:a}}.b{{animation-name:b}}",
               f'<path class="a" d="{bar(48, 80)}"/><path class="b" d="{bar(136, 176)}"/>'),
}
CALM = "@media(prefers-reduced-motion:reduce){*{animation:none!important}}"
DAY = f".ink{{fill:{DEEP}}}@media(prefers-color-scheme:dark){{.ink{{fill:{INK}}}}}"


def svg(w, h, style, body):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}">'
            f"<style>{style}{CALM}</style>{body}</svg>\n")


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


def png(path, size, body):
    """Drawn four times too large, then down, so the edges come out clean; see-through around it."""
    k = size * 4 / 256
    args = ["magick", "-size", f"{size * 4}x{size * 4}", "xc:none", "-stroke", "none"]
    for d, fill in body:
        args += ["-fill", fill, "-draw", f"scale {k},{k} path '{d}'"]
    subprocess.run([*args, "-filter", "box", "-resize", f"{size}x{size}", "-strip", f"png32:{path}"], check=True)


def icon(size):
    """The app icon. Small ones are a drawing of their own: fewer, thicker, flatter shapes."""
    small = size <= 32
    shape = (plank(128, 92, 88, 34, 12) + caret(128, 124, 212, 72, 36)) if small else (
        plank(128, 98, 78, 21) + caret(128, 117, 196, 57, 21))
    return [(squircle(), GROUND), (shape, INK)]


def main():
    BRAND.mkdir(parents=True, exist_ok=True)
    for name, (style, body) in MARKS.items():
        (BRAND / f"{name}.svg").write_text(svg(256, 256, DAY + style, f'<g class="ink">{body}</g>'))
        still = f'<g fill="#000">{body}</g>'.replace(' class="rock"', "")
        (BRAND / f"{name}-one-colour.svg").write_text(svg(256, 256, "", still))
        text, end = words(TEXT, "Seesaw", 276, 178, 150)
        (BRAND / f"{name}-wordmark.svg").write_text(
            svg(round(end + 16), 256, DAY + style + ".word{fill:#0A1020}@media(prefers-color-scheme:dark){.word{fill:#F4F8FF}}",
                f'<g class="ink">{body}</g><path class="word" d="{text}"/>'))

    two_way()
    (ICONS / f"{ID}.svg").write_text(
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="256" height="256">'
        + "".join(f'<path d="{d}" fill="{fill}"/>' for d, fill in icon(256)) + "</svg>\n")
    shots = {}
    for s in (16, 24, 32, 48, 64, 128, 256, 512, 1024):
        out = ICONS / f"{s}x{s}" / f"{ID}.png" if s < 1024 else BRAND / "icon-1024.png"
        out.parent.mkdir(parents=True, exist_ok=True)
        png(out, s, icon(s))
        shots[s] = out
    subprocess.run(["magick", *[str(shots[s]) for s in (16, 24, 32, 48, 64, 256)], str(ROOT / "packaging/seesaw.ico")],
                   check=True)
    kinds = [(b"icp4", 16), (b"icp5", 32), (b"icp6", 64), (b"ic07", 128), (b"ic08", 256), (b"ic09", 512), (b"ic10", 1024)]
    parts = b"".join(k + struct.pack(">I", 8 + len(d)) + d for k, d in ((k, shots[s].read_bytes()) for k, s in kinds))
    (ROOT / "packaging/seesaw.icns").write_bytes(b"icns" + struct.pack(">I", 8 + len(parts)) + parts)


def two_way():
    """The product in one picture: the film's playhead moves and the command that made it is rewritten."""
    steps, hold = [8, 24, 40, 16], 25
    x0, size = 48, 26
    line, x = words(MONO, "see film.mp4 --at 0:", x0 + 32, 78, size)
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


TEXT, MONO = "GeistPlus-SemiBold.ttf", "GeistMono-Regular.ttf"
if __name__ == "__main__":
    main()
