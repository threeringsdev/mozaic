use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use mozaic_update::PROGRAMS;
use serde_json::{Value, json};

use crate::common::{
    LATEST, LISTED, Place, app, clone, manifest, names_in, sha256, sign, until, zip, zip_path,
    zipped,
};

const MISMATCH: &str = "The download didn't match, so it was thrown away.";
const UNSIGNED: &str = "The update isn't signed by Mozaic's developer, so it wasn't installed.";
const UNFINISHED: &str = "The download didn't finish.";
const NO_ANSWER: &str = "Mozaic couldn't get an answer from GitHub.";

fn changed(version: &str, from: &[u8], to: &[u8]) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let mut bytes = fs::read(zipped(version)).unwrap();
    let mut found = 0;
    for at in 0..bytes.len() - from.len() {
        if bytes[at..].starts_with(from) {
            bytes[at..at + to.len()].copy_from_slice(to);
            found += 1;
        }
    }
    assert!(found > 0);
    bytes
}

fn zip_of_a_changed_app(place: &Place, name: &str, change: impl FnOnce(&Path)) -> Vec<u8> {
    let other = place.home().join(name).join("Mozaic.app");
    clone(&app("0.2.1"), &other);
    change(&other);
    let file = place.home().join(format!("{name}.zip"));
    zip(&other, &file);
    fs::read(file).unwrap()
}

#[test]
fn a_higher_version_is_downloaded_checked_and_staged() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    place.fetch().is(Some("0.2.1"), Some("0.2.1"));
    assert_eq!(
        place.file("staged/staged.json"),
        json!({ "format": 1, "version": "0.2.1" })
    );
    let info = fs::read(
        place
            .versions()
            .join("staged/Mozaic.app/Contents/Info.plist"),
    )
    .unwrap();
    assert_eq!(
        info,
        fs::read(app("0.2.1").join("Contents/Info.plist")).unwrap()
    );
    assert!(place.downloading().is_empty());
}

#[test]
fn a_zip_with_the_attributes_a_mac_keeps_beside_files_is_unpacked_with_them() {
    let bytes = fs::read(zipped("0.2.1")).unwrap();
    let beside = b"__MACOSX/Mozaic.app/";
    assert!(bytes.windows(beside.len()).any(|name| name == beside));
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    place.fetch().is(Some("0.2.1"), Some("0.2.1"));
    let mozaic = place
        .versions()
        .join("staged/Mozaic.app")
        .join(PROGRAMS)
        .join("mozaic");
    let note = Command::new("/usr/bin/xattr")
        .args(["-p", "test.mozaic.note"])
        .arg(mozaic)
        .output()
        .unwrap();
    assert!(note.status.success());
    assert_eq!(
        names_in(&place.versions().join("staged")),
        ["Mozaic.app", "staged.json"]
    );
}

#[test]
fn a_staged_version_isnt_downloaded_again() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    place.fetch();
    place.fetch().is(Some("0.2.1"), Some("0.2.1"));
    place
        .update(&["fetch", "--retry"])
        .is(Some("0.2.1"), Some("0.2.1"));
    assert_eq!(place.downloads("0.2.1"), 1);
}

#[test]
fn a_newer_release_takes_the_place_of_a_staged_one() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    place.fetch();
    place.release("0.2.2");
    place.fetch().is(Some("0.2.2"), Some("0.2.2"));
    assert_eq!(place.file("staged/staged.json")["version"], "0.2.2");
}

#[test]
fn a_version_no_higher_than_the_installed_one_isnt_offered() {
    let place = Place::with("0.2.1");
    for version in ["0.2.0", "0.2.1"] {
        place.release(version);
        place.fetch().is(None, None);
        assert_eq!(place.downloads(version), 0);
    }
}

#[test]
fn a_staged_version_that_is_no_longer_higher_is_deleted() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    place.fetch();
    place.install("0.2.2");
    place.fetch().is(None, None);
    assert!(!place.versions().join("staged").exists());
}

#[test]
fn no_release_yet_isnt_a_problem() {
    let place = Place::with("0.2.0");
    place.fetch().is(None, None);
    let prerelease = ["fetch", "--channel", "prerelease"];
    place.update(&prerelease).is(None, None);
    place.server.serve(LISTED, b"[]".to_vec());
    place.update(&prerelease).is(None, None);
}

