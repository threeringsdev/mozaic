use std::time::Duration;

use serde_json::{Value, json};

use crate::common::Place;

const BUSY: &str = "Claude is in the middle of something.";

fn with_claudes(claudes: &Value) -> Place {
    let place = Place::ready("0.2.1");
    place.acts("0.2.0", &json!({ "mozaic": { "claudes": claudes } }));
    place
}

#[test]
fn a_run_that_waits_for_quiet_is_refused_while_a_claude_works() {
    let mut place = with_claudes(&json!({ "exits": 1, "says": "one Claude is working\n" }));
    let (mut window, mut daemon) = (place.window(), place.daemon());
    for claudes in [
        json!({ "exits": 1, "says": "one Claude is working\n" }),
        json!({ "exits": 1, "complains": "Error: mozaicd closed the connection\n" }),
        json!({ "afterMs": 5000 }),
    ] {
        place.acts("0.2.0", &json!({ "mozaic": { "claudes": claudes } }));
        place.world.limits.quiet = Duration::from_millis(700);
        place
            .update(&["apply", "--when-quiet"])
            .refuses(BUSY, "busy");
    }
    assert!(window.is_running() && daemon.is_running());
    assert_eq!(place.log(), "");
}

#[test]
fn a_run_that_waits_for_quiet_goes_on_once_no_claude_works() {
    for claudes in [
        json!({ "exits": 0, "says": "no Claude is working\n" }),
        json!({ "exits": 1, "complains": "Error: no extension adds `mozaic claudes`\nusage: mozaic\n" }),
    ] {
        let place = with_claudes(&claudes);
        let _daemon = place.daemon();
        place.starts(&["apply", "--when-quiet"], "0.2.1");
        assert_eq!(place.ended()["kind"], "applied", "{}", place.log());
    }
}

#[test]
fn nobody_is_asked_when_no_daemon_runs_or_you_want_it_now() {
    let working = json!({ "exits": 1, "says": "one Claude is working\n" });
    let place = with_claudes(&working);
    place.starts(&["apply", "--when-quiet"], "0.2.1");
    assert_eq!(place.ended()["kind"], "applied", "{}", place.log());
    let place = with_claudes(&working);
    let _daemon = place.daemon();
    assert_eq!(place.applies()["kind"], "applied", "{}", place.log());
}
