use scute_config::{Allow, Design, Field, FieldOverride, RAMPS, Rgb, contrast, mix};

#[test]
fn roles_match_derive_ts() {
    // tests/roles.golden.json is derive.ts's own output for every bundled theme.
    let golden: serde_json::Value =
        serde_json::from_str(include_str!("roles.golden.json")).unwrap();
    let design = Design::defaults().unwrap();
    assert_eq!(design.themes.len(), golden.as_object().unwrap().len());
    for theme in &design.themes {
        let ours = serde_json::to_value(theme.roles(&design.ui.derive)).unwrap();
        for (role, want) in golden[&theme.name].as_object().unwrap() {
            let got = ours[role]
                .as_str()
                .unwrap_or_else(|| panic!("{}: no role {role}", theme.name));
            assert_eq!(
                got.to_lowercase(),
                want.as_str().unwrap().to_lowercase(),
                "{} {role}",
                theme.name
            );
        }
    }
}

#[test]
fn every_theme_reads() {
    let design = Design::defaults().unwrap();
    for theme in &design.themes {
        let r = theme.roles(&design.ui.derive);
        let lift = design.ui.settings.page.lift[usize::from(!theme.is_light(&design.ui.derive))];
        let card = mix(r.ground, r.raised, f64::from(lift));
        // An off switch's track as it lies on a card.
        let rest = f64::from(design.ui.settings.switch.rest);
        let track = Rgb([0, 1, 2].map(|i| {
            let (ink, card) = (f64::from(r.ink.0[i]), f64::from(card.0[i]));
            (card + (ink - card) * rest).round() as u8
        }));
        let rows = [
            ("an off switch on a card", track, card, 3.0),
            ("an off switch's knob", r.ground, track, 3.0),
            ("ink on ground", r.ink, r.ground, 7.0),
            ("ink on raised", r.ink, r.raised, 7.0),
            ("ink2 on frame", r.ink2, r.frame, 4.5),
            ("accent on ground", r.accent, r.ground, 4.5),
            ("on_accent on accent", r.on_accent, r.accent, 3.0),
            ("red on raised", r.red, r.raised, 4.5),
        ];
        for (name, a, b, want) in rows {
            assert!(
                contrast(a, b) >= want,
                "{}: {name} is {:.2}",
                theme.name,
                contrast(a, b)
            );
        }
        let ansi = theme.ansi(&design.ui.derive);
        assert_eq!(ansi[15], r.ink, "{}: bright white is the ink", theme.name);
    }
}

#[test]
fn colours_parse() {
    let rows = [
        ("#111D1C", Some(Rgb([0x11, 0x1d, 0x1c]))),
        ("111d1c", Some(Rgb([0x11, 0x1d, 0x1c]))),
        ("#fff", None),
        ("#gg0000", None),
        ("", None),
        ("#éé0000", None),
    ];
    for (text, want) in rows {
        assert_eq!(Rgb::parse(text), want, "{text:?}");
    }
}

#[test]
fn trust_overrides_per_host() {
    let trust = r#"{"local_files":"show","remote_images":"click","web_pages":"click","video":"click",
        "controls":"click","follow_links":"click","clipboard_write":"show","clipboard_read":"never","hosts":{"lab":{"web_pages":"show"},"prod":{"local_files":"never"},"Müller.DE":{"web_pages":"show"},"me@evil.com":{"web_pages":"show"}}}"#;
    let d = Design::defaults().unwrap();
    let design = Design::parse(
        scute_config::DEFAULT_THEMES,
        scute_config::DEFAULT_UI,
        scute_config::DEFAULT_COMMANDS,
        trust,
        scute_config::DEFAULT_ICONS,
    )
    .unwrap();
    let rows = [
        ("no override", "elsewhere", Allow::Click, Allow::Show),
        ("one rule", "lab", Allow::Show, Allow::Show),
        ("other rule", "prod", Allow::Click, Allow::Never),
        (
            "typed by hand",
            "xn--mller-kva.de",
            Allow::Show,
            Allow::Show,
        ),
        ("as written", "Müller.DE", Allow::Show, Allow::Show),
        (
            "a login is not its host",
            "evil.com",
            Allow::Click,
            Allow::Show,
        ),
    ];
    for (name, host, web, local) in rows {
        let r = design.trust.rules_for(host);
        assert_eq!((r.web_pages, r.local_files), (web, local), "{name}");
    }
    assert_eq!(
        d.trust.rules_for("x").local_files,
        Allow::Show,
        "bundled default shows local files"
    );
    let typo = trust.replace("\"web_pages\":\"show\"", "\"web_page\":\"show\"");
    assert!(
        Design::parse(
            scute_config::DEFAULT_THEMES,
            scute_config::DEFAULT_UI,
            scute_config::DEFAULT_COMMANDS,
            &typo,
            scute_config::DEFAULT_ICONS,
        )
        .is_err(),
        "a misspelt rule is an error, not ignored"
    );
}

