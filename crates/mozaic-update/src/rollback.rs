use anyhow::Context;

use crate::daemon::{self, Origin};
use crate::processes::{are_gone, end, is_running};
use crate::run::Running;
use crate::runs::{self, Ending, Maker, Started, Step};
use crate::starting::{Goal, start_and_wait};
use crate::state::{self, Skip, Why, staged_app};
use crate::tools::exchange;
use crate::world::World;
use crate::{checking, databases};

pub fn roll_back(running: &mut Running, error: &anyhow::Error) -> anyhow::Result<()> {
    running.update.why = Some(running.reason(error));
    running.update.leaves_data =
        running.update.only_turned_away && is_held_by_another(&running.world)?;
    running.write(Step::RollingBack)?;
    put_back(running)
}

pub fn put_back(running: &mut Running) -> anyhow::Result<()> {
    let back = put_data_back(running).and_then(|()| {
        running.world.reaches("data back");
        put_app_back(running)
    });
    if let Err(error) = back {
        return incomplete(running, &error);
    }
    running.write(Step::Restored)?;
    restored(running)
}

pub fn restored(running: &mut Running) -> anyhow::Result<()> {
    running.daemon_lock = None;
    if let Err(error) = start_and_wait(&running.world, Goal::AnyAnswer, None, |_| Ok(())) {
        return incomplete(running, &error);
    }
    running.world.reaches("old one answers");
    let (world, update) = (&running.world, &running.update);
    leave_alone(running)?;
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
    let saved = [runs::undo_app(world), staged_app(world)];
    if let Some(old) = saved.iter().find(|app| is_old(app)) {
        exchange(old, &world.app)?;
    }
    anyhow::ensure!(is_old(&world.app), "{} isn't {from}", world.app.display());
    Ok(())
}

fn leave_alone(running: &Running) -> anyhow::Result<()> {
    state::skip(
        &running.world,
        Skip {
            version: running.update.to.clone(),
            why: Why::DidNotStart,
            sha256: None,
            problem: running.update.why.clone(),
        },
    )
}

fn incomplete(running: &mut Running, error: &anyhow::Error) -> anyhow::Result<()> {
    let (world, update) = (&running.world, &running.update);
    world.log(&format!("putting {} back: {error:#}", update.from));
    running.daemon_lock = None;
    let kept = put_aside(running)?;
    leave_alone(running)?;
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
    if checking::version_of(&staged_app(world)).is_ok_and(|found| found == *from) {
        std::fs::rename(staged_app(world), runs::undo_app(world)).context("keeping the old app")?;
    }
    let kept = runs::keep_undo(world, Maker::RollbackIncomplete, Some(from))?;
    world.reaches("put aside");
    Ok(Some(kept))
}
