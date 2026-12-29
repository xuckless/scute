# Scute starts zsh with ZDOTDIR here (Apache-2.0). Put the owner's own ZDOTDIR back first, so zsh reads their own
# .zprofile, .zshrc and .zlogin after this file, then read their .zshenv, then add our prompt marks.
if [[ -n ${SCUTE_ZDOTDIR-} ]]; then
  ZDOTDIR=$SCUTE_ZDOTDIR
else
  unset ZDOTDIR
fi
unset SCUTE_ZDOTDIR
typeset _scute_dir=${${(%):-%x}:A:h}
[[ -r ${ZDOTDIR:-$HOME}/.zshenv ]] && source ${ZDOTDIR:-$HOME}/.zshenv
source $_scute_dir/scute.zsh
unset _scute_dir
