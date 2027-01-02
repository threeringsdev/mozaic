use mozaic_wit_json::U64;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::deciding::{Kind, Now, Refusal, Run};
use crate::knowing::is_higher;
use crate::mozaic_updater::{AboutKept, Channel, Kept, LeftAlone, Outcome, Release, Standing};

const PROGRAM: &str = "mozaic-update";
const IN_AN_APP: &str = ".app/Contents/";
const SILENT: &str = "Mozaic's update helper didn't answer.";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Folders {
    bin: String,
    data: String,
    config: String,
    cache: String,
}

impl Folders {
    pub fn named(variable: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let socket = variable("MOZAIC_SOCKET")?;
        let (data, _) = socket.rsplit_once('/')?;
        Some(Folders {
            bin: variable("MOZAIC_BIN")?,
            data: data.to_owned(),
            config: variable("MOZAIC_CONFIG_DIR")?,
            cache: variable("MOZAIC_CACHE_DIR")?,
        })
    }

    pub fn are_an_apps(&self) -> bool {
        self.bin.contains(IN_AN_APP)
    }

    pub fn program(&self) -> String {
        format!("{}/{PROGRAM}", self.bin)
    }

    pub fn versions(&self) -> String {
        format!("{}/versions", self.data)
    }

    pub fn outcome(&self) -> String {
        format!("{}/outcome.json", self.versions())
    }

    pub fn settings(&self) -> String {
        format!("{}/settings.toml", self.config)
    }

    pub fn args<'a>(&'a self, run: &'a Run) -> Vec<&'a str> {
        let places = [
            ["--data", &self.data],
            ["--config", &self.config],
            ["--cache", &self.cache],
        ];
        said(run)
            .into_iter()
            .chain(places.into_iter().flatten())
            .collect()
    }
}

fn said(run: &Run) -> Vec<&str> {
    match run {
        Run::Status => vec!["status"],
        Run::Look { channel, retry } => {
            let channel = match channel {
                Channel::Stable => "stable",
                Channel::Prerelease => "prerelease",
            };
            let looks = ["fetch", "--channel", channel];
            looks
                .into_iter()
                .chain(retry.then_some("--retry"))
                .collect()
        }
        Run::Discard => vec!["discard"],
        Run::ApplyNow { .. } => vec!["apply", "--now"],
        Run::ApplyWhenQuiet { .. } => vec!["apply", "--when-quiet"],
        Run::GoBack { kept, .. } => vec!["go-back", kept],
        Run::Forget { kept, .. } => vec!["forget", kept],
    }
}

#[derive(Deserialize)]
struct Problem {
    problem: String,
    kind: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    installed: Release,
    staged: Option<Release>,
    #[serde(default)]
    installs_by_itself: bool,
    skipped: Vec<Skipped>,
    kept: Vec<PutAside>,
    outcome: Option<Ended>,
    step: Option<String>,
    log: String,
}

#[derive(Deserialize)]
struct Skipped {
    version: String,
    why: String,
    problem: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PutAside {
    id: String,
    folder: String,
    made_by: Option<String>,
    version: Option<String>,
    bytes: Option<u64>,
    day: Option<String>,
}

#[derive(Deserialize)]
struct Ended {
    id: String,
    run: String,
    kind: String,
    from: Option<String>,
    to: Option<String>,
    why: Option<String>,
    kept: Option<String>,
}

fn named<T: DeserializeOwned>(word: &str) -> Option<T> {
    let mut parts = word.split('-');
    let first = parts.next()?.to_owned();
    let name = parts.fold(first, |name, part| {
        let (initial, rest) = part.split_at_checked(1).unwrap_or(("", part));
        name + &initial.to_uppercase() + rest
    });
    serde_json::from_value(Value::String(name)).ok()
}

fn left_alone(skipped: Skipped) -> Option<LeftAlone> {
    Some(LeftAlone {
        why: named(&skipped.why)?,
        version: skipped.version,
        problem: skipped.problem,
    })
}

fn put_aside(aside: PutAside) -> Kept {
    let about = || {
        Some(AboutKept {
            made_by: named(aside.made_by.as_deref()?)?,
            version: aside.version,
            bytes: U64(aside.bytes?),
            day: aside.day?,
        })
    };
    Kept {
        about: about(),
        id: aside.id,
        folder: aside.folder,
    }
}

fn last(ended: Ended) -> Option<Outcome> {
    Some(Outcome {
        run: named(&ended.run)?,
        ending: named(&ended.kind)?,
        id: ended.id,
        before: ended.from,
        after: ended.to,
        why: ended.why,
        kept: ended.kept,
    })
}

fn refusal(said: &str) -> Refusal {
    let Ok(Problem { problem, kind }) = serde_json::from_str(said) else {
        return Refusal {
            sentence: SILENT.to_owned(),
            kind: Kind::Other,
        };
    };
    Refusal {
        sentence: problem,
        kind: match kind.as_str() {
            "busy" => Kind::Busy,
            "updating" => Kind::Updating,
            _ => Kind::Other,
        },
    }
}

pub fn stands(said: &str) -> Result<Now, Refusal> {
    let status: Status = serde_json::from_str(said).map_err(|_| refusal(said))?;
    let is_newer = |staged: &Release| is_higher(&staged.version, &status.installed.version);
    Ok(Now {
        unfinished: status.step.is_some(),
        installs_by_itself: status.installs_by_itself,
        standing: Standing {
            staged: status.staged.filter(is_newer),
            installed: Some(status.installed),
            left_alone: status.skipped.into_iter().filter_map(left_alone).collect(),
            kept: status.kept.into_iter().map(put_aside).collect(),
            last: status.outcome.and_then(last),
            log: status.log,
        },
    })
}

pub fn ended(said: &str) -> Result<(), Refusal> {
    match serde_json::from_str(said) {
        Ok(Value::Object(line)) if !line.contains_key("problem") => Ok(()),
        _ => Err(refusal(said)),
    }
}

#[cfg(test)]
mod tests {
    use mozaic_wit_json::U64;
    use serde_json::json;

