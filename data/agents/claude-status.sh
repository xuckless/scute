#!/bin/sh
# Scute's Claude Code hook (Apache-2.0). Claude Code passes the hook's JSON on stdin; only its event name is read.
# - As a session starts, in Scute or Rex, it tells the agent in one line where Scute's skill is, if that is installed.
# - In Scute, it tells the terminal what Claude is doing with OSC 7501, the program status shown on the tab. (In Rex,
#   Claude Code says that itself.)
[ -n "$SCUTE$REX_BLOCK" ] || exit 0
event=$(sed -n 's/.*"hook_event_name" *: *"\([A-Za-z]*\)".*/\1/p' | head -n 1)
skill=$(dirname "$0")/scute/SKILL.md
if [ "$event" = SessionStart ] && [ -f "$skill" ]; then
  where=Scute
  [ -n "$SCUTE" ] || where='a Rex terminal, which the person may be looking at in Scute'
  echo "You are in $where. It can do more than a plain shell: show pictures, charts and pages beside you, use other terminals, reach other agents. When that would help, read $skill."
fi
[ -n "$SCUTE" ] || exit 0
case $event in
  UserPromptSubmit|PreToolUse) state=working ;;
  Notification) state=blocked:kind=permission ;;
  Stop) state=done ;;
  *) state=idle ;;
esac
# An agent's commands have no terminal of their own: it is the one of the nearest program above that has.
tty=/dev/tty
pid=$PPID
# (`true`: where `:` can't write, a POSIX shell ends the script.)
while ! { true > "$tty"; } 2>/dev/null && [ "${pid:-0}" -gt 1 ]; do
  tty=/dev/$(ps -o tty= -p "$pid" | tr -d ' ')
  pid=$(ps -o ppid= -p "$pid" | tr -d ' ')
done
{ printf '\033]7501;state=%s:app=claude\033\\' "$state" > "$tty"; } 2>/dev/null
exit 0
