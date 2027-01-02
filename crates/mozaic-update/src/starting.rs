use std::process::Child;
use std::time::Instant;

use semver::Version;

use crate::daemon::{self, ALREADY_RUNNING, Origin, Said};
use crate::problem::Problem;
use crate::processes::{is_running, started};
use crate::runs::Started;
use crate::world::World;

pub const ANOTHER_STARTED: &str = "Another Mozaic started on this data.";

#[derive(Clone, Copy)]
pub enum Goal<'a> {
    Version(&'a Version, &'a str),
    AnyAnswer,
}

pub enum Event {
    MayTouchData,
    Started(Option<Started>),
    TurnedAway,
}

enum Own {
    Nothing,
    Ours(Child),
    Earlier(Started),
}

#[derive(Debug, PartialEq, Eq)]
enum Then {
    Wait,
    Start,
    Done,
    Fail,
}

pub fn start_and_wait(
    world: &World,
    goal: Goal,
    earlier: Option<Started>,
    mut record: impl FnMut(Event) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let deadline = Instant::now() + world.limits.start;
    let mut own = earlier.map_or(Own::Nothing, Own::Earlier);
    let mut last_start: Option<Instant> = None;
    let mut saw_a_new_one = false;
    while !is_met(world, goal)? {
        if own.was_turned_away(goal)? {
            record(Event::TurnedAway)?;
            own = Own::Nothing;
        }
        if !own.is_running() {
            let holder = daemon::holder(world)?.map(|holder| holder.origin);
            match goal.without_our_own(holder) {
                Then::Done => break,
                Then::Fail => return Err(Problem::other(ANOTHER_STARTED).into()),
                Then::Start if last_start.is_none_or(|at| at.elapsed() >= world.limits.again) => {
                    record(Event::MayTouchData)?;
                    world.reaches("before spawned");
                    let daemon = daemon::start(world)?;
                    world.reaches("spawned");
                    record(Event::Started(started(i32::try_from(daemon.id())?)))?;
                    last_start = Some(Instant::now());
                    own = Own::Ours(daemon);
                }
                Then::Wait if !saw_a_new_one => {
                    record(Event::MayTouchData)?;
                    saw_a_new_one = true;
                }
                Then::Start | Then::Wait => {}
            }
        }
        if Instant::now() >= deadline {
            return Err(goal.missed("didn't answer within 3 minutes").into());
        }
        std::thread::sleep(world.limits.looks);
    }
    Ok(())
}

fn is_met(world: &World, goal: Goal) -> anyhow::Result<bool> {
    let said = daemon::says(world);
    Ok(match goal {
        Goal::AnyAnswer => said != Said::Nothing,
        Goal::Version(version, _) => {
            said.is(version)
                && daemon::holder(world)?.is_some_and(|holder| holder.origin == Origin::ThisApp)
        }
    })
}

impl Goal<'_> {
    fn missed(self, what: &str) -> Problem {
        let which = match self {
            Goal::Version(_, name) => name,
            Goal::AnyAnswer => "The old version",
        };
        Problem::other(format!("{which} {what}."))
    }

    fn without_our_own(self, holder: Option<Origin>) -> Then {
        match (holder, self) {
            (None, _) => Then::Start,
            (Some(Origin::ThisApp), _) => Then::Wait,
            (Some(_), Goal::AnyAnswer) => Then::Done,
            (Some(_), Goal::Version(..)) => Then::Fail,
        }
    }
}

impl Own {
    fn was_turned_away(&mut self, goal: Goal) -> anyhow::Result<bool> {
        let Own::Ours(daemon) = self else {
            return Ok(false);
        };
        match daemon.try_wait()? {
            None => Ok(false),
            Some(status) if status.code() == Some(ALREADY_RUNNING) => Ok(true),
            Some(_) => Err(goal.missed("stopped before it answered").into()),
        }
    }

    fn is_running(&self) -> bool {
        match self {
            Own::Nothing => false,
            Own::Ours(_) => true,
            Own::Earlier(process) => is_running(*process),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whose_daemon_has_the_lock_decides_what_follows_when_ours_has_gone() {
        let version = Version::new(0, 2, 1);
        for (holder, new, old) in [
            (None, Then::Start, Then::Start),
            (Some(Origin::ThisApp), Then::Wait, Then::Wait),
            (Some(Origin::AnotherApp), Then::Fail, Then::Done),
            (Some(Origin::Elsewhere), Then::Fail, Then::Done),
        ] {
            let found = Goal::Version(&version, "The new version").without_our_own(holder);
            assert_eq!(found, new, "{holder:?}");
            assert_eq!(Goal::AnyAnswer.without_our_own(holder), old, "{holder:?}");
        }
    }
}
