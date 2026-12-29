use scute_config::store::{Store, diff, merge, move_former};
use serde_json::{Value, json};

#[test]
fn a_patch_round_trips() {
    let rows = [
        ("same", json!({"a": 1}), json!({"a": 1})),
        ("changed", json!({"a": 1, "b": 2}), json!({"a": 1, "b": 3})),
        (
            "nested",
            json!({"a": {"b": 1, "c": 2}}),
            json!({"a": {"b": 1, "c": 5}}),
        ),
        ("removed", json!({"a": 1, "b": 2}), json!({"a": 1})),
        ("added", json!({}), json!({"a": {"b": 1}})),
        ("array", json!({"a": [1, 2]}), json!({"a": [1]})),
        ("type", json!({"a": 1}), json!({"a": {"b": 1}})),
    ];
    for (name, base, want) in rows {
        let got = diff(&base, &want).map_or(base.clone(), |p| merge(&base, &p));
        assert_eq!(got, want, "{name}");
    }
}

#[test]
fn merge_diff_nulls() {
    // A null addition is no change; a null over a key removes it; nulls never leak through merge.
    assert_eq!(diff(&json!({}), &json!({"a": null})), None);
    assert_eq!(
        merge(&json!(5), &json!({"a": null, "b": 1})),
        json!({"b": 1})
    );
    let patch = diff(&json!({"a": 1}), &json!({"a": null, "b": 2})).unwrap();
    assert_eq!(merge(&json!({"a": 1}), &patch), json!({"b": 2}));
}

