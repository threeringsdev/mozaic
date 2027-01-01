use mozaic_update::PROGRAMS;
use serde_json::json;

use crate::common::{Place, app, clone, until};
use crate::running::{Running, started, with_line};

const ANOTHER: &str =
    "Another Mozaic is running on this data. Stop it with mozaic stop, then try again.";

fn daemon_of_another_app(place: &Place, version: &str) -> Running {
    let other = place.home().join("Other/Mozaic.app");
    clone(&app(version), &other);
    let daemon = place.daemon_of(&other);
    until("its answer", || place.daemon_says().is_some());
    daemon
}

fn is_left_running(place: &Place, mut daemon: Running, problem: &str, kind: &str) {
    let (app, data) = (place.installed(), place.data());
    place.update(&["apply", "--now"]).refuses(problem, kind);
    assert!(daemon.is_running());
    assert!(place.installed() == app);
    assert!(place.data() == data);
    assert!(!place.versions().join("update.json").exists());
}

#[test]
fn a_daemon_from_a_checkout_is_left_running() {
    let place = Place::ready("0.2.1");
    let checkout = started(place.checkout_daemon());
    until("its answer", || place.daemon_says().is_some());
    is_left_running(&place, checkout, ANOTHER, "other");
}

#[test]
fn a_newer_daemon_is_left_running() {
    let place = Place::ready("0.2.1");
    let newer = daemon_of_another_app(&place, "0.2.2");
    is_left_running(&place, newer, ANOTHER, "other");
}

#[test]
fn a_daemon_that_is_still_starting_is_left_running() {
    let place = Place::ready("0.2.1");
    place.acts("0.2.0", &json!({ "mozaicd": { "neverAnswers": true } }));
    let starting = place.daemon_of(&place.world.app);
    until("its lock", || {
        place
            .checkout_daemon()
            .status()
            .is_ok_and(|status| status.code() == Some(75))
    });
    is_left_running(&place, starting, "Mozaic is still starting.", "busy");
}

#[test]
fn a_daemon_of_another_copy_of_the_same_version_is_stopped() {
    let place = Place::ready("0.2.1");
    let mut other = daemon_of_another_app(&place, "0.2.0");
    assert_eq!(place.applies()["kind"], "applied", "{}", place.log());
    assert!(!other.is_running());
    assert_eq!(place.daemon_says().as_deref(), Some("0.2.1"));
}

#[test]
fn a_daemon_from_before_the_lock_is_found_by_its_socket() {
    let place = Place::ready("0.2.1");
    let mut old = place.daemon();
    std::fs::remove_file(place.world.folders.data.join("daemon.lock")).unwrap();
    assert_eq!(place.applies()["kind"], "applied", "{}", place.log());
    assert!(!old.is_running());
    assert!(place.world.app.join(PROGRAMS).join("mozaicd").exists());
}

#[test]
fn a_newer_daemon_that_starts_after_the_checks_is_left_running_too() {
    let mut place = Place::ready("0.2.1");
    let (app, data) = (place.installed(), place.data());
    place.acts("0.2.2", &json!({ "mozaicd": { "adds": "theirs" } }));
    let mut newer = place.applies_while(|place| daemon_of_another_app(place, "0.2.2"));
    let outcome = place.ended();
    assert_eq!(outcome["kind"], "not-applied", "{}", place.log());
    assert_eq!(outcome["why"], ANOTHER);
    assert!(newer.is_running());
    assert!(place.installed() == app);
    assert!(place.data() == with_line(&data, "theirs"));
}

#[test]
fn a_daemon_of_another_copy_isnt_taken_for_the_new_version() {
    let mut place = Place::ready("0.2.1");
    let app = place.installed();
    place.interrupted("before spawned", libc::SIGSTOP);
    place.starts(&["apply", "--now"], "0.2.1");
    let paused = place.paused();
    let mut other = daemon_of_another_app(&place, "0.2.1");
    paused.goes_on();
    let outcome = place.ended();
    assert_eq!(outcome["kind"], "rolled-back", "{}", place.log());
    assert_eq!(outcome["why"], "Another Mozaic started on this data.");
    assert!(other.is_running());
    assert!(place.installed() == app);
}
