use std::fs::{self, File};
use std::time::Instant;

use anyhow::Context;

use crate::checks::Wanted;
use crate::daemon;
use crate::environment::{self, with_own_environment};
use crate::problem::Problem;
use crate::processes::{self, are_gone, end};
use crate::runs::{self, Ending, Maker, Run, Source, Step, Update};
use crate::starting::{ANOTHER_STARTED, Event, Goal, start_and_wait};
use crate::state::{self, Skip, Why};
use crate::tools::{exchange, ran, ran_within, text};
use crate::world::World;
use crate::{checking, checks, databases, rollback};

pub struct Running {
    pub world: World,
    pub update: Update,
    pub daemon_lock: Option<File>,
}

impl Running {
    pub fn begin(world: &World, helper: String, wanted: &Wanted) -> anyhow::Result<Self> {
        let passed = checks::check(world, wanted)?;
        let goes_back = passed.source.run() == Run::GoBack;
        if goes_back {
            state::unstage(world)?;
        }
        let mut running = Running {
            world: world.clone(),
            update: Update {
                source: passed.source,
                helper,
                app: world.app.clone(),
                from: passed.from,
                to: passed.to,
                step: Step::Quitting,
                reopen: passed.has_window || goes_back,
                only_turned_away: true,
                daemon: None,
                why: None,
                replaces_data: false,
                leaves_data: false,
            },
            daemon_lock: None,
        };
        running.write(Step::Quitting)?;
        Ok(running)
    }

    pub fn install(mut self) {
        let mut stopped_daemon = false;
        let ended = match self.up_to_the_exchange(&mut stopped_daemon) {
            Ok(()) => self.after_the_exchange(),
            Err(error) => self.not_applied(&error, stopped_daemon),
        };
        self.end(ended);
    }

    pub fn end(&self, ended: anyhow::Result<()>) {
        if let Err(error) = ended {
            self.world.log(&format!("the run can't end: {error:#}"));
        }
        if let Err(error) = self.reopen() {
            self.world.log(&format!("opening Mozaic again: {error:#}"));
        }
    }

    pub fn write(&mut self, step: Step) -> anyhow::Result<()> {
        self.world.reaches(&format!("before {}", step.name()));
        self.update.step = step;
        self.save()?;
        self.world.log(&format!(
            "{} to {}: {}",
            self.update.from,
            self.update.to,
            step.name()
        ));
        self.world.reaches(&step.name());
        Ok(())
    }

    fn save(&self) -> anyhow::Result<()> {
        runs::write_update(&self.world, &self.update)
    }

    fn up_to_the_exchange(&mut self, stopped_daemon: &mut bool) -> anyhow::Result<()> {
        self.close_windows()?;
        self.take_over_data(stopped_daemon)?;
        self.write(Step::BackingUp)?;
        let undo = runs::start_undo(&self.world)?;
        databases::save(&self.world, &undo)?;
        self.write(Step::Swapping)?;
        exchange(&self.update.source.app(&self.world), &self.world.app)
    }

    fn close_windows(&mut self) -> anyhow::Result<()> {
        let windows = processes::windows(&self.world)?.yours;
        if !windows.is_empty() && !self.update.reopen {
            self.update.reopen = true;
            self.save()?;
        }
        for window in &windows {
            end(*window, libc::SIGTERM)?;
        }
        if !are_gone(&windows, self.world.limits.window) {
            return Err(Problem::other("Mozaic's window didn't close.").into());
        }
        Ok(())
    }

