use std::fs;
use std::time::Duration;

use serde_json::{Value, json};

use crate::common::{Place, app, sign};
use crate::running::{Files, files_in, files_of, flagged, with_line};

const BEFORE: &str = "0.2.0-0";
const PUT_ASIDE: &str = "0.2.1-100";
const NO_EARLIER: &str = "There's no earlier version to go back to.";

struct Updated {
    place: Place,
    before: Files,
    since: Files,
}

impl Updated {
    fn new() -> Self {
        Self::of(Place::updated())
    }

    fn of(place: Place) -> Self {
        let kept = place.kept_folder(BEFORE);
        let (before, since) = (files_of(&kept, &kept), place.data());
        assert!(since == with_line(&before, "since the update"));
        Updated {
            place,
            before,
            since,
        }
    }

    fn goes_back(&self) -> Value {
        self.place.starts(&["go-back"], "0.2.0");
        self.place.ended()
    }

    fn went_back() -> Self {
        let updated = Self::new();
        let outcome = updated.goes_back();
        assert_eq!(outcome["kind"], "went-back", "{}", updated.place.log());
        updated.place.adds("after going back");
        updated
    }

    fn is_as_it_was(&self) {
        let place = &self.place;
        assert!(place.installed() == files_in(&app("0.2.1")));
        assert!(place.data() == self.since);
        assert_eq!(place.kept(), [BEFORE]);
        self.has_kept_the_version_before();
    }

    fn has_kept_the_version_before(&self) {
        let kept = self.place.kept_folder(BEFORE);
        assert!(files_of(&kept, &kept) == self.before);
        assert!(files_in(&kept.join("Mozaic.app")) == files_in(&app("0.2.0")));
    }

    fn has_put_aside_what_it_replaced(&self, id: &str) {
        let kept = self.place.kept_folder(id);
        assert!(files_of(&kept, &kept) == self.since, "{id}");
        assert!(files_in(&kept.join("Mozaic.app")) == files_in(&app("0.2.1")));
    }
}

fn is_over(place: &Place) {
    assert!(!place.versions().join("update.json").exists());
    assert!(!place.versions().join("undo").exists());
    assert!(place.is_free("update.lock"));
}

#[test]
fn the_version_before_the_update_comes_back_with_its_data() {
    let mut place = Place::ready("0.2.1");
    assert_eq!(place.applies()["kind"], "applied", "{}", place.log());
    place.goes_on_after_the_update();
    let updated = Updated::of(place);
    let place = &updated.place;
    assert_eq!(place.daemon_says().as_deref(), Some("0.2.1"));
    place.release("0.2.2");
    place.fetch().is(Some("0.2.2"), Some("0.2.2"));
    assert!(place.reopened().is_empty());

    let outcome = updated.goes_back();
    assert_eq!(outcome["kind"], "went-back", "{}", place.log());
    assert_eq!(
        (&outcome["run"], &outcome["from"], &outcome["to"]),
        (&json!("go-back"), &json!("0.2.1"), &json!("0.2.0"))
    );
    assert!(place.installed() == files_in(&app("0.2.0")));
    assert_eq!(place.daemon_says().as_deref(), Some("0.2.0"));
    assert!(place.data() == updated.before);
    assert_eq!(place.reopened(), [place.world.app.to_str().unwrap()]);

    assert_eq!(place.kept(), [PUT_ASIDE]);
    updated.has_put_aside_what_it_replaced(PUT_ASIDE);
    let kept = place.file("kept/0.2.1-100/kept.json");
    assert_eq!(
        (&kept["madeBy"], &kept["version"]),
        (&json!("go-back"), &json!("0.2.1"))
    );
    assert_eq!(
        place.file("skipped.json")["versions"],
        json!([{ "version": "0.2.1", "why": "went-back" }])
    );
    is_over(place);

    assert!(!place.versions().join("staged").exists());
    assert_eq!(place.next(), "open");
    place.fetch().is(Some("0.2.2"), Some("0.2.2"));
}

