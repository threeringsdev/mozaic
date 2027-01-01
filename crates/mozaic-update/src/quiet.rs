use std::process::Command;

use crate::environment::with_own_environment;
use crate::tools::{ran_within, text};
use crate::world::World;

const AGENT_ISNT_LOADED: &str = "no extension adds `mozaic claudes`";

pub fn is_quiet(world: &World) -> anyhow::Result<bool> {
    let mut claudes = Command::new(world.program("mozaic"));
    with_own_environment(world, &mut claudes);
    let output = ran_within(claudes.arg("claudes"), world.limits.quiet)?;
    Ok(output.is_some_and(|output| {
        says_quiet(
            output.status.code(),
            &text(&output.stdout),
            &text(&output.stderr),
        )
    }))
}

fn says_quiet(code: Option<i32>, said: &str, complained: &str) -> bool {
    match code {
        Some(0) => true,
        Some(1) => said.is_empty() && complained.contains(AGENT_ISNT_LOADED),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_daemon_that_says_so_or_has_no_agent_is_quiet() {
        let missing = "Error: no extension adds `mozaic claudes`\nusage: mozaic stop";
        for (code, said, complained, quiet) in [
            (Some(0), "", "", true),
            (Some(0), "nobody is working", "", true),
            (Some(1), "", missing, true),
            (Some(1), "one is working", "", false),
            (Some(1), "one is working", missing, false),
            (Some(1), "", "Error: mozaicd closed the connection", false),
            (Some(2), "", missing, false),
            (None, "", "", false),
        ] {
            assert_eq!(
                says_quiet(code, said, complained),
                quiet,
                "{code:?} {said} {complained}"
            );
        }
    }

    #[test]
    fn the_sentence_for_a_missing_agent_is_the_one_mozaic_prints() {
        let printed = include_str!("../../mozaicd/src/bin/mozaic/main.rs");
        let sentence = AGENT_ISNT_LOADED.replace("claudes", "{name}");
        assert!(printed.contains(&format!("bail!(\"{sentence}\\n")));
    }
}