#[test]
fn chords_parse() {
    use scute_config::{Chord, Platform::*};
    let c = |ctrl, shift, alt, super_, key: &str| {
        Some(Chord {
            ctrl,
            shift,
            alt,
            super_,
            key: key.into(),
        })
    };
    let rows = [
        (
            "mod on linux is ctrl+shift",
            "mod+b",
            Other,
            c(true, true, false, false, "b"),
        ),
        (
            "mod on mac is cmd",
            "mod+b",
            Mac,
            c(false, false, false, true, "b"),
        ),
        (
            "mod+shift on linux adds alt",
            "mod+shift+b",
            Other,
            c(true, true, true, false, "b"),
        ),
        (
            "mod+shift on mac",
            "mod+shift+b",
            Mac,
            c(false, true, false, true, "b"),
        ),
        (
            "plain shift",
            "shift+tab",
            Other,
            c(false, true, false, false, "tab"),
        ),
        (
            "named key",
            "mod+backspace",
            Other,
            c(true, true, false, false, "backspace"),
        ),
        (
            "plus is shift on its key",
            "mod++",
            Other,
            c(true, true, false, false, "="),
        ),
        (
            "no modifier",
            "f12",
            Other,
            c(false, false, false, false, "f12"),
        ),
        ("unknown modifier", "hyper+x", Other, None),
        ("empty", "", Other, None),
        ("trailing plus only", "mod+", Other, None),
    ];
    for (name, spec, platform, want) in rows {
        assert_eq!(Chord::parse(spec, platform), want, "{name}");
    }
}

#[test]
fn bundled_keys_are_understood() {
    for platform in [scute_config::Platform::Mac, scute_config::Platform::Other] {
        let (_, bad) = Design::defaults().unwrap().ui.chords(platform);
        assert!(bad.is_empty(), "{bad:?}");
    }
}

#[test]
fn see_round_trips() {
    use scute_config::scee::{Kind, Opens, Show};
    let show = Show {
        kind: Kind::Image,
        src: "/tmp/a:b é.png".into(),
        opens: Opens::Split,
        cols: 48,
        rows: 16,
        argv: vec!["scee".into(), "a b.png".into()],
    };
    let fields: Vec<(String, String)> = show
        .encode()
        .split(':')
        .filter_map(|kv| {
            kv.split_once('=')
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
        })
        .collect();
    assert_eq!(
        Show::decode(&fields),
        Some(show.clone()),
        "a colon and spaces in the path survive"
    );
    let old: Vec<_> = fields.into_iter().filter(|(k, _)| k != "in").collect();
    assert_eq!(
        Show::decode(&old).map(|s| s.opens),
        Some(Opens::Line),
        "an older scee left its rows blank in the text"
    );
    let rows: &[(&str, &[(&str, &str)])] = &[
        (
            "unknown kind",
            &[
                ("kind", "smell"),
                ("src", "YQ=="),
                ("cols", "1"),
                ("rows", "1"),
            ],
        ),
        ("no src", &[("kind", "image"), ("cols", "1"), ("rows", "1")]),
        (
            "bad cols",
            &[
                ("kind", "image"),
                ("src", "YQ=="),
                ("cols", "x"),
                ("rows", "1"),
            ],
        ),
    ];
    for (name, f) in rows {
        let f: Vec<(String, String)> = f
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        assert_eq!(Show::decode(&f), None, "{name}");
    }
}

