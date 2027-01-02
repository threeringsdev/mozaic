use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::common::{Place, app, clone, names_in, sign, until};
use crate::running::{Files, Running, files_in, files_of, flagged, with_line};

const ANOTHER: &str = "Another Mozaic started on this data.";
const CUT_OFF: &str = "It was cut off before anything changed.";
const STOPPED: &str = "The new version stopped before it answered.";

struct CutOff {
    place: Place,
    data: Files,
}

impl CutOff {
    fn at(step: &str) -> Self {
        Self::with(step, |_| {})
    }

    fn with(step: &str, prepare: impl FnOnce(&Place)) -> Self {
        let place = Place::ready("0.2.1");
        prepare(&place);
        Self::run(place, step, &["apply", "--now"])
    }

    fn run(mut place: Place, step: &str, args: &[&str]) -> Self {
        let data = place.data();
        place.interrupted(step, libc::SIGKILL);
        let said = place.update(args);
        assert!(said.code == Some(0) || step == "quitting", "{step}");
        place.is_cut_off();
        assert!(place.step().is_some(), "{step}: {}", place.log());
        assert_eq!(place.next(), "resume", "{step}");
        place.world.interrupted = None;
        CutOff { place, data }
    }

    fn resumes(&self, says: &Value) -> Value {
        let said = self.place.update(&["resume"]);
        assert_eq!(said.json, *says, "{}", self.place.log());
        assert_eq!(said.code, Some(0));
        let outcome = self.place.ended();
        assert!(!self.place.versions().join("update.json").exists());
        assert!(!self.place.versions().join("undo").exists());
        assert_eq!(self.place.next(), "open");
        outcome
    }

    fn goes_on(&self) -> Value {
        self.resumes(&json!({ "started": "0.2.1" }))
    }

    fn is_finished(&self) -> Value {
        self.resumes(&json!({ "finished": true }))
    }
}

fn is_applied(cut: &CutOff, outcome: &Value, step: &str) {
    let place = &cut.place;
    assert_eq!(outcome["kind"], "applied", "{step}: {}", place.log());
    assert!(place.installed() == files_in(&app("0.2.1")), "{step}");
    assert_eq!(place.daemon_says().as_deref(), Some("0.2.1"), "{step}");
    assert_eq!(place.kept(), ["0.2.0-0"], "{step}");
    let kept = place.kept_folder("0.2.0-0");
    assert!(files_of(&kept, &kept) == cut.data, "{step}");
    assert!(
        files_in(&kept.join("Mozaic.app")) == files_in(&app("0.2.0")),
        "{step}"
    );
}

#[test]
fn a_run_cut_off_before_the_exchange_changed_nothing() {
    for step in [
        "quitting",
        "before backing-up",
        "before swapping",
        "swapping",
    ] {
        let cut = CutOff::at(step);
        let outcome = cut.is_finished();
        assert_eq!(outcome["kind"], "not-applied", "{step}");
        assert_eq!(outcome["why"], CUT_OFF);
        assert!(cut.place.installed() == files_in(&app("0.2.0")), "{step}");
        assert!(cut.place.data() == cut.data, "{step}");
        assert!(cut.place.versions().join("staged/staged.json").exists());
        assert_eq!(cut.place.daemons_started("0.2.1"), 0);
    }
}

#[test]
fn a_run_cut_off_after_the_exchange_goes_on() {
    for step in [
        "exchanged",
        "unstaged",
        "before starting",
        "starting",
        "spawned",
    ] {
        let cut = CutOff::at(step);
        is_applied(&cut, &cut.goes_on(), step);
    }
}

#[test]
fn a_new_daemon_that_answers_late_is_waited_for_and_no_second_one_starts() {
    let cut = CutOff::with("recorded", |place| {
        place.new_daemon(&json!({ "afterMs": 1000, "adds": "once" }));
    });
    is_applied(&cut, &cut.goes_on(), "recorded");
    assert_eq!(cut.place.daemons_started("0.2.1"), 1);
    assert!(cut.place.data() == with_line(&cut.data, "once"));
}

