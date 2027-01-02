use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use mozaic_update::{Folders, Interruption, PROGRAMS};
use serde_json::{Value, json};

use crate::common::{Place, app, clone, names_in, said, until};

pub const DATA: [&str; 4] = [
    "log.sqlite",
    "log.sqlite-wal",
    "content.sqlite",
    "content.sqlite-shm",
];

pub type Files = BTreeMap<String, Vec<u8>>;

pub struct Running(pub Child);

impl Running {
    pub fn is_running(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        drop(self.0.kill());
        drop(self.0.wait());
    }
}

impl Place {
    pub fn ready(version: &str) -> Self {
        let mut place = Place::with("0.2.0");
        place.note_reopening();
        place.fill();
        place.release(version);
        place.fetch().is(Some(version), Some(version));
        place
    }

    pub fn updated() -> Self {
        let mut place = Place::with("0.2.1");
        place.note_reopening();
        place.fill();
        place.keeps("0.2.0-0", "update", "0.2.0");
        place.goes_on_after_the_update();
        place
    }

    pub fn goes_on_after_the_update(&mut self) {
        self.release("0.2.1");
        self.adds("since the update");
        self.world.fixed_time = Some(100);
    }

    pub fn keeps(&self, id: &str, made_by: &str, version: &str) {
        let kept = self.kept_folder(id);
        clone(&app(version), &kept.join("Mozaic.app"));
        for (name, bytes) in self.data() {
            fs::write(kept.join(name), bytes).unwrap();
        }
        let about = json!({
            "format": 1, "madeBy": made_by, "version": version, "bytes": 1, "at": 0,
        });
        self.write(&format!("kept/{id}/kept.json"), &about.to_string());
    }

    pub fn log_file(&self) -> u64 {
        let log = self.world.folders.data.join("log.sqlite");
        fs::metadata(log).unwrap().ino()
    }

    pub fn adds(&self, line: &str) {
        let Folders { data, config, .. } = &self.world.folders;
        for file in ["log.sqlite", "log.sqlite-wal", "content.sqlite"] {
            append(&data.join(file), &format!("{line}\n"));
        }
        append(&config.join("settings.toml"), &format!("# {line}\n"));
    }

