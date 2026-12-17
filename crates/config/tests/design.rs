use seesaw_config::{contrast, Allow, Design, Rgb};

#[test]
fn roles_match_derive_ts() {
    // tests/roles.golden.json is derive.ts's own output for every bundled theme.
    let golden: serde_json::Value = serde_json::from_str(include_str!("roles.golden.json")).unwrap();
    let design = Design::defaults().unwrap();
    assert_eq!(design.themes.len(), golden.as_object().unwrap().len());
    for theme in &design.themes {
        let ours = serde_json::to_value(theme.roles()).unwrap();
        for (role, want) in golden[&theme.name].as_object().unwrap() {
            let got = ours[role].as_str().unwrap_or_else(|| panic!("{}: no role {role}", theme.name));
            assert_eq!(got.to_lowercase(), want.as_str().unwrap().to_lowercase(), "{} {role}", theme.name);
        }
    }
}

#[test]
fn every_theme_reads() {
    for theme in &Design::defaults().unwrap().themes {
        let r = theme.roles();
        let rows = [
            ("ink on ground", r.ink, r.ground, 7.0),
            ("ink on raised", r.ink, r.raised, 7.0),
            ("ink2 on frame", r.ink2, r.frame, 4.5),
            ("accent on ground", r.accent, r.ground, 4.5),
            ("on_accent on accent", r.on_accent, r.accent, 3.0),
            ("red on raised", r.red, r.raised, 4.5),
        ];
        for (name, a, b, want) in rows {
            assert!(contrast(a, b) >= want, "{}: {name} is {:.2}", theme.name, contrast(a, b));
        }
        let ansi = theme.ansi();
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
        "controls":"click","follow_links":"click","hosts":{"lab":{"web_pages":"show"},"prod":{"local_files":"never"}}}"#;
    let d = Design::defaults().unwrap();
    let design = Design::parse(seesaw_config::DEFAULT_THEMES, seesaw_config::DEFAULT_UI, seesaw_config::DEFAULT_COMMANDS, trust).unwrap();
    let rows = [
        ("no override", "elsewhere", Allow::Click, Allow::Show),
        ("one rule", "lab", Allow::Show, Allow::Show),
        ("other rule", "prod", Allow::Click, Allow::Never),
    ];
    for (name, host, web, local) in rows {
        let r = design.trust.rules_for(host);
        assert_eq!((r.web_pages, r.local_files), (web, local), "{name}");
    }
    assert_eq!(d.trust.rules_for("x").local_files, Allow::Show, "bundled default shows local files");
    let typo = trust.replace("\"web_pages\":\"show\"", "\"web_page\":\"show\"");
    assert!(Design::parse(seesaw_config::DEFAULT_THEMES, seesaw_config::DEFAULT_UI, seesaw_config::DEFAULT_COMMANDS, &typo).is_err(), "a misspelt rule is an error, not ignored");
}
