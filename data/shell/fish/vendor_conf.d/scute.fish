# Scute's fish integration (Apache-2.0, written from the OSC 133 semantic prompt spec). Scute puts its folder first
# in XDG_DATA_DIRS so fish reads this file; we take it out again at once. Then each prompt is marked (133 A/B), each
# command's output (C, with the command line) and its status (D); the working folder (OSC 7) and the window title
# (OSC 2) follow along.

if set -q SCUTE_XDG_DIR
    set -l ours (string split : -- $SCUTE_XDG_DIR)
    set -l keep
    for d in (string split : -- "$XDG_DATA_DIRS")
        contains -- $d $ours; or set -a keep $d
    end
    if test (count $keep) -gt 0
        set -gx XDG_DATA_DIRS (string join : -- $keep)
    else
        set -e XDG_DATA_DIRS
    end
    set -e SCUTE_XDG_DIR
end

status is-interactive; or exit 0
set -q _scute_marks; and exit 0
set -g _scute_marks 1
set -g _scute_ran 0

# Hands a status on to the prompt we wrap.
function _scute_status
    return $argv[1]
end

# Before each prompt: Scute's own setup once (after the person's config.fish, so it wins), then the folder, and our
# marks around whatever fish_prompt is now, wrapping it again whenever a theme has put a new one in its place.
function _scute_prompt --on-event fish_prompt
    set -l s $status
    if test "$SCUTE_KIT" = 1; and not set -q _scute_kit
        set -g _scute_kit 1
        command -q starship; and starship init fish | source
    end
    printf '\e]7;file://%s%s\a' $hostname (string escape --style=url -- $PWD)
    if not functions -q _scute_inner_prompt; or not functions fish_prompt | string match -q '*_scute_inner_prompt*'
        functions -e _scute_inner_prompt
        functions -q fish_prompt; and functions -c fish_prompt _scute_inner_prompt
        function fish_prompt
            set -l s $status
            printf '\e]133;A;redraw=1\a'
            _scute_status $s
            functions -q _scute_inner_prompt; and _scute_inner_prompt
            printf '\e]133;B\a'
        end
    end
    _scute_status $s
end

function _scute_preexec --on-event fish_preexec
    set -g _scute_ran 1
    printf '\e]133;C;cmdline_url=%s\a\e]2;%s\a' (string escape --style=url -- $argv[1]) (string replace -ra '[[:cntrl:]]' ' ' -- $argv[1])
end

function _scute_postexec --on-event fish_postexec
    set -l s $status
    test $_scute_ran = 1; and printf '\e]133;D;%s\a' $s
    set -g _scute_ran 0
end