#[test]
fn the_prerelease_channel_takes_the_highest_version_and_stable_the_latest_release() {
    let place = Place::with("0.2.0");
    place.release("0.2.2");
    place.release("0.2.1");
    let releases = json!([
        { "tag_name": "nightly", "draft": false, "prerelease": true },
        { "tag_name": "v0.2.1", "draft": false, "prerelease": false },
        { "tag_name": "v0.2.2", "draft": false, "prerelease": true },
        { "tag_name": "v0.2.2-rc.1", "draft": false, "prerelease": true },
        { "tag_name": "v0.3.0", "draft": true, "prerelease": false },
    ]);
    place.server.serve(LISTED, releases.to_string().into());
    place
        .update(&["fetch", "--channel", "stable"])
        .is(Some("0.2.1"), Some("0.2.1"));
    assert!(place.server.starts_asked_for(LISTED).is_empty());
    place
        .update(&["fetch", "--channel", "prerelease"])
        .is(Some("0.2.2"), Some("0.2.2"));
}

#[test]
fn a_manifest_that_doesnt_fit_this_mac_or_this_helper_downloads_nothing() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    let fits = manifest("0.2.1", &fs::read(zipped("0.2.1")).unwrap());
    let page = format!("{}/mozaic/releases", place.server.url);
    let unreadable = |page: &str| {
        format!("This version can't read the update. Download the new one from {page}.")
    };
    let tagged = unreadable(&format!("{page}/tag/v0.2.1"));
    let refusals: [(&str, Value, &str); 8] = [
        ("/format", json!(2), &tagged),
        ("/arch", json!("x86_64"), &tagged),
        ("/minMacos", json!("soon"), &tagged),
        ("/zip/name", json!("../Mozaic.zip"), &tagged),
        ("/zip/name", json!(""), &tagged),
        ("/zip/sha256", json!("../../log.sqlite"), &tagged),
        ("/version", json!("latest"), &unreadable(&page)),
        (
            "/minMacos",
            json!("99.0"),
            "Mozaic 0.2.1 needs macOS 99 or newer.",
        ),
    ];
    for (field, value, problem) in refusals {
        let mut offered = fits.clone();
        *offered.pointer_mut(field).unwrap() = value;
        place.offer("0.2.1", &offered);
        place.fetch().refuses(problem, "other");
    }
    place.server.serve(LATEST, b"<html>".to_vec());
    place.fetch().refuses(&unreadable(&page), "other");
    assert_eq!(place.downloads("0.2.1"), 0);
    assert!(!place.versions().join("skipped.json").exists());
}

#[test]
fn a_later_manifest_with_more_fields_still_reads() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    let mut offered = manifest("0.2.1", &fs::read(zipped("0.2.1")).unwrap());
    offered["notes"] = json!("new");
    offered["zip"]["signature"] = json!("new");
    place.offer("0.2.1", &offered);
    place.fetch().is(Some("0.2.1"), Some("0.2.1"));
}

