use std::path::PathBuf;
use std::process::ExitCode;

use serde::Serialize;
use serde_json::{Value, json};

use crate::fetching::fetch;
use crate::next::next;
use crate::problem::Problem;
use crate::releases::Channel;
use crate::state;
use crate::status::status;
use crate::world::{Folders, World};

const USAGE: &str = "usage: mozaic-update fetch [--channel stable|prerelease] [--retry] | mozaic-update discard | mozaic-update next | mozaic-update status, each with [--data <folder>] [--config <folder>] [--cache <folder>]";

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Fetch { channel: Channel, retry: bool },
    Discard,
    Next,
    Status,
}

#[derive(Default)]
struct Named {
    data: Option<PathBuf>,
    config: Option<PathBuf>,
    cache: Option<PathBuf>,
}

impl Named {
    fn or(self, folders: &Folders) -> Folders {
        Folders {
            data: self.data.unwrap_or_else(|| folders.data.clone()),
            config: self.config.unwrap_or_else(|| folders.config.clone()),
            cache: self.cache.unwrap_or_else(|| folders.cache.clone()),
        }
    }
}

pub fn run(
    args: impl Iterator<Item = String>,
    world: impl FnOnce() -> anyhow::Result<World>,
) -> ExitCode {
    let Some((command, named)) = parse(args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let answer = world()
        .map_err(|error| Problem::other(format!("{error:#}.")))
        .and_then(|mut world| {
            world.folders = named.or(&world.folders);
            answer(&world, &command).map_err(|error| {
                world.log(&format!("{error:#}"));
                Problem::of(error, &world.log_file().display().to_string())
            })
        });
    match answer {
        Ok(answer) => {
            println!("{answer}");
            ExitCode::SUCCESS
        }
        Err(problem) => {
            println!("{}", json!(problem));
            ExitCode::FAILURE
        }
    }
}

fn answer(world: &World, command: &Command) -> anyhow::Result<Value> {
    match *command {
        Command::Fetch { channel, retry } => printed(fetch(world, channel, retry)?),
        Command::Discard => {
            let _between_runs = state::lock_between_runs(world)?;
            state::unstage(world)?;
            Ok(json!({}))
        }
        Command::Next => printed(next(world)?),
        Command::Status => printed(status(world)?),
    }
}

fn printed(answer: impl Serialize) -> anyhow::Result<Value> {
    Ok(serde_json::to_value(answer)?)
}

fn parse(mut args: impl Iterator<Item = String>) -> Option<(Command, Named)> {
    let mut command = match args.next()?.as_str() {
        "fetch" => Command::Fetch {
            channel: Channel::Stable,
            retry: false,
        },
        "discard" => Command::Discard,
        "next" => Command::Next,
        "status" => Command::Status,
        _ => return None,
    };
    let mut named = Named::default();
    while let Some(arg) = args.next() {
        match (arg.as_str(), &mut command) {
            ("--channel", Command::Fetch { channel, .. }) => {
                *channel = Channel::named(&args.next()?)?;
            }
            ("--retry", Command::Fetch { retry, .. }) => *retry = true,
            ("--data", _) => named.data = Some(args.next()?.into()),
            ("--config", _) => named.config = Some(args.next()?.into()),
            ("--cache", _) => named.cache = Some(args.next()?.into()),
            _ => return None,
        }
    }
    Some((command, named))
}
