use mozaic_wit_json::Event;
use serde::{Deserialize, Serialize};

use crate::mozaic_updater::{
    Dismissed, Fold, Known, Looked, NextOpening, QuietEnded, QuietWanted, Refused, Standing,
    StateReply, Upcasters, UpdateReply, UpdateStatusReply,
};
use crate::showing;

#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Updates(Known);

impl Upcasters for Updates {}

impl Fold for Updates {
    fn standing(&mut self, event: Event<Standing>) -> Result<(), String> {
        self.0.stands(event.payload);
        Ok(())
    }

    fn next_opening(&mut self, event: Event<NextOpening>) -> Result<(), String> {
        self.0.opens_next(event.payload);
        Ok(())
    }

    fn looked(&mut self, event: Event<Looked>) -> Result<(), String> {
        self.0.looked(event.payload);
        Ok(())
    }

    fn quiet_wanted(&mut self, event: Event<QuietWanted>) -> Result<(), String> {
        self.0.wants_quiet(event.payload);
        Ok(())
    }

    fn quiet_ended(&mut self, _event: Event<QuietEnded>) -> Result<(), String> {
        self.0.stops_waiting();
        Ok(())
    }

    fn refused(&mut self, event: Event<Refused>) -> Result<(), String> {
        self.0.is_refused(event.payload);
        Ok(())
    }

    fn dismissed(&mut self, event: Event<Dismissed>) -> Result<(), String> {
        self.0.dismisses(event.payload);
        Ok(())
    }

    fn state(&self) -> StateReply {
        self.0.clone()
    }

    fn update_status(&self) -> UpdateStatusReply {
        Some(showing::button(&self.0))
    }

