# Scute's nushell integration (Apache-2.0). Scute puts its folders first in XDG_DATA_DIRS so nushell autoloads this
# file (and, with Scute's shell setup on, Starship's); we take them out again at once. Nushell marks its own prompts
# (OSC 133), folder (OSC 7) and title (OSC 2): we only make sure those are on.

if ($env.SCUTE_XDG_DIR? | is-not-empty) {
    let ours = ($env.SCUTE_XDG_DIR | split row (char esep))
    let keep = ($env.XDG_DATA_DIRS? | default "" | split row (char esep) | where {|d| $d not-in $ours and $d != "" })
    if ($keep | is-empty) { hide-env XDG_DATA_DIRS } else { $env.XDG_DATA_DIRS = ($keep | str join (char esep)) }
    hide-env SCUTE_XDG_DIR
}

$env.config.shell_integration = ($env.config.shell_integration? | default {} | merge {osc2: true, osc7: true, osc133: true})