    use super::*;
    use crate::deciding::Kind;
    use crate::mozaic_updater::{
        AboutKept, Ending, Kept, LeftAlone, Maker, Outcome, Release, Run as Ran, Standing, Why,
    };

    fn release(version: &str) -> Release {
        Release {
            version: version.to_owned(),
            page: format!("https://example.test/v{version}"),
        }
    }

    fn said() -> serde_json::Value {
        let page = |version: &str| format!("https://example.test/v{version}");
        json!({
            "installed": { "version": "0.2.0", "page": page("0.2.0") },
            "staged": { "version": "0.2.2", "page": page("0.2.2") },
            "installsByItself": true,
            "skipped": [
                { "page": page("0.2.1"), "version": "0.2.1", "why": "did-not-start", "later": 1 },
                { "page": page("0.2.3"), "version": "0.2.3", "why": "bad-download", "problem": "Bad.", "sha256": "ab" },
                { "page": page("0.2.4"), "version": "0.2.4", "why": "of-a-later-kind" },
            ],
            "kept": [
                { "id": "0.1.9-1", "folder": "/kept/0.1.9-1", "madeBy": "update", "version": "0.1.9", "bytes": 12, "at": 1, "day": "15 January" },
                { "id": "odd", "folder": "/kept/odd" },
                { "id": "unknown-2", "folder": "/kept/unknown-2", "madeBy": "rollback-incomplete", "version": null, "bytes": 3, "at": 1, "day": "16 January" },
            ],
            "outcome": {
                "id": "9-1", "run": "go-back", "kind": "rollback-incomplete",
                "from": "0.2.1", "to": "0.2.0", "why": "It broke.", "kept": "odd", "at": 1,
            },
            "step": "swapping",
            "log": "/update.log",
        })
    }

    #[test]
    fn what_status_says_becomes_how_mozaic_stands() {
        let about = |made_by, version: Option<&str>, bytes: u64, day: &str| {
            Some(AboutKept {
                made_by,
                version: version.map(str::to_owned),
                bytes: U64(bytes),
                day: day.to_owned(),
            })
        };
        let kept = |id: &str, about| Kept {
            id: id.to_owned(),
            folder: format!("/kept/{id}"),
            about,
        };
        let expected = Standing {
            installed: Some(release("0.2.0")),
            staged: Some(release("0.2.2")),
            left_alone: vec![
                LeftAlone {
                    version: "0.2.1".to_owned(),
                    why: Why::DidNotStart,
                    problem: None,
                },
                LeftAlone {
                    version: "0.2.3".to_owned(),
                    why: Why::BadDownload,
                    problem: Some("Bad.".to_owned()),
                },
            ],
            kept: vec![
                kept(
                    "0.1.9-1",
                    about(Maker::Update, Some("0.1.9"), 12, "15 January"),
                ),
                kept("odd", None),
                kept(
                    "unknown-2",
                    about(Maker::RollbackIncomplete, None, 3, "16 January"),
                ),
            ],
            last: Some(Outcome {
                id: "9-1".to_owned(),
                run: Ran::GoBack,
                ending: Ending::RollbackIncomplete,
                before: Some("0.2.1".to_owned()),
                after: Some("0.2.0".to_owned()),
                why: Some("It broke.".to_owned()),
                kept: Some("odd".to_owned()),
            }),
            log: "/update.log".to_owned(),
        };
        assert_eq!(
            stands(&said().to_string()),
            Ok(Now {
                standing: expected,
                installs_by_itself: true,
                unfinished: true,
            })
        );
    }

