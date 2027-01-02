use std::fs;
use std::io::ErrorKind;

use semver::Version;
use toml::{Table, Value};

use crate::releases::Channel;
use crate::world::World;

const EXTENSION: &str = "mozaic:updater";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    check: bool,
    channel: Channel,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            check: true,
            channel: Channel::Stable,
        }
    }
}

impl Settings {
    pub fn read(world: &World) -> Self {
        let file = world.folders.config.join("settings.toml");
        let read = match fs::read_to_string(&file) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.to_string()),
            Ok(text) => Self::parse(&text).map_err(|error| error.message().to_owned()),
        };
        read.unwrap_or_else(|said| {
            world.log(&format!("{} can't be read: {said}", file.display()));
            Self::default()
        })
    }

    fn parse(text: &str) -> Result<Self, toml::de::Error> {
        let settings: Table = text.parse()?;
        let chosen = settings
            .get("extensions")
            .and_then(|extensions| extensions.get(EXTENSION));
        let Settings { check, channel } = Self::default();
        let said = |name: &str| chosen.and_then(|chosen| chosen.get(name));
        Ok(Settings {
            check: said("check").and_then(Value::as_bool).unwrap_or(check),
            channel: said("channel")
                .and_then(Value::as_str)
                .and_then(Channel::named)
                .unwrap_or(channel),
        })
    }

    pub fn allow(self, version: &Version) -> bool {
        self.check && (self.channel == Channel::Prerelease || version.pre.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chosen(settings: &str) -> Settings {
        Settings::parse(&format!("[extensions.\"mozaic:updater\"]\n{settings}")).unwrap()
    }

    #[test]
    fn what_you_didnt_choose_is_as_the_extension_ships_it() {
        let manifest = include_str!("../../../extensions/updater/mozaic.toml");
        let shipped: Table = manifest.parse().unwrap();
        let settings = format!("extensions.\"mozaic:updater\" = {}", shipped["settings"]);
        assert_eq!(Settings::parse(&settings).unwrap(), Settings::default());
        for text in [
            "",
            "[terminal]\nkeep-prompt-eol-mark = true",
            "[extensions.\"mozaic:agent\"]\ncheck = false",
            "extensions = 1",
        ] {
            assert_eq!(
                Settings::parse(text).unwrap(),
                Settings::default(),
                "{text}"
            );
        }
        for settings in ["", "check = \"off\"", "channel = \"nightly\""] {
            assert_eq!(chosen(settings), Settings::default(), "{settings}");
        }
        assert!(Settings::parse("check = ").is_err());
    }

    #[test]
    fn what_you_chose_is_read_one_setting_at_a_time() {
        let off = Settings {
            check: false,
            ..Settings::default()
        };
        assert_eq!(chosen("check = false"), off);
        assert_eq!(chosen("check = false\nchannel = \"nightly\""), off);
        let candidates = Settings {
            channel: Channel::Prerelease,
            ..Settings::default()
        };
        assert_eq!(chosen("channel = \"prerelease\""), candidates);
        let inline = "extensions.\"mozaic:updater\" = { check = false }";
        assert_eq!(Settings::parse(inline).unwrap(), off);
    }

    #[test]
    fn a_version_installs_by_itself_only_while_looking_is_on_and_in_your_channel() {
        for (check, channel, version, allowed) in [
            (true, Channel::Stable, "0.2.2", true),
            (true, Channel::Stable, "0.2.2-rc.1", false),
            (true, Channel::Prerelease, "0.2.2", true),
            (true, Channel::Prerelease, "0.2.2-rc.1", true),
            (false, Channel::Stable, "0.2.2", false),
            (false, Channel::Prerelease, "0.2.2-rc.1", false),
        ] {
            let settings = Settings { check, channel };
            let version = version.parse().unwrap();
            assert_eq!(settings.allow(&version), allowed, "{settings:?} {version}");
        }
    }
}
