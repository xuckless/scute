#!/bin/sh
# Seesaw's Claude Code hook (Apache-2.0): tells the terminal what Claude is doing with OSC 7501, the program status
# Seesaw and Rex show on the tab. Claude Code passes the hook's JSON on stdin; only its event name is read.
# Does nothing outside Seesaw or Rex, or without a terminal to write to.
[ -n "$SEESAW$REX_SESSION" ] || exit 0
event=$(sed -n 's/.*"hook_event_name" *: *"\([A-Za-z]*\)".*/\1/p' | head -n 1)
case $event in
  UserPromptSubmit|PreToolUse) state=working ;;
  Notification) state=blocked:kind=permission ;;
  Stop) state=done ;;
  *) state=idle ;;
esac
{ printf '\033]7501;state=%s:app=claude\033\\' "$state" > /dev/tty; } 2>/dev/null
exit 0
