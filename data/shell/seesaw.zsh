# Seesaw's zsh integration (Apache-2.0, written from the OSC 133 semantic prompt spec). It marks where each prompt
# starts (A) and ends (B), where a command's output starts (C) and ends with its status (D). With the marks the
# terminal knows a prompt from output: on a resize it clears the prompt for zsh to redraw instead of rewrapping it
# into the line above, and every prompt starts on a fresh line.

[[ -o interactive ]] || return 0
[[ -n $_seesaw_marks ]] && return 0
typeset -g _seesaw_marks=1 _seesaw_ran=

_seesaw_precmd() {
  local status_=$?
  [[ -n $_seesaw_ran ]] && builtin print -n -- $'\e]133;D;'"$status_"$'\a'
  _seesaw_ran=
  # Themes may rewrite the prompt before each one: mark it again whenever the marks are gone.
  [[ $PS1 == *$'\e]133;A'* ]] || PS1=$'%{\e]133;A;redraw=1\a%}'"$PS1"$'%{\e]133;B\a%}'
}

_seesaw_preexec() {
  _seesaw_ran=1
  builtin print -n -- $'\e]133;C\a'
}

# Our prompt hook runs after every other one, so it marks the prompt the theme has just built. Prompt hooks are
# often added by .zshrc after this file runs, so the first prompt moves ours to the end and runs it.
_seesaw_first() {
  precmd_functions=(${precmd_functions:#_seesaw_first} _seesaw_precmd)
  _seesaw_precmd
}
autoload -Uz add-zsh-hook
add-zsh-hook precmd _seesaw_first
add-zsh-hook preexec _seesaw_preexec
