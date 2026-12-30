# Scute's zsh integration (Apache-2.0, written from the OSC 133 semantic prompt spec). It marks where each prompt
# starts (A) and ends (B), where a command's output starts (C, with the command line) and ends with its status (D).
# With the marks the terminal knows a prompt from output: on a resize it clears the prompt for zsh to redraw instead
# of rewrapping it into the line above, and every prompt starts on a fresh line. It also reports the working folder
# (OSC 7) and names the window after the running command (OSC 2).

[[ -o interactive ]] || return 0
[[ -n ${_scute_marks-} ]] && return 0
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

# Prompts nobody chose: zsh's own, Fedora's and macOS's. Only one of these is replaced by ours; add a row for another.
typeset -ga _scute_defaults=('%m%# ' '[%n@%m]%~%# ' '%n@%m %1~ %# ')

# Agnoster, as data/shell/starship/agnoster.toml draws it, in ANSI colours. Set once: what changes per prompt comes
# through %-escapes and psvar (11 the ref, 12 set when dirty, 13 set once a command has run), which zsh never
# expands again, so a branch name is only ever text, with or without prompt_subst. Without 13 the first prompt would
# show the startup files' own status, and macOS's /etc/zshrc ends in a failed test.
# The blocks (folder, clean branch, changed branch) take the theme's colours, which the app keeps in a file: read before
# each prompt, so a shell already open follows a change of theme.
_scute_paint() {
  emulate -L zsh
  local a= b= c= was=${_scute_agnoster-}
  [[ -r $_scute_root/shell/colours ]] && builtin read -r a b c <$_scute_root/shell/colours
  : ${a:=4} ${b:=2} ${c:=3}
  typeset -g _scute_agnoster='%k%f%b%K{0} %(13V.%(?..%F{1}✘%f%(!.. )).)%(!.%F{3}⚡%f .)%(!.%F{3}%n%f.%n)@%m %F{0}%K{'$a'} %~ %(11V.%F{'$a'}%(12V.%K{'$c'}.%K{'$b'})%F{0} %11v %k%(12V.%F{'$c'}.%F{'$b'}).%k%F{'$a'})%f%k '
  [[ -n $was && $PS1 == *"$was"* ]] && PS1=${PS1/"$was"/$_scute_agnoster}
  return 0
}

# The branch for the prompt, from one `git status`, cut off after 0.2 s: a huge or slow repository shows none.
_scute_git() {
  emulate -L zsh
  psvar[11]= psvar[12]=
  local d=$PWD
  while [[ ! -e $d/.git ]]; do
    [[ -n $d ]] || return 0
    d=${d%/*}
  done
  local -a limit=(timeout 0.2)
  (( $+commands[timeout] )) || limit=(perl -e 'alarm 1; exec @ARGV')
  local line oid= ref= ahead=0 behind=0 unstaged= staged=
  while IFS= read -r line; do
    case $line in
      '# branch.oid '*) oid=${line##* } ;;
      '# branch.head '*) ref=${line#\# branch.head } ;;
      '# branch.ab '*) ahead=${${line#*+}%% *} behind=${line##*-} ;;
      [12]' '*)
        psvar[12]=1
        [[ ${line[3]} != . ]] && staged=✚
        [[ ${line[4]} != . ]] && unstaged=± ;;
      u' '*) psvar[12]=1 unstaged=± ;;
      '? '*) psvar[12]=1 ;;
    esac
  done < <(GIT_OPTIONAL_LOCKS=0 $limit git -c core.fsmonitor=false status --porcelain=v2 --branch --ignore-submodules=dirty 2>/dev/null | head -n 200)
  [[ -n $ref ]] || return 0
  local sign=''
  (( ahead )) && sign=↱
  (( behind )) && sign=↰
  (( ahead && behind )) && sign=⇅
  [[ $ref == '(detached)' ]] && ref=${oid[1,7]} sign=➦
  local marks=$unstaged$staged
  psvar[11]="$sign $ref${marks:+ $marks}"
}

_scute_precmd() {
  local status_=$?
  [[ -n $_scute_ran ]] && builtin print -n -- $'\e]133;D;'"$status_"$'\a'
  _scute_ran=
  _scute_url $PWD
  builtin print -n -- $'\e]7;file://'"${HOST}${REPLY}"$'\a'
  builtin print -Pn -- $'\e]2;%~\a'
  [[ -n ${_scute_ps1-} ]] && PS1=$_scute_ps1 RPS1=$_scute_rps1
  _scute_paint
  # A prompt of theirs is never one of the defaults, so it stays.
  [[ $_scute_prompt != (plain|own) ]] && (( ${_scute_defaults[(Ie)$PS1]} )) && PS1=$_scute_agnoster
  [[ $PS1 == *"$_scute_agnoster"* ]] && _scute_git
  # Themes may rewrite the prompt before each one: mark it again whenever the marks are gone.
  [[ $PS1 == *$'\e]133;A'* ]] || PS1=$'%{\e]133;A;redraw=1\a%}'"$PS1"$'%{\e]133;B\a%}'
}

_scute_preexec() {
  _scute_ran=1 psvar[13]=1
  _scute_url $1
  builtin print -n -- $'\e]133;C;cmdline_url='"$REPLY"$'\a'
  builtin print -rn -- $'\e]2;'"${1//[[:cntrl:]]/ }"$'\a'
}

# Scute's folder (named without resolving links, as Scute puts it in PATH): this file sits in <root>/shell/zsh, `scee` in <root>/bin and the shell setup (Starship and Sheldon's
# plugins, switched on in the app while kit/on exists) in <root>/kit. Found from here, so a shell Scute didn't start
# (Rex's, or `scee --init zsh` in an rc file) gets the same.
typeset -g _scute_root=${${(%):-%x}:a:h:h:h}
# The chosen prompt (`shell.json` `preset`): from Scute, else from the file the app keeps for shells it didn't start.
typeset -g _scute_prompt=${SCUTE_PROMPT-}
[[ -z $_scute_prompt && -r $_scute_root/shell/prompt ]] && _scute_prompt=$(<$_scute_root/shell/prompt)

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
  [[ -e $kit/starship.toml && -z ${STARSHIP_CONFIG-} ]] && export STARSHIP_CONFIG=$kit/starship.toml
  [[ -d $kit/sheldon ]] && export SHELDON_CONFIG_DIR=$kit/sheldon SHELDON_DATA_DIR=$kit/sheldon-data
  [[ -r $kit/sheldon/plugins.zsh ]] && source $kit/sheldon/plugins.zsh
  # Starship sets the prompt once; a theme that rebuilds it before every prompt (Powerlevel10k, pure) would win from the
  # second prompt on, so what Starship set is put back each time, last (`_scute_precmd`).
  [[ $_scute_prompt != own ]] && (( $+commands[starship] )) && eval "$(starship init zsh)" && typeset -g _scute_ps1=$PS1 _scute_rps1=$RPS1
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
  # A Starship with no config of the person's own draws agnoster too.
  [[ $_scute_prompt != (plain|own) && -n ${STARSHIP_SHELL-} && -z ${STARSHIP_CONFIG-} && ! -e $HOME/.config/starship.toml ]] &&
    export STARSHIP_CONFIG=$_scute_root/shell/starship/agnoster.toml
  precmd_functions=(${precmd_functions:#_scute_precmd} _scute_precmd)
  _scute_precmd
}
autoload -Uz add-zsh-hook
add-zsh-hook precmd _scute_first
add-zsh-hook preexec _scute_preexec
