# Scute's bash integration (Apache-2.0, written from the OSC 133 semantic prompt spec). Scute starts bash with
# `--rcfile` on this file, so bash skips ~/.bashrc: we read it first (most distros read their /etc/bashrc from it),
# then load Scute's shell setup if it is on, then mark each prompt (133 A/B), each command's output (C, with the
# command line) and its status (D), report the working folder (OSC 7) and name the window after the command (OSC 2).
# Needs bash 4.4 or newer for the C mark (PS0); older bash still gets the prompt marks.

[[ $- == *i* ]] || return 0
if [[ -z $_scute_rc ]]; then
  _scute_rc=1
  [[ -r ~/.bashrc ]] && builtin source ~/.bashrc
fi
[[ -n $_scute_marks ]] && return 0
_scute_marks=1
_scute_ran=

# Scute's folder: this file sits in <root>/shell/bash, `scee` in <root>/bin and the shell setup (Starship, switched on in
# the app while kit/on exists; Sheldon's plugins are zsh only) in <root>/kit. Found from here, so a shell Scute didn't
# start (Rex's, or `scee --init bash` in an rc file) gets the same. Loaded after the person's files so it wins; our
# folders go first in PATH again because a .bashrc that builds PATH from scratch (or macOS's path_helper) drops them.
_scute_root=${BASH_SOURCE[0]%/*/*/*}
_scute_kit=$_scute_root/kit
for _scute_d in "$_scute_kit/bin" "$_scute_root/bin"; do
  [[ -d $_scute_d ]] || continue
  [[ $_scute_d == "$_scute_kit/bin" && ! -e $_scute_kit/on ]] && continue
  _scute_p=":$PATH:"
  _scute_p=${_scute_p//":$_scute_d:"/:}
  PATH=$_scute_d${_scute_p%:}
done
unset _scute_d _scute_p
if [[ -e $_scute_kit/on ]]; then
  # Only what the kit wrote: where the person has their own Starship or Sheldon config, the kit wrote none.
  [[ -e $_scute_kit/starship.toml ]] && export STARSHIP_CONFIG=$_scute_kit/starship.toml
  [[ -d $_scute_kit/sheldon ]] && export SHELDON_CONFIG_DIR=$_scute_kit/sheldon SHELDON_DATA_DIR=$_scute_kit/sheldon-data
  command -v starship >/dev/null && eval "$(starship init bash)"
fi

# Percent-encodes $1 byte by byte, keeping what a URL path may hold as it is.
_scute_url() {
  local LC_ALL=C s=$1 out= c i
  for (( i = 0; i < ${#s}; i++ )); do
    c=${s:i:1}
    case $c in
      [a-zA-Z0-9/._~-]) out+=$c ;;
      *) printf -v c '%%%02X' "'$c"; out+=$c ;;
    esac
  done
  printf '%s' "$out"
}

# First in PROMPT_COMMAND: closes the last command with its status, and hands the status on unchanged.
_scute_pre() {
  local s=$?
  [[ -n $_scute_ran ]] && printf '\e]133;D;%s\a' "$s"
  _scute_ran=
  return $s
}

# Last in PROMPT_COMMAND: the folder, the title, and the marks around whatever prompt the theme has just built.
_scute_post() {
  local s=$?
  printf '\e]7;file://%s%s\a\e]2;%s\a' "$HOSTNAME" "$(_scute_url "$PWD")" "${PWD/#$HOME/\~}"
  [[ $PS1 == *'133;A'* ]] || PS1='\[\e]133;A;redraw=1\a\]'"$PS1"'\[\e]133;B\a\]'
  [[ ${PROMPT_COMMAND[0]} == _scute_pre$'\n'* && ${PROMPT_COMMAND[*]} == *$'\n'_scute_post ]] || _scute_wrap
  return $s
}

# Puts ours around everyone else's prompt commands (a string or, in bash 5.1, an array), keeping theirs in order.
_scute_wrap() {
  local IFS=$'\n' rest
  rest="${PROMPT_COMMAND[*]}"
  rest=${rest//_scute_pre$'\n'/}
  rest=${rest//$'\n'_scute_post/}
  rest=${rest#_scute_pre}
  rest=${rest%_scute_post}
  unset PROMPT_COMMAND
  PROMPT_COMMAND="_scute_pre"$'\n'"${rest:+$rest$'\n'}_scute_post"
}

# The command line, from history, as the C mark and the title; runs in PS0's own subshell.
_scute_c() {
  local c
  c=$(HISTTIMEFORMAT= builtin history 1)
  c=${c#*[0-9]  }
  printf '\e]133;C;cmdline_url=%s\a\e]2;%s\a' "$(_scute_url "$c")" "${c//[[:cntrl:]]/ }"
}

_scute_wrap
# `${x:0:$((…))}` sets the flag in this shell and prints nothing; `$(…)` prints the marks from a subshell.
PS0+='${_scute_ran:0:$((_scute_ran=1,0))}$(_scute_c)'
