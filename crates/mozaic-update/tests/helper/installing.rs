use std::fs;
use std::io::Write;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::common::{Place, app, names_in, sign, until};
use crate::running::{Files, files_in, files_of, flagged, ps, with_line};

const ANOTHER: &str = "Another Mozaic started on this data.";
const UNSIGNED: &str = "The update isn't signed by Mozaic's developer, so it wasn't installed.";

struct Before {
    app: Files,
    data: Files,
}

fn before(place: &Place) -> Before {
    Before {
        app: place.installed(),
        data: place.data(),
    }
}

fn is_over(place: &Place) {
    assert!(!place.versions().join("update.json").exists());
    assert!(!place.versions().join("undo").exists());
    assert!(place.is_free("update.lock"));
}

fn wasnt_applied(place: &Place, before: &Before, why: &str) {
    let outcome = place.ended();
    assert_eq!(outcome["kind"], "not-applied", "{}", place.log());
    assert_eq!(outcome["why"], why);
    assert!(place.installed() == before.app);
    assert!(place.data() == before.data);
    assert!(place.versions().join("staged/staged.json").exists());
    assert!(place.kept().is_empty());
    assert_eq!(place.next(), "open");
    is_over(place);
}

fn was_rolled_back(place: &Place, before: &Before, why: &str) {
    let outcome = place.ended();
    assert_eq!(outcome["kind"], "rolled-back", "{}", place.log());
    assert_eq!(outcome["why"], why);
    assert!(place.installed() == before.app);
    assert!(place.data() == before.data);
    assert!(!place.versions().join("staged").exists());
    assert!(place.kept().is_empty());
    let skipped = place.file("skipped.json");
    assert_eq!(
        skipped["versions"],
        json!([{ "version": "0.2.1", "why": "did-not-start", "problem": why }])
    );
    is_over(place);
}

fn stays_alone_when_staged_again(place: &Place) {
    assert_eq!(place.next(), "open");
    place.fetch().is(Some("0.2.1"), None);
    place
        .update(&["fetch", "--retry"])
        .is(Some("0.2.1"), Some("0.2.1"));
    assert_eq!(place.next(), "open");
}

#[test]
fn a_staged_version_takes_the_place_of_the_installed_one() {
    let place = Place::ready("0.2.1");
    let (mut window, mut old) = (place.window(), place.daemon());
    place.new_daemon(&json!({ "adds": "written by 0.2.1" }));
    place.write("undo/log.sqlite-shm", "left by an earlier run");
    let before = before(&place);

    let outcome = place.applies();
    assert_eq!(outcome["kind"], "applied", "{}", place.log());
    assert_eq!(
        (&outcome["from"], &outcome["to"]),
        (&json!("0.2.0"), &json!("0.2.1"))
    );
    assert!(!window.is_running() && !old.is_running());
    assert!(place.installed() == files_in(&app("0.2.1")));
    assert_eq!(place.daemon_says().as_deref(), Some("0.2.1"));
    assert!(place.data()["log.sqlite"].ends_with(b"written by 0.2.1\n"));
    assert_eq!(place.reopened(), [place.world.app.to_str().unwrap()]);

    let kept = place.kept_folder("0.2.0-0");
    assert!(files_in(&kept.join("Mozaic.app")) == before.app);
    assert!(files_of(&kept, &kept) == before.data);
    let about = place.file("kept/0.2.0-0/kept.json");
    assert_eq!(
        (&about["madeBy"], &about["version"]),
        (&json!("update"), &json!("0.2.0"))
    );
    let sizes = files_in(&kept)
        .into_iter()
        .filter(|(name, _)| name != "kept.json");
    assert_eq!(
        about["bytes"],
        sizes.map(|(_, file)| file.len()).sum::<usize>()
    );

    is_over(&place);
    assert!(!place.versions().join("staged").exists());
    assert_eq!(names_in(&place.versions().join("helper")).len(), 1);
    assert_eq!(place.next(), "open");
    assert_eq!(
        place.update(&["status"]).json["outcome"],
        without_format(&outcome)
    );
}

