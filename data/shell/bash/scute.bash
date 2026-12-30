# Scute's bash integration (Apache-2.0, written from the OSC 133 semantic prompt spec). Scute starts bash with
# `--rcfile` on this file, so bash skips ~/.bashrc: we read it first (most distros read their /etc/bashrc from it),
# then load Scute's shell setup if it is on, then mark each prompt (133 A/B), each command's output (C, with the
# command line) and its status (D), report the working folder (OSC 7) and name the window after the command (OSC 2).
# Needs bash 4.4 or newer for the C mark (PS0); older bash still gets the prompt marks.

[[ $- == *i* ]] || return 0
if [[ -z ${_scute_rc-} ]]; then
  _scute_rc=1
  [[ -r ~/.bashrc ]] && builtin source ~/.bashrc
fi
[[ -n ${_scute_marks-} ]] && return 0
_scute_marks=1
_scute_ran=

# Scute's folder: this file sits in <root>/shell/bash, `scee` in <root>/bin and the shell setup (Starship, switched on in
# the app while kit/on exists; Sheldon's plugins are zsh only) in <root>/kit. Found from here, so a shell Scute didn't
# start (Rex's, or `scee --init bash` in an rc file) gets the same. Loaded after the person's files so it wins; our
# folders go first in PATH again because a .bashrc that builds PATH from scratch (or macOS's path_helper) drops them.
_scute_root=${BASH_SOURCE[0]%/*/*/*}
_scute_kit=$_scute_root/kit
# The chosen prompt (`shell.json` `preset`): from Scute, else from the file the app keeps for shells it didn't start.
_scute_prompt=${SCUTE_PROMPT-}
[[ -z $_scute_prompt && -r $_scute_root/shell/prompt ]] && _scute_prompt=$(<"$_scute_root/shell/prompt")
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
  [[ -e $_scute_kit/starship.toml && -z ${STARSHIP_CONFIG-} ]] && export STARSHIP_CONFIG=$_scute_kit/starship.toml
  [[ -d $_scute_kit/sheldon ]] && export SHELDON_CONFIG_DIR=$_scute_kit/sheldon SHELDON_DATA_DIR=$_scute_kit/sheldon-data
  [[ $_scute_prompt != own ]] && command -v starship >/dev/null && eval "$(starship init bash)"
fi
# A Starship with no config of the person's own draws agnoster too.
[[ $_scute_prompt != plain && $_scute_prompt != own && -n ${STARSHIP_SHELL-} && -z ${STARSHIP_CONFIG-} && ! -e $HOME/.config/starship.toml ]] &&
  export STARSHIP_CONFIG=$_scute_root/shell/starship/agnoster.toml

# Prompts nobody chose: bash's own, Fedora's and Arch's, macOS's, Debian's and Ubuntu's (three). Only one of these is
# replaced by ours; add a row for another.
_scute_defaults=(
  '\s-\v\$ '
  '[\u@\h \W]\$ '
  '\h:\W \u\$ '
  '${debian_chroot:+($debian_chroot)}\u@\h:\w\$ '
  '${debian_chroot:+($debian_chroot)}\[\033[01;32m\]\u@\h\[\033[00m\]:\[\033[01;34m\]\w\[\033[00m\]\$ '
  '\[\e]0;${debian_chroot:+($debian_chroot)}\u@\h: \w\a\]${debian_chroot:+($debian_chroot)}\[\033[01;32m\]\u@\h\[\033[00m\]:\[\033[01;34m\]\w\[\033[00m\]\$ '
)
_scute_own=

