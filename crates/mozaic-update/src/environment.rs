use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Command;

use crate::world::{Folders, World};

const PASSED_ON: [&str; 6] = [
    "USER",
    "LOGNAME",
    "SHELL",
    "TMPDIR",
    "LANG",
    "SSH_AUTH_SOCK",
];
const SYSTEM_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

pub fn with_own_environment(world: &World, command: &mut Command) {
    command
        .env_clear()
        .envs(basic(world, |name| std::env::var_os(name)))
        .envs(folders(world));
}

pub fn reopening(world: &World) -> Command {
    let mut command = Command::new(&world.reopens_with);
    command
        .env_clear()
        .envs(basic(world, |name| std::env::var_os(name)))
        .args(reopening_arguments(world));
    command
}

fn basic(world: &World, given: impl Fn(&str) -> Option<OsString>) -> Vec<(&'static str, OsString)> {
    let passed_on = PASSED_ON
        .into_iter()
        .filter_map(|name| Some((name, given(name)?)));
    [
        ("HOME", world.home.clone().into_os_string()),
        ("PATH", SYSTEM_PATH.into()),
    ]
    .into_iter()
    .chain(passed_on)
    .collect()
}

fn folders(world: &World) -> Vec<(&'static str, PathBuf)> {
    let (named, usual) = (&world.folders, Folders::under(&world.home));
    let other_data = named.data != usual.data;
    [
        ("MOZAIC_DATA_DIR", &named.data, other_data),
        (
            "MOZAIC_CONFIG_DIR",
            &named.config,
            named.config != usual.config,
        ),
        (
            "MOZAIC_CACHE_DIR",
            &named.cache,
            other_data || named.cache != usual.cache,
        ),
    ]
    .into_iter()
    .filter(|(.., differs)| *differs)
    .map(|(name, folder, _)| (name, folder.clone()))
    .collect()
}

fn reopening_arguments(world: &World) -> Vec<OsString> {
    let mut arguments = Vec::new();
    for (name, folder) in folders(world) {
        let mut pair = OsString::from(format!("{name}="));
        pair.push(folder);
        arguments.extend(["--env".into(), pair]);
    }
    arguments.push(world.app.clone().into_os_string());
    arguments
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world(folders: Option<Folders>) -> World {
        let mut world = World::for_tests();
        world.folders = folders.unwrap_or(world.folders);
        world
    }

    fn elsewhere() -> Folders {
        Folders {
            data: "/d a".into(),
            config: "/c".into(),
            cache: "/d a/cache".into(),
        }
    }

    #[test]
    fn a_daemon_gets_nothing_else_from_the_program_that_started_the_helper() {
        let given = |name: &str| match name {
            "USER" | "LANG" | "MOZAIC_TERMINAL" | "PATH" | "HOME" => Some(name.into()),
            _ => None,
        };
        assert_eq!(
            basic(&world(None), given),
            [
                ("HOME", OsString::from("/Users/you")),
                ("PATH", SYSTEM_PATH.into()),
                ("USER", "USER".into()),
                ("LANG", "LANG".into()),
            ]
        );
    }

    #[test]
    fn a_folder_is_named_only_when_mozaic_wouldnt_pick_it_itself() {
        assert_eq!(folders(&world(None)), []);
        let names = |folders: Vec<(&'static str, PathBuf)>| -> Vec<&str> {
            folders.into_iter().map(|(name, _)| name).collect()
        };
        assert_eq!(
            names(folders(&world(Some(elsewhere())))),
            ["MOZAIC_DATA_DIR", "MOZAIC_CONFIG_DIR", "MOZAIC_CACHE_DIR"]
        );
        let usual = Folders::under("/Users/you".as_ref());
        let other_data = Folders {
            data: "/d".into(),
            ..usual.clone()
        };
        assert_eq!(
            names(folders(&world(Some(other_data)))),
            ["MOZAIC_DATA_DIR", "MOZAIC_CACHE_DIR"]
        );
        let other_config = Folders {
            config: "/c".into(),
            ..usual
        };
        assert_eq!(
            names(folders(&world(Some(other_config)))),
            ["MOZAIC_CONFIG_DIR"]
        );
    }

    #[test]
    fn mozaic_opens_again_with_the_folders_it_had() {
        assert_eq!(
            reopening_arguments(&world(None)),
            ["/Applications/Mozaic.app"]
        );
        assert_eq!(
            reopening_arguments(&world(Some(elsewhere()))),
            [
                "--env",
                "MOZAIC_DATA_DIR=/d a",
                "--env",
                "MOZAIC_CONFIG_DIR=/c",
                "--env",
                "MOZAIC_CACHE_DIR=/d a/cache",
                "/Applications/Mozaic.app",
            ]
        );
    }
}
