use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, ExitStatus};

use mozaic_update::PROGRAMS;
use serde_json::json;

use crate::common::{Place, sign, until};

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        drop(self.0.kill());
        drop(self.0.wait());
    }
}

fn program(place: &Place, name: &str) -> Command {
    let mut command = Command::new(place.world.app.join(PROGRAMS).join(name));
    command.env_clear().env("HOME", place.home());
    command
}

fn daemon(place: &Place) -> Running {
    Running(program(place, "mozaicd").spawn().unwrap())
}

fn ended(place: &Place) -> ExitStatus {
    program(place, "mozaicd").status().unwrap()
}

fn acts(place: &Place, version: &str, acts: serde_json::Value) {
    std::fs::write(
        place.home().join(format!("fake-{version}.json")),
        acts.to_string(),
    )
    .unwrap();
}

fn upgraded(place: &Place) -> String {
    let socket = place.world.folders.data.join("mozaicd.sock");
    until("the daemon's socket", || {
        UnixStream::connect(&socket).is_ok()
    });
    let mut client = UnixStream::connect(&socket).unwrap();
    client
        .write_all(b"GET / HTTP/1.1\r\nupgrade: websocket\r\n\r\n")
        .unwrap();
    let mut said = String::new();
    client.read_to_string(&mut said).unwrap();
    said
}

#[test]
fn the_stand_in_daemon_holds_the_lock_and_says_its_apps_version() {
    let place = Place::with("0.2.1");
    let _running = daemon(&place);
    assert!(upgraded(&place).contains("\r\nx-mozaic-version: 0.2.1\r\n"));
    assert_eq!(ended(&place).code(), Some(75));
    let health = program(&place, "mozaic").arg("health").output().unwrap();
    assert!(health.stdout.starts_with(b"writer ok, "));
}

#[test]
fn a_stand_in_acts_as_the_file_for_its_version_says() {
    let place = Place::with("0.2.1");
    acts(&place, "0.2.0", json!({ "mozaicd": { "exits": 1 } }));
    acts(
        &place,
        "0.2.1",
        json!({
            "mozaicd": { "says": "0.9.0", "adds": "a line" },
            "mozaic": { "writer": "stuck" },
        }),
    );
    let _running = daemon(&place);
    assert!(upgraded(&place).contains("x-mozaic-version: 0.9.0"));
    let health = program(&place, "mozaic").arg("health").output().unwrap();
    assert!(health.stdout.starts_with(b"writer stuck, "));
    let log = place.world.folders.data.join("log.sqlite");
    assert_eq!(std::fs::read_to_string(log).unwrap(), "a line\n");
    place.install("0.2.0");
    assert_eq!(ended(&place).code(), Some(1));
}

#[test]
fn the_copy_of_the_helper_passes_the_requirement_for_it_and_an_app_doesnt() {
    let place = Place::with("0.2.0");
    let passes = |what: &std::path::Path| {
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict"])
            .arg(format!("-R={}", place.world.helper_requirement))
            .arg(what)
            .output()
            .unwrap()
            .status
            .success()
    };
    let helper = place.starting(&[]).get_program().to_owned();
    assert!(passes(helper.as_ref()));
    assert!(!passes(&place.world.app));
    let other = place.home().join("other");
    std::fs::copy(&helper, &other).unwrap();
    sign(&other, "someone.else");
    assert!(!passes(&other));
}
