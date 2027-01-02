use semver::Version;
use serde_json::{Value, json};

use crate::problem::Problem;
use crate::run::Running;
use crate::runs::{self, Ending, Maker, Run, Step, Update};
use crate::state::Found;
use crate::world::World;
use crate::{checking, daemon, databases, rollback, starting_copy};

const CUT_OFF: &str = "It was cut off before anything changed.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Left {
    Nothing,
    OnlyToSayItSucceeded,
    TheSwap,
    TheStart,
    TheRollback,
    TheOldDaemon,
}

pub enum Resumed {
    Finished,
    GoesOn(Box<Running>, Unfinished),
}

pub struct Unfinished(Left);

pub fn resume(world: &World) -> anyhow::Result<Resumed> {
    let update = match runs::update(world) {
        Found::Nothing => return Ok(Resumed::Finished),
        Found::Unreadable => {
            leave_as_it_is(world)?;
            return Ok(Resumed::Finished);
        }
        Found::Read(update) => update,
    };
    let mut running = taken_over(world, update)?;
    let has_new_app =
        checking::version_of(&running.world.app).is_ok_and(|found| found == running.update.to);
    let was_exchanged = has_new_app || running.update.replaces_data;
    match left_to_do(running.update.step, was_exchanged) {
        Left::Nothing => {
            runs::remove_undo(world)?;
            let why = Some(CUT_OFF.to_owned());
            runs::finish(world, &running.update, Ending::NotApplied, why, None)?;
        }
        Left::OnlyToSayItSucceeded => {
            running.succeeded()?;
            running.end(Ok(()));
        }
        left => return Ok(Resumed::GoesOn(Box::new(running), Unfinished(left))),
    }
    Ok(Resumed::Finished)
}

fn taken_over(world: &World, update: Update) -> anyhow::Result<Running> {
    let mut world = world.clone();
    if update.app.is_dir() {
        world.app.clone_from(&update.app);
    }
    let helper = starting_copy::own_name()?;
    world.log(&format!("{} was cut off", update.step.name()));
    Ok(Running {
        world,
        update: Update { helper, ..update },
        daemon_lock: None,
    })
}

fn left_to_do(step: Step, was_exchanged: bool) -> Left {
    match step {
        Step::Swapping if was_exchanged => Left::TheSwap,
        Step::Quitting | Step::BackingUp | Step::Swapping => Left::Nothing,
        Step::Starting => Left::TheStart,
        Step::Answered => Left::OnlyToSayItSucceeded,
        Step::RollingBack => Left::TheRollback,
        Step::Restored => Left::TheOldDaemon,
    }
}

impl Resumed {
    pub fn line(&self) -> Value {
        match self {
            Resumed::Finished => json!({ "finished": true }),
            Resumed::GoesOn(running, _) => json!({ "started": running.update.to }),
        }
    }

    pub fn go_on(self) {
        if let Resumed::GoesOn(mut running, unfinished) = self {
            let ended = unfinished.finish(&mut running);
            running.end(ended);
        }
    }
}

impl Unfinished {
    fn finish(&self, running: &mut Running) -> anyhow::Result<()> {
        match self.0 {
            Left::Nothing | Left::OnlyToSayItSucceeded => Ok(()),
            Left::TheSwap => {
                running.daemon_lock = daemon::take_lock(&running.world)?;
                running.after_the_exchange()
            }
            Left::TheStart => running.start_new(),
            Left::TheRollback => rollback::put_back(running),
            Left::TheOldDaemon => rollback::restored(running),
        }
    }
}

fn leave_as_it_is(world: &World) -> anyhow::Result<()> {
    if !is_whole(world) {
        let log = world.log_file();
        return Err(Problem::other(format!(
            "Mozaic can't tell how far its last update got, so it changed nothing. Its log is {}.",
            log.display()
        ))
        .into());
    }
    let kept = put_aside(world)?;
    runs::tell(
        world,
        Run::Apply,
        None,
        Ending::RollbackIncomplete,
        None,
        kept,
    )?;
    runs::set_update_aside(world)
}

fn is_whole(world: &World) -> bool {
    let checked = checking::version_of(&world.app)
        .and_then(|version| checking::check(world, &world.app, &version));
    checked.is_ok() && databases::are_in(&world.folders.data)
}

fn put_aside(world: &World) -> anyhow::Result<Option<String>> {
    if runs::undo_is_empty(world) {
        runs::remove_undo(world)?;
        return Ok(None);
    }
    let version: Option<Version> = checking::version_of(&runs::undo_app(world)).ok();
    runs::keep_undo(world, Maker::RollbackIncomplete, version.as_ref()).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_left_to_do_follows_from_the_step_and_whether_the_apps_were_exchanged() {
        for (step, before, after) in [
            (Step::Quitting, Left::Nothing, Left::Nothing),
            (Step::BackingUp, Left::Nothing, Left::Nothing),
            (Step::Swapping, Left::Nothing, Left::TheSwap),
            (Step::Starting, Left::TheStart, Left::TheStart),
            (
                Step::Answered,
                Left::OnlyToSayItSucceeded,
                Left::OnlyToSayItSucceeded,
            ),
            (Step::RollingBack, Left::TheRollback, Left::TheRollback),
            (Step::Restored, Left::TheOldDaemon, Left::TheOldDaemon),
        ] {
            assert_eq!(left_to_do(step, false), before, "{step:?}");
            assert_eq!(left_to_do(step, true), after, "{step:?}");
        }
    }
}
