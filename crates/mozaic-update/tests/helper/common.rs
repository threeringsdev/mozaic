use std::fs::{self, File};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use mozaic_update::{Folders, Limits, PROGRAMS, World};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

use crate::server::Server;

pub const LATEST: &str = "/mozaic/releases/latest/download/manifest.json";
pub const LISTED: &str = "/api/releases?per_page=20";
const VERSIONS: [&str; 3] = ["0.2.0", "0.2.1", "0.2.2"];
const IDENTIFIER: &str = "test.mozaic";
const SOON: Duration = Duration::from_secs(20);

pub struct Said {
    pub code: Option<i32>,
    pub json: Value,
}

pub struct Place {
    home: TempDir,
    pub server: Server,
    pub world: World,
}

impl Place {
    pub fn with(installed: &str) -> Self {
        let home = tempfile::Builder::new()
            .prefix("mz-")
            .tempdir_in("/tmp")
            .unwrap();
        let server = Server::start();
        let app = home.path().join("Applications/Mozaic.app");
        clone(&signed(&app_name(installed)), &app);
        let world = World {
            app,
            repository: format!("{}/mozaic", server.url),
            api: format!("{}/api", server.url),
            protocols: "=http".to_owned(),
            requirement: format!("identifier \"{IDENTIFIER}\""),
            helper_requirement: format!("identifier \"{IDENTIFIER}.helper\""),
            home: home.path().to_owned(),
            folders: Folders::under(home.path()),
            reopens_with: "/usr/bin/true".into(),
            free_space: 0,
            limits: Limits {
                look: SOON,
                stall: SOON,
                lock: Duration::from_millis(50),
                check: SOON,
                quiet: SOON,
                says: SOON,
                window: SOON,
                stop: SOON,
                copy: SOON,
                start: SOON,
                again: Duration::from_millis(50),
                health: SOON,
            },
            fixed_time: Some(0),
            ends_at: None,
        };
        Place {
            home,
            server,
            world,
        }
    }

    pub fn versions(&self) -> PathBuf {
        self.world.folders.data.join("versions")
    }

    pub fn home(&self) -> &Path {
        self.home.path()
    }

    pub fn starting(&self, args: &[&str]) -> Command {
        let world = self.home().join("world.json");
        fs::write(&world, serde_json::to_vec(&self.world).unwrap()).unwrap();
        let mut command = Command::new(signed("test_update"));
        command
            .args(args)
            .env("HOME", self.home())
            .env("TEST_UPDATE_WORLD", world)
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        command
    }

    pub fn update(&self, args: &[&str]) -> Said {
        said(self.starting(args).spawn().unwrap())
    }

    pub fn fetch(&self) -> Said {
        self.update(&["fetch"])
    }

    pub fn release(&self, version: &str) {
        self.release_as(version, fs::read(zipped(version)).unwrap());
    }

    pub fn release_as(&self, version: &str, zip: Vec<u8>) {
        let manifest = manifest(version, &zip);
        self.server.serve(&zip_path(version), zip);
        self.offer(version, &manifest);
    }

    pub fn offer(&self, version: &str, manifest: &Value) {
        let manifest = manifest.to_string().into_bytes();
        self.server.serve(LATEST, manifest.clone());
        self.server.serve(
            &format!("/mozaic/releases/download/v{version}/manifest.json"),
            manifest,
        );
    }

    pub fn downloads(&self, version: &str) -> usize {
        self.server.starts_asked_for(&zip_path(version)).len()
    }

    pub fn file(&self, name: &str) -> Value {
        serde_json::from_slice(&fs::read(self.versions().join(name)).unwrap()).unwrap()
    }

    pub fn write(&self, name: &str, text: &str) {
        let file = self.versions().join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    pub fn hold(&self, lock: &str) -> File {
        fs::create_dir_all(self.versions()).unwrap();
        let lock = File::create(self.versions().join(lock)).unwrap();
        lock.try_lock().unwrap();
        lock
    }

    pub fn log(&self) -> String {
        fs::read_to_string(self.home().join("Library/Logs/Mozaic/update.log")).unwrap_or_default()
    }

    pub fn downloading(&self) -> Vec<String> {
        names_in(&self.versions().join("download"))
    }

    pub fn install(&self, version: &str) {
        fs::remove_dir_all(&self.world.app).unwrap();
        clone(&signed(&app_name(version)), &self.world.app);
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let home = self.home().canonicalize().unwrap();
        let listed = Command::new("/bin/ps")
            .args(["-xww", "-o", "pid=,comm="])
            .output()
            .unwrap();
        for line in String::from_utf8_lossy(&listed.stdout).lines() {
            let (pid, program) = line.trim_start().split_once(' ').unwrap_or_default();
            let program = Path::new(program.trim());
            if program.starts_with(&home) || program.starts_with(self.home()) {
                drop(Command::new("/bin/kill").args(["-9", pid]).output());
            }
        }
    }
}

impl Said {
    pub fn is(&self, found: Option<&str>, staged: Option<&str>) {
        assert_eq!(self.json, json!({ "found": found, "staged": staged }));
        assert_eq!(self.code, Some(0));
    }

