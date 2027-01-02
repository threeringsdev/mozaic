use std::process::Stdio;

use crate::common::Place;

#[test]
fn a_command_it_doesnt_know_prints_how_to_use_it() {
    let place = Place::with("0.2.0");
    for args in [
        &[][..],
        &["install"],
        &["fetch", "--channel"],
        &["fetch", "--channel", "nightly"],
        &["discard", "--retry"],
        &["status", "now"],
        &["status", "--data"],
        &["apply"],
        &["apply", "--now", "--when-quiet"],
        &["apply", "--now", "--app", "/a/Mozaic.app"],
        &["resume", "--now"],
        &["go-back", "0.2.0-0", "0.2.1-0"],
        &["go-back", "--yes"],
        &["forget"],
        &["forget", "--data", "/d"],
        &["forget", "0.2.0-0", "0.2.1-0"],
        &["run", "apply", "--app", "/a/Mozaic.app", "--kept"],
        &["run", "apply"],
        &["run", "fetch", "--app", "/a/Mozaic.app"],
    ] {
        let output = place
            .starting(args)
            .stderr(Stdio::piped())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty());
        assert!(
            String::from_utf8(output.stderr)
                .unwrap()
                .starts_with("usage: mozaic-update ")
        );
    }
}

#[test]
fn a_folder_you_name_is_used_in_place_of_the_apps_own() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    let elsewhere = place.home().join("elsewhere");
    let data = elsewhere.to_str().unwrap();
    place
        .update(&["fetch", "--data", data, "--config", "/c", "--cache", "/k"])
        .is(Some("0.2.1"), Some("0.2.1"));
    assert!(elsewhere.join("versions/staged/staged.json").exists());
    assert!(!place.versions().exists());
}