#[test]
fn settings_change_save_and_reset() {
    let dir = std::env::temp_dir().join(format!("scute-store-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let open = || Store::load(Some(dir.clone())).unwrap();
    let (mut s, bad) = open();
    assert!(bad.is_empty());
    // (path, value, taken?)
    let rows: [(&str, Value, bool); 24] = [
        ("ui/type/size", json!(15.5), true),
        ("ui/type/size", json!("big"), false),
        ("ui/type/size", json!(1e300), false),
        // Nothing of one's own: the shipped themes, all of them.
        ("themes", json!([]), true),
        ("ui/grid", json!(0), false),
        ("ui/grid", json!(-4), false),
        ("ui/grid", json!(1e39), false),
        ("ui/grid", json!(4), true),
        ("ui/fit/steps", json!([[0, 0]]), false),
        ("ui/fit/steps", json!([[0, -1]]), false),
        ("ui/fit/steps", json!([[0, 1], [900, 1.25]]), true),
        ("ui/fit/least", json!(0), false),
        ("ui/fit/least", json!(2), false),
        ("ui/fit/least", json!(0.5), true),
        ("ui/fit/most", json!(0.25), false),
        ("ui/fit/most", json!(2), true),
        ("ui/keys/theme", Value::Null, true),
        ("ui/keys/mine", json!("mod+m"), true),
        ("themes/0/accent", json!("#ff0000"), true),
        ("themes/0/accent", json!("red"), false),
        ("ui/nothing/here", json!(1), false),
        ("nofile/x", json!(1), false),
        ("ui/tabs/railMin", json!(10000), false),
        ("ui/tabs/railMin", json!(8), true),
    ];
    for (path, value, taken) in rows {
        assert_eq!(
            s.set(path, value.clone()).is_ok(),
            taken,
            "{path} = {value}"
        );
    }
    s.flush().unwrap();
    let (mut again, bad) = open();
    assert!(bad.is_empty(), "{bad:?}");
    assert_eq!(again.design, s.design, "what was saved comes back");
    assert_eq!(again.design.ui.kind.size, 15.5);
    assert!(!again.design.ui.keys.contains_key("theme"));
    for path in ["ui", "themes"] {
        again.reset(path).unwrap();
    }
    again.flush().unwrap();
    assert_eq!(again.design, scute_config::Design::defaults().unwrap());
    std::fs::write(dir.join("ui.json"), "{ not json").unwrap();
    let (broken, bad) = open();
    assert_eq!(bad.len(), 1, "a broken file is named");
    assert_eq!(broken.design, again.design, "and left out");
    std::fs::write(
        dir.join("ui.json"),
        r#"{"wallpaper": {"source": "nonsense"}, "type": {"size": 17}}"#,
    )
    .unwrap();
    let (half, bad) = open();
    assert_eq!(bad.len(), 1, "a bad section is named");
    assert_eq!(half.design.ui.kind.size, 17., "and the others still count");
    assert_eq!(half.design.ui.wallpaper, again.design.ui.wallpaper);
    // The bad section is held, not lost: a change elsewhere in the file writes it back as it was...
    let (mut half, _) = open();
    half.set("ui/type/size", json!(15)).unwrap();
    half.flush().unwrap();
    let disk = |d: &std::path::Path| -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(d.join("ui.json")).unwrap()).unwrap()
    };
    assert_eq!(disk(&dir)["wallpaper"]["source"], "nonsense", "held");
    assert_eq!(disk(&dir)["type"]["size"], 15, "and the change is saved");
    // ...until the person changes that section, which replaces it.
    half.reset("ui/wallpaper").unwrap();
    half.flush().unwrap();
    assert!(disk(&dir).get("wallpaper").is_none(), "replaced");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn themes_lay_over_the_shipped_ones_by_name() {
    let dir = scratch("themes");
    let shipped = scute_config::Design::defaults().unwrap().themes;
    let n = shipped.len();
    let value = |d: &scute_config::Theme| serde_json::to_value(d).unwrap();
    let with = |name: &str, accent: &str| {
        let mut t = value(&shipped[1]);
        t["name"] = json!(name);
        t["accent"] = json!(accent);
        t
    };
    let changed = with(&shipped[1].name, "#ff0000");
    let mine = with("mine", "#00ff00");
    let bare = with("bare", "1b2727");
    let bad = with("bad", "red");
    let all: Vec<Value> = shipped.iter().map(value).collect();
    let full = [all.clone(), vec![mine.clone()]].concat();
    // (name, on disk, themes after the shipped ones, second theme's accent, left out, what a save writes)
    let rows = [
        ("nothing", json!([]), vec![], "#8fc7f2", 0, json!([])),
        (
            "an empty object",
            json!({}),
            vec![],
            "#8fc7f2",
            0,
            json!([]),
        ),
        (
            "a changed one keeps its place",
            json!([changed]),
            vec![],
            "#ff0000",
            0,
            json!([changed]),
        ),
        (
            "a new one joins the end",
            json!([mine]),
            vec!["mine"],
            "#8fc7f2",
            0,
            json!([mine]),
        ),
        (
            "a full old list",
            Value::Array(full),
            vec!["mine"],
            "#8fc7f2",
            0,
            json!([mine]),
        ),
        (
            "no leading #",
            json!([bare]),
            vec!["bare"],
            "#8fc7f2",
            0,
            json!([bare]),
        ),
        (
            "one bad theme",
            json!([bad, mine, 5]),
            vec!["mine"],
            "#8fc7f2",
            2,
            json!([mine, bad, 5]),
        ),
        (
            "two of one new name",
            json!([mine, mine]),
            vec!["mine", "mine"],
            "#8fc7f2",
            0,
            json!([mine, mine]),
        ),
    ];
    let file = dir.join("themes.json");
    let disk = || -> Value { serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap() };
    for (name, on_disk, added, accent, left_out, saved) in rows {
        std::fs::write(&file, on_disk.to_string()).unwrap();
        let (mut s, errors) = Store::load(Some(dir.clone())).unwrap();
        assert_eq!(errors.len(), left_out, "{name}: {errors:?}");
        let got = &s.design.themes;
        assert!(
            got[..n]
                .iter()
                .map(|t| &t.name)
                .eq(shipped.iter().map(|t| &t.name)),
            "{name}"
        );
        assert!(got[n..].iter().map(|t| t.name.as_str()).eq(added), "{name}");
        assert_eq!(got[1].accent.hex(), accent, "{name}");
        s.set(
            "themes/0/accent",
            s.default("themes/0/accent").unwrap().clone(),
        )
        .unwrap();
        s.flush().unwrap();
        assert_eq!(disk(), saved, "{name}");
    }
    std::fs::write(&file, "[]").unwrap();
    let (mut s, _) = Store::load(Some(dir.clone())).unwrap();
    let own = format!("themes/{n}");
    // (name, path, value, taken?, themes after)
    let rows = [
        (
            "a shipped one can't be deleted",
            "themes/1",
            Value::Null,
            false,
            n,
        ),
        ("nor renamed", "themes/1/name", json!("other"), false, n),
        ("nor moved", "themes", json!(null), false, n),
        ("changed", "themes/1/accent", json!("ff0000"), true, n),
        ("added", own.as_str(), mine.clone(), true, n + 1),
        (
            "not under a shipped name",
            "themes/0/name",
            json!("mine"),
            false,
            n + 1,
        ),
        ("one's own is deleted", own.as_str(), Value::Null, true, n),
    ];
    for (name, path, value, taken, len) in rows {
        assert_eq!(s.set(path, value).is_ok(), taken, "{name}");
        assert_eq!(s.design.themes.len(), len, "{name}");
    }
    s.reset("themes/1").unwrap();
    s.flush().unwrap();
    assert_eq!(disk(), json!([]), "reset leaves nothing to save");
    // A change to a theme replaces what was held for it.
    std::fs::write(&file, json!([with(&shipped[1].name, "red")]).to_string()).unwrap();
    let (mut s, errors) = Store::load(Some(dir.clone())).unwrap();
    assert_eq!(errors.len(), 1);
    s.reset("themes/1").unwrap();
    s.flush().unwrap();
    assert_eq!(disk(), json!([]), "the held one is replaced");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The temporary files a write left in `dir`.
#[cfg(unix)]
fn leftovers(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "new"))
        .collect()
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("scute-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn what_a_design_cannot_be_is_refused() {
    let (mut s, _) = Store::load(None).unwrap();
    let plat = {
        let d = &s.design;
        d.shell.tools[0].assets.keys().next().unwrap().clone()
    };
    let hash = format!("shell/tools/0/assets/{plat}/sha256");
    let rows: [(&str, Value); 14] = [
        ("icons/grid", json!(0)),
        ("icons/grid", json!(-15)),
        ("ui/tabs/railMax", json!(10)),
        ("commands/show/flags/cols/min", json!(500)),
        ("commands/show/flags/cols/max", json!(1)),
        ("shell/tools/0/name", json!("../x")),
        ("shell/tools/0/name", json!("/abs")),
        ("shell/tools/0/name", json!("nul")),
        ("shell/tools/0/name", json!("tool.")),
        ("shell/tools/0/name", json!("")),
        (&hash, json!("abc")),
        (&hash, json!("A".repeat(64))),
        ("shell/plugins/0/name", json!("a/b")),
        ("ui/fit/most", json!(0.001)),
    ];
    for (path, value) in rows {
        assert!(s.set(path, value.clone()).is_err(), "{path} = {value}");
    }
    assert!(s.set(&hash, json!("a".repeat(64))).is_ok());
}

#[test]
fn a_file_we_could_not_take_is_never_overwritten() {
    let dir = scratch("unread");
    // (name, what is on disk)
    let rows: [(&str, &[u8]); 3] = [
        ("broken json", b"{ not json"),
        ("bad utf-8", &[0xff, 0xfe, b'{', b'}']),
        ("not an object", b"[1, 2]"),
    ];
    for (name, disk) in rows {
        std::fs::write(dir.join("ui.json"), disk).unwrap();
        let (mut s, bad) = Store::load(Some(dir.clone())).unwrap();
        assert_eq!(bad.len(), 1, "{name}: named");
        assert!(!s.stale(), "{name}: not stale again and again");
        let why = s.set("ui/type/size", json!(15)).unwrap_err();
        assert!(
            why.contains("ui.json") && why.contains("fixed"),
            "{name}: {why}"
        );
        assert!(
            s.set("themes/0/accent", json!("#ff0000")).is_ok(),
            "{name}: other files still change"
        );
        s.flush().unwrap();
        assert_eq!(
            std::fs::read(dir.join("ui.json")).unwrap(),
            disk,
            "{name}: left as it was"
        );
        assert!(s.save_failure().is_none(), "{name}");
        // Fixed on disk: stale, read again, and settings change again.
        std::fs::write(dir.join("ui.json"), "{}").unwrap();
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(dir.join("ui.json"))
            .unwrap()
            .set_modified(later)
            .unwrap();
        assert!(s.stale(), "{name}: the fix is seen");
        assert!(s.read().is_empty(), "{name}");
        assert!(
            s.set("ui/type/size", json!(15)).is_ok(),
            "{name}: taken once fixed"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_edit_on_disk_wins_over_a_change_waiting_to_be_written() {
    let dir = scratch("edited");
    let (mut s, _) = Store::load(Some(dir.clone())).unwrap();
    s.set("ui/type/size", json!(15)).unwrap();
    s.set("trust/local_files", json!("never")).unwrap();
    std::fs::write(dir.join("ui.json"), r#"{"type": {"size": 20}}"#).unwrap();
    assert!(s.stale());
    s.flush().unwrap();
    assert!(s.read().is_empty());
    assert_eq!(s.get("ui/type/size"), Some(&json!(20)));
    assert_eq!(s.get("trust/local_files"), Some(&json!("never")));
    assert!(!s.stale());
    let disk = std::fs::read_to_string(dir.join("ui.json")).unwrap();
    assert!(disk.contains("20"), "{disk}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_failed_save_is_kept_and_retried() {
    let dir = scratch("failed");
    let (mut s, _) = Store::load(Some(dir.clone())).unwrap();
    // A folder where the file goes: the rename can't replace it.
    std::fs::create_dir_all(dir.join("ui.json")).unwrap();
    s.set("ui/type/size", json!(15.5)).unwrap();
    assert!(s.flush().is_err());
    assert!(s.save_failure().is_some_and(|w| w.contains("ui.json")));
    assert!(leftovers(&dir).is_empty(), "no temp left behind");
    std::fs::remove_dir_all(dir.join("ui.json")).unwrap();
    s.flush().unwrap();
    assert!(s.save_failure().is_none());
    assert!(
        std::fs::read_to_string(dir.join("ui.json"))
            .unwrap()
            .contains("15.5")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn atomic_writes_keep_links_and_modes() {
    use scute_config::store::write_atomic;
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = scratch("atomic");
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    // plain file
    let plain = dir.join("plain");
    std::fs::write(&plain, "old").unwrap();
    write_atomic(&plain, b"new").unwrap();
    assert_eq!(std::fs::read_to_string(&plain).unwrap(), "new");
    // private file keeps its mode
    let private = dir.join("private");
    std::fs::write(&private, "old").unwrap();
    std::fs::set_permissions(&private, std::fs::Permissions::from_mode(0o600)).unwrap();
    write_atomic(&private, b"new").unwrap();
    assert_eq!(
        (mode(&private), std::fs::read(&private).unwrap()),
        (0o600, b"new".to_vec())
    );
    // a link stays a link and its target changes
    let (target, link) = (dir.join("target"), dir.join("link"));
    std::fs::write(&target, "old").unwrap();
    symlink(&target, &link).unwrap();
    write_atomic(&link, b"new").unwrap();
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
    // a link to a file that isn't there yet stays a link too
    let (target, link) = (dir.join("later/target"), dir.join("dangling"));
    symlink("later/target", &link).unwrap();
    write_atomic(&link, b"new").unwrap();
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
    // a missing file (and its folder) is made
    let fresh = dir.join("deep/fresh");
    write_atomic(&fresh, b"hi").unwrap();
    assert_eq!(std::fs::read_to_string(&fresh).unwrap(), "hi");
    // a failure leaves no temp file
    let blocked = dir.join("blocked");
    std::fs::create_dir_all(&blocked).unwrap();
    assert!(write_atomic(&blocked, b"x").is_err());
    assert!(leftovers(&dir).is_empty(), "{:?}", leftovers(&dir));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn folders_of_the_former_name_move_once() {
    let base = scratch("former");
    let sheldon = |root: &std::path::Path| root.join("kit/sheldon");
    // (name, former folder there, today's folder there, moved?)
    let rows = [
        ("only the former", true, false, true),
        ("both: today's wins, nothing moves", true, true, false),
        ("only today's", false, true, false),
        ("neither", false, false, false),
    ];
    for (name, former, today, moved) in rows {
        let _ = std::fs::remove_dir_all(&base);
        let (old, new) = (base.join("seesaw"), base.join("scute"));
        if former {
            std::fs::create_dir_all(sheldon(&old)).unwrap();
            let line = format!("source {}/kit/sheldon-data/repos/x.zsh\n", old.display());
            std::fs::write(sheldon(&old).join("plugins.zsh"), line).unwrap();
        }
        if today {
            std::fs::create_dir_all(&new).unwrap();
        }
        assert_eq!(move_former(&base, "scute").is_some(), moved, "{name}");
        if moved {
            assert!(!old.exists(), "{name}: the former folder is gone");
            let text = std::fs::read_to_string(sheldon(&new).join("plugins.zsh")).unwrap();
            assert!(
                text.contains(&*new.to_string_lossy()) && !text.contains("seesaw"),
                "{name}: sheldon's paths follow: {text}"
            );
        }
    }
    let _ = std::fs::remove_dir_all(&base);
}
