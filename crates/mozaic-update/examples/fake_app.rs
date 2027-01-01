use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use anyhow::Context;
use serde::Deserialize;

const ALREADY_RUNNING: u8 = 75;
const LONGEST: Duration = Duration::from_secs(60);

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Acts {
    after_ms: u64,
    exits: Option<u8>,
    never_answers: bool,
    ignores_sigterm: bool,
    says: Option<String>,
    writer: Option<String>,
    adds: Option<String>,
    claudes: Claudes,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Claudes {
    after_ms: u64,
    exits: u8,
    says: String,
    complains: String,
}

fn main() -> anyhow::Result<ExitCode> {
    let program = std::env::current_exe()?;
    let name = program
        .file_name()
        .and_then(|name| name.to_str())
        .context("this program has no name")?;
    let home = PathBuf::from(std::env::var_os("HOME").context("HOME isn't set")?);
    let version = version_of(&program)?;
    let acts = acts_of(&home, &version, name)?;
    if acts.ignores_sigterm {
        unsafe { libc::signal(libc::SIGTERM, libc::SIG_IGN) };
    }
    std::thread::sleep(Duration::from_millis(acts.after_ms));
    let data = std::env::var_os("MOZAIC_DATA_DIR").map_or_else(
        || home.join("Library/Application Support/Mozaic"),
        PathBuf::from,
    );
    let config = std::env::var_os("MOZAIC_CONFIG_DIR")
        .map_or_else(|| home.join(".config/mozaic"), PathBuf::from);
    match name {
        "mozaicd" => daemon(&data, &config, &version, &acts),
        "mozaic" if std::env::args().nth(1).as_deref() == Some("claudes") => {
            Ok(claudes(&acts.claudes))
        }
        "mozaic" => health(&data, &acts),
        _ => {
            std::fs::write(home.join("window"), std::process::id().to_string())?;
            std::thread::sleep(LONGEST);
            Ok(ExitCode::SUCCESS)
        }
    }
}

fn version_of(program: &Path) -> anyhow::Result<String> {
    let app = program
        .ancestors()
        .find(|folder| folder.extension().is_some_and(|ending| ending == "app"))
        .context("this program isn't in an app")?;
    let info = std::fs::read_to_string(app.join("Contents/Info.plist"))?;
    info.split_once("<key>CFBundleShortVersionString</key>")
        .and_then(|(_, rest)| rest.split_once("<string>"))
        .and_then(|(_, rest)| rest.split_once("</string>"))
        .map(|(version, _)| version.to_owned())
        .context("the app has no version")
}

fn acts_of(home: &Path, version: &str, name: &str) -> anyhow::Result<Acts> {
    let Ok(text) = std::fs::read(home.join(format!("fake-{version}.json"))) else {
        return Ok(Acts::default());
    };
    let mut programs: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&text)?;
    Ok(programs
        .remove(name)
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default())
}

fn daemon(data: &Path, config: &Path, version: &str, acts: &Acts) -> anyhow::Result<ExitCode> {
    let names: Vec<String> = std::env::vars().map(|(name, _)| name).collect();
    println!("mozaicd {version} has {}", names.join(" "));
    std::fs::create_dir_all(data)?;
    let lock = appending(&data.join("daemon.lock"))?;
    if lock.try_lock().is_err() {
        return Ok(ExitCode::from(ALREADY_RUNNING));
    }
    if let Some(line) = &acts.adds {
        std::fs::create_dir_all(config)?;
        for file in ["log.sqlite", "log.sqlite-wal", "content.sqlite"] {
            writeln!(appending(&data.join(file))?, "{line}")?;
        }
        writeln!(appending(&config.join("settings.toml"))?, "# {line}")?;
    }
    if let Some(code) = acts.exits {
        return Ok(ExitCode::from(code));
    }
    if acts.never_answers {
        std::thread::sleep(LONGEST);
        return Ok(ExitCode::SUCCESS);
    }
    let socket = data.join("mozaicd.sock");
    drop(std::fs::remove_file(&socket));
    let listener = UnixListener::bind(&socket)?;
    std::thread::spawn(move || {
        std::thread::sleep(LONGEST);
        std::process::exit(0);
    });
    let says = acts.says.as_deref().unwrap_or(version);
    for client in listener.incoming() {
        drop(upgrade(client?, says));
    }
    Ok(ExitCode::SUCCESS)
}

fn appending(path: &Path) -> std::io::Result<File> {
    File::options().create(true).append(true).open(path)
}

fn upgrade(mut client: UnixStream, says: &str) -> std::io::Result<()> {
    let asked = BufReader::new(client.try_clone()?);
    for line in asked.lines() {
        if line?.is_empty() {
            break;
        }
    }
    write!(
        client,
        "HTTP/1.1 101 Switching Protocols\r\nconnection: Upgrade\r\nupgrade: websocket\r\nx-mozaic-version: {says}\r\n\r\n"
    )
}

fn health(data: &Path, acts: &Acts) -> anyhow::Result<ExitCode> {
    if UnixStream::connect(data.join("mozaicd.sock")).is_err() {
        eprintln!("no daemon is running");
        return Ok(ExitCode::FAILURE);
    }
    let writer = acts.writer.as_deref().unwrap_or("ok");
    println!("writer {writer}, last seq 0, fold memory 0 bytes");
    Ok(ExitCode::SUCCESS)
}

fn claudes(acts: &Claudes) -> ExitCode {
    std::thread::sleep(Duration::from_millis(acts.after_ms));
    print!("{}", acts.says);
    eprint!("{}", acts.complains);
    ExitCode::from(acts.exits)
}