#[test]
fn a_version_you_went_back_from_isnt_staged_again_by_itself() {
    let updated = Updated::went_back();
    updated.place.fetch().is(Some("0.2.1"), None);
}

#[test]
fn an_update_leaves_what_a_go_back_put_aside_as_it_is() {
    let mut updated = Updated::went_back();
    let place = &mut updated.place;
    let aside = files_in(&place.kept_folder(PUT_ASIDE));
    place.update(&["fetch", "--retry"]);
    place.world.fixed_time = Some(200);
    assert_eq!(place.applies()["kind"], "applied", "{}", place.log());
    assert_eq!(place.kept(), ["0.2.0-200", PUT_ASIDE]);
    place.release("0.2.2");
    place.fetch().is(Some("0.2.2"), Some("0.2.2"));
    place.world.fixed_time = Some(300);
    place.starts(&["apply", "--now"], "0.2.2");
    assert_eq!(place.ended()["kind"], "applied", "{}", place.log());
    assert_eq!(place.kept(), [PUT_ASIDE, "0.2.1-300"]);
    assert!(files_in(&place.kept_folder(PUT_ASIDE)) == aside);
}

#[test]
fn what_was_put_aside_can_be_returned_to() {
    let mut updated = Updated::went_back();
    let place = &mut updated.place;
    let gone_back = place.data();
    place.world.fixed_time = Some(200);
    place.update(&["go-back"]).refuses(NO_EARLIER, "other");
    place.starts(&["go-back", PUT_ASIDE], "0.2.1");
    assert_eq!(place.ended()["kind"], "went-back", "{}", place.log());
    assert!(place.installed() == files_in(&app("0.2.1")));
    assert!(place.data() == updated.since);
    assert_eq!(place.kept(), ["0.2.0-200"]);
    let kept = place.kept_folder("0.2.0-200");
    assert!(files_of(&kept, &kept) == gone_back);
    assert!(files_in(&kept.join("Mozaic.app")) == files_in(&app("0.2.0")));
    assert_eq!(place.next(), "open");
}

#[test]
fn data_put_aside_by_the_installed_version_can_be_returned_to_as_well() {
    let mut updated = Updated::went_back();
    let place = &mut updated.place;
    place.update(&["fetch", "--retry"]);
    place.world.fixed_time = Some(200);
    assert_eq!(place.applies()["kind"], "applied", "{}", place.log());
    let current = place.data();
    place.world.fixed_time = Some(300);
    place.starts(&["go-back", PUT_ASIDE], "0.2.1");
    assert_eq!(place.ended()["kind"], "went-back", "{}", place.log());
    assert!(place.data() == updated.since);
    let kept = place.kept_folder("0.2.1-300");
    assert!(files_of(&kept, &kept) == current);
    assert!(files_in(&kept.join("Mozaic.app")) == files_in(&app("0.2.1")));
    assert_eq!(place.kept(), ["0.2.0-200", "0.2.1-300"]);
}

#[test]
fn a_go_back_whose_version_doesnt_start_changes_nothing() {
    let updated = Updated::new();
    let place = &updated.place;
    let kept = files_in(&place.kept_folder(BEFORE));
    place.acts(
        "0.2.0",
        &json!({ "mozaicd": { "adds": "old", "exits": 1 } }),
    );
    let outcome = updated.goes_back();
    assert_eq!(outcome["kind"], "rolled-back", "{}", place.log());
    assert_eq!(
        outcome["why"],
        "The new version stopped before it answered."
    );
    updated.is_as_it_was();
    assert!(files_in(&place.kept_folder(BEFORE)) == kept);
    assert_eq!(place.daemon_says().as_deref(), Some("0.2.1"));
    assert!(!place.versions().join("skipped.json").exists());
    is_over(place);

    fs::remove_file(place.home().join("fake-0.2.0.json")).unwrap();
    assert_eq!(updated.goes_back()["kind"], "went-back", "{}", place.log());
}