#[test]
fn a_download_that_doesnt_match_is_thrown_away_and_not_tried_again_by_itself() {
    let place = Place::with("0.2.0");
    let real = fs::read(zipped("0.2.1")).unwrap();
    place.release_as("0.2.1", real.clone());
    let mut bytes = real.clone();
    bytes[100] ^= 1;
    place.server.serve(&zip_path("0.2.1"), bytes);
    place.fetch().refuses(MISMATCH, "other");
    assert!(place.downloading().is_empty());
    assert_eq!(
        place.file("skipped.json"),
        json!({ "format": 1, "versions": [{
            "version": "0.2.1",
            "why": "bad-download",
            "sha256": sha256(&real),
            "problem": MISMATCH,
        }] })
    );
    place.fetch().is(Some("0.2.1"), None);
    assert_eq!(place.downloads("0.2.1"), 1);

    place
        .update(&["fetch", "--retry"])
        .refuses(MISMATCH, "other");
    assert_eq!(place.downloads("0.2.1"), 2);
    assert_eq!(
        place.file("skipped.json")["versions"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    place.server.serve(&zip_path("0.2.1"), real);
    place
        .update(&["fetch", "--retry"])
        .is(Some("0.2.1"), Some("0.2.1"));
    assert_eq!(place.file("skipped.json")["versions"], json!([]));
}

#[test]
fn a_bad_download_is_tried_again_once_the_release_has_other_bytes() {
    let place = Place::with("0.2.0");
    place.release_as("0.2.1", b"not a zip".to_vec());
    place.fetch().refuses(MISMATCH, "other");
    place.release("0.2.1");
    place.fetch().is(Some("0.2.1"), Some("0.2.1"));
}

#[test]
fn an_app_that_fails_a_check_is_never_staged() {
    let place = Place::with("0.2.0");
    let foreign = zip_of_a_changed_app(&place, "foreign", |app| sign(app, "someone.else"));
    place.release_as("0.2.1", foreign);
    place.fetch().refuses(UNSIGNED, "other");
    let broken = zip_of_a_changed_app(&place, "broken", |app| {
        fs::write(app.join(PROGRAMS).join("mozaic"), "changed").unwrap();
    });
    place.release_as("0.2.1", broken);
    place.fetch().refuses(UNSIGNED, "other");
    let too_new = zip_of_a_changed_app(&place, "too-new", |app| {
        let file = app.join("Contents/Info.plist");
        let info = fs::read_to_string(&file).unwrap();
        fs::write(file, info.replace(">13.0<", ">99.0<")).unwrap();
        sign(app, "test.mozaic");
    });
    place.release_as("0.2.1", too_new);
    place
        .fetch()
        .refuses("Mozaic 0.2.1 needs macOS 99 or newer.", "other");
    place.release_as("0.2.1", fs::read(zipped("0.2.2")).unwrap());
    place.fetch().refuses(MISMATCH, "other");
    place.release_as("0.2.1", fs::read(zipped("0.2.0")).unwrap());
    place.fetch().refuses(MISMATCH, "other");
    assert!(!place.versions().join("staged").exists());
}

#[test]
fn an_archive_with_names_outside_the_app_isnt_unpacked() {
    let place = Place::with("0.2.0");
    let inside = b"Mozaic.app/Contents/Info.plist";
    for (from, to) in [
        (&inside[..], &b"Mozaic.app/../../../Info.plist"[..]),
        (inside, b"/ozaic.app/Contents/Info.plist"),
        (inside, b"Mozaid.app/Contents/Info.plist"),
    ] {
        place.release_as("0.2.1", changed("0.2.1", from, to));
        place.fetch().refuses(MISMATCH, "other");
    }
    assert!(place.log().contains("Mozaic.app/../../../Info.plist"));
    assert!(place.log().contains("Mozaid.app/Contents/Info.plist"));
}

#[test]
fn an_archive_that_wont_unpack_is_bad_unless_the_disk_is_full() {
    let mut place = Place::with("0.2.0");
    let without_headers = changed("0.2.1", b"PK\x03\x04", b"PK\x09\x09");
    place.release_as("0.2.1", without_headers);
    place.world.free_space = u64::MAX;
    place
        .fetch()
        .refuses("Mozaic needs 2 GB free to update.", "other");
    assert!(!place.versions().join("skipped.json").exists());
    place.world.free_space = 0;
    place.fetch().refuses(MISMATCH, "other");
    assert_eq!(
        place.file("skipped.json")["versions"][0]["version"],
        "0.2.1"
    );
}

#[test]
fn a_download_that_was_cut_continues_where_it_stopped() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    place.server.cut_next(&zip_path("0.2.1"), 1000);
    place.fetch().refuses(UNFINISHED, "other");
    assert!(!place.versions().join("skipped.json").exists());
    place.fetch().is(Some("0.2.1"), Some("0.2.1"));
    assert_eq!(place.server.starts_asked_for(&zip_path("0.2.1")), [0, 1000]);
}

#[test]
fn a_look_and_a_cut_download_follow_the_redirects_github_answers_with() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    let zip = fs::read(zipped("0.2.1")).unwrap();
    let manifest = manifest("0.2.1", &zip).to_string().into_bytes();
    place.server.serve("/files/manifest", manifest);
    place.server.serve("/files/zip", zip);
    place.server.redirect(LATEST, "/files/manifest");
    place.server.redirect(&zip_path("0.2.1"), "/files/zip");
    place.server.cut_next("/files/zip", 1000);
    place.fetch().refuses(UNFINISHED, "other");
    place.fetch().is(Some("0.2.1"), Some("0.2.1"));
    assert_eq!(place.server.starts_asked_for("/files/zip"), [0, 1000]);
}