#[test]
fn see_rewrites_flags() {
    use scute_config::scee::{Kind, Opens, Show};
    let at = |argv: &[&str]| Show {
        kind: Kind::Image,
        src: String::new(),
        opens: Opens::Split,
        cols: 1,
        rows: 1,
        argv: argv.iter().map(|s| s.to_string()).collect(),
    };
    let rows: &[(&str, &[&str], &str, Option<&str>, &[&str])] = &[
        (
            "adds",
            &["scee", "a.png"],
            "cols",
            Some("40"),
            &["scee", "a.png", "--cols", "40"],
        ),
        (
            "replaces",
            &["scee", "--cols", "20", "a.png"],
            "cols",
            Some("40"),
            &["scee", "a.png", "--cols", "40"],
        ),
        (
            "replaces = form",
            &["scee", "--cols=20", "a.png"],
            "cols",
            Some("40"),
            &["scee", "a.png", "--cols", "40"],
        ),
        (
            "removes",
            &["scee", "a.png", "--cols", "20"],
            "cols",
            None,
            &["scee", "a.png"],
        ),
        (
            "leaves others",
            &["scee", "--at", "1:00", "f.mp4"],
            "cols",
            Some("9"),
            &["scee", "--at", "1:00", "f.mp4", "--cols", "9"],
        ),
    ];
    for (name, argv, flag, value, want) in rows {
        assert_eq!(
            at(argv).rewrite(flag, *value),
            want.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            "{name}"
        );
    }
}

#[test]
fn icons_keep_to_their_grid() {
    // Numbers are scaled to Parallax's grid, so a path may not hold an arc's flags, and the ink stays in the box.
    let icons = Design::defaults().unwrap().icons;
    assert!(!icons.draw.is_empty());
    for (name, svg) in &icons.draw {
        for d in svg.split("d='").skip(1) {
            let d = d.split('\'').next().unwrap_or_default();
            assert!(!d.contains(['A', 'a']), "{name}: arc in a path");
        }
        let numbers = svg
            .split(|c: char| !(c.is_ascii_digit() || c == '.'))
            .filter(|n| !n.is_empty())
            .map(|n| n.parse::<f32>().unwrap());
        for n in numbers {
            assert!((0.0..=icons.grid).contains(&n), "{name}: {n} off the grid");
        }
    }
}

#[test]
fn seeds_grow_fields() {
    // Seed 0 is the shipped field, number for number (the shader's constants before seeds).
    let shipped = Field::from_seed(0);
    assert_eq!(shipped.lattice, [0.1031, 0.1030, 33.33]);
    assert_eq!((shipped.turn, shipped.lacunarity), ([0.8, 0.6], 2.03));
    assert_eq!((shipped.shift, shipped.warp), ([17.1, 9.2], [3.5, 3.0]));
    assert_eq!((shipped.drift, shipped.ramp), ([1.0, 0.35], 0));
    // Any other seed: the same every time, different from its neighbours, every value inside its range.
    let mut ramps = std::collections::BTreeSet::new();
    for seed in 1..200u64 {
        let f = Field::from_seed(seed);
        assert_eq!(f, Field::from_seed(seed));
        assert_ne!(f, Field::from_seed(seed + 1));
        let [c, s] = f.turn;
        assert!(
            (c * c + s * s - 1.0).abs() < 1e-4 && (0.449..=0.851).contains(&s.atan2(c)),
            "{seed} turn"
        );
        assert!((1.9..=2.2).contains(&f.lacunarity), "{seed} lacunarity");
        assert!(
            (2.2..=4.2).contains(&f.warp[0]) && (2.0..=3.6).contains(&f.warp[1]),
            "{seed} warp"
        );
        assert!(
            f.lattice[..2].iter().all(|l| (0.08..=0.13).contains(l)),
            "{seed} lattice"
        );
        assert!(f.ramp < RAMPS.len());
        ramps.insert(f.ramp);
    }
    assert_eq!(ramps.len(), RAMPS.len(), "every ramp is some seed's");
    // A value set by hand wins over the seed's.
    let o = FieldOverride {
        warp: Some([1.0, 1.0]),
        ..FieldOverride::default()
    };
    assert_eq!(Field::new(7, &o).warp, [1.0, 1.0]);
    assert_eq!(Field::new(7, &o).turn, Field::from_seed(7).turn);
}

