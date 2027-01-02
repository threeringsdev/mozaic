use semver::Version;
use serde::Serialize;

use crate::checking;
use crate::releases::is_higher;
use crate::runs::{self, Ending, Outcome};
use crate::settings::Settings;
use crate::state::{self, Found};
use crate::world::World;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Do {
    Open,
    Apply,
    Wait,
    Resume,
}

#[derive(Serialize)]
pub struct Next {
    #[serde(rename = "do")]
    what: Do,
}

pub fn next(world: &World) -> anyhow::Result<Next> {
    let what = if runs::update_file(world).exists() {
        during_a_run(state::is_updating(world))
    } else {
        opening(
            world,
            state::staged(world).as_ref(),
            &checking::version_of(&world.app)?,
        )
    };
    Ok(Next { what })
}

pub fn installs_by_itself(world: &World, staged: Option<&Version>, installed: &Version) -> bool {
    opening(world, staged, installed) == Do::Apply
}

fn opening(world: &World, staged: Option<&Version>, installed: &Version) -> Do {
    between_runs(
        staged.filter(|staged| Settings::read(world).allow(staged)),
        installed,
        &runs::outcome(world),
        state::has_unreadable_skips(world),
    )
}

fn during_a_run(goes_on: bool) -> Do {
    if goes_on { Do::Wait } else { Do::Resume }
}

fn between_runs(
    staged: Option<&Version>,
    installed: &Version,
    last: &Found<Outcome>,
    skips_unreadable: bool,
) -> Do {
    let installs = staged.is_some_and(|staged| {
        is_higher(staged, installed) && !skips_unreadable && !has_failed(staged, last)
    });
    if installs { Do::Apply } else { Do::Open }
}

fn has_failed(staged: &Version, last: &Found<Outcome>) -> bool {
    match last {
        Found::Nothing => false,
        Found::Unreadable => true,
        Found::Read(outcome) => match outcome.kind {
            Ending::Applied | Ending::WentBack => false,
            Ending::NotApplied | Ending::RolledBack | Ending::RollbackIncomplete => {
                outcome.to.as_ref().is_none_or(|to| to == staged)
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::Run;

    fn version(text: &str) -> Version {
        text.parse().unwrap()
    }

    fn ended(kind: Ending, to: Option<&str>) -> Found<Outcome> {
        Found::Read(Outcome {
            id: "1".to_owned(),
            run: Run::Apply,
            kind,
            from: None,
            to: to.map(version),
            why: None,
            kept: None,
            at: 1,
        })
    }

    fn with(staged: Option<&str>, last: &Found<Outcome>, skips_unreadable: bool) -> Do {
        let staged = staged.map(version);
        between_runs(staged.as_ref(), &version("0.2.1"), last, skips_unreadable)
    }

    #[test]
    fn a_window_waits_for_a_run_and_finishes_one_that_was_cut_off() {
        assert_eq!(during_a_run(true), Do::Wait);
        assert_eq!(during_a_run(false), Do::Resume);
    }

    #[test]
    fn a_staged_version_is_installed_when_it_is_higher() {
        for (staged, what) in [
            (None, Do::Open),
            (Some("0.2.0"), Do::Open),
            (Some("0.2.1"), Do::Open),
            (Some("0.2.2-rc.1"), Do::Apply),
            (Some("0.2.2"), Do::Apply),
        ] {
            assert_eq!(with(staged, &Found::Nothing, false), what, "{staged:?}");
        }
    }

    #[test]
    fn a_version_that_failed_isnt_installed_again_by_itself() {
        for (kind, what) in [
            (Ending::Applied, Do::Apply),
            (Ending::WentBack, Do::Apply),
            (Ending::NotApplied, Do::Open),
            (Ending::RolledBack, Do::Open),
            (Ending::RollbackIncomplete, Do::Open),
        ] {
            let last = ended(kind, Some("0.2.2"));
            assert_eq!(with(Some("0.2.2"), &last, false), what, "{kind:?}");
            assert_eq!(with(Some("0.2.3"), &last, false), Do::Apply, "{kind:?}");
        }
        let unnamed = ended(Ending::RollbackIncomplete, None);
        assert_eq!(with(Some("0.2.2"), &unnamed, false), Do::Open);
    }

    #[test]
    fn nothing_is_installed_by_itself_when_a_file_cant_be_read() {
        let (staged, none) = (Some("0.2.2"), Found::Nothing);
        assert_eq!(with(staged, &Found::Unreadable, false), Do::Open);
        assert_eq!(with(staged, &none, true), Do::Open);
    }
}
