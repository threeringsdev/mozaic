use std::fs;

use serde_json::json;

use crate::common::{Place, said, until, zip_path};

const UPDATING: (&str, &str) = ("Mozaic is already updating.", "updating");

#[test]
fn a_second_look_is_refused_while_the_first_one_downloads() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    let go_on = place.server.hold_next(&zip_path("0.2.1"), 1000);
    let first = place.starting(&["fetch"]).spawn().unwrap();
    until("the download", || place.downloads("0.2.1") == 1);
    place.fetch().refuses(UPDATING.0, UPDATING.1);
    assert_eq!(place.update(&["discard"]).code, Some(0));
    assert_eq!(place.update(&["status"]).code, Some(0));
    go_on.send(()).unwrap();
    said(first).is(Some("0.2.1"), Some("0.2.1"));
}

#[test]
fn a_download_that_ends_during_a_run_is_kept_for_the_next_look() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    let run = place.hold("update.lock");
    place.fetch().refuses(UPDATING.0, UPDATING.1);
    assert!(!place.versions().join("staged").exists());
    drop(run);
    place.fetch().is(Some("0.2.1"), Some("0.2.1"));
    assert_eq!(place.downloads("0.2.1"), 1);
}

#[test]
fn a_bad_download_that_ends_during_a_run_is_recorded_by_the_next_look() {
    let place = Place::with("0.2.0");
    place.release_as("0.2.1", b"not a zip".to_vec());
    let run = place.hold("update.lock");
    place.fetch().refuses(UPDATING.0, UPDATING.1);
    drop(run);
    assert_eq!(place.fetch().json["kind"], "other");
    place.fetch().is(Some("0.2.1"), None);
    assert_eq!(place.downloads("0.2.1"), 1);
}

#[test]
fn a_staged_version_stays_while_a_run_may_be_using_it() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    place.fetch();
    let run = place.hold("update.lock");
    place.update(&["discard"]).refuses(UPDATING.0, UPDATING.1);
    place.install("0.2.1");
    place.fetch().refuses(UPDATING.0, UPDATING.1);
    drop(run);
    place.write("update.json", "{}");
    place.update(&["discard"]).refuses(UPDATING.0, UPDATING.1);
    place.fetch().refuses(UPDATING.0, UPDATING.1);
    assert!(place.versions().join("staged/Mozaic.app").exists());
    fs::remove_file(place.versions().join("update.json")).unwrap();
    place.fetch().is(None, None);
}

#[test]
fn a_staged_version_can_be_thrown_away() {
    let place = Place::with("0.2.0");
    let nothing = place.update(&["discard"]);
    assert_eq!((nothing.code, nothing.json), (Some(0), json!({})));
    place.release("0.2.1");
    place.fetch();
    let thrown_away = place.update(&["discard"]);
    assert_eq!((thrown_away.code, thrown_away.json), (Some(0), json!({})));
    assert!(!place.versions().join("staged").exists());
    place.fetch().is(Some("0.2.1"), Some("0.2.1"));
}

#[test]
fn a_version_you_went_back_from_while_it_downloaded_isnt_staged() {
    for is_good in [true, false] {
        let place = Place::with("0.2.0");
        if is_good {
            place.release("0.2.1");
        } else {
            place.release_as("0.2.1", b"not a zip".to_vec());
        }
        let go_on = place.server.hold_next(&zip_path("0.2.1"), 3);
        let look = place.starting(&["fetch"]).spawn().unwrap();
        until("the download", || place.downloads("0.2.1") == 1);
        let skipped =
            json!({ "format": 1, "versions": [{ "version": "0.2.1", "why": "went-back" }] });
        place.write("skipped.json", &skipped.to_string());
        go_on.send(()).unwrap();
        said(look).is(Some("0.2.1"), None);
        assert!(!place.versions().join("staged").exists());
        assert!(place.downloading().is_empty());
        assert_eq!(place.file("skipped.json"), skipped);
        place.fetch().is(Some("0.2.1"), None);
        assert_eq!(place.downloads("0.2.1"), 1);
    }
}