#[test]
fn a_run_cut_off_after_the_new_version_answered_succeeded() {
    for step in ["answered", "forgotten", "kept", "told"] {
        let cut = CutOff::with(step, |place| {
            place.acts("0.2.1", &json!({ "mozaicd": { "adds": "work" } }));
            place.write(
                "kept/0.1.0-0/kept.json",
                r#"{ "format": 1, "madeBy": "update", "version": "0.1.0", "bytes": 1, "at": 0 }"#,
            );
        });
        is_applied(&cut, &cut.is_finished(), step);
        assert!(cut.place.data() == with_line(&cut.data, "work"), "{step}");
    }
}

fn failing_to_start(place: &Place) {
    place.new_daemon(&json!({ "adds": "written by 0.2.1", "exits": 1 }));
}

fn is_rolled_back(cut: &CutOff, outcome: &Value, step: &str) {
    let place = &cut.place;
    assert_eq!(outcome["kind"], "rolled-back", "{step}: {}", place.log());
    assert_eq!(outcome["why"], STOPPED, "{step}");
    assert!(place.installed() == files_in(&app("0.2.0")), "{step}");
    assert_eq!(place.daemon_says().as_deref(), Some("0.2.0"), "{step}");
    assert!(place.kept().is_empty(), "{step}");
    assert!(!place.versions().join("staged").exists(), "{step}");
    assert_eq!(
        place.file("skipped.json")["versions"][0]["version"],
        "0.2.1"
    );
}

#[test]
fn a_rollback_that_is_cut_off_ends_with_the_old_app_and_its_data() {
    for step in [
        "before rolling-back",
        "rolling-back",
        "emptied",
        "data back",
        "before restored",
    ] {
        let cut = CutOff::with(step, failing_to_start);
        is_rolled_back(&cut, &cut.goes_on(), step);
        assert!(cut.place.data() == cut.data, "{step}");
    }
}

#[test]
fn what_the_old_daemon_wrote_since_it_was_restored_stays() {
    for step in ["old one answers", "told"] {
        let cut = CutOff::with(step, |place| {
            failing_to_start(place);
            place.acts("0.2.0", &json!({ "mozaicd": { "adds": "since" } }));
        });
        is_rolled_back(&cut, &cut.goes_on(), step);
        assert!(cut.place.data() == with_line(&cut.data, "since"), "{step}");
    }
}

#[test]
fn a_rollback_that_fails_and_is_cut_off_still_says_where_the_data_is() {
    for step in ["restored", "put aside", "told"] {
        let cut = CutOff::with(step, |place| {
            failing_to_start(place);
            place.acts("0.2.0", &json!({ "mozaicd": { "exits": 1 } }));
        });
        let outcome = cut.goes_on();
        assert_eq!(
            outcome["kind"],
            "rollback-incomplete",
            "{step}: {}",
            cut.place.log()
        );
        assert_eq!(outcome["kept"], "0.2.0-0", "{step}");
        let kept = cut.place.kept_folder("0.2.0-0");
        assert!(files_of(&kept, &kept) == cut.data, "{step}");
        assert!(cut.place.data() == cut.data, "{step}");
        assert!(cut.place.installed() == files_in(&app("0.2.0")), "{step}");
    }
}

#[test]
fn data_another_mozaic_took_stays_its_own_also_after_that_one_stopped() {
    let mut place = Place::ready("0.2.1");
    place.acts("checkout", &json!({ "mozaicd": { "adds": "theirs" } }));
    let data = place.data();
    place.interrupted("before spawned", libc::SIGSTOP);
    place.starts(&["apply", "--now"], "0.2.1");
    let paused = place.paused();
    let theirs = place.checkout_has_the_data();
    paused.goes_on();
    assert_eq!(place.ended()["why"], ANOTHER, "{}", place.log());
    drop(theirs);
    place.world.interrupted = None;
    let update = json!({
        "format": 1, "run": "apply", "helper": "gone", "app": place.world.app, "from": "0.2.0",
        "to": "0.2.1", "step": "rolling-back", "reopen": false, "onlyTurnedAway": true,
        "leavesData": true, "why": ANOTHER,
    });
    place.write("update.json", &update.to_string());
    place.write("undo/log.sqlite", "older");
    let said = place.update(&["resume"]);
    assert_eq!(said.json, json!({ "started": "0.2.1" }));
    assert_eq!(place.ended()["kind"], "rolled-back", "{}", place.log());
    assert!(place.data() == with_line(&data, "theirs"));
}

