# Seesaw starts zsh with ZDOTDIR here (Apache-2.0). Put the owner's own ZDOTDIR back first, so zsh reads their own
# .zprofile, .zshrc and .zlogin after this file, then read their .zshenv, then add our prompt marks.
if [[ -n $SEESAW_ZDOTDIR ]]; then
  ZDOTDIR=$SEESAW_ZDOTDIR
else
  unset ZDOTDIR
fi
unset SEESAW_ZDOTDIR
typeset _seesaw_dir=${${(%):-%x}:A:h}
[[ -r ${ZDOTDIR:-$HOME}/.zshenv ]] && source ${ZDOTDIR:-$HOME}/.zshenv
source $_seesaw_dir/seesaw.zsh
unset _seesaw_dir