    fn update(&self) -> UpdateReply {
        showing::blocks(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use mozaic_fold::testing::Folded;
    use mozaic_ui::Block;
    use serde_json::{Value, json};

    use super::*;
    use crate::mozaic_updater;

    const LOG: &str = "/Users/you/Library/Logs/Mozaic/update.log";
    const RESTART: &str = "Restart Mozaic now? The window closes and opens again by itself. Terminals keep running. A turn Claude is in the middle of stops and is picked up again, and helpers it started stop.";

    fn page(version: &str) -> String {
        format!("https://github.com/threeringsdev/mozaic/releases/tag/v{version}")
    }

    fn release(version: &str) -> Value {
        json!({ "version": version, "page": page(version) })
    }

    fn standing() -> Value {
        json!({
            "installed": release("0.2.0"),
            "staged": null,
            "leftAlone": [],
            "kept": [],
            "last": null,
            "log": LOG,
        })
    }

    fn with(mut standing: Value, changes: Value) -> Value {
        let changes = changes.as_object().unwrap().clone();
        standing.as_object_mut().unwrap().extend(changes);
        standing
    }

    fn staged(version: &str) -> Value {
        with(standing(), json!({ "staged": release(version) }))
    }

    fn ended(ending: &str, why: Option<&str>) -> Value {
        json!({
            "id": "9-1", "run": "apply", "ending": ending,
            "before": "0.2.0", "after": "0.2.1", "why": why, "kept": null,
        })
    }

    fn kept(id: &str, made_by: &str, version: Option<&str>) -> Value {
        json!({
            "id": id,
            "folder": format!("/data/versions/kept/{id}"),
            "about": { "madeBy": made_by, "version": version, "bytes": "1234567890", "day": "15 January" },
        })
    }

    fn folded(standing: Value) -> Folded<Updates> {
        let mut folded = mozaic_fold::folded!(Updates, mozaic_updater);
        folded.fold("standing", standing);
        folded
    }

    fn installs(folded: &mut Folded<Updates>, installs: bool) {
        folded.fold("next-opening", json!({ "installs": installs }));
    }

    fn blocks(folded: &Folded<Updates>) -> Vec<Value> {
        let drawn = folded.ask("update", json!({}));
        let read: Vec<Block> = serde_json::from_value(drawn.clone()).unwrap();
        let notes: Vec<String> = mozaic_design::check(&read)
            .into_iter()
            .map(|note| note.message)
            .collect();
        assert!(notes.is_empty(), "{notes:?}");
        drawn.as_array().unwrap().clone()
    }

    fn only(folded: &Folded<Updates>) -> Value {
        let blocks = blocks(folded);
        assert_eq!(blocks.len(), 1, "{blocks:?}");
        blocks[0].clone()
    }

    fn titles(folded: &Folded<Updates>) -> Vec<String> {
        blocks(folded)
            .iter()
            .filter_map(|block| block["title"].as_str().map(str::to_owned))
            .collect()
    }

    fn buttons(block: &Value) -> Vec<(String, String, String)> {
        let text = |button: &Value, field: &str| button[field].as_str().unwrap().to_owned();
        std::iter::once(&block["primary"])
            .filter(|primary| primary.is_object())
            .chain(block["actions"].as_array().unwrap())
            .map(|button| {
                (
                    text(button, "label"),
                    text(button, "request"),
                    text(button, "payload"),
                )
            })
            .collect()
    }

    fn sends(label: &str, request: &str, payload: Value) -> (String, String, String) {
        (label.to_owned(), request.to_owned(), payload.to_string())
    }

    fn asks(label: &str, request: &str) -> (String, String, String) {
        sends(label, &format!("mozaic:updater/{request}"), json!({}))
    }

    fn whats_new(version: &str) -> (String, String, String) {
        sends(
            "What's new",
            "mozaic:web/show",
            json!({ "url": page(version) }),
        )
    }

    fn dismiss() -> (String, String, String) {
        sends("Dismiss", "mozaic:updater/dismiss", json!({ "id": "9-1" }))
    }

    fn chip(folded: &Folded<Updates>) -> Value {
        let chip = folded.ask("update-status", json!({}));
        json!([chip["text"], chip["tone"], chip["detail"]])
    }

    fn no_chip() -> Value {
        json!(["", null, null])
    }

    #[test]
    fn it_says_it_is_finding_out_before_the_helper_has_answered() {
        let mut folded = mozaic_fold::folded!(Updates, mozaic_updater);
        assert_eq!(only(&folded)["_tag"], "empty");
        assert_eq!(only(&folded)["title"], "Finding out which version you have");
        assert_eq!(chip(&folded), no_chip());
        let silent = "Mozaic's update helper didn't answer.";
        folded.fold(
            "looked",
            json!({ "at": "1 January at 14:32", "problem": silent }),
        );
        assert_eq!(only(&folded)["title"], "Couldn't look for updates");
        assert_eq!(only(&folded)["detail"], silent);
        assert_eq!(chip(&folded), no_chip());
    }

    #[test]
    fn a_mozaic_built_from_source_updates_with_git() {
        let folded = folded(with(standing(), json!({ "installed": null, "log": "" })));
        let said = only(&folded);
        assert_eq!(said["_tag"], "empty");
        assert_eq!(
            said["detail"],
            "This Mozaic is built from source, so it updates with git."
        );
        assert_eq!(said["action"], Value::Null);
        assert_eq!(chip(&folded), no_chip());
    }

    #[test]
    fn with_nothing_to_say_mozaic_is_up_to_date_and_you_can_look() {
        let mut folded = folded(standing());
        assert_eq!(only(&folded)["title"], "You have Mozaic 0.2.0");
        assert_eq!(
            only(&folded)["detail"],
            "It hasn't looked for a new version yet."
        );
        folded.fold(
            "looked",
            json!({ "at": "1 January at 14:32", "problem": null }),
        );
        let said = only(&folded);
        assert_eq!(said["title"], "Mozaic is up to date");
        assert_eq!(
            said["detail"],
            "You have 0.2.0. Last checked 1 January at 14:32."
        );
        assert_eq!(said["action"]["label"], "Check now");
        assert_eq!(said["action"]["request"], "mozaic:updater/check-now");
        assert_eq!(chip(&folded), no_chip());
    }

    #[test]
    fn a_staged_version_is_ready_and_asks_before_it_restarts() {
        let mut folded = folded(staged("0.2.1"));
        installs(&mut folded, true);
        let ready = only(&folded);
        assert_eq!(ready["title"], "Mozaic 0.2.1 is ready");
        assert_eq!(ready["tone"], "info");
        assert_eq!(
            ready["detail"],
            "It installs the next time you open Mozaic, if no Claude is in the middle of something. You have 0.2.0."
        );
        assert_eq!(
            buttons(&ready),
            [
                asks("Restart now", "restart-now"),
                asks("When Claude is quiet", "when-quiet"),
                whats_new("0.2.1"),
            ]
        );
        assert_eq!(ready["primary"]["confirm"], RESTART);
        assert_eq!(ready["actions"][0]["confirm"], Value::Null);
        assert_eq!(
            chip(&folded),
            json!(["Update ready", "info", "Mozaic 0.2.1 is ready"])
        );
    }

    #[test]
    fn waiting_for_quiet_stands_in_for_a_ready_version() {
        let mut folded = folded(staged("0.2.1"));
        folded.fold("quiet-wanted", json!({ "version": "0.2.1" }));
        let waiting = only(&folded);
        assert_eq!(
            waiting["title"],
            "Mozaic 0.2.1 installs when Claude is quiet"
        );
        assert_eq!(
            waiting["detail"],
            "If Mozaic is open then, it closes and opens again by itself, even if you are typing."
        );
        assert_eq!(
            buttons(&waiting),
            [
                asks("Restart now", "restart-now"),
                asks("Don't wait", "stop-waiting"),
            ]
        );
        assert_eq!(waiting["actions"][0]["confirm"], RESTART);
        assert_eq!(chip(&folded)[0], "Update waiting");
        folded.fold("quiet-ended", json!({ "why": "stopped" }));
        assert_eq!(only(&folded)["title"], "Mozaic 0.2.1 is ready");
    }

    #[test]
    fn waiting_is_only_for_the_version_that_is_staged_and_ends_with_any_outcome() {
        let waits = |folded: &Folded<Updates>| folded.ask("state", json!({}))["waiting"].clone();
        let mut other = folded(staged("0.2.2"));
        other.fold("quiet-wanted", json!({ "version": "0.2.1" }));
        assert_eq!(waits(&other), Value::Null);

        for next in [
            staged("0.2.2"),
            standing(),
            with(
                staged("0.2.1"),
                json!({ "last": ended("not-applied", None) }),
            ),
            with(staged("0.2.1"), json!({ "last": ended("went-back", None) })),
        ] {
            let next = camel(next);
            let mut folded = folded(staged("0.2.1"));
            folded.fold("quiet-wanted", json!({ "version": "0.2.1" }));
            let more = with(staged("0.2.1"), json!({ "log": "/elsewhere" }));
            folded.fold("standing", more);
            assert_eq!(waits(&folded), "0.2.1");
            folded.fold("standing", next.clone());
            assert_eq!(waits(&folded), Value::Null, "{next}");
        }
    }

    fn camel(mut standing: Value) -> Value {
        if let Some(ending) = standing["last"]["ending"].as_str() {
            let mut words = ending.split('-');
            let first = words.next().unwrap_or_default().to_owned();
            let rest = words.map(|word| word[..1].to_uppercase() + &word[1..]);
            let joined = first + &rest.collect::<String>();
            standing["last"]["ending"] = json!(joined);
        }
        standing
    }

    fn after(standing: Value, last: Value) -> Folded<Updates> {
        folded(camel(with(standing, json!({ "last": last }))))
    }

    #[test]
    fn a_refusal_says_why_until_you_ask_again() {
        let mut folded = folded(staged("0.2.1"));
        let sentence = "Move Mozaic to your Applications folder, then try again.";
        folded.fold(
            "refused",
            json!({ "version": "0.2.1", "sentence": sentence }),
        );
        let refused = only(&folded);
        assert_eq!(refused["title"], "Mozaic 0.2.1 can't be installed yet");
        assert_eq!(refused["detail"], sentence);
        assert_eq!(
            buttons(&refused),
            [
                asks("Restart now", "restart-now"),
                asks("When Claude is quiet", "when-quiet"),
            ]
        );
        assert_eq!(chip(&folded)[0], "Update ready");
        folded.fold("quiet-wanted", json!({ "version": "0.2.1" }));
        folded.fold("quiet-ended", json!({ "why": "stopped" }));
        assert_eq!(only(&folded)["title"], "Mozaic 0.2.1 is ready");
    }

    #[test]
    fn a_version_that_wasnt_installed_says_why_and_offers_it_again() {
        let why = "Mozaic's window didn't close.";
        let mut folded = after(staged("0.2.1"), ended("not-applied", Some(why)));
        let failed = only(&folded);
        assert_eq!(failed["title"], "Mozaic 0.2.1 wasn't installed");
        assert_eq!(failed["detail"], "Nothing changed.");
        assert_eq!(failed["output"], why);
        assert_eq!(
            buttons(&failed),
            [
                asks("Restart now", "restart-now"),
                asks("When Claude is quiet", "when-quiet"),
                dismiss(),
            ]
        );
        assert_eq!(
            chip(&folded),
            json!(["Update failed", "bad", "Mozaic 0.2.1 wasn't installed"])
        );
        folded.fold("dismissed", json!({ "id": "9-1" }));
        assert_eq!(
            only(&folded)["detail"],
            "Choose when to install it. You have 0.2.0."
        );
        assert_eq!(chip(&folded)[0], "Update ready");
    }

    #[test]
    fn a_version_that_wasnt_installed_offers_only_itself() {
        let mut newer = after(staged("0.2.2"), ended("not-applied", None));
        installs(&mut newer, true);
        let both = blocks(&newer);
        assert_eq!(buttons(&both[0]), [dismiss()]);
        assert_eq!(both[1]["title"], "Mozaic 0.2.2 is ready");
        assert!(
            both[1]["detail"]
                .as_str()
                .unwrap()
                .starts_with("It installs the next time")
        );
        let gone = after(standing(), ended("not-applied", None));
        assert_eq!(buttons(&only(&gone)), [dismiss()]);
    }

    #[test]
    fn a_version_that_didnt_start_says_the_one_before_is_back() {
        let why = "The new version stopped before it answered.";
        let mut folded = after(standing(), ended("rolled-back", Some(why)));
        let failed = only(&folded);
        assert_eq!(
            failed["title"],
            "Mozaic 0.2.1 didn't start, so 0.2.0 is back"
        );
        assert_eq!(failed["detail"], "Your data is as it was before.");
        assert_eq!(failed["output"], why);
        assert_eq!(
            buttons(&failed),
            [asks("Try again", "try-again"), dismiss()]
        );
        assert_eq!(chip(&folded)[0], "Update failed");
        folded.fold("dismissed", json!({ "id": "9-1" }));
        assert_eq!(only(&folded)["title"], "You have Mozaic 0.2.0");
        assert_eq!(chip(&folded), no_chip());
    }

    #[test]
    fn a_ready_version_that_doesnt_install_by_itself_is_left_to_you() {
        let mut folded = folded(staged("0.2.1"));
        installs(&mut folded, true);
        installs(&mut folded, false);
        let ready = only(&folded);
        assert_eq!(ready["title"], "Mozaic 0.2.1 is ready");
        assert_eq!(
            ready["detail"],
            "Choose when to install it. You have 0.2.0."
        );
        assert_eq!(
            buttons(&ready),
            [
                asks("Restart now", "restart-now"),
                asks("When Claude is quiet", "when-quiet"),
                whats_new("0.2.1"),
            ]
        );
        assert_eq!(chip(&folded)[0], "Update ready");
    }

    #[test]
    fn a_go_back_that_didnt_start_has_nothing_to_try_again() {
        let back = with(
            ended("rolled-back", None),
            json!({ "run": "goBack", "before": "0.2.1", "after": "0.2.0" }),
        );
        let installed = with(standing(), json!({ "installed": release("0.2.1") }));
        let folded = after(installed, back);
        let failed = only(&folded);
        assert_eq!(
            failed["title"],
            "Mozaic 0.2.0 didn't start, so 0.2.1 is back"
        );
        assert_eq!(buttons(&failed), [dismiss()]);
    }

    #[test]
    fn a_rollback_that_failed_says_where_your_data_is() {
        let aside = kept("0.2.0-9", "rollbackIncomplete", Some("0.2.0"));
        let standing = with(standing(), json!({ "kept": [aside] }));
        let last = with(
            ended("rollback-incomplete", Some("It broke.")),
            json!({ "kept": "0.2.0-9" }),
        );
        let folded = after(standing, last);
        let failed = &blocks(&folded)[0];
        assert_eq!(failed["title"], "Mozaic couldn't put 0.2.0 back");
        assert_eq!(
            failed["detail"],
            format!(
                "Your data from before the update is in /data/versions/kept/0.2.0-9. What went wrong is in {LOG}."
            )
        );
        assert_eq!(buttons(failed), [dismiss()]);
        assert_eq!(chip(&folded)[0], "Update failed");
    }

    #[test]
    fn a_go_back_that_couldnt_be_undone_says_which_data_it_put_aside() {
        let aside = kept("0.2.1-9", "rollbackIncomplete", Some("0.2.1"));
        let back = with(
            went_back(),
            json!({ "ending": "rollback-incomplete", "kept": "0.2.1-9" }),
        );
        let folded = after(with(standing(), json!({ "kept": [aside] })), back);
        let failed = &blocks(&folded)[0];
        assert_eq!(failed["title"], "Mozaic couldn't put 0.2.1 back");
        assert!(
            failed["detail"]
                .as_str()
                .unwrap()
                .starts_with("Your data from before you went back is in ")
        );
    }

    #[test]
    fn an_update_that_was_cut_short_names_no_version_it_doesnt_know() {
        let last = with(
            ended("rollback-incomplete", None),
            json!({ "before": null, "after": null }),
        );
        let failed = only(&after(standing(), last.clone()));
        assert_eq!(failed["title"], "Mozaic's last update was cut short");
        assert_eq!(failed["detail"], format!("What went wrong is in {LOG}."));
        let ready = &blocks(&after(staged("0.2.1"), last))[1];
        assert_eq!(
            ready["detail"],
            "Choose when to install it. You have 0.2.0."
        );
    }

    #[test]
    fn after_an_update_the_chip_says_updated_until_its_minute_is_over() {
        let installed = with(standing(), json!({ "installed": release("0.2.1") }));
        let mut folded = after(installed, ended("applied", None));
        folded.fold(
            "looked",
            json!({ "at": "1 January at 14:32", "problem": null }),
        );
        let updated = only(&folded);
        assert_eq!(updated["title"], "You have Mozaic 0.2.1");
        assert_eq!(updated["tone"], "ok");
        assert_eq!(
            buttons(&updated),
            [whats_new("0.2.1"), asks("Check now", "check-now")]
        );
        assert_eq!(
            chip(&folded),
            json!(["Updated", "ok", "You have Mozaic 0.2.1"])
        );
        folded.fold("dismissed", json!({ "id": "9-1" }));
        assert_eq!(chip(&folded), no_chip());
        assert_eq!(only(&folded), updated);
    }

    fn went_back() -> Value {
        with(
            ended("went-back", None),
            json!({ "run": "goBack", "before": "0.2.1", "after": "0.2.0" }),
        )
    }

    #[test]
    fn after_going_back_the_version_you_left_waits_until_you_ask() {
        let folded = after(standing(), went_back());
        let back = only(&folded);
        assert_eq!(back["title"], "You went back to Mozaic 0.2.0");
        assert_eq!(
            back["detail"],
            "0.2.1 isn't installed again unless you ask. A newer version is offered again after Mozaic next looks."
        );
        assert_eq!(buttons(&back), [asks("Try 0.2.1 again", "try-again")]);
        assert_eq!(chip(&folded), no_chip());
        let again = after(staged("0.2.1"), went_back());
        assert_eq!(titles(&again), ["Mozaic 0.2.1 is ready"]);
        let newer = after(staged("0.2.2"), went_back());
        assert_eq!(
            titles(&newer),
            ["Mozaic 0.2.2 is ready", "You went back to Mozaic 0.2.0"]
        );
    }

    #[test]
    fn returning_to_the_newer_version_offers_nothing_to_try_again() {
        let installed = with(standing(), json!({ "installed": release("0.2.1") }));
        let returned = with(went_back(), json!({ "before": "0.2.0", "after": "0.2.1" }));
        let folded = after(installed, returned);
        assert_eq!(titles(&folded), ["You have Mozaic 0.2.1"]);
        assert_eq!(
            only(&folded)["action"]["request"],
            "mozaic:updater/check-now"
        );
    }

    #[test]
    fn an_outcome_says_nothing_about_an_app_you_put_in_place_by_hand() {
        let by_hand = with(standing(), json!({ "installed": release("0.3.0") }));
        let back = after(by_hand.clone(), went_back());
        assert_eq!(titles(&back), ["You have Mozaic 0.3.0"]);
        let applied = after(by_hand, ended("applied", None));
        assert_eq!(titles(&applied), ["You have Mozaic 0.3.0"]);
        assert_eq!(chip(&applied), no_chip());
        for ending in ["not-applied", "rolled-back"] {
            let failed = after(
                with(standing(), json!({ "installed": release("0.3.0") })),
                ended(ending, None),
            );
            assert_eq!(titles(&failed), ["You have Mozaic 0.3.0"], "{ending}");
            assert_eq!(chip(&failed), no_chip(), "{ending}");
        }
    }

    fn bad_download(version: &str) -> Value {
        json!({
            "version": version, "why": "badDownload",
            "problem": "The download didn't match, so it was thrown away.",
        })
    }

    #[test]
    fn a_bad_download_says_what_was_wrong_once() {
        let left = json!([bad_download("0.2.1"), bad_download("0.1.9")]);
        let mut folded = folded(with(standing(), json!({ "leftAlone": left })));
        let problem = "The download didn't match, so it was thrown away.";
        folded.fold(
            "looked",
            json!({ "at": "1 January at 14:32", "problem": problem }),
        );
        let failed = only(&folded);
        assert_eq!(failed["title"], "Couldn't get Mozaic 0.2.1");
        assert_eq!(failed["detail"], problem);
        assert_eq!(buttons(&failed), [asks("Try again", "try-again")]);
        assert_eq!(chip(&folded), no_chip());
    }

    #[test]
    fn a_bad_download_is_forgotten_once_a_newer_version_is_ready_or_installed() {
        let left = json!({ "leftAlone": [bad_download("0.2.1")] });
        let ready = folded(with(staged("0.2.2"), left.clone()));
        assert_eq!(titles(&ready), ["Mozaic 0.2.2 is ready"]);
        let installed = with(standing(), json!({ "installed": release("0.2.1") }));
        let installed = folded(with(installed, left));
        assert_eq!(titles(&installed), ["You have Mozaic 0.2.1"]);
    }

    #[test]
    fn a_look_that_failed_says_why_and_can_be_tried_again() {
        let mut folded = folded(standing());
        folded.fold(
            "looked",
            json!({ "at": "1 January at 14:32", "problem": "Mozaic 0.2.1 needs macOS 14 or newer." }),
        );
        let failed = only(&folded);
        assert_eq!(failed["title"], "Couldn't look for updates");
        assert_eq!(failed["detail"], "Mozaic 0.2.1 needs macOS 14 or newer.");
        assert_eq!(buttons(&failed), [asks("Check now", "check-now")]);
        assert_eq!(chip(&folded), no_chip());
    }

    #[test]
    fn several_rows_show_in_order_and_the_chip_is_the_first_rows() {
        let left = json!({ "leftAlone": [bad_download("0.2.3")], "staged": release("0.2.2") });
        let last = ended("rolled-back", None);
        let mut folded = after(with(standing(), left), last);
        folded.fold("quiet-wanted", json!({ "version": "0.2.2" }));
        folded.fold(
            "looked",
            json!({ "at": "1 January at 14:32", "problem": "GitHub didn't answer." }),
        );
        assert_eq!(
            titles(&folded),
            [
                "Mozaic 0.2.1 didn't start, so 0.2.0 is back",
                "Mozaic 0.2.2 installs when Claude is quiet",
                "Couldn't get Mozaic 0.2.3",
                "Couldn't look for updates",
            ]
        );
        assert_eq!(chip(&folded)[0], "Update failed");
        folded.fold("dismissed", json!({ "id": "9-1" }));
        assert_eq!(chip(&folded)[0], "Update waiting");
    }

    fn kept_rows(folded: &Folded<Updates>) -> Vec<Value> {
        let listing = blocks(folded).pop().unwrap();
        assert_eq!(listing["_tag"], "listing");
        listing["entries"].as_array().unwrap().clone()
    }

    #[test]
    fn what_is_kept_is_listed_under_everything_else() {
        let asides = json!([
            kept("0.2.0-1", "update", Some("0.2.0")),
            kept("0.2.1-2", "goBack", Some("0.2.1")),
            kept("unknown-3", "rollbackIncomplete", None),
            { "id": "odd", "folder": "/data/versions/kept/odd", "about": null },
        ]);
        let folded = folded(with(staged("0.2.2"), json!({ "kept": asides })));
        assert_eq!(titles(&folded), ["Mozaic 0.2.2 is ready", "Kept versions"]);
        let rows = kept_rows(&folded);
        let said: Vec<(&str, &str)> = rows
            .iter()
            .map(|entry| {
                (
                    entry["row"]["label"].as_str().unwrap(),
                    entry["row"]["detail"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            said,
            [
                (
                    "Mozaic 0.2.0",
                    "Your data until you updated on 15 January. 1.2 GB."
                ),
                (
                    "Mozaic 0.2.1, put aside",
                    "Your data until you went back on 15 January. Kept until you delete it. 1.2 GB."
                ),
                (
                    "Data put aside",
                    "Your data until an update failed on 15 January. Kept until you delete it. 1.2 GB."
                ),
                ("Data put aside", "Kept until you delete it."),
            ]
        );
        let back =
            |label: &str, id: &str| sends(label, "mozaic:updater/go-back", json!({ "id": id }));
        let delete = |id: &str| sends("Delete…", "mozaic:updater/forget", json!({ "id": id }));
        let offered: Vec<_> = rows.iter().map(buttons).collect();
        assert_eq!(
            offered,
            [
                vec![back("Go back to 0.2.0…", "0.2.0-1")],
                vec![back("Return to 0.2.1…", "0.2.1-2"), delete("0.2.1-2")],
                vec![delete("unknown-3")],
                vec![delete("odd")],
            ]
        );
    }

    #[test]
    fn going_back_returning_and_deleting_each_say_what_becomes_of_your_data() {
        let asides = json!([
            kept("0.2.0-1", "update", Some("0.2.0")),
            kept("0.2.1-2", "goBack", Some("0.2.1")),
            kept("unknown-3", "rollbackIncomplete", None),
        ]);
        let folded = folded(with(standing(), json!({ "kept": asides })));
        let rows = kept_rows(&folded);
        let goes_back = |version: &str| {
            format!(
                "Go back to Mozaic {version}? Mozaic restarts with your data as it was on 15 January. Conversations, workspaces, and settings from since then are put aside, and stay on this Mac until you delete them here. Files and commits in your projects stay."
            )
        };
        assert_eq!(rows[0]["actions"][0]["confirm"], goes_back("0.2.0"));
        assert_eq!(rows[1]["actions"][0]["confirm"], goes_back("0.2.1"));
        assert_eq!(
            rows[1]["actions"][1]["confirm"],
            "Delete what was put aside from Mozaic 0.2.1? Its conversations, workspaces, and settings can't be brought back."
        );
        assert_eq!(
            rows[2]["actions"][0]["confirm"],
            "Delete what was put aside? Its conversations, workspaces, and settings can't be brought back."
        );
    }

    #[test]
    fn a_size_is_said_in_the_unit_that_fits() {
        for (bytes, said) in [
            ("0", "0 MB"),
            ("400000", "0.4 MB"),
            ("387568898", "388 MB"),
            ("999600000", "1 GB"),
            ("1400000000", "1.4 GB"),
            ("12000000000", "12 GB"),
        ] {
            let mut aside = kept("0.2.0-1", "update", Some("0.2.0"));
            aside["about"]["bytes"] = json!(bytes);
            let folded = folded(with(standing(), json!({ "kept": [aside] })));
            let detail = kept_rows(&folded)[0]["row"]["detail"].clone();
            assert_eq!(
                detail,
                format!("Your data until you updated on 15 January. {said}.")
            );
        }
    }
}
