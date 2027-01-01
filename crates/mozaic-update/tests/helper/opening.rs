use serde_json::json;

use crate::common::{Place, said, until, zip_path};

fn next(place: &Place) -> String {
    let said = place.update(&["next"]);
    assert_eq!(said.code, Some(0));
    said.json["do"].as_str().unwrap().to_owned()
}

fn with_staged(version: &str) -> Place {
    let place = Place::with("0.2.0");
    place.release(version);
    place.fetch().is(Some(version), Some(version));
    place
}

fn outcome(kind: &str, to: &str) -> String {
    json!({ "format": 1, "id": "1", "run": "apply", "kind": kind, "to": to, "at": 1 }).to_string()
}

#[test]
fn a_window_opens_as_usual_when_nothing_is_staged() {
    let place = Place::with("0.2.0");
    assert_eq!(next(&place), "open");
    assert!(!place.versions().exists());
}

#[test]
fn a_staged_version_is_installed_as_mozaic_opens_until_it_is_the_installed_one() {
    let place = with_staged("0.2.1");
    assert_eq!(next(&place), "apply");
    place.install("0.2.1");
    assert_eq!(next(&place), "open");
}

#[test]
fn a_version_that_failed_waits_for_you_also_when_it_is_staged_again() {
    let place = with_staged("0.2.1");
    for kind in ["not-applied", "rolled-back", "rollback-incomplete"] {
        place.write("outcome.json", &outcome(kind, "0.2.1"));
        assert_eq!(next(&place), "open", "{kind}");
        place.update(&["discard"]);
        place.fetch().is(Some("0.2.1"), Some("0.2.1"));
        assert_eq!(next(&place), "open", "{kind}");
    }
    place.write("outcome.json", &outcome("applied", "0.2.1"));
    assert_eq!(next(&place), "apply");
}

#[test]
fn a_run_is_waited_for_and_one_that_was_cut_off_is_finished() {
    let place = with_staged("0.2.1");
    let run = place.hold("update.lock");
    assert_eq!(next(&place), "apply");
    place.write("update.json", "{ can't be read");
    assert_eq!(next(&place), "wait");
    drop(run);
    assert_eq!(next(&place), "resume");
    assert!(!place.log().contains("update.json"));
}

#[test]
fn a_download_never_holds_up_a_window() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    let go_on = place.server.hold_next(&zip_path("0.2.1"), 1000);
    let look = place.starting(&["fetch"]).spawn().unwrap();
    until("the download", || place.downloads("0.2.1") == 1);
    assert_eq!(next(&place), "open");
    go_on.send(()).unwrap();
    said(look).is(Some("0.2.1"), Some("0.2.1"));
}
