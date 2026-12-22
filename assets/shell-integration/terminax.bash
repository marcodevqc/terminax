# Terminax shell integration for bash. Add to ~/.bashrc:
#   [ "$TERM_PROGRAM" = Terminax ] && . /path/to/terminax.bash
# Emits OSC 133 prompt marks and OSC 7 (current folder).
[ -n "$__TERMINAX_SI" ] && return
__TERMINAX_SI=1
__terminax_ready=
__terminax_ran=

__terminax_save() { __terminax_ec=$?; }
__terminax_precmd() {
  [ -n "$__terminax_ran" ] && printf '\e]133;D;%s\a' "$__terminax_ec"
  __terminax_ran=
  printf '\e]7;file://%s%s\a\e]133;A\a' "$HOSTNAME" "$(printf '%s' "$PWD" | sed 's/%/%25/g; s/ /%20/g')"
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