fn without_format(outcome: &Value) -> Value {
    let mut outcome = outcome.clone();
    outcome.as_object_mut().unwrap().remove("format");
    outcome
}

#[test]
fn no_window_opens_when_none_was_open_and_the_new_daemon_gets_a_clean_environment() {
    let place = Place::ready("0.2.1");
    assert_eq!(place.applies()["kind"], "applied", "{}", place.log());
    assert!(place.reopened().is_empty());
    let log = fs::read_to_string(place.home().join("Library/Logs/Mozaic/mozaicd.log")).unwrap();
    assert!(log.starts_with("mozaicd 0.2.1 has HOME "));
    assert!(log.contains(" PATH ") || log.contains(" PATH\n"));
    assert!(
        !log.contains("TEST_UPDATE_WORLD") && !log.contains("CARGO") && !log.contains("MOZAIC_")
    );
}

#[test]
fn folders_you_named_are_the_ones_the_new_version_gets() {
    let mut place = Place::ready("0.2.1");
    let elsewhere = place.home().join("else where");
    fs::rename(&place.world.folders.data, &elsewhere).unwrap();
    let _window = place.window();
    let data = elsewhere.to_str().unwrap();
    place.starts(&["apply", "--now", "--data", data], "0.2.1");
    place.world.folders.data = elsewhere.clone();
    assert_eq!(place.ended()["kind"], "applied", "{}", place.log());
    assert_eq!(place.daemon_says().as_deref(), Some("0.2.1"));
    let cache = place.world.folders.cache.display();
    assert_eq!(
        place.reopened(),
        [
            "--env".to_owned(),
            format!("MOZAIC_DATA_DIR={data}"),
            "--env".to_owned(),
            format!("MOZAIC_CACHE_DIR={cache}"),
            place.world.app.display().to_string(),
        ]
    );
}

#[test]
fn only_the_version_kept_by_the_update_before_is_deleted() {
    let place = Place::ready("0.2.1");
    let about = |made_by: &str| {
        json!({ "format": 1, "madeBy": made_by, "version": "0.1.0", "bytes": 1, "at": 1 })
            .to_string()
    };
    place.write("kept/0.1.0-1/kept.json", &about("update"));
    place.write("kept/0.1.0-2/kept.json", &about("rollback-incomplete"));
    place.write("kept/0.1.0-3/kept.json", &about("something-later"));
    place.write("kept/0.1.0-4/kept.json", "{");
    assert_eq!(place.applies()["kind"], "applied", "{}", place.log());
    assert_eq!(place.kept(), ["0.1.0-2", "0.1.0-3", "0.1.0-4", "0.2.0-0"]);
}

#[test]
fn a_window_that_opens_after_the_checks_is_closed_and_opened_again() {
    let mut place = Place::ready("0.2.1");
    let mut window = place.applies_while(Place::window);
    assert_eq!(place.ended()["kind"], "applied", "{}", place.log());
    assert!(!window.is_running());
    assert_eq!(place.reopened(), [place.world.app.to_str().unwrap()]);
}

#[test]
fn nothing_changes_when_the_window_or_the_daemon_wont_stop() {
    let mut place = Place::ready("0.2.1");
    let stubborn = json!({ "ignoresSigterm": true });
    place.acts("0.2.0", &json!({ "Mozaic": stubborn }));
    let _window = place.window();
    let mut old = place.daemon();
    let before = before(&place);
    place.world.limits.window = Duration::from_millis(200);
    place.applies();
    wasnt_applied(&place, &before, "Mozaic's window didn't close.");
    assert!(old.is_running());
    assert!(place.reopened().is_empty());

    drop(old);
    place.acts("0.2.0", &json!({ "mozaicd": stubborn }));
    drop(_window);
    let mut old = place.daemon();
    place.world.limits.stop = Duration::from_millis(700);
    place.applies();
    wasnt_applied(&place, &before, "Mozaic's daemon didn't stop.");
    assert!(old.is_running());
}