    fn note_reopening(&mut self) {
        let script = self.home().join("reopens");
        fs::write(
            &script,
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"$HOME/reopened\"\n",
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        self.world.reopens_with = script;
    }

    fn fill(&self) {
        let (data, config) = (&self.world.folders.data, &self.world.folders.config);
        for folder in [data, config] {
            fs::create_dir_all(folder).unwrap();
        }
        for file in DATA {
            fs::write(data.join(file), format!("{file} of 0.2.0\n")).unwrap();
        }
        fs::write(config.join("settings.toml"), "theme = \"dusk\"\n").unwrap();
    }

    pub fn acts(&self, version: &str, acts: &Value) {
        let file = self.home().join(format!("fake-{version}.json"));
        fs::write(file, acts.to_string()).unwrap();
    }

    pub fn new_daemon(&self, acts: &Value) {
        self.acts("0.2.1", &json!({ "mozaicd": acts }));
    }

    pub fn program(&self, app: &Path, name: &str) -> Command {
        let mut command = Command::new(app.join(name));
        command
            .env_clear()
            .env("HOME", self.home())
            .stdout(Stdio::null());
        command
    }

    pub fn window(&self) -> Running {
        let window = started(self.program(&self.world.app, "Contents/MacOS/Mozaic"));
        let pid = window.0.id().to_string();
        let said = self.home().join("window");
        until("the window", || {
            fs::read_to_string(&said).is_ok_and(|said| said == pid)
        });
        window
    }

    pub fn daemon_of(&self, app: &Path) -> Running {
        let daemon = self.program(app, &format!("{PROGRAMS}/mozaicd"));
        started(daemon)
    }

    pub fn daemon(&self) -> Running {
        let daemon = self.daemon_of(&self.world.app);
        until("the daemon's answer", || self.daemon_says().is_some());
        daemon
    }

    pub fn checkout_daemon(&self) -> Command {
        let checkout = self.home().join("Checkout.app");
        let daemon = "target/debug/mozaicd";
        if !checkout.exists() {
            let built = app("0.2.0");
            clone(
                &built.join(PROGRAMS).join("mozaicd"),
                &checkout.join(daemon),
            );
            let info = fs::read_to_string(built.join("Contents/Info.plist")).unwrap();
            fs::create_dir(checkout.join("Contents")).unwrap();
            fs::write(
                checkout.join("Contents/Info.plist"),
                info.replace("0.2.0", "checkout"),
            )
            .unwrap();
        }
        self.program(&checkout, daemon)
    }

    pub fn processes(&self) -> Vec<(i32, PathBuf)> {
        let homes = [self.home().to_owned(), self.home().canonicalize().unwrap()];
        let listed = Command::new("/bin/ps")
            .args(["-xww", "-o", "pid=,comm="])
            .output()
            .unwrap();
        String::from_utf8_lossy(&listed.stdout)
            .lines()
            .filter_map(|line| line.trim_start().split_once(' '))
            .map(|(pid, program)| (pid.parse().unwrap(), PathBuf::from(program.trim())))
            .filter(|(_, program)| homes.iter().any(|home| program.starts_with(home)))
            .collect()
    }

    pub fn signal(&self, pid: i32, signal: i32) {
        assert!(pid > 1);
        unsafe { libc::kill(pid, signal) };
    }

    pub fn interrupted(&mut self, at: &str, signal: i32) {
        self.world.interrupted = Some(Interruption {
            at: at.to_owned(),
            signal,
        });
    }

    #[track_caller]
    pub fn is_cut_off(&self) {
        until("the run's end", || self.is_free("update.lock"));
    }

    pub fn paused(&self) -> Paused<'_> {
        let helpers = self.versions().join("helper").canonicalize().unwrap();
        let mut pid = 0;
        until("the pause", || {
            let running = self.processes();
            let helper = running.iter().find(|(_, program)| {
                program
                    .canonicalize()
                    .is_ok_and(|program| program.starts_with(&helpers))
            });
            pid = helper.map_or(0, |(pid, _)| *pid);
            pid != 0 && ps(pid, "stat").starts_with('T')
        });
        Paused { place: self, pid }
    }

    pub fn applies_while<T>(&mut self, happens: impl FnOnce(&Place) -> T) -> T {
        self.runs_while(&["apply", "--now"], "0.2.1", happens)
    }

    pub fn runs_while<T>(
        &mut self,
        args: &[&str],
        version: &str,
        happens: impl FnOnce(&Place) -> T,
    ) -> T {
        self.interrupted("quitting", libc::SIGSTOP);
        let run = self.starting(args).spawn().unwrap();
        until("the copy", || self.versions().join("helper").exists());
        let paused = self.paused();
        let happened = happens(self);
        paused.goes_on();
        assert_eq!(said(run).json, json!({ "started": version }));
        happened
    }

    pub fn checkout_is_turned_away(&self) {
        let code = self.checkout_daemon().status().unwrap().code();
        assert_eq!(code, Some(75));
    }

    pub fn checkout_has_the_data(&self) -> Running {
        let theirs = started(self.checkout_daemon());
        until("the checkout's answer", || {
            self.daemon_says().as_deref() == Some("checkout")
        });
        theirs
    }

    pub fn daemon_says(&self) -> Option<String> {
        let mut daemon = UnixStream::connect(self.world.folders.data.join("mozaicd.sock")).ok()?;
        daemon.write_all(b"GET / HTTP/1.1\r\n\r\n").ok()?;
        let mut said = String::new();
        daemon.read_to_string(&mut said).ok()?;
        let (_, version) = said.split_once("x-mozaic-version: ")?;
        Some(version.trim().to_owned())
    }

