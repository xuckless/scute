#!/bin/sh
# Cuts the page's fonts from assets/fonts into public/fonts: Latin and the few signs the page uses, as WOFF.
# Needs hb-subset (harfbuzz) and python3. Run from anywhere.
set -eu
cd "$(dirname "$0")"
from=../assets/fonts to=public/fonts
mkdir -p "$to"
for font in GeistPlus-Regular GeistPlus-Medium GeistPlus-SemiBold GeistMono-Regular; do
  hb-subset "$from/$font.ttf" --unicodes='U+0020-007E,U+00A0-00FF,U+2013,U+2014,U+2018-201D,U+2026,U+2318' \
    --output-file="$to/$font.ttf"
  # WOFF 1 is the same tables, each deflated; Python's own zlib does it.
  python3 -I - "$to/$font.ttf" "$to/$font.woff" <<'PY'
import struct, sys, zlib
data = open(sys.argv[1], "rb").read()
flavor, count = struct.unpack(">4sH", data[:6])
tables = [struct.unpack(">4sLLL", data[12 + 16 * i : 28 + 16 * i]) for i in range(count)]
offset = 44 + 20 * count
entries, body = b"", b""
for tag, checksum, start, length in tables:
    raw = data[start : start + length]
    packed = zlib.compress(raw, 9)
    packed = packed if len(packed) < length else raw
    entries += struct.pack(">4sLLLL", tag, offset + len(body), len(packed), length, checksum)
    body += packed + b"\0" * (-len(packed) % 4)
size = 12 + 16 * count + sum((t[3] + 3) & ~3 for t in tables)
header = struct.pack(">4s4sLHHLHHLLLLL", b"wOFF", flavor, offset + len(body), count, 0, size, 1, 0, 0, 0, 0, 0, 0)
open(sys.argv[2], "wb").write(header + entries + body)
PY
  rm "$to/$font.ttf"
done
cp "$from/GeistPlus-OFL.txt" "$from/GeistMono-OFL.txt" "$to/"
