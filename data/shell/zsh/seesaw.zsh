# Seesaw's zsh integration (Apache-2.0, written from the OSC 133 semantic prompt spec). It marks where each prompt
# starts (A) and ends (B), where a command's output starts (C, with the command line) and ends with its status (D).
# With the marks the terminal knows a prompt from output: on a resize it clears the prompt for zsh to redraw instead
# of rewrapping it into the line above, and every prompt starts on a fresh line. It also reports the working folder
# (OSC 7) and names the window after the running command (OSC 2).

[[ -o interactive ]] || return 0
[[ -n $_seesaw_marks ]] && return 0
typeset -g _seesaw_marks=1 _seesaw_ran=

# Percent-encodes $1 byte by byte into REPLY, keeping what a URL path may hold as it is.
_seesaw_url() {
  emulate -L zsh
  setopt nomultibyte
  local s=$1 out= c hex i
  for (( i = 1; i <= ${#s}; i++ )); do
    c=${s[i]}
    if [[ $c == [a-zA-Z0-9/._~-] ]]; then
      out+=$c
    else
      printf -v hex '%%%02X' "'$c"
      out+=$hex
    fi
  done
  REPLY=$out
}

_seesaw_precmd() {
  local status_=$?
  [[ -n $_seesaw_ran ]] && builtin print -n -- $'\e]133;D;'"$status_"$'\a'
  _seesaw_ran=
  _seesaw_url $PWD
  builtin print -n -- $'\e]7;file://'"${HOST}${REPLY}"$'\a'
  builtin print -Pn -- $'\e]2;%~\a'
  # Themes may rewrite the prompt before each one: mark it again whenever the marks are gone.
  [[ $PS1 == *$'\e]133;A'* ]] || PS1=$'%{\e]133;A;redraw=1\a%}'"$PS1"$'%{\e]133;B\a%}'
}

_seesaw_preexec() {
  _seesaw_ran=1
  _seesaw_url $1
  builtin print -n -- $'\e]133;C;cmdline_url='"$REPLY"$'\a'
  builtin print -rn -- $'\e]2;'"${1//[[:cntrl:]]/ }"$'\a'
}

# Seesaw's own shell setup (Starship and Sheldon in Seesaw's data folder, switched on in the app): loaded after the
# person's own files so it wins, before our marks so they wrap its prompt.
_seesaw_kit() {
  [[ $SEESAW_KIT == 1 ]] || return 0
  (( $+commands[sheldon] )) && eval "$(sheldon --quiet source)"
  (( $+commands[starship] )) && eval "$(starship init zsh)"
}

# Our prompt hook runs after every other one, so it marks the prompt the theme has just built. Prompt hooks are
# often added by .zshrc after this file runs, so the first prompt loads the kit, moves ours to the end and runs it.
_seesaw_first() {
  precmd_functions=(${precmd_functions:#_seesaw_first})
  _seesaw_kit
  precmd_functions=(${precmd_functions:#_seesaw_precmd} _seesaw_precmd)
  _seesaw_precmd
}
autoload -Uz add-zsh-hook
add-zsh-hook precmd _seesaw_first
add-zsh-hook preexec _seesaw_preexec