fn is_left_to_the_other(cut: &CutOff) -> Value {
    let place = &cut.place;
    place.acts("checkout", &json!({ "mozaicd": { "adds": "theirs" } }));
    let mut theirs = place.checkout_has_the_data();
    let found = place.data();
    let outcome = cut.goes_on();
    assert_eq!(outcome["why"], ANOTHER, "{}", place.log());
    assert!(theirs.is_running());
    assert!(place.data() == found);
    outcome
}

#[test]
fn another_mozaic_found_after_the_cut_keeps_its_data() {
    let cut = CutOff::at("exchanged");
    let outcome = is_left_to_the_other(&cut);
    assert_eq!(outcome["kind"], "rolled-back", "{}", cut.place.log());
    assert!(cut.place.installed() == files_in(&app("0.2.0")));
}

#[test]
fn another_mozaic_that_took_data_the_new_version_had_changed_keeps_it_too() {
    let cut = CutOff::with("recorded", |place| {
        place.new_daemon(&json!({ "adds": "written by 0.2.1" }));
    });
    let place = &cut.place;
    until("the new daemon", || place.daemon_says().is_some());
    for (pid, _) in place.processes() {
        place.signal(pid, libc::SIGKILL);
    }
    until("its end", || place.processes().is_empty());
    let outcome = is_left_to_the_other(&cut);
    assert_eq!(outcome["kind"], "rollback-incomplete", "{}", place.log());
    let kept = place.kept_folder("0.2.0-0");
    assert!(files_of(&kept, &kept) == cut.data);
    assert!(files_in(&kept.join("Mozaic.app")) == files_in(&app("0.2.0")));
}

#[test]
fn no_daemon_can_start_while_a_resumed_run_finishes_the_exchange() {
    let mut cut = CutOff::at("exchanged");
    cut.place.interrupted("unstaged", libc::SIGSTOP);
    cut.place.starts(&["resume"], "0.2.1");
    let paused = cut.place.paused();
    cut.place.checkout_is_turned_away();
    paused.goes_on();
    is_applied(&cut, &cut.place.ended(), "resumed");
}

#[test]
fn the_old_app_comes_back_from_where_the_new_one_was_too() {
    let cut = CutOff::at("exchanged");
    let place = &cut.place;
    let undo = place.versions().join("undo");
    flagged(&undo, "uchg");
    place.starts(&["resume"], "0.2.1");
    place.is_cut_off();
    flagged(&undo, "nouchg");
    assert!(
        place.installed() == files_in(&app("0.2.0")),
        "{}",
        place.log()
    );
    assert!(place.data() == cut.data);
    assert_eq!(cut.goes_on()["kind"], "rolled-back");
}

#[test]
fn a_log_is_there_only_when_the_databases_are_whole() {
    let mut cut = CutOff::with("rolling-back", failing_to_start);
    let saved = cut.place.versions().join("undo/content.sqlite");
    let readable =
        |file: &Path, mode| fs::set_permissions(file, Permissions::from_mode(mode)).unwrap();
    readable(&saved, 0);
    cut.place.interrupted("put aside", libc::SIGKILL);
    cut.place.starts(&["resume"], "0.2.1");
    cut.place.is_cut_off();
    let kept = cut.place.kept_folder("0.2.0-0");
    readable(&kept.join("content.sqlite"), 0o644);
    let data = cut.place.data();
    assert!(!data.contains_key("log.sqlite"));
    cut.place.world.interrupted = None;
    let outcome = cut.goes_on();
    assert_eq!(
        outcome["kind"],
        "rollback-incomplete",
        "{}",
        cut.place.log()
    );
    assert_eq!(outcome["kept"], "0.2.0-0");
    assert!(files_of(&kept, &kept) == cut.data);
}

