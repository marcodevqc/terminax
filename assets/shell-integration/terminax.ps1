# Terminax shell integration for PowerShell 7. Add to $PROFILE:
#   if ($env:TERM_PROGRAM -eq 'Terminax') { . C:\path\to\terminax.ps1 }
if ($global:__TerminaxSI) { return }
$global:__TerminaxSI = $true
$global:__TerminaxOriginalPrompt = $function:prompt

function global:prompt {
    $ok = $?
    $e = [char]27; $bel = [char]7
    $out = ""
    if ($global:__TerminaxRan) { $out += "$e]133;D;$(if ($ok) { 0 } else { 1 })$bel" }
    $global:__TerminaxRan = $true
    # Percent-encode each segment so a folder name can never carry escape sequences.
    $path = ((Get-Location).ProviderPath -split '[\\/]' | ForEach-Object { [uri]::EscapeDataString($_) }) -join '/'
    $out += "$e]7;file:///$path$bel$e]133;A$bel"
    $out + (& $global:__TerminaxOriginalPrompt) + "$e]133;B$bel"
}

if (Get-Module PSReadLine) {
    Set-PSReadLineKeyHandler -Key Enter -ScriptBlock {
        [Microsoft.PowerShell.PSConsoleReadLine]::AcceptLine()
        [Console]::Write("$([char]27)]133;C$([char]7)")
    }
}
