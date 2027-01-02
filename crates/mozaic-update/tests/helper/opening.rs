use std::fs;

use serde_json::json;

use crate::common::{Place, said, until, zip_path};

fn with_staged(version: &str) -> Place {
    let place = Place::with("0.2.0");
    place.release(version);
    place.fetch().is(Some(version), Some(version));
    place
}

fn outcome(kind: &str, to: &str) -> String {
    json!({ "format": 1, "id": "1", "run": "apply", "kind": kind, "to": to, "at": 1 }).to_string()
}

fn choose(place: &Place, settings: &str) {
    let config = &place.world.folders.config;
    fs::create_dir_all(config).unwrap();
    let table = "[extensions.\"mozaic:updater\"]";
    fs::write(
        config.join("settings.toml"),
        format!("{table}\n{settings}\n"),
    )
    .unwrap();
}

#[track_caller]
fn installs_by_itself(place: &Place, installs: bool) {
    assert_eq!(place.next(), if installs { "apply" } else { "open" });
    let status = place.update(&["status"]).json;
    assert_eq!(status["installsByItself"], installs);
}

#[test]
fn a_window_opens_as_usual_when_nothing_is_staged() {
    let place = Place::with("0.2.0");
    assert_eq!(place.next(), "open");
    assert!(!place.versions().exists());
}

#[test]
fn a_staged_version_is_installed_as_mozaic_opens_until_it_is_the_installed_one() {
    let place = with_staged("0.2.1");
    assert_eq!(place.next(), "apply");
    place.install("0.2.1");
    assert_eq!(place.next(), "open");
}

#[test]
fn a_version_that_failed_waits_for_you_also_when_it_is_staged_again() {
    let place = with_staged("0.2.1");
    for kind in ["not-applied", "rolled-back", "rollback-incomplete"] {
        place.write("outcome.json", &outcome(kind, "0.2.1"));
        assert_eq!(place.next(), "open", "{kind}");
        place.update(&["discard"]);
        place.fetch().is(Some("0.2.1"), Some("0.2.1"));
        assert_eq!(place.next(), "open", "{kind}");
    }
    place.write("outcome.json", &outcome("applied", "0.2.1"));
    assert_eq!(place.next(), "apply");
}

#[test]
fn a_staged_version_waits_for_you_while_looking_is_off() {
    let place = with_staged("0.2.1");
    installs_by_itself(&place, true);
    choose(&place, "check = false");
    installs_by_itself(&place, false);
    choose(&place, "check = true");
    installs_by_itself(&place, true);
    choose(&place, "check = ");
    installs_by_itself(&place, true);
    assert!(place.log().contains("settings.toml can't be read: "));
}

#[test]
fn a_release_candidate_installs_by_itself_only_when_you_want_them() {
    let place = with_staged("0.2.1");
    let staged = json!({ "format": 1, "version": "0.2.1-rc.1" });
    place.write("staged/staged.json", &staged.to_string());
    installs_by_itself(&place, false);
    choose(&place, "channel = \"prerelease\"");
    installs_by_itself(&place, true);
    choose(&place, "channel = \"stable\"");
    installs_by_itself(&place, false);
}

#[test]
fn a_staged_version_still_installs_when_you_say_so() {
    for when in ["--now", "--when-quiet"] {
        let place = Place::ready("0.2.1");
        choose(&place, "check = false");
        assert_eq!(place.next(), "open");
        place.starts(&["apply", when], "0.2.1");
        assert_eq!(place.ended()["kind"], "applied", "{when}: {}", place.log());
    }
}

#[test]
fn a_run_that_was_cut_off_is_finished_whatever_you_chose() {
    let place = with_staged("0.2.1");
    place.write("update.json", "{ can't be read");
    for settings in [
        "",
        "check = true",
        "check = false",
        "check = ",
        "channel = \"stable\"",
    ] {
        choose(&place, settings);
        assert_eq!(place.next(), "resume", "{settings}");
    }
    let run = place.hold("update.lock");
    assert_eq!(place.next(), "wait");
    drop(run);
}

#[test]
fn a_run_is_waited_for_and_one_that_was_cut_off_is_finished() {
    let place = with_staged("0.2.1");
    let run = place.hold("update.lock");
    assert_eq!(place.next(), "apply");
    place.write("update.json", "{ can't be read");
    assert_eq!(place.next(), "wait");
    drop(run);
    assert_eq!(place.next(), "resume");
    assert!(!place.log().contains("update.json"));
}

#[test]
fn a_download_never_holds_up_a_window() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    let go_on = place.server.hold_next(&zip_path("0.2.1"), 1000);
    let look = place.starting(&["fetch"]).spawn().unwrap();
    until("the download", || place.downloads("0.2.1") == 1);
    assert_eq!(place.next(), "open");
    go_on.send(()).unwrap();
    said(look).is(Some("0.2.1"), Some("0.2.1"));
}