fn ran_into_a_problem(place: &Place) -> String {
    format!(
        "Mozaic's update helper ran into a problem. What went wrong is in {}.",
        place
            .home()
            .join("Library/Logs/Mozaic/update.log")
            .display()
    )
}

#[test]
fn the_installed_app_goes_on_when_its_data_cant_be_saved_or_the_apps_cant_be_exchanged() {
    use std::os::unix::fs::PermissionsExt;
    let place = Place::ready("0.2.1");
    let (_window, _old) = (place.window(), place.daemon());
    let before = before(&place);
    let content = place.world.folders.data.join("content.sqlite");
    let readable = |mode| fs::set_permissions(&content, fs::Permissions::from_mode(mode)).unwrap();
    readable(0);
    place.applies();
    place.ended();
    readable(0o644);
    wasnt_applied(&place, &before, &ran_into_a_problem(&place));
    until("the old daemon", || {
        place.daemon_says().as_deref() == Some("0.2.0")
    });
    assert_eq!(place.reopened().len(), 1);

    let staged = place.versions().join("staged/Mozaic.app");
    flagged(&staged, "uchg");
    place.applies();
    flagged(&staged, "nouchg");
    wasnt_applied(&place, &before, &ran_into_a_problem(&place));
    until("the old daemon", || {
        place.daemon_says().as_deref() == Some("0.2.0")
    });
}

#[test]
fn a_new_version_that_stops_is_rolled_back_with_what_it_wrote() {
    let place = Place::ready("0.2.1");
    let (_window, _old) = (place.window(), place.daemon());
    let before = before(&place);
    place.new_daemon(&json!({ "adds": "written by 0.2.1", "exits": 1 }));
    place.applies();
    was_rolled_back(
        &place,
        &before,
        "The new version stopped before it answered.",
    );
    assert_eq!(place.daemon_says().as_deref(), Some("0.2.0"));
    assert_eq!(place.reopened(), [place.world.app.to_str().unwrap()]);
    stays_alone_when_staged_again(&place);
}

fn never_answers(acts: &Value) {
    let mut place = Place::ready("0.2.1");
    let before = before(&place);
    place.new_daemon(acts);
    place.world.limits.start = Duration::from_secs(3);
    place.world.limits.stop = Duration::from_secs(1);
    place.applies();
    let why = "The new version didn't answer within 3 minutes.";
    was_rolled_back(&place, &before, why);
    assert_eq!(place.daemon_says().as_deref(), Some("0.2.0"));
}

#[test]
fn a_new_version_that_never_answers_is_stopped_and_rolled_back() {
    never_answers(&json!({ "adds": "late", "neverAnswers": true, "ignoresSigterm": true }));
}

#[test]
fn a_new_version_that_says_another_version_is_rolled_back() {
    never_answers(&json!({ "adds": "wrong", "says": "0.2.2" }));
}

#[test]
fn a_new_version_that_cant_write_is_rolled_back() {
    let mut place = Place::ready("0.2.1");
    let before = before(&place);
    place.acts(
        "0.2.1",
        &json!({ "mozaicd": { "adds": "stuck" }, "mozaic": { "writer": "stuck" } }),
    );
    place.world.limits.health = Duration::from_millis(300);
    place.applies();
    was_rolled_back(&place, &before, "The new version couldn't write its data.");
}

#[test]
fn an_app_that_was_changed_on_its_way_into_place_is_rolled_back() {
    let place = Place::ready("0.2.1");
    place.acts("0.2.0", &json!({ "Mozaic": { "ignoresSigterm": true } }));
    let window = place.window();
    let before = before(&place);
    place.starts(&["apply", "--now"], "0.2.1");
    let staged = place
        .versions()
        .join("staged/Mozaic.app/Contents/Info.plist");
    let mut info = fs::File::options().append(true).open(staged).unwrap();
    info.write_all(b"\n").unwrap();
    drop(window);
    was_rolled_back(&place, &before, UNSIGNED);
}

