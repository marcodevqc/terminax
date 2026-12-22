# Terminax shell integration for zsh. Add to ~/.zshrc:
#   [[ $TERM_PROGRAM == Terminax ]] && source /path/to/terminax.zsh
(( ${+__TERMINAX_SI} )) && return
typeset -g __TERMINAX_SI=1 __terminax_ran=

# Percent-encode every byte outside [A-Za-z0-9/._~-], so a folder name can never carry
# escape sequences into the terminal.
__terminax_urlencode() {
  emulate -L zsh
  local LC_ALL=C s=$1 out= c i
  for (( i = 1; i <= ${#s}; i++ )); do
    c=${s[i]}
    if [[ $c == [a-zA-Z0-9/._~-] ]]; then out+=$c
    else out+=$(printf '%%%02X' "'$c"); fi
  done
  printf '%s' "$out"
}
__terminax_precmd() {
  local ec=$?
  [[ -n $__terminax_ran ]] && printf '\e]133;D;%s\a' "$ec"
  __terminax_ran=
  printf '\e]7;file://%s%s\a\e]133;A\a' "$(__terminax_urlencode "$HOST")" "$(__terminax_urlencode "$PWD")"
}
__terminax_preexec() { __terminax_ran=1; printf '\e]133;C\a'; }
autoload -Uz add-zsh-hook
add-zsh-hook precmd __terminax_precmd
add-zsh-hook preexec __terminax_preexec
PS1="$PS1%{"$'\e]133;B\a'"%}"
