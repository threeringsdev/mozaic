use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use anyhow::Context;
use sha2::{Digest, Sha256};

use crate::problem::Problem;
use crate::releases::Zip;
use crate::state::{self, APP};
use crate::tools::{ran, text, tool};
use crate::world::World;

const ATTRIBUTES: &str = "__MACOSX";

pub fn unpack(world: &World, file: &Path, zip: &Zip, into: &Path) -> anyhow::Result<PathBuf> {
    check_bytes(world, file, zip)?;
    check_names(world, file)?;
    state::remove(into)?;
    fs::create_dir(into).with_context(|| format!("making {}", into.display()))?;
    let output = ran(tool("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(file)
        .arg(into))?;
    if !output.status.success() {
        world.log(&text(&output.stderr));
        return Err(Problem::mismatch().into());
    }
    Ok(into.join(APP))
}

fn check_bytes(world: &World, file: &Path, zip: &Zip) -> anyhow::Result<()> {
    let mut content = File::open(file).with_context(|| format!("opening {}", file.display()))?;
    let mut digest = Sha256::new();
    let bytes = io::copy(&mut content, &mut digest)
        .with_context(|| format!("reading {}", file.display()))?;
    let sha256 = format!("{:x}", digest.finalize());
    if bytes == zip.bytes && sha256 == zip.sha256 {
        return Ok(());
    }
    world.log(&format!(
        "{} has {bytes} bytes and sha256 {sha256}, not {} and {}",
        zip.name, zip.bytes, zip.sha256
    ));
    Err(Problem::mismatch().into())
}

fn check_names(world: &World, file: &Path) -> anyhow::Result<()> {
    let output = ran(tool("/usr/bin/zipinfo").arg("-1").arg(file))?;
    if !output.status.success() {
        world.log(&text(&output.stdout));
        return Err(Problem::mismatch().into());
    }
    let names = String::from_utf8_lossy(&output.stdout);
    let Some(outside) = names.lines().find(|name| !is_in_the_app(name)) else {
        return Ok(());
    };
    world.log(&format!("the archive has {outside}, outside {APP}"));
    Err(Problem::mismatch().into())
}

fn is_in_the_app(name: &str) -> bool {
    let mut folders = name.split('/');
    let first = folders.next().unwrap_or_default();
    (first == APP || first == ATTRIBUTES) && folders.all(|folder| folder != "..")
}