#[test]
fn what_couldnt_be_put_back_is_kept_when_the_old_daemon_wont_start_either() {
    let place = Place::ready("0.2.1");
    let _old = place.daemon();
    let before = before(&place);
    place.new_daemon(&json!({ "adds": "written by 0.2.1", "exits": 1 }));
    place.acts("0.2.0", &json!({ "mozaicd": { "exits": 1 } }));
    let outcome = place.applies();
    assert_eq!(outcome["kind"], "rollback-incomplete", "{}", place.log());
    assert_eq!(
        outcome["why"],
        "The new version stopped before it answered."
    );
    assert_eq!(outcome["kept"], "0.2.0-0");
    let kept = place.kept_folder("0.2.0-0");
    assert!(files_of(&kept, &kept) == before.data);
    assert!(place.installed() == before.app);
    assert!(place.data() == before.data);
    assert!(!place.versions().join("staged").exists());
    is_over(&place);
    stays_alone_when_staged_again(&place);
}

#[test]
fn the_old_app_is_kept_too_when_its_data_cant_be_put_back() {
    let mut place = Place::ready("0.2.1");
    let before = before(&place);
    place.new_daemon(&json!({ "neverAnswers": true }));
    place.world.limits.start = Duration::from_secs(3);
    place.starts(&["apply", "--now"], "0.2.1");
    until("the new daemon", || {
        place.step().as_deref() == Some("starting")
    });
    let content = place.world.folders.data.join("content.sqlite");
    flagged(&content, "uchg");
    let outcome = place.ended();
    flagged(&content, "nouchg");
    assert_eq!(outcome["kind"], "rollback-incomplete", "{}", place.log());
    let kept = place.kept_folder("0.2.0-0");
    assert!(files_of(&kept, &kept) == before.data);
    assert!(files_in(&kept.join("Mozaic.app")) == before.app);
    assert_eq!(
        place.file("kept/0.2.0-0/kept.json")["madeBy"],
        "rollback-incomplete"
    );
    is_over(&place);
    assert_eq!(place.next(), "open");
}

#[test]
fn another_mozaic_that_takes_the_data_keeps_it_and_the_old_app_comes_back() {
    let mut place = Place::ready("0.2.1");
    let _old = place.daemon();
    let before = before(&place);
    place.new_daemon(&json!({ "adds": "never written" }));
    place.acts("checkout", &json!({ "mozaicd": { "adds": "theirs" } }));
    place.interrupted("before spawned", libc::SIGSTOP);
    place.starts(&["apply", "--now"], "0.2.1");
    let paused = place.paused();
    let mut theirs = place.checkout_has_the_data();
    let began = Instant::now();
    paused.goes_on();
    let outcome = place.ended();
    assert!(began.elapsed() < place.world.limits.start / 2);
    assert_eq!(outcome["kind"], "rolled-back", "{}", place.log());
    assert_eq!(outcome["why"], ANOTHER);
    assert!(theirs.is_running());
    assert!(place.installed() == before.app);
    assert!(place.data() == with_line(&before.data, "theirs"));
    is_over(&place);
}

#[test]
fn no_daemon_can_start_while_the_apps_are_exchanged() {
    let mut place = Place::ready("0.2.1");
    place.interrupted("swapping", libc::SIGSTOP);
    place.starts(&["apply", "--now"], "0.2.1");
    let paused = place.paused();
    assert_eq!(ps(paused.pid, "pgid"), paused.pid.to_string());
    place.checkout_is_turned_away();
    assert_eq!(place.next(), "wait");
    place
        .update(&["apply", "--now"])
        .refuses("Mozaic is already updating.", "updating");
    paused.goes_on();
    assert_eq!(place.ended()["kind"], "applied", "{}", place.log());
    let daemons: Vec<i32> = place.processes().into_iter().map(|(pid, _)| pid).collect();
    assert_eq!(daemons.len(), 1);
    assert_eq!(ps(daemons[0], "pgid"), daemons[0].to_string());
}