    pub fn data(&self) -> Files {
        files_of(&self.world.folders.data, &self.world.folders.config)
    }

    pub fn installed(&self) -> Files {
        files_in(&self.world.app)
    }

    pub fn is_free(&self, lock: &str) -> bool {
        File::open(self.versions().join(lock)).is_ok_and(|lock| lock.try_lock_shared().is_ok())
    }

    pub fn starts(&self, args: &[&str], version: &str) {
        let said = self.update(args);
        assert_eq!(said.json, json!({ "started": version }));
        assert_eq!(said.code, Some(0));
    }

    #[track_caller]
    pub fn ended(&self) -> Value {
        self.is_cut_off();
        self.file("outcome.json")
    }

    pub fn applies(&self) -> Value {
        self.starts(&["apply", "--now"], "0.2.1");
        self.ended()
    }

    pub fn step(&self) -> Option<String> {
        let update = fs::read(self.versions().join("update.json")).ok()?;
        let update: Value = serde_json::from_slice(&update).ok()?;
        Some(update["step"].as_str()?.to_owned())
    }

    pub fn daemons_started(&self, version: &str) -> usize {
        fs::read_to_string(self.home().join("Library/Logs/Mozaic/mozaicd.log"))
            .unwrap_or_default()
            .matches(&format!("mozaicd {version} has "))
            .count()
    }

    pub fn kept(&self) -> Vec<String> {
        names_in(&self.versions().join("kept"))
    }

    pub fn kept_folder(&self, id: &str) -> PathBuf {
        self.versions().join("kept").join(id)
    }

    pub fn reopened(&self) -> Vec<String> {
        fs::read_to_string(self.home().join("reopened"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    pub fn next(&self) -> String {
        let said = self.update(&["next"]);
        assert_eq!(said.code, Some(0));
        said.json["do"].as_str().unwrap().to_owned()
    }
}

pub struct Paused<'a> {
    place: &'a Place,
    pub pid: i32,
}

impl Paused<'_> {
    pub fn goes_on(self) {
        self.place.signal(self.pid, libc::SIGCONT);
    }
}

pub fn ps(pid: i32, what: &str) -> String {
    let found = Command::new("/bin/ps")
        .args(["-o", &format!("{what}="), "-p", &pid.to_string()])
        .output()
        .unwrap();
    String::from_utf8(found.stdout).unwrap().trim().to_owned()
}

pub fn started(mut command: Command) -> Running {
    Running(command.spawn().unwrap())
}

pub fn files_of(data: &Path, config: &Path) -> Files {
    let mut files: Files = files_in(data)
        .into_iter()
        .filter(|(name, _)| name.contains(".sqlite") && !name.contains('/'))
        .collect();
    files.extend(files_in(config).remove_entry("settings.toml"));
    files
}

pub fn files_in(folder: &Path) -> Files {
    let mut files = Files::new();
    for name in names_in(folder) {
        let path = folder.join(&name);
        if path.is_dir() {
            let inside = files_in(&path);
            files.extend(
                inside
                    .into_iter()
                    .map(|(file, bytes)| (format!("{name}/{file}"), bytes)),
            );
        } else if path.is_file() {
            files.insert(name, fs::read(path).unwrap());
        }
    }
    files
}

fn append(file: &Path, text: &str) {
    let mut file = File::options().append(true).open(file).unwrap();
    file.write_all(text.as_bytes()).unwrap();
}

pub fn with_line(data: &Files, line: &str) -> Files {
    let mut data = data.clone();
    for (name, bytes) in &mut data {
        match name.as_str() {
            "content.sqlite-shm" => {}
            "settings.toml" => bytes.extend(format!("# {line}\n").bytes()),
            _ => bytes.extend(format!("{line}\n").bytes()),
        }
    }
    data
}

pub fn flagged(file: &Path, flag: &str) {
    let done = Command::new("/usr/bin/chflags")
        .arg(flag)
        .arg(file)
        .status();
    assert!(done.unwrap().success());
}
