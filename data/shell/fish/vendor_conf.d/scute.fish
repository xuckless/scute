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

# `return`: `exit` would end the shell, and `scee --init fish` sources this file a second time.
status is-interactive; or return 0
set -q _scute_marks; and return 0
set -g _scute_marks 1
set -g _scute_ran 0
# Scute's shell folder, and the chosen prompt (`shell.json` `preset`): from Scute, else from the file the app keeps.
set -g _scute_shell (string replace -r '/fish/vendor_conf\.d/[^/]*$' '' -- (status filename))
set -g _scute_prompt_name "$SCUTE_PROMPT"
if test -z "$_scute_prompt_name"; and test -r $_scute_shell/prompt
    read _scute_prompt_name <$_scute_shell/prompt
end

# Agnoster, as data/shell/starship/agnoster.toml draws it, in ANSI colours; only ever in place of fish's own prompt.
# The branch is from one `git status`, cut off after 0.2 s: a huge or slow repository shows none.
function _scute_agnoster
    set -l s $status
    set -l ref
    set -l head
    set -l oid
    set -l ahead 0
    set -l behind 0
    set -l dirty
    set -l unstaged
    set -l staged
    set -l d $PWD
    while test -n "$d"; and not test -e $d/.git
        set d (string replace -r '/[^/]*$' '' -- $d)
    end
    if test -n "$d"
        set -l limit timeout 0.2
        command -q timeout; or set limit perl -e 'alarm 1; exec @ARGV'
        for line in (env GIT_OPTIONAL_LOCKS=0 $limit git -c core.fsmonitor=false status --porcelain=v2 --branch --ignore-submodules=dirty 2>/dev/null | head -n 200)
            set -l f (string split ' ' -- $line)
            switch $f[1]
                case '#'
                    switch $f[2]
                        case branch.oid
                            set oid $f[3]
                        case branch.head
                            set head $f[3]
                        case branch.ab
                            set ahead (string sub -s 2 -- $f[3])
                            set behind (string sub -s 2 -- $f[4])
                    end
                case 1 2
                    set dirty 1
                    test (string sub -s 1 -l 1 -- $f[2]) != .; and set staged ✚
                    test (string sub -s 2 -l 1 -- $f[2]) != .; and set unstaged ±
                case u
                    set dirty 1
                    set unstaged ±
                case '*'
                    set dirty 1
            end
        end
    end
    if test -n "$head"
        set -l sign 
        test $ahead -gt 0; and set sign ↱
        test $behind -gt 0; and set sign ↰
        test $ahead -gt 0 -a $behind -gt 0; and set sign ⇅
        if test "$head" = '(detached)'
            set head (string sub -l 7 -- $oid)
            set sign ➦
        end
        set ref "$sign $head"
        test -n "$unstaged$staged"; and set ref "$ref $unstaged$staged"
    end
    set_color normal
    set_color -b black
    echo -n ' '
    if test $s -ne 0; or fish_is_root_user
        if test $s -ne 0
            set_color red
            echo -n ✘
        end
        if fish_is_root_user
            set_color yellow
            echo -n ⚡
        end
        set_color normal
        set_color -b black
        echo -n ' '
    end
    fish_is_root_user; and set_color yellow
    echo -n $USER
    set_color normal
    set_color -b black
    echo -n @(prompt_hostname)' '
    # The blocks (folder, clean branch, changed branch) take the theme's colours, which the app keeps in a file.
    set -l blocks 4 2 3
    test -r $_scute_shell/colours; and read -l -d ' ' -a blocks <$_scute_shell/colours
    set -l ansi red green yellow blue magenta cyan
    set -l folder $ansi[$blocks[1]]
    set_color -b $folder black
    echo -n ' '(string replace -r '^'(string escape --style=regex -- $HOME)'(?=$|/)' '~' -- $PWD)' '
    if test -n "$ref"
        set -l colour $ansi[$blocks[2]]
        test -n "$dirty"; and set colour $ansi[$blocks[3]]
        set_color -b $colour $folder
        echo -n 
        set_color black
        echo -n " $ref "
        set_color normal
        set_color $colour
        echo -n 
    else
        set_color normal
        set_color $folder
        echo -n 
    end
    set_color normal
    echo -n ' '
end

# Hands a status on to the prompt we wrap.
function _scute_status
    return $argv[1]
end

# Before each prompt: Scute's own setup once (after the person's config.fish, so it wins), then the folder, and our
# marks around whatever fish_prompt is now, wrapping it again whenever a theme has put a new one in its place.
function _scute_prompt --on-event fish_prompt
    set -l s $status
    if not set -q _scute_once
        set -g _scute_once 1
        test "$SCUTE_KIT" = 1; and test "$_scute_prompt_name" != own; and command -q starship; and starship init fish | source
        if not contains -- "$_scute_prompt_name" plain own
            # A Starship with no config of the person's own draws agnoster too.
            if set -q STARSHIP_SHELL; and not set -q STARSHIP_CONFIG; and not test -e $HOME/.config/starship.toml
                set -gx STARSHIP_CONFIG $_scute_shell/starship/agnoster.toml
            end
            # Fish's own prompt, not one they saved or a theme's: fish says which file it came from.
            set -l from (functions --details fish_prompt)
            if string match -q 'embedded:*' -- $from; or string match -q -- "$__fish_data_dir/*" $from
                functions -e fish_prompt
                functions -c _scute_agnoster fish_prompt
            end
        end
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