#[test]
fn a_new_daemon_that_hasnt_got_as_far_as_the_lock_is_stopped_too() {
    let mut place = Place::ready("0.2.1");
    let before = before(&place);
    place.new_daemon(&json!({ "afterMs": 30_000 }));
    place.world.limits.start = Duration::from_secs(3);
    place.applies();
    let why = "The new version didn't answer within 3 minutes.";
    was_rolled_back(&place, &before, why);
    assert_eq!(place.processes().len(), 1);
}

#[test]
fn of_two_runs_at_once_one_installs_and_the_other_says_so() {
    let place = Place::ready("0.2.1");
    let first = place.starting(&["apply", "--now"]).spawn().unwrap();
    let second = place.starting(&["apply", "--now"]).spawn().unwrap();
    let mut said = [first, second].map(crate::common::said);
    said.sort_by_key(|said| said.code);
    assert_eq!(said[0].json, json!({ "started": "0.2.1" }));
    said[1].refuses("Mozaic is already updating.", "updating");
    place.update(&["apply", "--when-quiet"]);
    assert_eq!(place.ended()["kind"], "applied", "{}", place.log());
}

#[test]
fn a_run_is_refused_before_anything_changes() {
    use std::os::unix::fs::PermissionsExt;
    let mut place = Place::ready("0.2.1");
    let _window = place.window();
    let before = before(&place);
    let refuses = |place: &Place, sentence: &str| {
        place.update(&["apply", "--now"]).refuses(sentence, "other");
        assert!(place.installed() == before.app);
        assert!(!place.versions().join("update.json").exists());
        assert!(!place.versions().join("outcome.json").exists());
    };

    let applications = place.home().join("Applications");
    let writable =
        |mode| fs::set_permissions(&applications, fs::Permissions::from_mode(mode)).unwrap();
    writable(0o555);
    let sentence = "You can't change the folder Mozaic is in. Ask an administrator to install the new version.";
    refuses(&place, sentence);
    writable(0o755);

    place.world.free_space = u64::MAX;
    refuses(&place, "Mozaic needs 2 GB free to update.");
    place.world.free_space = 0;

    let staged = place.versions().join("staged/Mozaic.app");
    sign(&staged, "someone.else");
    refuses(&place, UNSIGNED);
    place.update(&["discard"]);
    refuses(&place, "There's no new version to install.");

    let installed = place.world.app.clone();
    let moved = place.home().join("AppTranslocation/d/Mozaic.app");
    fs::create_dir_all(moved.parent().unwrap()).unwrap();
    fs::rename(&installed, &moved).unwrap();
    place.world.app.clone_from(&moved);
    refuses(
        &place,
        "Move Mozaic to your Applications folder, then try again.",
    );
    fs::rename(&moved, &installed).unwrap();
    std::os::unix::fs::symlink(&installed, &moved).unwrap();
    let linked = place.home().join("Linked.app");
    std::os::unix::fs::symlink(&installed, &linked).unwrap();
    place.world.app = linked;
    refuses(
        &place,
        "Move Mozaic to your Applications folder, then try again.",
    );
}

#[test]
fn a_helper_that_stops_before_it_says_anything_is_a_problem() {
    let mut place = Place::ready("0.2.1");
    place.interrupted("before quitting", libc::SIGKILL);
    let log = place.home().join("Library/Logs/Mozaic/update.log");
    let sentence = format!("The update helper stopped. Its log is {}.", log.display());
    place
        .update(&["apply", "--now"])
        .refuses(&sentence, "other");
}

#[test]
fn a_helper_stopped_by_a_run_that_deleted_its_copy_says_mozaic_is_updating() {
    let mut place = Place::ready("0.2.1");
    place.world.limits.lock = Duration::from_secs(20);
    let _other_run = place.hold("update.lock");
    let run = place.starting(&["apply", "--now"]).spawn().unwrap();
    let helpers = place.versions().join("helper");
    until("the copy", || !place.processes().is_empty());
    let copies = names_in(&helpers);
    assert_eq!(copies.len(), 1);
    fs::remove_file(helpers.join(&copies[0])).unwrap();
    for (pid, _) in place.processes() {
        place.signal(pid, libc::SIGKILL);
    }
    crate::common::said(run).refuses("Mozaic is already updating.", "updating");
}
