# Terminax shell integration for fish 3. Add to ~/.config/fish/config.fish:
#   test "$TERM_PROGRAM" = Terminax; and source /path/to/terminax.fish
# fish 4 and newer emit OSC 133 and OSC 7 on their own, so this does nothing there.
set -q __terminax_si; and return
set -g __terminax_si 1
test (string split . -- $version)[1] -ge 4; and return

function __terminax_prompt --on-event fish_prompt
    set -l ec $status
    if set -q __terminax_ran
        printf '\e]133;D;%s\a' $ec
        set -e __terminax_ran
    end
    # url-escaping keeps a folder name from carrying escape sequences into the terminal.
    printf '\e]7;file://%s%s\a\e]133;A\a' (string escape --style=url -- (hostname)) (string escape --style=url -- $PWD)
end
function __terminax_preexec --on-event fish_preexec
    set -g __terminax_ran 1
    printf '\e]133;C\a'
end
