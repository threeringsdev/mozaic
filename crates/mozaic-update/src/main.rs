use std::process::ExitCode;

use mozaic_update::World;

fn main() -> ExitCode {
    mozaic_update::run(std::env::args().skip(1), World::shipped)
}