#[test]
fn a_cut_download_a_server_wont_continue_starts_again_at_the_next_look() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    place.server.always_send_whole(&zip_path("0.2.1"));
    place.server.cut_next(&zip_path("0.2.1"), 1000);
    place.fetch().refuses(UNFINISHED, "other");
    place.fetch().refuses(UNFINISHED, "other");
    place.fetch().is(Some("0.2.1"), Some("0.2.1"));
    assert_eq!(
        place.server.starts_asked_for(&zip_path("0.2.1")),
        [0, 1000, 0]
    );
}

#[test]
fn a_download_that_stalls_is_given_up_and_continues_at_the_next_look() {
    let mut place = Place::with("0.2.0");
    place.world.limits.stall = Duration::from_secs(1);
    place.release("0.2.1");
    let _never = place.server.hold_next(&zip_path("0.2.1"), 1000);
    place.fetch().refuses(UNFINISHED, "other");
    place.fetch().is(Some("0.2.1"), Some("0.2.1"));
}

#[test]
fn a_download_that_cant_be_written_says_how_much_space_it_needs_when_the_disk_is_full() {
    let mut place = Place::with("0.2.0");
    place.release("0.2.1");
    let sha256 = sha256(&fs::read(zipped("0.2.1")).unwrap());
    let in_the_way = format!("versions/download/{sha256}.zip");
    fs::create_dir_all(place.world.folders.data.join(in_the_way)).unwrap();
    place.fetch().refuses(UNFINISHED, "other");
    place.world.free_space = u64::MAX;
    place
        .fetch()
        .refuses("Mozaic needs 2 GB free to update.", "other");
}

#[test]
fn a_part_of_an_older_release_is_deleted() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    place.server.cut_next(&zip_path("0.2.1"), 1000);
    place.fetch();
    place.release("0.2.2");
    place.server.cut_next(&zip_path("0.2.2"), 1000);
    place.fetch();
    let newer = sha256(&fs::read(zipped("0.2.2")).unwrap());
    assert_eq!(place.downloading(), [format!("{newer}.zip")]);
}

#[test]
fn a_server_that_cant_be_reached_is_a_problem_that_isnt_recorded() {
    let mut place = Place::with("0.2.0");
    place.world.repository = "http://127.0.0.1:1".to_owned();
    place.fetch().refuses(NO_ANSWER, "other");
    assert!(place.log().contains("127.0.0.1"));
    assert!(!place.versions().join("skipped.json").exists());
}

#[test]
fn a_look_that_gets_no_answer_in_time_is_given_up() {
    let mut place = Place::with("0.2.0");
    place.world.limits.look = Duration::from_millis(200);
    place.release("0.2.1");
    let _never = place.server.hold_next(LATEST, 0);
    let began = Instant::now();
    place.fetch().refuses(NO_ANSWER, "other");
    assert!(began.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_server_is_only_asked_over_the_protocol_the_helper_allows() {
    let mut place = Place::with("0.2.0");
    place.world.protocols = "=https".to_owned();
    place.release("0.2.1");
    place.fetch().refuses(NO_ANSWER, "other");
    assert!(place.server.starts_asked_for(LATEST).is_empty());
}

#[test]
fn your_own_settings_for_curl_dont_change_a_look() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    fs::write(place.home().join(".curlrc"), "proxy = http://127.0.0.1:1\n").unwrap();
    place.fetch().is(Some("0.2.1"), Some("0.2.1"));
}

#[test]
fn a_download_outlives_a_helper_that_was_killed_without_being_written_twice() {
    let place = Place::with("0.2.0");
    place.release("0.2.1");
    let go_on = place.server.hold_next(&zip_path("0.2.1"), 1000);
    let mut first = place.starting(&["fetch"]).spawn().unwrap();
    until("the download", || place.downloads("0.2.1") == 1);
    first.kill().unwrap();
    first.wait().unwrap();
    place
        .fetch()
        .refuses("Mozaic is already updating.", "updating");
    go_on.send(()).unwrap();
    until("the end of the first download", || {
        place.fetch().json["staged"] == "0.2.1"
    });
    assert_eq!(place.downloads("0.2.1"), 1);
}
