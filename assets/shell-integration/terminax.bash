# Terminax shell integration for bash. Add to ~/.bashrc:
#   [ "$TERM_PROGRAM" = Terminax ] && . /path/to/terminax.bash
# Emits OSC 133 prompt marks and OSC 7 (current folder).
[ -n "$__TERMINAX_SI" ] && return
__TERMINAX_SI=1
__terminax_ready=
__terminax_ran=

# Percent-encode every byte outside [A-Za-z0-9/._~-], so a folder name can never carry
# escape sequences into the terminal.
__terminax_urlencode() {
  local LC_ALL=C s="$1" out= c i
  for ((i = 0; i < ${#s}; i++)); do
    c=${s:i:1}
    case $c in
      [a-zA-Z0-9/._~-]) out+=$c ;;
      *) printf -v c '%%%02X' "'$c"; out+=${c: -3} ;;
    esac
  done
  printf '%s' "$out"
}
__terminax_save() { __terminax_ec=$?; }
__terminax_precmd() {
  [ -n "$__terminax_ran" ] && printf '\e]133;D;%s\a' "$__terminax_ec"
  __terminax_ran=
  printf '\e]7;file://%s%s\a\e]133;A\a' "$(__terminax_urlencode "$HOSTNAME")" "$(__terminax_urlencode "$PWD")"
  # Armed last, so the DEBUG trap ignores every other PROMPT_COMMAND hook.
  __terminax_ready=1
}
__terminax_preexec() {
  [ -z "$__terminax_ready" ] && return
  [ -n "$COMP_LINE" ] && return
  __terminax_ready=
  __terminax_ran=1
  printf '\e]133;C\a'
}
PS1="$PS1"'\[\e]133;B\a\]'
PROMPT_COMMAND="__terminax_save${PROMPT_COMMAND:+;$PROMPT_COMMAND};__terminax_precmd"
trap '__terminax_preexec' DEBUG
