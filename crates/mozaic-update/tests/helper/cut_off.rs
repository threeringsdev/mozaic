use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use serde_json::{Value, json};

use crate::common::{Place, app, clone, names_in, sign, until};
use crate::running::{Files, files_in, files_of, flagged, with_line};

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
        let mut place = Place::ready("0.2.1");
        prepare(&place);
        let data = place.data();
        place.interrupted(step, libc::SIGKILL);
        let said = place.update(&["apply", "--now"]);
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
