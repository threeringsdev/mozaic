use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Context;
use semver::Version;
use serde::{Deserialize, Serialize};

pub const PROGRAMS: &str = "Contents/Resources/sdk/target/release";

const IDENTITY: &str = include_str!("../../../app/packaging/release.json");
const HELPER: &str = "mozaic-update";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Identity {
    bundle_id: String,
    team_id: String,
    repository: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Folders {
    pub data: PathBuf,
    pub config: PathBuf,
    pub cache: PathBuf,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Limits {
    pub look: Duration,
    pub stall: Duration,
    pub lock: Duration,
    pub check: Duration,
    pub quiet: Duration,
    pub says: Duration,
    pub window: Duration,
    pub stop: Duration,
    pub copy: Duration,
    pub start: Duration,
    pub again: Duration,
    pub looks: Duration,
    pub health: Duration,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct World {
    pub app: PathBuf,
    pub repository: String,
    pub api: String,
    pub protocols: String,
    pub requirement: String,
    pub helper_requirement: String,
    pub home: PathBuf,
    pub folders: Folders,
    pub reopens_with: PathBuf,
    pub free_space: u64,
    pub limits: Limits,
    pub fixed_time: Option<u64>,
    pub interrupted: Option<Interruption>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Interruption {
    pub at: String,
    pub signal: i32,
}

impl Folders {
    pub fn under(home: &Path) -> Self {
        Folders {
            data: home.join("Library/Application Support/Mozaic"),
            config: home.join(".config/mozaic"),
            cache: home.join("Library/Caches/Mozaic"),
        }
    }
}

impl World {
    pub fn shipped(app: Option<PathBuf>) -> anyhow::Result<Self> {
        let app = app.map_or_else(app_around_this_program, Ok)?;
        let home = std::env::home_dir().context("HOME isn't set")?;
        Ok(Self::of(serde_json::from_str(IDENTITY)?, app, home))
    }

    fn of(identity: Identity, app: PathBuf, home: PathBuf) -> Self {
        let Identity {
            bundle_id,
            team_id,
            repository,
        } = identity;
        let signer = signed_by(&team_id);
        World {
            app,
            repository: format!("https://github.com/{repository}"),
            api: format!("https://api.github.com/repos/{repository}"),
            protocols: "=https".to_owned(),
            requirement: format!("identifier \"{bundle_id}\" and {signer} and notarized"),
            helper_requirement: signer,
            folders: Folders::under(&home),
            home,
            reopens_with: "/usr/bin/open".into(),
            free_space: 2_000_000_000,
            limits: Limits {
                look: Duration::from_secs(30),
                stall: Duration::from_secs(60),
                lock: Duration::from_secs(2),
                check: Duration::from_secs(60),
                quiet: Duration::from_secs(10),
                says: Duration::from_secs(3),
                window: Duration::from_secs(20),
                stop: Duration::from_secs(30),
                copy: Duration::from_secs(120),
                start: Duration::from_secs(180),
                again: Duration::from_secs(2),
                looks: Duration::from_millis(100),
                health: Duration::from_secs(30),
            },
            fixed_time: None,
            interrupted: None,
        }
    }

    pub fn page(&self, version: &Version) -> String {
        format!("{}/releases/tag/v{version}", self.repository)
    }

    pub fn log_file(&self) -> PathBuf {
        self.home.join("Library/Logs/Mozaic/update.log")
    }

    pub fn log(&self, said: &str) {
        let line = format!("{} {}\n", utc(self.now()), said.trim());
        let appended = self
            .open_log()
            .and_then(|mut log| log.write_all(line.as_bytes()));
        drop(appended);
    }

    pub fn open_log(&self) -> std::io::Result<File> {
        appending_to(&self.log_file())
    }

    pub fn program(&self, name: &str) -> PathBuf {
        self.app.join(PROGRAMS).join(name)
    }

    pub fn reaches(&self, place: &str) {
        if let Some(Interruption { at, signal }) = &self.interrupted
            && at == place
        {
            unsafe { libc::kill(libc::getpid(), *signal) };
        }
    }

    pub fn now(&self) -> u64 {
        self.fixed_time.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_secs())
        })
    }
}

fn signed_by(team: &str) -> String {
    format!(
        "anchor apple generic \
         and certificate 1[field.1.2.840.113635.100.6.2.6] exists \
         and certificate leaf[field.1.2.840.113635.100.6.1.13] exists \
         and certificate leaf[subject.OU] = \"{team}\""
    )
}

fn app_around_this_program() -> anyhow::Result<PathBuf> {
    let program = std::env::current_exe()
        .and_then(fs::canonicalize)
        .context("finding the helper's own path")?;
    app_holding(&program).with_context(|| format!("{} isn't inside an app", program.display()))
}

fn app_holding(program: &Path) -> Option<PathBuf> {
    let app = program.ancestors().nth(6)?;
    let holds = app.extension()? == "app" && app.join(PROGRAMS).join(HELPER) == program;
    holds.then(|| app.to_owned())
}

pub fn appending_to(log: &Path) -> std::io::Result<File> {
    log.parent().map_or(Ok(()), fs::create_dir_all)?;
    File::options().create(true).append(true).open(log)
}

fn utc(seconds: u64) -> String {
    let (days, second) = (seconds / 86_400, seconds % 86_400);
    let shifted = days + 719_468;
    let era = shifted / 146_097;
    let of_era = shifted % 146_097;
    let year_of_era = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let from_march = (5 * of_year + 2) / 153;
    let day = of_year - (153 * from_march + 2) / 5 + 1;
    let month = (from_march + 2) % 12 + 1;
    let year = era * 400 + year_of_era + u64::from(month <= 2);
    let (hour, minute, second) = (second / 3_600, second / 60 % 60, second % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

#[cfg(test)]
impl World {
    pub fn for_tests() -> Self {
        Self::of(
            serde_json::from_str(IDENTITY).unwrap(),
            "/Applications/Mozaic.app".into(),
            "/Users/you".into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_has_to_pass_the_requirement_a_release_is_checked_with() {
        let released = include_str!("../../../app/test/fixtures/requirement.txt");
        assert_eq!(World::for_tests().requirement, released.trim_end());
    }

    #[test]
    fn it_only_asks_our_repository_over_https() {
        let world = World::for_tests();
        assert_eq!(world.protocols, "=https");
        assert_eq!(world.repository, "https://github.com/threeringsdev/mozaic");
        assert_eq!(
            world.api,
            "https://api.github.com/repos/threeringsdev/mozaic"
        );
    }

    #[test]
    fn it_finds_the_app_it_is_in() {
        let app = Path::new("/Applications/Mozaic.app");
        let found = |program: PathBuf| app_holding(&program);
        assert_eq!(found(app.join(PROGRAMS).join(HELPER)).as_deref(), Some(app));
        assert_eq!(found("/repo/target/release/mozaic-update".into()), None);
        assert_eq!(found(Path::new("/a/b").join(PROGRAMS).join(HELPER)), None);
    }

    #[test]
    fn the_log_says_the_time_in_utc() {
        assert_eq!(utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(utc(951_782_399), "2000-02-28T23:59:59Z");
        assert_eq!(utc(1_709_210_096), "2024-02-29T12:34:56Z");
        assert_eq!(utc(1_798_761_600), "2027-01-01T00:00:00Z");
    }
}
