#!/bin/sh
# Signs one file of the Windows build, in place: the only place it is done. scripts/package.sh calls it for scute.exe
# and scee.exe, then cargo-packager (packaging/packager.json) for the uninstaller, the setup and the msi as each is
# made. $SCUTE_SIGN_COMMAND is a shell command that signs the file named after it, for example
#   SCUTE_SIGN_COMMAND='signtool sign /fd sha256 /tr http://time.example /td sha256 /n "Name on the certificate"'
# Unset, nothing is signed. Keys and passwords stay where that command keeps them, never here.
set -eu
[ -n "${SCUTE_SIGN_COMMAND:-}" ] || { echo "sign.sh: ${1##*[/\\]} is not signed (SCUTE_SIGN_COMMAND is not set)"; exit 0; }
# Git's shell would take /fd for a path and rewrite it.
export MSYS2_ARG_CONV_EXCL='*'
exec sh -c "$SCUTE_SIGN_COMMAND"' "$1"' sign "$1"
