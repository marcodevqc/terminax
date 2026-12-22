# Terminax shell integration for zsh. Add to ~/.zshrc:
#   [[ $TERM_PROGRAM == Terminax ]] && source /path/to/terminax.zsh
(( ${+__TERMINAX_SI} )) && return
typeset -g __TERMINAX_SI=1 __terminax_ran=

__terminax_precmd() {
  local ec=$?
  [[ -n $__terminax_ran ]] && print -n "\e]133;D;$ec\a"
  __terminax_ran=
  print -n "\e]7;file://${HOST}${PWD// /%20}\a\e]133;A\a"
}
__terminax_preexec() { __terminax_ran=1; print -n "\e]133;C\a"; }
autoload -Uz add-zsh-hook
add-zsh-hook precmd __terminax_precmd
add-zsh-hook preexec __terminax_preexec
PS1="$PS1%{"$'\e]133;B\a'"%}"
