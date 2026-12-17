#!/bin/sh
# The grid's test card: run the twin with SHELL pointing here to see every kind of text the grid draws.
#   SHELL=$PWD/crates/twin/card.sh cargo run -q -p seesaw-twin -- /abs/out.png 1180 760 1.25 3
e=$(printf '\033')
p() { printf '%s\n' "$@"; }
printf '%s' "${e}[0m"
# CARD=full fills the screen with coloured text instead (for timing the paint: RUST_LOG=seesaw::grid=debug).
if [ "$CARD" = full ]; then
  i=0
  while [ $i -lt 80 ]; do
    printf '%s' "${e}[3$((i % 8))m"; cat /etc/services | head -c 2000 | tr -d '\n\t' | cut -c$((i+1))-$((i+200)); i=$((i+1))
  done
  exec sleep 600
fi
p "Plain ABCDEFGHIJ abcdefghij 0123456789 {}[]()<>=!~|&*%\$#@ -> => != <= /* */"
printf '%s\n' "${e}[1mBold${e}[0m ${e}[3mItalic${e}[0m ${e}[1;3mBoth${e}[0m ${e}[2mFaint${e}[0m ${e}[7mInverse${e}[0m ${e}[9mStrike${e}[0m ${e}[53mOverline${e}[0m ${e}[5mBlink${e}[0m"
printf '%s\n' "${e}[4mSingle${e}[0m ${e}[4:2mDouble${e}[0m ${e}[4:3mCurly${e}[0m ${e}[4:4mDotted${e}[0m ${e}[4:5mDashed${e}[0m ${e}[4:3;58:2::255:80:80mRed curl${e}[0m ${e}[4;58:5:45mCyan line${e}[0m"
printf '%s\n' "${e}[30;44m user ${e}[34;43m${e}[30;43m ~/work/seesaw ${e}[33;42m${e}[30;42m main ±  x ${e}[32;49m${e}[0m ${e}[34m${e}[44;30m round ${e}[0m${e}[34m${e}[0m ${e}[34m${e}[44;30m left ${e}[0m ${e}[45;30m slant ${e}[35;49m${e}[0m"
printf '%s\n' "${e}[30;44m user ${e}[34;43m${e}[30;43m ~/work/seesaw ${e}[33;42m${e}[30;42m main ± ${e}[32;49m${e}[0m  "
p "┌─┬─┐ ┏━┳━┓ ╔═╦═╗ ╭─┬─╮ ┍━┑ ╓─╖ ╒═╕ ┄┄┅┅ ┈┈┉┉ ╌╌╍╍ ╱╲╳ ╴╵╶╷ ╸╹╺╻ ╼╽╾╿"
p "├─┼─┤ ┣━╋━┫ ╠═╬═╣ │ │ │ ┝━┥ ╟─╢ ╞═╡ ┆┇┊┋╎╏ ╪╫ ┽┾┿╀╁╂╃╄╅╆╇╈╉╊"
p "└─┴─┘ ┗━┻━┛ ╚═╩═╝ ╰─┴─╯ ┕━┙ ╙─╜ ╘═╛ ▀▁▂▃▄▅▆▇█▉▊▋▌▍▎▏▐░▒▓▔▕ ▖▗▘▙▚▛▜▝▞▟"
p "🬀🬁🬂🬃🬄🬅🬆🬇🬈🬉🬊🬋🬌🬍🬎🬏🬐🬑🬒🬓🬔🬕🬖🬗🬘🬙🬚🬛🬜🬝🬞🬟🬠🬡🬢🬣🬤🬥🬦🬧🬨🬩🬪🬫🬬🬭🬮🬯🬰🬱🬲🬳🬴🬵🬶🬷🬸🬹🬺🬻 ◢◣◤◥"
p "⠁⠂⠄⡀⠈⠐⠠⢀ ⣿⣾⣽⣻⢿⡿⣟⣯⣷ ⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏ █▓▒░ ████████"
p "Icons:    󰊢     Emoji: 😀 🎉 👍🏽 🇫🇷 Wide: 日本語 한국어 中文 Combining: é ñ ẽ̃"
p "Emoji: 😀|👍🏽|👨‍👩‍👧‍👦|🇫🇷|1️⃣|❤︎|❤️|☺|☺️|🎉|end"
printf '%s\n' "${e}[38;5;240mDim 240${e}[0m ${e}[38;2;40;40;60mNear ground${e}[0m ${e}[41m red ${e}[42m green ${e}[43m yellow ${e}[44m blue ${e}[45m magenta ${e}[46m cyan ${e}[0m ${e}[48;2;200;200;200;30m light ground ${e}[0m"
printf '%s' "\$ cursor here: "
exec sleep 600