#[test]
fn what_you_had_is_kept_with_its_app_ready_when_neither_version_starts() {
    let updated = Updated::new();
    let place = &updated.place;
    for version in ["0.2.0", "0.2.1"] {
        place.acts(version, &json!({ "mozaicd": { "exits": 1 } }));
    }
    let outcome = updated.goes_back();
    assert_eq!(outcome["kind"], "rollback-incomplete", "{}", place.log());
    assert_eq!(outcome["kept"], PUT_ASIDE);
    assert!(place.installed() == files_in(&app("0.2.1")));
    assert!(place.data() == updated.since);
    updated.has_kept_the_version_before();
    let aside = place.kept_folder(PUT_ASIDE);
    assert!(files_of(&aside, &aside) == updated.since);
    assert!(!aside.join("Mozaic.app").exists());
    assert!(!place.versions().join("skipped.json").exists());
    assert!(place.log().contains(
        "0.2.1's data is back and its app is in place, but no daemon answers: \
         The old version stopped before it answered."
    ));
    is_over(place);
}

#[test]
fn a_go_back_that_couldnt_begin_opens_mozaic_again_as_it_was() {
    let mut updated = Updated::new();
    updated
        .place
        .acts("0.2.1", &json!({ "Mozaic": { "ignoresSigterm": true } }));
    let _window = updated.place.window();
    updated.place.world.limits.window = Duration::from_millis(200);
    let outcome = updated.goes_back();
    assert_eq!(outcome["kind"], "not-applied", "{}", updated.place.log());
    assert_eq!(outcome["run"], "go-back");
    updated.is_as_it_was();
    is_over(&updated.place);
}

#[test]
fn another_mozaic_that_takes_the_data_keeps_it_and_yours_is_kept_with_its_app() {
    let mut updated = Updated::new();
    let place = &mut updated.place;
    place.acts("checkout", &json!({ "mozaicd": { "adds": "theirs" } }));
    place.interrupted("before spawned", libc::SIGSTOP);
    place.starts(&["go-back"], "0.2.0");
    let paused = place.paused();
    let mut theirs = place.checkout_has_the_data();
    paused.goes_on();
    let outcome = place.ended();
    assert_eq!(outcome["kind"], "rollback-incomplete", "{}", place.log());
    assert_eq!(outcome["why"], "Another Mozaic started on this data.");
    assert_eq!(outcome["kept"], PUT_ASIDE);
    assert!(theirs.is_running());
    assert!(place.data() == with_line(&updated.before, "theirs"));
    assert!(place.log().contains("0.2.1's data couldn't be put back"));
    updated.has_put_aside_what_it_replaced(PUT_ASIDE);
    let kept = updated.place.kept_folder(BEFORE);
    assert!(files_of(&kept, &kept) == updated.before);
    is_over(&updated.place);

    drop(theirs);
    updated.place.world.interrupted = None;
    updated.place.world.fixed_time = Some(200);
    updated.place.starts(&["go-back", PUT_ASIDE], "0.2.1");
    assert_eq!(updated.place.ended()["kind"], "went-back");
    assert!(updated.place.data() == updated.since);
}

#[test]
fn what_couldnt_be_put_aside_stays_until_it_can_be() {
    let updated = Updated::new();
    let place = &updated.place;
    let kept = place.versions().join("kept");
    flagged(&kept, "uchg");
    place.starts(&["go-back"], "0.2.0");
    place.is_cut_off();
    flagged(&kept, "nouchg");
    let used = place.kept_folder(BEFORE);
    assert!(files_of(&used, &used) == updated.before);
    assert_eq!(place.next(), "resume", "{}", place.log());
    assert_eq!(
        place.update(&["resume"]).json,
        json!({ "finished": true }),
        "{}",
        place.log()
    );
    assert_eq!(place.ended()["kind"], "went-back");
    updated.has_put_aside_what_it_replaced(PUT_ASIDE);
}

