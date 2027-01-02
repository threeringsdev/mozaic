use std::path::PathBuf;
use std::process::ExitCode;

use serde::Serialize;
use serde_json::{Value, json};

use crate::checks::Wanted;
use crate::fetching::fetch;
use crate::going_back;
use crate::next::next;
use crate::problem::{Kind, Problem};
use crate::releases::Channel;
use crate::resume::resume;
use crate::run::Running;
use crate::runs;
use crate::starting_copy::{self, hand_over};
use crate::state;
use crate::status::status;
use crate::world::{Folders, World};

const USAGE: &str = "usage: mozaic-update fetch [--channel stable|prerelease] [--retry] | mozaic-update discard | mozaic-update next | mozaic-update apply --now|--when-quiet | mozaic-update resume | mozaic-update go-back [<kept id>] | mozaic-update forget <kept id> | mozaic-update status, each with [--data <folder>] [--config <folder>] [--cache <folder>]";

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Fetch { channel: Channel, retry: bool },
    Discard,
    Next,
    Apply(Option<When>),
    Resume,
    GoBack(Option<String>),
    Forget(String),
    Run(Work),
    Status,
}

#[derive(Debug, PartialEq, Eq)]
struct Work {
    what: What,
    when_quiet: bool,
    kept: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What {
    Apply,
    Resume,
    GoBack,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum When {
    Now,
    Quiet,
}

impl What {
    fn named(name: &str) -> Option<Self> {
        match name {
            "apply" => Some(What::Apply),
            "resume" => Some(What::Resume),
            "go-back" => Some(What::GoBack),
            _ => None,
        }
    }
}

#[derive(Default)]
struct Named {
    app: Option<PathBuf>,
    data: Option<PathBuf>,
    config: Option<PathBuf>,
    cache: Option<PathBuf>,
}

impl Named {
    fn or(self, folders: &Folders) -> std::io::Result<Folders> {
        let named = |folder: Option<PathBuf>, usual: &PathBuf| {
            std::path::absolute(folder.as_ref().unwrap_or(usual))
        };
        Ok(Folders {
            data: named(self.data, &folders.data)?,
            config: named(self.config, &folders.config)?,
            cache: named(self.cache, &folders.cache)?,
        })
    }
}

pub fn run(
    args: impl Iterator<Item = String>,
    world: impl FnOnce(Option<PathBuf>) -> anyhow::Result<World>,
) -> ExitCode {
    let Some((command, mut named)) = parse(args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let mut world = match world(named.app.take()) {
        Ok(world) => world,
        Err(error) => {
            println!("{}", json!(Problem::other(format!("{error:#}."))));
            return ExitCode::FAILURE;
        }
    };
    let line = named
        .or(&world.folders)
        .map_err(anyhow::Error::from)
        .and_then(|folders| {
            world.folders = folders;
            answer(&world, command)
        })
        .unwrap_or_else(|error| Some(refusal(&world, &error)));
    if let Some(line) = &line {
        println!("{line}");
    }
    let refused = line.is_some_and(|line| line.get("problem").is_some());
    ExitCode::from(u8::from(refused))
}

fn refusal(world: &World, error: &anyhow::Error) -> Value {
    let problem = Problem::of(error, &world.log_file());
    if problem.kind == Kind::Other {
        world.log(&format!("{error:#}"));
    }
    json!(problem)
}

fn answer(world: &World, command: Command) -> anyhow::Result<Option<Value>> {
    let line = match command {
        Command::Fetch { channel, retry } => printed(fetch(world, channel, retry)?)?,
        Command::Discard => {
            let _between_runs = state::lock_between_runs(world)?;
            state::unstage(world)?;
            json!({})
        }
        Command::Next => printed(next(world)?)?,
        Command::Apply(Some(When::Quiet)) => hand_over(world, &["apply", "--when-quiet"])?,
        Command::Apply(_) => hand_over(world, &["apply"])?,
        Command::Resume => hand_over(world, &["resume"])?,
        Command::GoBack(id) => going_back::go_back(world, id.as_deref())?,
        Command::Forget(id) => {
            going_back::forget(world, &id)?;
            json!({})
        }
        Command::Run(work) => {
            run_as_the_copy(world, work)?;
            return Ok(None);
        }
        Command::Status => printed(status(world)?)?,
    };
    Ok(Some(line))
}

fn run_as_the_copy(world: &World, work: Work) -> anyhow::Result<()> {
    let wanted = match work.what {
        What::Apply => Some(Wanted::Staged {
            when_quiet: work.when_quiet,
        }),
        What::GoBack => Some(Wanted::Kept(work.kept)),
        What::Resume => None,
    };
    let _lock = state::lock_for_a_run(world)?;
    starting_copy::delete_others(world)?;
    if let Some(wanted) = wanted.filter(|_| !runs::update_file(world).exists()) {
        let running = Running::begin(world, starting_copy::own_name()?, &wanted)?;
        starting_copy::say(world, &json!({ "started": running.update.to }));
        running.install();
    } else {
        let resumed = resume(world)?;
        starting_copy::say(world, &resumed.line());
        resumed.go_on();
    }
    Ok(())
}

fn printed(answer: impl Serialize) -> anyhow::Result<Value> {
    Ok(serde_json::to_value(answer)?)
}

fn is_a_name(arg: &str) -> bool {
    !arg.starts_with("--")
}

fn parse(mut args: impl Iterator<Item = String>) -> Option<(Command, Named)> {
    let mut command = match args.next()?.as_str() {
        "fetch" => Command::Fetch {
            channel: Channel::Stable,
            retry: false,
        },
        "discard" => Command::Discard,
        "next" => Command::Next,
        "apply" => Command::Apply(None),
        "resume" => Command::Resume,
        "go-back" => Command::GoBack(None),
        "forget" => Command::Forget(args.next().filter(|arg| is_a_name(arg))?),
        "run" => Command::Run(Work {
            what: What::named(&args.next()?)?,
            when_quiet: false,
            kept: None,
        }),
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
            ("--now", Command::Apply(when @ None)) => *when = Some(When::Now),
            ("--when-quiet", Command::Apply(when @ None)) => *when = Some(When::Quiet),
            ("--when-quiet", Command::Run(work)) => work.when_quiet = true,
            ("--kept", Command::Run(work)) => work.kept = Some(args.next()?),
            ("--app", Command::Run(_)) => named.app = Some(args.next()?.into()),
            ("--data", _) => named.data = Some(args.next()?.into()),
            ("--config", _) => named.config = Some(args.next()?.into()),
            ("--cache", _) => named.cache = Some(args.next()?.into()),
            (_, Command::GoBack(kept @ None)) if is_a_name(&arg) => *kept = Some(arg),
            _ => return None,
        }
    }
    let is_whole = match command {
        Command::Apply(when) => when.is_some(),
        Command::Run(_) => named.app.is_some(),
        _ => true,
    };
    is_whole.then_some((command, named))
}
