use anyhow::Context;

use crate::daemon::{self, Origin};
use crate::processes::{are_gone, end, is_running};
use crate::run::Running;
use crate::runs::{self, Ending, Maker, Source, Started, Step};
use crate::starting::{Goal, start_and_wait};
use crate::state::{self, Skip, Why};
use crate::tools::exchange;
use crate::world::World;
use crate::{checking, databases};

pub fn roll_back(running: &mut Running, error: &anyhow::Error) -> anyhow::Result<()> {
    running.update.why = Some(running.reason(error));
    running.update.leaves_data = match running.update.source {
        Source::Staged => running.update.only_turned_away && is_held_by_another(&running.world)?,
        Source::Kept { .. } => !running.update.replaces_data,
    };
    running.write(Step::RollingBack)?;
    put_back(running)
}

pub fn put_back(running: &mut Running) -> anyhow::Result<()> {
    if let Err(error) = put_data_back(running) {
        let said = format!("{}'s data couldn't be put back", running.update.from);
        return incomplete(running, &said, &error);
    }
    running.world.reaches("data back");
    if let Err(error) = put_app_back(running) {
        let said = format!("{}, but its app couldn't be put back", data_is(running));
        return incomplete(running, &said, &error);
    }
    running.write(Step::Restored)?;
    restored(running)
}

pub fn restored(running: &mut Running) -> anyhow::Result<()> {
    running.daemon_lock = None;
    if let Err(error) = start_and_wait(&running.world, Goal::AnyAnswer, None, |_| Ok(())) {
        let said = format!(
            "{} and its app is in place, but no daemon answers",
            data_is(running)
        );
        return incomplete(running, &said, &error);
    }
    running.world.reaches("old one answers");
    let (world, update) = (&running.world, &running.update);
    settle(running)?;
    state::unstage(world)?;
    runs::remove_undo(world)?;
    runs::finish(world, update, Ending::RolledBack, update.why.clone(), None)
}

fn is_held_by_another(world: &World) -> anyhow::Result<bool> {
    Ok(daemon::holder(world)?.is_some_and(|holder| holder.origin != Origin::ThisApp))
}

fn put_data_back(running: &mut Running) -> anyhow::Result<()> {
    if running.update.leaves_data {
        return Ok(());
    }
    if let Some(daemon) = running.update.daemon {
        stop(&running.world, daemon)?;
    }
    if running.daemon_lock.is_none() {
        let holder = daemon::holder(&running.world)?;
        if let Some(holder) = holder.filter(|holder| holder.origin == Origin::ThisApp) {
            stop(&running.world, holder.process)?;
        }
        running.daemon_lock = daemon::take_lock(&running.world)?;
    }
    anyhow::ensure!(
        running.daemon_lock.is_some(),
        "another Mozaic has daemon.lock"
    );
    databases::put_in_place(&running.world, &runs::undo(&running.world))
}

fn stop(world: &World, process: Started) -> anyhow::Result<()> {
    for signal in [libc::SIGTERM, libc::SIGKILL] {
        end(process, signal)?;
        if are_gone(&[process], world.limits.stop) {
            return Ok(());
        }
    }
    anyhow::ensure!(
        !is_running(process),
        "process {} can't be stopped",
        process.pid
    );
    Ok(())
}

fn put_app_back(running: &Running) -> anyhow::Result<()> {
    let (world, from) = (&running.world, &running.update.from);
    let is_old =
        |app: &std::path::Path| checking::version_of(app).is_ok_and(|found| found == *from);
    let saved = [runs::undo_app(world), running.update.source.app(world)];
    if let Some(old) = saved.iter().find(|app| is_old(app)) {
        exchange(old, &world.app)?;
    }
    anyhow::ensure!(is_old(&world.app), "{} isn't {from}", world.app.display());
    Ok(())
}

fn data_is(running: &Running) -> String {
    let from = &running.update.from;
    if running.update.leaves_data {
        format!("{from}'s data was left alone")
    } else {
        format!("{from}'s data is back")
    }
}

fn settle(running: &Running) -> anyhow::Result<()> {
    let (world, update) = (&running.world, &running.update);
    match &update.source {
        Source::Staged => state::skip(
            world,
            Skip {
                problem: update.why.clone(),
                ..Skip::of(&update.to, Why::DidNotStart)
            },
        ),
        Source::Kept { .. } => keep_app_again(running),
    }
}

fn keep_app_again(running: &Running) -> anyhow::Result<()> {
    let (world, update) = (&running.world, &running.update);
    let (saved, kept) = (runs::undo_app(world), update.source.app(world));
    let is_the_older = checking::version_of(&saved).is_ok_and(|found| found == update.to);
    if is_the_older && !kept.exists() {
        std::fs::rename(saved, kept).context("keeping the older app again")?;
    }
    world.reaches("app kept again");
    Ok(())
}

fn incomplete(running: &mut Running, said: &str, error: &anyhow::Error) -> anyhow::Result<()> {
    let (world, update) = (&running.world, &running.update);
    world.log(&format!("{said}: {error:#}"));
    running.daemon_lock = None;
    settle(running)?;
    let kept = put_aside(running)?;
    state::unstage(world)?;
    runs::finish(
        world,
        update,
        Ending::RollbackIncomplete,
        update.why.clone(),
        kept,
    )
}

fn put_aside(running: &Running) -> anyhow::Result<Option<String>> {
    let (world, from) = (&running.world, &running.update.from);
    if !runs::has_undo(world) {
        return Ok(runs::last_put_aside(world));
    }
    let (app, undo) = (running.update.source.app(world), runs::undo_app(world));
    if !undo.exists() && checking::version_of(&app).is_ok_and(|found| found == *from) {
        std::fs::rename(app, undo).context("keeping the old app")?;
    }
    let kept = runs::keep_undo(world, Maker::RollbackIncomplete, Some(from))?;
    world.reaches("put aside");
    Ok(Some(kept))
}
