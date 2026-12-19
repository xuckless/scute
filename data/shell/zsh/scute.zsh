# Scute's zsh integration (Apache-2.0, written from the OSC 133 semantic prompt spec). It marks where each prompt
# starts (A) and ends (B), where a command's output starts (C, with the command line) and ends with its status (D).
# With the marks the terminal knows a prompt from output: on a resize it clears the prompt for zsh to redraw instead
# of rewrapping it into the line above, and every prompt starts on a fresh line. It also reports the working folder
# (OSC 7) and names the window after the running command (OSC 2).

[[ -o interactive ]] || return 0
[[ -n $_scute_marks ]] && return 0
typeset -g _scute_marks=1 _scute_ran=

# Percent-encodes $1 byte by byte into REPLY, keeping what a URL path may hold as it is.
_scute_url() {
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

_scute_precmd() {
  local status_=$?
  [[ -n $_scute_ran ]] && builtin print -n -- $'\e]133;D;'"$status_"$'\a'
  _scute_ran=
  _scute_url $PWD
  builtin print -n -- $'\e]7;file://'"${HOST}${REPLY}"$'\a'
  builtin print -Pn -- $'\e]2;%~\a'
  [[ -n $_scute_ps1 ]] && PS1=$_scute_ps1 RPS1=$_scute_rps1
  # Themes may rewrite the prompt before each one: mark it again whenever the marks are gone.
  [[ $PS1 == *$'\e]133;A'* ]] || PS1=$'%{\e]133;A;redraw=1\a%}'"$PS1"$'%{\e]133;B\a%}'
}

_scute_preexec() {
  _scute_ran=1
  _scute_url $1
  builtin print -n -- $'\e]133;C;cmdline_url='"$REPLY"$'\a'
  builtin print -rn -- $'\e]2;'"${1//[[:cntrl:]]/ }"$'\a'
}

# Scute's folder (named without resolving links, as Scute puts it in PATH): this file sits in <root>/shell/zsh, `scee` in <root>/bin and the shell setup (Starship and Sheldon's
# plugins, switched on in the app while kit/on exists) in <root>/kit. Found from here, so a shell Scute didn't start
# (Rex's, or `scee --init zsh` in an rc file) gets the same.
typeset -g _scute_root=${${(%):-%x}:a:h:h:h}

# Loaded after the person's own files so it wins, before our marks so they wrap its prompt. Our folders go first in PATH
# again here: /etc/zprofile's path_helper (macOS) and a .zshrc that builds PATH from scratch move or drop them. The
# plugins come from the file `sheldon source` wrote when they were installed: nothing is fetched or run per shell.
_scute_kit() {
  local kit=$_scute_root/kit
  local -a ours=($_scute_root/bin(N/))
  [[ -e $kit/on ]] && ours+=($kit/bin(N/))
  # Compared resolved: a folder can come spelled two ways (macOS's /var is a link to /private/var).
  local d real=(${ours:A}) rest=()
  for d in $path; do (( ${real[(Ie)${d:A}]} )) || rest+=($d); done
  path=($ours $rest)
  [[ -e $kit/on ]] || return 0
  # Only what the kit wrote: where the person has their own Starship or Sheldon config, the kit wrote none.
  [[ -e $kit/starship.toml ]] && export STARSHIP_CONFIG=$kit/starship.toml
  [[ -d $kit/sheldon ]] && export SHELDON_CONFIG_DIR=$kit/sheldon SHELDON_DATA_DIR=$kit/sheldon-data
  [[ -r $kit/sheldon/plugins.zsh ]] && source $kit/sheldon/plugins.zsh
  # Starship sets the prompt once; a theme that rebuilds it before every prompt (Powerlevel10k, pure) would win from the
  # second prompt on, so what Starship set is put back each time, last (`_scute_precmd`).
  (( $+commands[starship] )) && eval "$(starship init zsh)" && typeset -g _scute_ps1=$PS1 _scute_rps1=$RPS1
}

# Our prompt hook runs after every other one, so it marks the prompt the theme has just built. Prompt hooks are
# often added by .zshrc after this file runs, so the first prompt loads the kit, runs the hooks it added (they would
# wait for the second prompt otherwise: suggestions would not work in the first), moves ours to the end and runs it.
_scute_first() {
  precmd_functions=(${precmd_functions:#_scute_first})
  local -a before=($precmd_functions)
  local hook
  _scute_kit
  for hook in ${precmd_functions:|before}; do $hook; done
  precmd_functions=(${precmd_functions:#_scute_precmd} _scute_precmd)
  _scute_precmd
}
autoload -Uz add-zsh-hook
add-zsh-hook precmd _scute_first
add-zsh-hook preexec _scute_preexec