# The branch for the prompt, from one `git status`, cut off after 0.2 s: a huge or slow repository shows none. Sets
# _scute_ref (empty: none), which the prompt names rather than holds, so a branch name is only ever text, and
# _scute_dirty.
_scute_git() {
  _scute_ref= _scute_dirty=
  local d=$PWD
  while [[ ! -e $d/.git ]]; do
    [[ -n $d ]] || return 0
    d=${d%/*}
  done
  local limit='timeout 0.2'
  command -v timeout >/dev/null || limit='perl -e alarm(1);exec(@ARGV)'
  local line oid= ref= ahead=0 behind=0 unstaged= staged= IFS=' '
  while IFS= read -r line; do
    case $line in
      '# branch.oid '*) oid=${line##* } ;;
      '# branch.head '*) ref=${line#\# branch.head } ;;
      '# branch.ab '*) ahead=${line#*+} behind=${line##*-}; ahead=${ahead%% *} ;;
      [12]' '*)
        _scute_dirty=1
        [[ ${line:2:1} != . ]] && staged=✚
        [[ ${line:3:1} != . ]] && unstaged=± ;;
      u' '*) _scute_dirty=1 unstaged=± ;;
      '? '*) _scute_dirty=1 ;;
    esac
  done < <(GIT_OPTIONAL_LOCKS=0 $limit git -c core.fsmonitor=false status --porcelain=v2 --branch --ignore-submodules=dirty 2>/dev/null | head -n 200)
  [[ -n $ref ]] || return 0
  local sign=''
  ((ahead)) && sign=↱
  ((behind)) && sign=↰
  ((ahead && behind)) && sign=⇅
  [[ $ref == '(detached)' ]] && ref=${oid:0:7} sign=➦
  local marks=$unstaged$staged
  _scute_ref="$sign $ref${marks:+ $marks}"
}

# Agnoster, as data/shell/starship/agnoster.toml draws it, in ANSI colours, when the prompt is a default or already
# ours: a prompt of theirs stays. $1 is the last command's status.
_scute_agnoster() {
  [[ $_scute_prompt != plain && $_scute_prompt != own ]] || return 0
  local d is=
  [[ -n $_scute_own && $PS1 == *"$_scute_own"* ]] && is=1
  for d in "${_scute_defaults[@]}"; do [[ $PS1 == "$d" ]] && is=1; done
  # Fedora's colour prompt, with its own format and colour left as it ships them.
  [[ $PS1 == '${PROMPT_START@P}\[\e[0m\]'* &&
    "${PROMPT_USERHOST-}:${PROMPT_SEPARATOR-}:${PROMPT_DIRECTORY-}:${PROMPT_START-}${PROMPT_END-}:${PROMPT_COLOR-}" == '\u@\h:::\w::'3[25] ]] && is=1
  [[ -n $is ]] || return 0
  _scute_git
  # The blocks (folder, clean branch, changed branch) take the theme's colours, which the app keeps in a file: read
  # before each prompt, so a shell already open follows a change of theme.
  local a= b= c=
  [[ -r $_scute_root/shell/colours ]] && IFS=' ' builtin read -r a b c <"$_scute_root/shell/colours"
  a=${a:-4}
  local bad= root= user='\u' git='\[\e[49;3'$a'm\]'
  (($1)) && bad='\[\e[31m\]✘'
  ((EUID)) || root='\[\e[33m\]⚡' user='\[\e[33m\]\u\[\e[39m\]'
  if [[ -n $_scute_ref ]]; then
    local bg=${b:-2}
    [[ -n $_scute_dirty ]] && bg=${c:-3}
    git='\[\e[3'$a';4'$bg'm\]\[\e[30m\] ${_scute_ref} \[\e[49;3'$bg'm\]'
  fi
  _scute_own='\[\e[0;40m\] '
  [[ -n $bad$root ]] && _scute_own+=$bad$root'\[\e[39m\] '
  _scute_own+=$user'@\h \[\e[30;4'$a'm\] \w '$git'\[\e[0m\] '
  PS1=$_scute_own
}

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
  _scute_ran= _scute_status=$s
  return $s
}

# Last in PROMPT_COMMAND: the folder, the title, and the marks around whatever prompt the theme has just built.
_scute_post() {
  local s=$?
  printf '\e]7;file://%s%s\a\e]2;%s\a' "$HOSTNAME" "$(_scute_url "$PWD")" "${PWD/#$HOME/\~}"
  _scute_agnoster "${_scute_status-0}"
  [[ $PS1 == *'133;A'* ]] || PS1='\[\e]133;A;redraw=1\a\]'"$PS1"'\[\e]133;B\a\]'
  [[ ${PROMPT_COMMAND-} == _scute_pre$'\n'* && ${PROMPT_COMMAND[*]-} == *$'\n'_scute_post ]] || _scute_wrap
  return $s
}

# Puts ours around everyone else's prompt commands (a string or, in bash 5.1, an array), keeping theirs in order.
_scute_wrap() {
  local IFS=$'\n' rest
  rest="${PROMPT_COMMAND[*]-}"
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
PS0=${PS0-}'${_scute_ran:0:$((_scute_ran=1,0))}$(_scute_c)'
