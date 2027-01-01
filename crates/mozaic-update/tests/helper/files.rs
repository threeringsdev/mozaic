use std::os::unix::fs::PermissionsExt;

use serde_json::{Value, json};

use crate::common::{Place, sha256};

fn with_more(mut file: Value) -> String {
    file["later"] = json!({ "added": true });
    file.to_string()
}

fn in_format_2(mut file: Value) -> String {
    file["format"] = json!(2);
    file.to_string()
}

fn staged_version(place: &Place) -> Value {
    place.update(&["status"]).json["staged"]["version"].clone()
}

#[test]
fn a_staged_version_with_a_field_from_a_later_helper_is_still_staged() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    place.fetch();
    place.write(
        "staged/staged.json",
        &with_more(place.file("staged/staged.json")),
    );
    assert_eq!(staged_version(&place), "0.2.1");
    place.fetch().is(Some("0.2.1"), Some("0.2.1"));
    assert_eq!(place.downloads("0.2.1"), 1);
}

#[test]
fn nothing_is_staged_when_its_file_cant_be_read_and_the_next_look_stages_again() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    place.fetch();
    let real = place.file("staged/staged.json");
    let unreadable = [
        "{".to_owned(),
        String::new(),
        json!({ "format": 1 }).to_string(),
        json!({ "version": "0.2.1" }).to_string(),
        in_format_2(real),
    ];
    for (looks, text) in unreadable.iter().enumerate() {
        place.write("staged/staged.json", text);
        assert_eq!(staged_version(&place), Value::Null, "{text}");
        place.fetch().is(Some("0.2.1"), Some("0.2.1"));
        assert_eq!(place.downloads("0.2.1"), looks + 2);
    }
    let file = place.versions().join("staged/staged.json");
    assert!(place.log().contains(&format!(
        "1970-01-01T00:00:00Z {} can't be read",
        file.display()
    )));
}

#[test]
fn a_staged_version_whose_app_is_gone_isnt_staged() {
    let place = Place::with("0.2.0");
    place.write(
        "staged/staged.json",
        r#"{ "format": 1, "version": "0.2.1" }"#,
    );
    assert_eq!(staged_version(&place), Value::Null);
}

#[test]
fn a_skipped_version_is_left_alone_until_you_ask_even_with_a_later_helpers_fields() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    place.write(
        "skipped.json",
        &with_more(json!({ "format": 1, "versions": [
            { "version": "0.2.1", "why": "did-not-start", "later": 1 },
            { "version": "0.2.2", "why": "went-back" },
        ] })),
    );
    place.fetch().is(Some("0.2.1"), None);
    assert_eq!(place.downloads("0.2.1"), 0);
    place
        .update(&["fetch", "--retry"])
        .is(Some("0.2.1"), Some("0.2.1"));
    assert_eq!(
        place.file("skipped.json")["versions"],
        json!([{ "version": "0.2.2", "why": "went-back" }])
    );
}

#[test]
fn a_list_of_skipped_versions_that_cant_be_read_starts_again_empty() {
    let skipped = json!({ "format": 1, "versions": [{ "version": "0.2.1", "why": "went-back" }] });
    for text in ["{".to_owned(), in_format_2(skipped)] {
        let place = Place::with("0.2.1");
        place.write("skipped.json", &text);
        assert_eq!(place.update(&["status"]).json["skipped"], json!([]));
        place.fetch().is(None, None);
        assert_eq!(
            place.file("skipped.json"),
            json!({ "format": 1, "versions": [] })
        );
        assert!(place.log().contains("skipped.json can't be read"));
    }
}

#[test]
fn only_you_can_open_the_folder() {
    let place = Place::with("0.2.0");
    place.write("made-by-another-program", "");
    place.release("0.2.1");
    place.fetch();
    let mode = place.versions().metadata().unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn status_says_what_is_installed_staged_and_skipped_and_where_to_read_more() {
    let place = Place::with("0.2.0");
    let page = |version: &str| format!("{}/mozaic/releases/tag/v{version}", place.server.url);
    let log = place.home().join("Library/Logs/Mozaic/update.log");
    let fresh = place.update(&["status"]);
    assert_eq!(
        fresh.json,
        json!({
            "installed": { "version": "0.2.0", "page": page("0.2.0") },
            "staged": null,
            "skipped": [],
            "log": log,
        })
    );
    assert!(!place.versions().exists());
    place.release("0.2.1");
    place.fetch();
    place.release_as("0.2.2", b"not a zip".to_vec());
    place.fetch();
    let after = place.update(&["status"]);
    assert_eq!(after.code, Some(0));
    assert_eq!(
        after.json,
        json!({
            "installed": { "version": "0.2.0", "page": page("0.2.0") },
            "staged": { "version": "0.2.1", "page": page("0.2.1") },
            "skipped": [{
                "version": "0.2.2",
                "page": page("0.2.2"),
                "why": "bad-download",
                "sha256": sha256(b"not a zip"),
                "problem": "The download didn't match, so it was thrown away.",
            }],
            "log": log,
        })
    );
}
