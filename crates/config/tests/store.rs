use seesaw_config::store::{Store, diff, merge};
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
    let dir = std::env::temp_dir().join(format!("seesaw-store-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let open = || Store::load(Some(dir.clone())).unwrap();
    let (mut s, bad) = open();
    assert!(bad.is_empty());
    // (path, value, taken?)
    let rows: [(&str, Value, bool); 24] = [
        ("ui/type/size", json!(15.5), true),
        ("ui/type/size", json!("big"), false),
        ("ui/type/size", json!(1e300), false),
        ("themes", json!([]), false),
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
    assert_eq!(again.design, seesaw_config::Design::defaults().unwrap());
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
    let _ = std::fs::remove_dir_all(&dir);
}