#[test]
fn a_second_rollback_without_what_was_saved_deletes_nothing() {
    let mut cut = CutOff::with("rolling-back", failing_to_start);
    let place = &mut cut.place;
    let undo = place.versions().join("undo");
    fs::rename(&undo, place.home().join("lost")).unwrap();
    let data = place.data();
    let outcome = cut.goes_on();
    assert_eq!(outcome["kind"], "rollback-incomplete");
    assert_eq!(outcome["kept"], Value::Null);
    assert!(cut.place.data() == data);
}

#[test]
fn a_run_is_finished_where_it_began_also_from_another_copy_of_mozaic() {
    let mut cut = CutOff::at("starting");
    let began = cut.place.world.app.clone();
    let other = cut.place.home().join("Other/Mozaic.app");
    clone(&app("0.2.0"), &other);
    cut.place.world.app.clone_from(&other);
    let outcome = cut.goes_on();
    cut.place.world.app = began;
    is_applied(&cut, &outcome, "from another copy");
    assert!(files_in(&other) == files_in(&app("0.2.0")));
}

#[test]
fn a_run_is_finished_by_the_copy_that_began_it_while_that_is_ours() {
    for (changes, by_the_same) in [("", true), ("gone", false), ("not ours", false)] {
        let cut = CutOff::at("starting");
        let place = &cut.place;
        let helpers = place.versions().join("helper");
        let copy = place.file("update.json")["helper"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(names_in(&helpers), std::slice::from_ref(&copy));
        match changes {
            "gone" => fs::remove_file(helpers.join(&copy)).unwrap(),
            "not ours" => sign(&helpers.join(&copy), "someone.else"),
            _ => {}
        }
        is_applied(&cut, &cut.goes_on(), changes);
        let after = names_in(&helpers);
        assert_eq!(after.len(), 1);
        assert_eq!(after[0] == copy, by_the_same, "{changes}");
    }
}

#[test]
fn a_helper_named_outside_its_folder_isnt_started() {
    let cut = CutOff::at("starting");
    let place = &cut.place;
    let helper = place.file("update.json")["helper"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut update = place.file("update.json");
    update["helper"] = json!(format!("../helper/{helper}"));
    place.write("update.json", &update.to_string());
    is_applied(&cut, &cut.goes_on(), "named outside");
    assert_ne!(names_in(&place.versions().join("helper")), [helper]);
}

#[test]
fn a_run_with_a_later_helpers_fields_is_finished_also_by_an_install() {
    let cut = CutOff::at("starting");
    let mut update = cut.place.file("update.json");
    update["later"] = json!({ "added": true });
    cut.place.write("update.json", &update.to_string());
    cut.place.starts(&["apply", "--when-quiet"], "0.2.1");
    is_applied(&cut, &cut.place.ended(), "apply");
}

#[test]
fn mozaic_opens_again_when_a_resumed_run_had_closed_it() {
    let place = Place::ready("0.2.1");
    let window = place.window();
    let mut place = place;
    place.interrupted("starting", libc::SIGKILL);
    place.starts(&["apply", "--now"], "0.2.1");
    place.is_cut_off();
    drop(window);
    place.world.interrupted = None;
    let data = place.data();
    let cut = CutOff { place, data };
    is_applied(&cut, &cut.goes_on(), "starting");
    assert_eq!(
        cut.place.reopened(),
        [cut.place.world.app.to_str().unwrap()]
    );
}

#[test]
fn nothing_is_left_to_do_without_a_run() {
    let place = Place::with("0.2.0");
    let said = place.update(&["resume"]);
    assert_eq!(
        (said.code, said.json),
        (Some(0), json!({ "finished": true }))
    );
    assert!(!place.versions().join("outcome.json").exists());
}

fn unreadable(update: &Value) -> [String; 3] {
    let (mut later, mut unknown) = (update.clone(), update.clone());
    later["format"] = json!(2);
    unknown["step"] = json!("polishing");
    ["{".to_owned(), later.to_string(), unknown.to_string()]
}

#[test]
fn a_whole_app_opens_when_nobody_can_tell_how_far_its_update_got() {
    for (at, step) in ["backing-up", "before answered", "before swapping"]
        .iter()
        .enumerate()
    {
        let cut = CutOff::at(step);
        let place = &cut.place;
        let text = unreadable(&place.file("update.json"))[at].clone();
        place.write("update.json", &text);
        let (app, data) = (place.installed(), place.data());
        let outcome = cut.is_finished();
        assert_eq!(outcome["kind"], "rollback-incomplete", "{}", place.log());
        assert_eq!(
            (&outcome["from"], &outcome["to"]),
            (&Value::Null, &Value::Null)
        );
        assert!(place.installed() == app);
        assert!(place.data() == data);
        let aside = place.versions().join("update.unreadable.json");
        assert_eq!(fs::read_to_string(aside).unwrap(), text);
        let kept = place.kept();
        if *step == "backing-up" {
            assert!(kept.is_empty());
            assert_eq!(outcome["kept"], Value::Null);
            continue;
        }
        assert_eq!(outcome["kept"], *kept[0]);
        let folder = place.kept_folder(&kept[0]);
        assert!(files_of(&folder, &folder) == cut.data);
        let about: Value =
            serde_json::from_slice(&fs::read(folder.join("kept.json")).unwrap()).unwrap();
        assert_eq!(about["madeBy"], "rollback-incomplete");
        assert!(place.log().contains("update.json can't be read"));
    }
}

#[test]
fn nothing_changes_when_nobody_can_tell_and_the_app_or_its_data_isnt_whole() {
    let change_the_app = |place: &Place| {
        let info = place.world.app.join("Contents/Info.plist");
        let changed = fs::read_to_string(&info).unwrap() + "\n";
        fs::write(info, changed).unwrap();
    };
    let lose_the_log = |place: &Place| {
        fs::remove_file(place.world.folders.data.join("log.sqlite")).unwrap();
    };
    for (what, breaks) in [
        ("its app", &change_the_app as &dyn Fn(&Place)),
        ("its log", &lose_the_log),
    ] {
        let cut = CutOff::at("before starting");
        let place = &cut.place;
        place.write("update.json", "{");
        breaks(place);
        let (app, data) = (place.installed(), place.data());
        let undo = files_in(&place.versions().join("undo"));
        let log = place.home().join("Library/Logs/Mozaic/update.log");
        let sentence = format!(
            "Mozaic can't tell how far its last update got, so it changed nothing. Its log is {}.",
            log.display()
        );
        for _ in 0..2 {
            place.update(&["resume"]).refuses(&sentence, "other");
        }
        assert!(place.installed() == app, "{what}");
        assert!(place.data() == data, "{what}");
        assert!(files_in(&place.versions().join("undo")) == undo, "{what}");
        assert!(!place.versions().join("outcome.json").exists());
        assert_eq!(place.next(), "resume");
    }
}

struct GoBack {
    cut: CutOff,
    before: Files,
}

impl GoBack {
    fn at(step: &str) -> Self {
        Self::with(step, |_| {})
    }

    fn with(step: &str, prepare: impl FnOnce(&Place)) -> Self {
        let place = Place::updated();
        prepare(&place);
        let kept = place.kept_folder("0.2.0-0");
        let before = files_of(&kept, &kept);
        let cut = CutOff::run(place, step, &["go-back"]);
        GoBack { cut, before }
    }

    fn goes_on(&self) -> Value {
        self.cut.resumes(&json!({ "started": "0.2.0" }))
    }

    fn went_back(&self, outcome: &Value, step: &str) {
        let place = &self.cut.place;
        assert_eq!(outcome["kind"], "went-back", "{step}: {}", place.log());
        assert!(place.installed() == files_in(&app("0.2.0")), "{step}");
        assert!(place.data() == self.before, "{step}");
        assert_eq!(place.kept(), ["0.2.1-100"], "{step}");
        self.has_put_aside(&self.cut.data, step);
        let skipped = place.file("skipped.json");
        assert_eq!(
            skipped["versions"],
            json!([{ "version": "0.2.1", "why": "went-back" }])
        );
    }

    fn has_put_aside(&self, data: &Files, step: &str) {
        let kept = self.cut.place.kept_folder("0.2.1-100");
        assert!(files_of(&kept, &kept) == *data, "{step}");
        let app_kept = files_in(&kept.join("Mozaic.app"));
        assert!(app_kept == files_in(&app("0.2.1")), "{step}");
    }

    fn is_as_it_was(&self, outcome: &Value, kind: &str, step: &str) {
        let place = &self.cut.place;
        assert_eq!(outcome["kind"], kind, "{step}: {}", place.log());
        assert!(place.installed() == files_in(&app("0.2.1")), "{step}");
        assert_eq!(place.kept()[0], "0.2.0-0", "{step}");
        let kept = place.kept_folder("0.2.0-0");
        assert!(files_of(&kept, &kept) == self.before, "{step}");
        let app_kept = files_in(&kept.join("Mozaic.app"));
        assert!(app_kept == files_in(&app("0.2.0")), "{step}");
        assert!(!place.versions().join("skipped.json").exists(), "{step}");
    }

    fn stop_the_daemon(&self) {
        let place = &self.cut.place;
        for (pid, _) in place.processes() {
            place.signal(pid, libc::SIGKILL);
        }
        until("its end", || place.processes().is_empty());
    }
}

#[test]
fn a_go_back_cut_off_before_the_exchange_changed_nothing() {
    for step in [
        "quitting",
        "before backing-up",
        "before swapping",
        "swapping",
    ] {
        let back = GoBack::at(step);
        let outcome = back.cut.is_finished();
        assert_eq!(outcome["why"], CUT_OFF);
        back.is_as_it_was(&outcome, "not-applied", step);
        assert!(back.cut.place.data() == back.cut.data, "{step}");
        assert_eq!(back.cut.place.daemons_started("0.2.0"), 0);
    }
}

#[test]
fn a_go_back_cut_off_after_the_exchange_goes_on() {
    for step in [
        "exchanged",
        "unstaged",
        "saved again",
        "emptied",
        "data in place",
        "before starting",
        "starting",
        "spawned",
        "recorded",
    ] {
        let back = GoBack::at(step);
        back.went_back(&back.goes_on(), step);
    }
}

#[test]
fn a_go_back_cut_off_after_the_older_version_answered_succeeded() {
    for step in ["answered", "kept", "forgotten", "told"] {
        let back = GoBack::at(step);
        back.went_back(&back.cut.is_finished(), step);
    }
}

fn older_one_failing(place: &Place) {
    place.acts(
        "0.2.0",
        &json!({ "mozaicd": { "adds": "old", "exits": 1 } }),
    );
}

#[test]
fn a_rollback_of_a_go_back_that_is_cut_off_ends_as_it_was() {
    for step in [
        "before rolling-back",
        "rolling-back",
        "data back",
        "before restored",
        "restored",
        "old one answers",
        "app kept again",
        "told",
    ] {
        let back = GoBack::with(step, older_one_failing);
        let outcome = back.goes_on();
        back.is_as_it_was(&outcome, "rolled-back", step);
        assert_eq!(
            outcome["why"], "Mozaic 0.2.0 stopped before it answered.",
            "{step}"
        );
        assert!(back.cut.place.data() == back.cut.data, "{step}");
        assert_eq!(back.cut.place.kept(), ["0.2.0-0"], "{step}");
    }
}

#[test]
fn a_rollback_of_a_go_back_that_fails_and_is_cut_off_still_says_where_the_data_is() {
    for step in ["restored", "app kept again", "put aside", "told"] {
        let back = GoBack::with(step, |place| {
            older_one_failing(place);
            place.acts("0.2.1", &json!({ "mozaicd": { "exits": 1 } }));
        });
        let outcome = back.goes_on();
        back.is_as_it_was(&outcome, "rollback-incomplete", step);
        assert_eq!(outcome["kept"], "0.2.1-100", "{step}");
        let aside = back.cut.place.kept_folder("0.2.1-100");
        assert!(files_of(&aside, &aside) == back.cut.data, "{step}");
        assert!(back.cut.place.data() == back.cut.data, "{step}");
    }
}

#[test]
fn the_log_says_when_a_rollback_left_your_data_alone() {
    let back = GoBack::with("exchanged", |place| {
        place.acts("0.2.1", &json!({ "mozaicd": { "exits": 1 } }));
    });
    let place = &back.cut.place;
    let content = place.world.folders.data.join("content.sqlite");
    fs::set_permissions(&content, Permissions::from_mode(0o000)).unwrap();
    let outcome = back.goes_on();
    fs::set_permissions(&content, Permissions::from_mode(0o644)).unwrap();
    back.is_as_it_was(&outcome, "rollback-incomplete", "exchanged");
    assert!(place.data() == back.cut.data);
    assert!(
        place.log().contains(
            "0.2.1's data was left alone and its app is in place, but no daemon answers: "
        )
    );
}

#[test]
fn the_log_says_when_a_rollback_put_only_your_data_back() {
    let back = GoBack::with("rolling-back", older_one_failing);
    let place = &back.cut.place;
    fs::remove_dir_all(place.versions().join("undo/Mozaic.app")).unwrap();
    let outcome = back.goes_on();
    assert_eq!(outcome["kind"], "rollback-incomplete", "{}", place.log());
    assert!(place.data() == back.cut.data);
    let aside = place.kept_folder("0.2.1-100");
    assert!(files_of(&aside, &aside) == back.cut.data);
    assert!(
        place
            .log()
            .contains("0.2.1's data is back, but its app couldn't be put back: ")
    );
}

#[test]
fn what_was_recorded_after_the_cut_is_put_aside_with_the_rest() {
    for step in ["exchanged", "unstaged", "saved again"] {
        let back = GoBack::at(step);
        let place = &back.cut.place;
        place.adds("after the cut");
        fs::remove_file(place.world.folders.data.join("content.sqlite-shm")).unwrap();
        let data = place.data();
        let outcome = back.goes_on();
        assert_eq!(outcome["kind"], "went-back", "{step}: {}", place.log());
        assert!(place.data() == back.before, "{step}");
        back.has_put_aside(&data, step);
    }
}

fn taken_by_a_checkout(place: &Place, has_the_lock: bool) -> Running {
    place.acts("checkout", &json!({ "mozaicd": { "adds": "theirs" } }));
    let theirs = place.checkout_has_the_data();
    if !has_the_lock {
        fs::remove_file(place.world.folders.data.join("daemon.lock")).unwrap();
    }
    theirs
}

#[test]
fn data_another_mozaic_took_before_it_was_replaced_stays_its_own() {
    for has_the_lock in [true, false] {
        let back = GoBack::at("exchanged");
        let place = &back.cut.place;
        let mut theirs = taken_by_a_checkout(place, has_the_lock);
        let opened = place.log_file();
        let outcome = back.goes_on();
        assert_eq!(outcome["why"], ANOTHER, "{}", place.log());
        back.is_as_it_was(&outcome, "rolled-back", "exchanged");
        assert!(theirs.is_running());
        assert!(place.data() == with_line(&back.cut.data, "theirs"));
        assert_eq!(place.log_file(), opened);
    }
}

#[test]
fn a_daemon_you_started_on_the_newer_data_after_the_cut_loses_nothing() {
    let back = GoBack::with("exchanged", |place| {
        place.acts("0.2.0", &json!({ "mozaicd": { "adds": "yours" } }));
    });
    let place = &back.cut.place;
    let mut yours = place.daemon();
    let outcome = back.goes_on();
    back.is_as_it_was(&outcome, "rolled-back", "exchanged");
    assert!(yours.is_running());
    assert!(place.data() == with_line(&back.cut.data, "yours"));
}

#[test]
fn another_mozaic_that_took_data_cut_off_while_it_was_replaced_keeps_it() {
    for has_the_lock in [true, false] {
        let back = GoBack::at("emptied");
        let place = &back.cut.place;
        let mut theirs = taken_by_a_checkout(place, has_the_lock);
        let (found, opened) = (place.data(), place.log_file());
        let outcome = back.goes_on();
        assert_eq!(outcome["kind"], "rollback-incomplete", "{}", place.log());
        assert_eq!(place.log_file(), opened);
        assert_eq!(outcome["kept"], "0.2.1-100");
        assert!(theirs.is_running());
        assert!(place.data() == found);
        back.has_put_aside(&back.cut.data, "emptied");
    }
}

#[test]
fn the_newer_data_comes_back_when_you_installed_another_app_after_the_cut() {
    for step in ["emptied", "data in place"] {
        let back = GoBack::at(step);
        let place = &back.cut.place;
        place.install("0.2.2");
        let outcome = back.goes_on();
        assert_eq!(outcome["kind"], "rolled-back", "{step}: {}", place.log());
        assert!(place.data() == back.cut.data, "{step}");
        assert!(place.installed() == files_in(&app("0.2.1")), "{step}");
    }
}

#[test]
fn a_go_back_is_finished_after_its_older_daemon_has_gone() {
    let back = GoBack::at("recorded");
    back.stop_the_daemon();
    back.went_back(&back.goes_on(), "recorded");
}

#[test]
fn a_go_back_whose_file_cant_be_read_changes_nothing_and_keeps_what_was_saved() {
    for (step, kept) in [
        ("before starting", json!("../kept/0.2.0-0")),
        ("before answered", json!("")),
        ("before answered", Value::Null),
    ] {
        let back = GoBack::at(step);
        let place = &back.cut.place;
        let mut update = place.file("update.json");
        update["kept"] = kept;
        place.write("update.json", &update.to_string());
        let outcome = back.cut.is_finished();
        assert_eq!(outcome["kind"], "rollback-incomplete", "{}", place.log());
        assert!(place.installed() == files_in(&app("0.2.0")));
        assert!(place.data() == back.before);
        back.has_put_aside(&back.cut.data, step);
        assert!(place.kept().contains(&"0.2.0-0".to_owned()));
    }
}

#[test]
fn a_return_to_data_of_the_installed_version_is_finished_from_either_side_of_the_exchange() {
    for (step, kind) in [
        ("swapping", "went-back"),
        ("exchanged", "went-back"),
        ("data back", "rolled-back"),
    ] {
        let mut place = Place::updated();
        place.keeps("0.2.1-50", "go-back", "0.2.1");
        place.write("kept/0.2.1-50/log.sqlite", "put aside\n");
        let kept = place.kept_folder("0.2.1-50");
        let aside = files_in(&kept);
        if kind == "rolled-back" {
            place.new_daemon(&json!({ "says": "0.2.0" }));
        }
        place.world.limits.start = Duration::from_secs(2);
        let cut = CutOff::run(place, step, &["go-back", "0.2.1-50"]);
        let outcome = cut.goes_on();
        let place = &cut.place;
        assert_eq!(outcome["kind"], kind, "{step}: {}", place.log());
        assert!(place.installed() == files_in(&app("0.2.1")), "{step}");
        if kind == "rolled-back" {
            assert!(place.data() == cut.data, "{step}");
            assert!(files_in(&kept) == aside, "{step}");
            continue;
        }
        assert_eq!(place.data()["log.sqlite"], b"put aside\n", "{step}");
        assert!(!kept.exists(), "{step}");
        let kept = place.kept_folder("0.2.1-100");
        assert!(files_of(&kept, &kept) == cut.data, "{step}");
    }
}