/// A title names a program only when it is one's whole name, not when a word in it happens to be.
#[test]
fn the_program_a_title_names() {
    let design = Design::defaults().unwrap();
    let table = [
        ("✳ Claude Code", Some("claude")),
        ("claude", Some("claude")),
        ("claude-code", Some("claude")),
        ("docker-compose", Some("docker-compose")),
        ("fix-docker-login", None),
        ("vim ", Some("vim")),
        ("✳ Fix the go build", None),
        ("✳ Make docker compose start", None),
        ("me@host: ~/Dev/git", None),
        ("~/Dev/node", None),
        ("✳", None),
        ("", None),
    ];
    for (title, name) in table {
        assert_eq!(design.ui.programs.named(title), name, "{title}");
    }
}

/// Of a process and those that started it, the first we know shows.
#[test]
fn the_program_of_a_process_and_its_parents() {
    let design = Design::defaults().unwrap();
    let table: [(&[&str], &str); 6] = [
        (&["less", "git", "zsh", "login"], "git"),
        (&["scute_config-1f3a", "cargo", "zsh"], "cargo"),
        (&["git", "claude", "zsh"], "git"),
        (&["zsh", "login"], "zsh"),
        (&["my-tool", "zsh"], "my-tool"),
        (&[], ""),
    ];
    for (lines, name) in table {
        let owned: Vec<Vec<String>> = lines.iter().map(|l| vec![(*l).to_owned()]).collect();
        assert_eq!(design.ui.programs.shown(&owned), name, "{lines:?}");
    }
}

/// Real command lines (from shell marks, `/proc/<pid>/cmdline`, Rex's `process` or a tab title) and the program each
/// runs, seen through wrappers, runners, paths and versions.
#[test]
fn a_pane_is_busy_unless_its_own_shell_waits() {
    let programs = Design::defaults().unwrap().ui.programs;
    // (command in front, whether the pane began with it, busy)
    for (command, first, busy) in [
        ("", true, false),
        ("zsh", true, false),
        ("fish", true, false),
        ("bash", false, true),
        ("build.sh", false, true),
        ("cargo", false, true),
        ("vim", true, true),
    ] {
        assert_eq!(programs.busy(command, first), busy, "{command} {first}");
    }
}