#[test]
fn a_go_back_is_refused_when_there_is_nothing_whole_to_go_back_to() {
    let place = Place::updated();
    let kept = place.kept_folder(BEFORE);
    let refuses = |args: &[&str], sentence: &str| {
        place.update(args).refuses(sentence, "other");
        assert!(place.installed() == files_in(&app("0.2.1")));
        assert!(!place.versions().join("update.json").exists());
    };
    for id in ["0.1.0-0", "", ".", "..", "../kept/0.2.0-0"] {
        refuses(&["go-back", id], NO_EARLIER);
    }
    for missing in ["Mozaic.app", "log.sqlite", "content.sqlite"] {
        let away = place.home().join("away");
        fs::rename(kept.join(missing), &away).unwrap();
        refuses(&["go-back"], NO_EARLIER);
        refuses(&["go-back", BEFORE], NO_EARLIER);
        fs::rename(&away, kept.join(missing)).unwrap();
    }
    let real = place.file("kept/0.2.0-0/kept.json").to_string();
    place.write("kept/0.2.0-0/kept.json", "{");
    refuses(&["go-back", BEFORE], NO_EARLIER);
    place.write("kept/0.2.0-0/kept.json", &real.replace("0.2.0", "0.1.0"));
    refuses(&["go-back"], NO_EARLIER);
    place.write("kept/0.2.0-0/kept.json", &real);
    sign(&kept.join("Mozaic.app"), "someone.else");
    refuses(
        &["go-back"],
        "The update isn't signed by Mozaic's developer, so it wasn't installed.",
    );
    assert!(place.reopened().is_empty());
}

#[test]
fn only_the_version_you_name_is_forgotten() {
    let place = Place::updated();
    place.keeps("0.1.0-1", "update", "0.2.1");
    place.keeps("0.1.0-2", "go-back", "0.2.1");
    fs::remove_dir_all(place.kept_folder(BEFORE)).unwrap();
    place.write("kept/0.1.0-3/kept.json", "{");
    for id in ["0.1.0-4", "", ".", "..", "../kept/0.1.0-1"] {
        place
            .update(&["forget", id])
            .refuses("Nothing is kept under that name.", "other");
    }
    let run = place.hold("update.lock");
    place
        .update(&["forget", "0.1.0-2"])
        .refuses("Mozaic is already updating.", "updating");
    drop(run);
    assert_eq!(place.kept(), ["0.1.0-1", "0.1.0-2", "0.1.0-3"]);
    for (id, left) in [
        ("0.1.0-2", &["0.1.0-1", "0.1.0-3"][..]),
        ("0.1.0-3", &["0.1.0-1"]),
    ] {
        let said = place.update(&["forget", id]);
        assert_eq!((said.code, said.json), (Some(0), json!({})));
        assert_eq!(place.kept(), left);
    }
}

#[test]
fn what_is_only_partly_forgotten_cant_be_gone_back_to() {
    let place = Place::updated();
    let kept = place.kept_folder(BEFORE);
    let held = ["Mozaic.app", "content.sqlite", "log.sqlite"].map(|name| kept.join(name));
    held.iter().for_each(|path| flagged(path, "uchg"));
    assert_eq!(place.update(&["forget", BEFORE]).code, Some(1));
    held.iter().for_each(|path| flagged(path, "nouchg"));
    assert!(held.iter().all(|path| path.exists()));
    for args in [&["go-back"][..], &["go-back", BEFORE]] {
        place.update(args).refuses(NO_EARLIER, "other");
    }
    assert_eq!(place.update(&["forget", BEFORE]).code, Some(0));
    assert!(place.kept().is_empty());
}

#[test]
fn what_you_do_until_mozaic_has_closed_is_put_aside_too() {
    let mut updated = Updated::new();
    let place = &mut updated.place;
    place.runs_while(&["go-back"], "0.2.0", |place| {
        place.adds("at the last moment")
    });
    assert_eq!(place.ended()["kind"], "went-back", "{}", place.log());
    updated.since = with_line(&updated.since, "at the last moment");
    updated.has_put_aside_what_it_replaced(PUT_ASIDE);
}
