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
  [[ -n $_seesaw_ps1 ]] && PS1=$_seesaw_ps1 RPS1=$_seesaw_rps1
  # Themes may rewrite the prompt before each one: mark it again whenever the marks are gone.
  [[ $PS1 == *$'\e]133;A'* ]] || PS1=$'%{\e]133;A;redraw=1\a%}'"$PS1"$'%{\e]133;B\a%}'
}

_seesaw_preexec() {
  _seesaw_ran=1
  _seesaw_url $1
  builtin print -n -- $'\e]133;C;cmdline_url='"$REPLY"$'\a'
  builtin print -rn -- $'\e]2;'"${1//[[:cntrl:]]/ }"$'\a'
}

# Seesaw's folder (named without resolving links, as Seesaw puts it in PATH): this file sits in <root>/shell/zsh, `see` in <root>/bin and the shell setup (Starship and Sheldon's
# plugins, switched on in the app while kit/on exists) in <root>/kit. Found from here, so a shell Seesaw didn't start
# (Rex's, or `see --init zsh` in an rc file) gets the same.
typeset -g _seesaw_root=${${(%):-%x}:a:h:h:h}

# Loaded after the person's own files so it wins, before our marks so they wrap its prompt. Our folders go first in PATH
# again here: /etc/zprofile's path_helper (macOS) and a .zshrc that builds PATH from scratch move or drop them. The
# plugins come from the file `sheldon source` wrote when they were installed: nothing is fetched or run per shell.
_seesaw_kit() {
  local kit=$_seesaw_root/kit
  local -a ours=($_seesaw_root/bin(N/))
  [[ -e $kit/on ]] && ours+=($kit/bin(N/))
  path=($ours ${path:|ours})
  [[ -e $kit/on ]] || return 0
  export STARSHIP_CONFIG=$kit/starship.toml SHELDON_CONFIG_DIR=$kit/sheldon SHELDON_DATA_DIR=$kit/sheldon-data
  [[ -r $kit/sheldon/plugins.zsh ]] && source $kit/sheldon/plugins.zsh
  # Starship sets the prompt once; a theme that rebuilds it before every prompt (Powerlevel10k, pure) would win from the
  # second prompt on, so what Starship set is put back each time, last (`_seesaw_precmd`).
  (( $+commands[starship] )) && eval "$(starship init zsh)" && typeset -g _seesaw_ps1=$PS1 _seesaw_rps1=$RPS1
}

# Our prompt hook runs after every other one, so it marks the prompt the theme has just built. Prompt hooks are
# often added by .zshrc after this file runs, so the first prompt loads the kit, runs the hooks it added (they would
# wait for the second prompt otherwise: suggestions would not work in the first), moves ours to the end and runs it.
_seesaw_first() {
  precmd_functions=(${precmd_functions:#_seesaw_first})
  local -a before=($precmd_functions)
  local hook
  _seesaw_kit
  for hook in ${precmd_functions:|before}; do $hook; done
  precmd_functions=(${precmd_functions:#_seesaw_precmd} _seesaw_precmd)
  _seesaw_precmd
}
autoload -Uz add-zsh-hook
add-zsh-hook precmd _seesaw_first
add-zsh-hook preexec _seesaw_preexec
