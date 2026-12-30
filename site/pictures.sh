#!/bin/sh
# pictures.sh SHOTS: makes public/img and public/brand. SHOTS is a folder of window screenshots (scripts/shot.sh),
# named as in the table below; retake one, run this again. Window 1280x800 (hero: 1280x752). Needs ImageMagick.
set -eu
shots=$(realpath "${1:?usage: pictures.sh SHOTS}")
cd "$(dirname "$0")"
mkdir -p public/img public/brand
cp ../assets/brand/scute-wordmark.svg ../assets/brand/scute.svg public/brand/
# picture   shot     crop
while read -r name shot crop; do
  magick "$shots/$shot.png" -crop "$crop" +repage -strip -quality 84 -define webp:method=6 "public/img/$name.webp"
done <<'TABLE'
poster      hero     1280x720+0+0
media       media    640x620+0+40
before      film     696x462+0+70
after       two      696x462+0+70
panes       panes    1280x640+0+0
themes      themes   1040x690+232+48
rex         rex      600x470+0+0
agents      agents   880x140+0+0
TABLE