    #[test]
    fn a_status_with_nothing_to_say_is_finished() {
        let mut quiet = said();
        for none in ["staged", "outcome", "step"] {
            quiet[none] = json!(null);
        }
        quiet.as_object_mut().unwrap().remove("installsByItself");
        for empty in ["skipped", "kept"] {
            quiet[empty] = json!([]);
        }
        let now = stands(&quiet.to_string()).unwrap();
        assert!(!now.unfinished && !now.installs_by_itself);
        assert_eq!(
            now.standing,
            Standing {
                installed: Some(release("0.2.0")),
                log: "/update.log".to_owned(),
                ..Default::default()
            }
        );
    }

    #[test]
    fn a_staged_version_counts_only_while_it_is_newer_than_the_installed_one() {
        for (installed, counts) in [("0.2.1", true), ("0.2.2", false), ("0.3.0", false)] {
            let mut by_hand = said();
            by_hand["installed"] = json!(release(installed));
            let staged = stands(&by_hand.to_string()).unwrap().standing.staged;
            assert_eq!(staged.is_some(), counts, "{installed}");
        }
    }

    #[test]
    fn a_refusal_keeps_its_sentence_and_its_kind() {
        for (word, kind) in [
            ("busy", Kind::Busy),
            ("updating", Kind::Updating),
            ("other", Kind::Other),
            ("of-a-later-kind", Kind::Other),
        ] {
            let line = json!({ "problem": "Not now.", "kind": word }).to_string();
            let refusal = Refusal {
                sentence: "Not now.".to_owned(),
                kind,
            };
            assert_eq!(ended(&line), Err(refusal.clone()));
            assert_eq!(stands(&line), Err(refusal));
        }
        assert_eq!(ended(r#"{"started":"0.2.1"}"#), Ok(()));
        assert_eq!(ended("{}"), Ok(()));
    }

    #[test]
    fn a_helper_that_says_nothing_readable_is_a_refusal_too() {
        for said in ["", "usage: mozaic-update", "[]"] {
            let refusal = Refusal {
                sentence: "Mozaic's update helper didn't answer.".to_owned(),
                kind: Kind::Other,
            };
            assert_eq!(ended(said), Err(refusal.clone()));
            assert_eq!(stands(said), Err(refusal));
        }
    }

    fn folders(bin: &str) -> Folders {
        let variable = |name: &str| {
            let value = match name {
                "MOZAIC_BIN" => bin,
                "MOZAIC_SOCKET" => "/Me/Mozaic Dev/mozaicd.sock",
                "MOZAIC_CONFIG_DIR" => "/me/mozaic",
                "MOZAIC_CACHE_DIR" => "/Caches/Mozaic",
                _ => return None,
            };
            Some(value.to_owned())
        };
        Folders::named(variable).unwrap()
    }

    #[test]
    fn only_a_helper_inside_an_app_is_asked() {
        let bin = "/Applications/Mozaic.app/Contents/Resources/sdk/target/release";
        assert!(folders(bin).are_an_apps());
        assert_eq!(folders(bin).program(), format!("{bin}/mozaic-update"));
        assert!(!folders("/me/mozaic/target/release").are_an_apps());
    }

    #[test]
    fn every_command_names_the_folders_of_this_mozaic() {
        let (kept, request) = ("0.1.9-1".to_owned(), "e1".to_owned());
        let version = "0.2.1".to_owned();
        for (run, words) in [
            (Run::Status, vec!["status"]),
            (
                Run::Look {
                    channel: Channel::Stable,
                    retry: false,
                },
                vec!["fetch", "--channel", "stable"],
            ),
            (
                Run::Look {
                    channel: Channel::Prerelease,
                    retry: true,
                },
                vec!["fetch", "--channel", "prerelease", "--retry"],
            ),
            (Run::Discard, vec!["discard"]),
            (
                Run::ApplyNow {
                    version: version.clone(),
                    request: request.clone(),
                },
                vec!["apply", "--now"],
            ),
            (
                Run::ApplyWhenQuiet { version },
                vec!["apply", "--when-quiet"],
            ),
            (
                Run::GoBack {
                    kept: kept.clone(),
                    request: request.clone(),
                },
                vec!["go-back", "0.1.9-1"],
            ),
            (Run::Forget { kept, request }, vec!["forget", "0.1.9-1"]),
        ] {
            let places = [
                "--data",
                "/Me/Mozaic Dev",
                "--config",
                "/me/mozaic",
                "--cache",
                "/Caches/Mozaic",
            ];
            let expected: Vec<&str> = words.into_iter().chain(places).collect();
            assert_eq!(folders("/bin").args(&run), expected);
        }
    }
}