    pub fn refuses(&self, problem: &str, kind: &str) {
        assert_eq!(self.json, json!({ "problem": problem, "kind": kind }));
        assert_eq!(self.code, Some(1));
    }
}

pub fn said(child: Child) -> Said {
    let output = child.wait_with_output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(text.lines().count(), 1, "one line, not {text:?}");
    Said {
        code: output.status.code(),
        json: serde_json::from_str(&text).unwrap(),
    }
}

pub fn until(what: &str, mut holds: impl FnMut() -> bool) {
    let deadline = Instant::now() + SOON;
    while !holds() {
        assert!(Instant::now() < deadline, "{what} never happened");
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub fn names_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

pub fn zip_path(version: &str) -> String {
    format!("/mozaic/releases/download/v{version}/{}", zip_name(version))
}

pub fn manifest(version: &str, zip: &[u8]) -> Value {
    json!({
        "format": 1,
        "version": version,
        "commit": "ebc68aef",
        "minMacos": "13.0",
        "arch": "arm64",
        "zip": { "name": zip_name(version), "bytes": zip.len(), "sha256": sha256(zip) },
    })
}

pub fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn zipped(version: &str) -> PathBuf {
    signed(&zip_name(version))
}

pub fn app(version: &str) -> PathBuf {
    signed(&app_name(version))
}

pub fn clone(from: &Path, to: &Path) {
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    ran(Command::new("/bin/cp").arg("-cR").arg(from).arg(to));
}

pub fn sign(what: &Path, identifier: &str) {
    ran(Command::new("/usr/bin/codesign")
        .args(["--force", "--sign", "-", "--identifier", identifier])
        .arg(what));
}

pub fn zip(app: &Path, to: &Path) {
    ran(Command::new("/usr/bin/ditto")
        .args(["-c", "-k", "--sequesterRsrc", "--keepParent"])
        .arg(app)
        .arg(to));
}

fn zip_name(version: &str) -> String {
    format!("Mozaic-{version}-arm64.zip")
}

fn app_name(version: &str) -> String {
    format!("{version}/Mozaic.app")
}

fn example(name: &str) -> PathBuf {
    let test = std::env::current_exe().unwrap();
    let built = test.ancestors().nth(2).unwrap().join("examples").join(name);
    assert!(
        built.exists(),
        "{} is missing: run `cargo build -p mozaic-update --examples`, which --test leaves out",
        built.display()
    );
    built
}

fn stamp(program: &Path) -> String {
    let built = fs::metadata(program).unwrap();
    format!("{}.{}-{}", built.mtime(), built.mtime_nsec(), built.len())
}

fn signed(name: &str) -> PathBuf {
    let shared = Path::new(env!("CARGO_TARGET_TMPDIR"));
    fs::create_dir_all(shared).unwrap();
    let lock = File::create(shared.join("signing.lock")).unwrap();
    lock.lock().unwrap();
    let (fake_app, test_update) = (example("fake_app"), example("test_update"));
    let folder = format!("signed-{}-{}", stamp(&fake_app), stamp(&test_update));
    let kept = shared.join(&folder);
    if !kept.exists() {
        for stale in names_in(shared) {
            if stale.starts_with("signed-") {
                fs::remove_dir_all(shared.join(stale)).unwrap();
            }
        }
        let making = shared.join("signed-making");
        make_signed(&making, &fake_app, &test_update);
        fs::rename(making, &kept).unwrap();
    }
    kept.join(name)
}

fn make_signed(folder: &Path, fake_app: &Path, test_update: &Path) {
    let helper = folder.join("test_update");
    clone(test_update, &helper);
    sign(&helper, &format!("{IDENTIFIER}.helper"));
    for version in VERSIONS {
        let app = folder.join(app_name(version));
        make_app(&app, fake_app, version);
        sign(&app, IDENTIFIER);
        zip(&app, &folder.join(zip_name(version)));
    }
}

fn make_app(app: &Path, fake_app: &Path, version: &str) {
    for program in ["Contents/MacOS/Mozaic", "mozaicd", "mozaic"] {
        let place = if program.contains('/') {
            app.join(program)
        } else {
            app.join(PROGRAMS).join(program)
        };
        clone(fake_app, &place);
    }
    fs::write(app.join("Contents/Info.plist"), info(version)).unwrap();
    ran(Command::new("/usr/bin/xattr")
        .args(["-w", "test.mozaic.note", "kept beside the file in a zip"])
        .arg(app.join(PROGRAMS).join("mozaic")));
}

fn info(version: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>Mozaic</string>
  <key>CFBundleIdentifier</key><string>{IDENTIFIER}</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>{version}</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
</dict>
</plist>
"#
    )
}

fn ran(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}