    fn take_over_data(&mut self, stopped_daemon: &mut bool) -> anyhow::Result<()> {
        let didnt_stop = || Problem::other("Mozaic's daemon didn't stop.");
        let deadline = Instant::now() + self.world.limits.stop;
        loop {
            let found = daemon::holder(&self.world)?;
            let asked = found.map(|holder| (holder.origin, daemon::says(&self.world)));
            daemon::may_be_stopped(asked, &self.update.from)?;
            if let Some(holder) = found {
                end(holder.process, libc::SIGTERM)?;
                let left = deadline.saturating_duration_since(Instant::now());
                if !are_gone(&[holder.process], left) {
                    return Err(didnt_stop().into());
                }
                *stopped_daemon = true;
            }
            self.daemon_lock = daemon::take_lock(&self.world)?;
            if self.daemon_lock.is_some() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(didnt_stop().into());
            }
            std::thread::sleep(self.world.limits.looks);
        }
    }

    fn not_applied(&mut self, error: &anyhow::Error, stopped_daemon: bool) -> anyhow::Result<()> {
        let why = self.reason(error);
        self.daemon_lock = None;
        if stopped_daemon && let Err(error) = daemon::start(&self.world) {
            self.world.log(&format!("{error:#}"));
        }
        runs::remove_undo(&self.world)?;
        runs::finish(
            &self.world,
            &self.update,
            Ending::NotApplied,
            Some(why),
            None,
        )
    }

    pub fn after_the_exchange(&mut self) -> anyhow::Result<()> {
        self.world.reaches("exchanged");
        let works = self
            .finish_the_swap()
            .and_then(|()| checking::check(&self.world, &self.world.app, &self.update.to))
            .and_then(|()| self.write(Step::Starting));
        self.unless_it_fails(works, Self::start_new)
    }

    fn unless_it_fails(
        &mut self,
        works: anyhow::Result<()>,
        next: impl FnOnce(&mut Self) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        match works {
            Ok(()) => next(self),
            Err(error) => rollback::roll_back(self, &error),
        }
    }

    fn finish_the_swap(&mut self) -> anyhow::Result<()> {
        state::forget_staged(&self.world)?;
        self.world.reaches("unstaged");
        let old = self.update.source.app(&self.world);
        if old.exists() {
            fs::rename(&old, runs::undo_app(&self.world))
                .context("moving the old app into undo")?;
        }
        match self.update.source.clone() {
            Source::Staged => Ok(()),
            Source::Kept { kept } => self.replace_data(&kept),
        }
    }

    fn replace_data(&mut self, kept: &str) -> anyhow::Result<()> {
        if self.daemon_lock.is_none() {
            return Err(Problem::other(ANOTHER_STARTED).into());
        }
        if !self.update.replaces_data {
            databases::save(&self.world, &runs::undo(&self.world))?;
            self.world.reaches("saved again");
            self.update.replaces_data = true;
            self.save()?;
        }
        databases::put_in_place(&self.world, &runs::kept_version(&self.world, kept))?;
        self.world.reaches("data in place");
        Ok(())
    }

    pub fn start_new(&mut self) -> anyhow::Result<()> {
        self.daemon_lock = None;
        let (world, earlier) = (self.world.clone(), self.update.daemon);
        let (to, name) = (self.update.to.clone(), self.update.name_of_new());
        let mut until_now = self.update.only_turned_away;
        let answers = start_and_wait(&world, Goal::Version(&to, &name), earlier, |event| {
            match event {
                Event::MayTouchData => {
                    until_now = self.update.only_turned_away;
                    self.update.only_turned_away = false;
                }
                Event::Started(daemon) => self.update.daemon = daemon,
                Event::TurnedAway => self.update.only_turned_away = until_now,
            }
            self.save()?;
            if self.update.daemon.is_some() {
                self.world.reaches("recorded");
            }
            Ok(())
        });
        let works = answers
            .and_then(|()| self.write(Step::Answered))
            .and_then(|()| self.check_health());
        self.unless_it_fails(works, Self::succeeded)
    }

    fn check_health(&self) -> anyhow::Result<()> {
        let deadline = Instant::now() + self.world.limits.health;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let mut health = std::process::Command::new(self.world.program("mozaic"));
            with_own_environment(&self.world, &mut health);
            let said = ran_within(health.arg("health"), left)?;
            let said = said.map(|output| text(&output.stdout)).unwrap_or_default();
            if said.starts_with("writer ok") {
                return Ok(());
            }
            if Instant::now() >= deadline {
                self.world.log(&format!("mozaic health says: {said}"));
                let name = self.update.name_of_new();
                return Err(Problem::other(format!("{name} couldn't write its data.")).into());
            }
            std::thread::sleep(self.world.limits.looks);
        }
    }

    pub fn succeeded(&mut self) -> anyhow::Result<()> {
        match self.update.source.clone() {
            Source::Staged => self.applied(),
            Source::Kept { kept } => self.went_back(&kept),
        }
    }

    fn went_back(&self, kept: &str) -> anyhow::Result<()> {
        let (world, from) = (&self.world, &self.update.from);
        if runs::has_undo(world) {
            runs::keep_undo(world, Maker::GoBack, Some(from))?;
        }
        world.reaches("kept");
        state::skip(world, Skip::of(from, Why::WentBack))?;
        if let Err(error) = runs::forget(world, kept) {
            world.log(&format!("deleting {kept}, which is in use now: {error:#}"));
        }
        world.reaches("forgotten");
        runs::finish(world, &self.update, Ending::WentBack, None, None)
    }

    fn applied(&self) -> anyhow::Result<()> {
        if let Err(error) = self.keep_the_old_one() {
            self.world
                .log(&format!("keeping {}: {error:#}", self.update.from));
        }
        self.world.reaches("kept");
        runs::finish(&self.world, &self.update, Ending::Applied, None, None)
    }

    fn keep_the_old_one(&self) -> anyhow::Result<()> {
        state::unstage(&self.world)?;
        if runs::has_undo(&self.world) {
            runs::forget_kept_by_updates(&self.world)?;
            self.world.reaches("forgotten");
            runs::keep_undo(&self.world, Maker::Update, Some(&self.update.from))?;
        }
        Ok(())
    }

    pub fn reason(&self, error: &anyhow::Error) -> String {
        self.world.log(&format!("{error:#}"));
        Problem::of(error, &self.world.log_file()).sentence
    }

    fn reopen(&self) -> anyhow::Result<()> {
        if !self.update.reopen || !processes::windows(&self.world)?.yours.is_empty() {
            return Ok(());
        }
        let opened = ran(&mut environment::reopening(&self.world))?;
        anyhow::ensure!(opened.status.success(), "{}", text(&opened.stderr));
        Ok(())
    }
}