#[test]
fn the_program_a_command_line_runs() {
    let design = Design::defaults().unwrap();
    let p = &design.ui.programs;
    let table = [
        ("claude", "claude"),
        ("/usr/bin/sh /usr/bin/command claude --resume", "claude"),
        // All Rex shows of that line (it never gives the arguments): the pane then asks the tab's title (`named`).
        ("/usr/bin/sh /usr/bin/command", "sh"),
        ("node /usr/bin/claude", "claude"),
        ("/Users/me/.local/share/claude/versions/2.1.34 -c", "claude"),
        ("/opt/things/2.1.34", "2.1.34"),
        ("node /home/me/.npm-global/bin/claude --resume", "claude"),
        ("/usr/bin/node /home/me/.local/bin/codex", "codex"),
        ("codex exec fix it", "codex"),
        ("gemini -p hello", "gemini"),
        ("opencode", "opencode"),
        ("python -m pytest -x tests", "pytest"),
        ("python3 -m pytest", "pytest"),
        ("python3.14 -m pip install rich", "pip"),
        ("/usr/bin/python3.14 manage.py runserver", "python"),
        ("python script.py", "python"),
        ("python3 -m http.server 8123", "python3"),
        ("python", "python"),
        ("ipython", "ipython"),
        ("uv run pytest -q", "pytest"),
        ("uvx ruff check .", "ruff"),
        ("uv sync", "uv"),
        ("pipx run black .", "black"),
        ("poetry run pytest", "pytest"),
        ("npx vite", "vite"),
        ("npx create-something-new", "npx"),
        ("npm run dev", "npm"),
        ("npm install", "npm"),
        ("npm exec vitest", "vitest"),
        ("pnpm dlx nx graph", "nx"),
        ("pnpm dev", "pnpm"),
        ("yarn jest --watch", "jest"),
        ("bunx --bun vite", "vite"),
        ("bun run index.ts", "bun"),
        ("bun install", "bun"),
        ("deno run -A main.ts", "deno"),
        ("node server.js", "node"),
        ("node", "node"),
        ("tsx watch src/index.ts", "tsx"),
        ("sudo vim /etc/hosts", "vim"),
        ("sudo -E nvim", "nvim"),
        ("sudo -u root vim /etc/fstab", "vim"),
        ("sudo -u git ./run.sh", "run.sh"),
        ("sudo --user git -g docker vim", "vim"),
        ("sudo --user=git vim", "vim"),
        ("env -u PATH nice -n 5 htop", "htop"),
        ("doas pacman -Syu", "pacman"),
        ("sudo dnf upgrade", "dnf"),
        ("env RUST_LOG=debug cargo run", "cargo"),
        ("RUST_BACKTRACE=1 cargo test", "cargo"),
        ("nohup nice -n 10 ffmpeg -i a.mp4 b.webm", "ffmpeg"),
        ("time make -j8", "make"),
        ("timeout 30 curl https://example.com", "curl"),
        ("watch -n 1 kubectl get pods", "kubectl"),
        ("docker compose up -d", "docker-compose"),
        ("docker run -it alpine", "docker"),
        ("docker-compose logs -f", "docker-compose"),
        ("kubectl logs -f web", "kubectl"),
        ("k9s", "k9s"),
        ("helm upgrade --install x .", "helm"),
        ("terraform apply", "terraform"),
        ("tofu plan", "tofu"),
        ("git log --oneline", "git"),
        ("git lfs pull", "git-lfs"),
        ("lazygit", "lazygit"),
        ("gh pr view", "gh"),
        ("/usr/local/bin/hx src/main.rs", "hx"),
        ("C:\\Git\\bin\\git.exe status", "git"),
        ("psql -U postgres", "psql"),
        ("redis-cli", "redis-cli"),
        ("mongosh", "mongosh"),
        ("sqlite3 app.db", "sqlite3"),
        ("bundle exec rails server", "rails"),
        ("ruby app.rb", "ruby"),
        ("go test ./...", "go"),
        ("java -jar app.jar", "java"),
        ("./gradlew build", "gradlew"),
        ("mix phx.server", "mix"),
        ("iex -S mix", "iex"),
        ("zsh", "zsh"),
        ("-zsh", ""),
        ("bash deploy.sh", "bash"),
        ("htop", "htop"),
        ("ssh me@host", "ssh"),
        ("man git", "man"),
        ("skink", "skink"),
        ("some-tool --flag", "some-tool"),
        ("", ""),
    ];
    for (line, want) in table {
        assert_eq!(p.command(line.split_whitespace()), want, "{line}");
    }
}

/// Every shipped mark has a name, a view box, a brand colour and a source with its licence.
#[test]
fn every_mark_is_whole() {
    let marks = scute_config::marks();
    assert!(marks.len() >= 200);
    for m in marks {
        assert!(scute_config::Rgb::parse(&m.colour).is_some(), "{}", m.name);
        assert!(m.svg().is_some() && !m.view.is_empty(), "{}", m.name);
        assert!(
            !m.from.is_empty() && !m.licence.is_empty() && !m.label.is_empty(),
            "{}",
            m.name
        );
    }
}

#[test]
fn every_theme_has_a_prompt_of_its_own() {
    let design = Design::defaults().unwrap();
    let blocks = |name: &str| {
        let theme = design.themes.iter().find(|t| t.name == name);
        theme.expect(name).roles(&design.ui.derive).blocks()
    };
    // (theme, folder, clean branch, changed branch): the accent's colour first, then green and yellow where they are free.
    let table = [
        ("nacre", [4, 2, 3]),
        ("walnut", [3, 2, 5]),
        ("matcha", [2, 6, 3]),
        ("Everforest Dark", [2, 5, 3]),
        ("Nord", [6, 2, 3]),
    ];
    for (name, want) in table {
        assert_eq!(blocks(name), want, "{name}");
    }
    for theme in &design.themes {
        let [a, b, c] = blocks(&theme.name);
        assert!(a != b && b != c && a != c, "{}", theme.name);
    }
}
