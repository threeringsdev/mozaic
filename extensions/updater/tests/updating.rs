#[allow(dead_code)]
mod mozaic_updater {
    include!(concat!(env!("OUT_DIR"), "/package.rs"));
}

use std::path::Path;

use mozaic_test::{Rig, Spawned, until};
use mozaic_ui::Block;
use mozaic_updater::{QuietWanted, State, Update, WhenQuiet};
use mozaic_wit_json::WitResult;
use serde_json::{Value, json};

const STREAM: &str = "mozaic:updater";
const BIN: &str = "/Applications/Mozaic.app/Contents/Resources/sdk/target/release";

fn next_of_the_helper(rig: &Rig) -> Spawned {
    loop {
        let spawned = rig.spawned();
        if spawned.program.starts_with(BIN) {
            return spawned;
        }
        spawned.exit(Some(0));
    }
}

fn answers(helper: &Spawned, line: &Value) {
    helper.send_line(&line.to_string());
    helper.exit(Some(0));
}

fn status(staged: &str) -> Value {
    let release = |version: &str| json!({ "version": version, "page": format!("https://example.test/{version}") });
    json!({
        "installed": release("0.2.0"), "staged": release(staged), "installsByItself": true,
        "skipped": [], "kept": [], "outcome": null, "step": null, "log": "/update.log",
    })
}

fn titles(rig: &Rig) -> Vec<String> {
    rig.query(STREAM, &Update {})
        .into_iter()
        .filter_map(|block| match block {
            Block::Banner(banner) => Some(banner.title),
            _ => None,
        })
        .collect()
}

#[test]
#[ignore = "loads built extensions, which the real tier builds"]
fn a_downloaded_version_shows_and_is_installed_when_claude_is_quiet() {
    let rig = Rig::with_bin(&["extensions/updater"], Path::new(BIN));
    let data = rig.dir().to_path_buf();
    let places = [
        ("--data", data.clone()),
        ("--config", data.join("config")),
        ("--cache", data.join("cache")),
    ];
    let asks = |words: &[&str]| {
        let places = places
            .iter()
            .flat_map(|(flag, folder)| [(*flag).to_owned(), folder.display().to_string()]);
        let words = words.iter().map(|word| (*word).to_owned());
        words.chain(places).collect::<Vec<_>>()
    };

    let first = rig.spawned();
    assert_eq!(first.program, format!("{BIN}/mozaic-update"));
    assert_eq!(first.args, asks(&["status"]));
    answers(&first, &status("0.2.1"));
    until("a version that is ready", || {
        (titles(&rig) == ["Mozaic 0.2.1 is ready"]).then_some(())
    });

    assert_eq!(
        rig.request(STREAM, &WhenQuiet {}),
        WitResult::Ok { value: () }
    );
    assert_eq!(
        rig.query(STREAM, &State {}).waiting.as_deref(),
        Some("0.2.1")
    );
    assert_eq!(rig.facts::<QuietWanted>(STREAM).len(), 1);
    let tries = next_of_the_helper(&rig);
    assert_eq!(tries.args, asks(&["apply", "--when-quiet"]));
    tries.send_line(
        &json!({ "problem": "Claude is in the middle of something.", "kind": "busy" }).to_string(),
    );
    tries.exit(Some(1));
    assert_eq!(next_of_the_helper(&rig).args, asks(&["status"]));
    assert_eq!(
        rig.query(STREAM, &State {}).waiting.as_deref(),
        Some("0.2.1")
    );
}
