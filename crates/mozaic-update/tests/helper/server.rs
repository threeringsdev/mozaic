use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

enum Interruption {
    Close,
    Wait(Receiver<()>),
}

#[derive(Default)]
struct Served {
    bodies: HashMap<String, Arc<Vec<u8>>>,
    interruptions: HashMap<String, (usize, Interruption)>,
    moved: HashMap<String, String>,
    always_whole: HashSet<String>,
    asked: Vec<(String, usize)>,
}

pub struct Server {
    pub url: String,
    served: Arc<Mutex<Served>>,
}

impl Server {
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let served = Arc::new(Mutex::new(Served::default()));
        let serving = Arc::clone(&served);
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let served = Arc::clone(&serving);
                std::thread::spawn(move || drop(answer(client, &served)));
            }
        });
        Server { url, served }
    }

    pub fn serve(&self, path: &str, body: Vec<u8>) {
        locked(&self.served)
            .bodies
            .insert(path.to_owned(), Arc::new(body));
    }

    pub fn redirect(&self, path: &str, to: &str) {
        locked(&self.served)
            .moved
            .insert(path.to_owned(), format!("{}{to}", self.url));
    }

    pub fn always_send_whole(&self, path: &str) {
        locked(&self.served).always_whole.insert(path.to_owned());
    }

    pub fn cut_next(&self, path: &str, after: usize) {
        self.interrupt(path, after, Interruption::Close);
    }

    pub fn hold_next(&self, path: &str, after: usize) -> Sender<()> {
        let (go_on, waits) = channel();
        self.interrupt(path, after, Interruption::Wait(waits));
        go_on
    }

    pub fn starts_asked_for(&self, path: &str) -> Vec<usize> {
        locked(&self.served)
            .asked
            .iter()
            .filter(|(asked, _)| asked == path)
            .map(|(_, start)| *start)
            .collect()
    }

    fn interrupt(&self, path: &str, after: usize, interruption: Interruption) {
        locked(&self.served)
            .interruptions
            .insert(path.to_owned(), (after, interruption));
    }
}

fn locked(served: &Mutex<Served>) -> MutexGuard<'_, Served> {
    served.lock().unwrap_or_else(PoisonError::into_inner)
}

fn answer(mut client: TcpStream, served: &Mutex<Served>) -> std::io::Result<()> {
    let (path, start) = asked_for(&client)?;
    let (moved, start, body, interruption) = {
        let mut served = locked(served);
        served.asked.push((path.clone(), start.unwrap_or(0)));
        (
            served.moved.get(&path).cloned(),
            start.filter(|_| !served.always_whole.contains(&path)),
            served.bodies.get(&path).cloned(),
            served.interruptions.remove(&path),
        )
    };
    if let Some(to) = moved {
        return write!(
            client,
            "HTTP/1.1 302 Found\r\nlocation: {to}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
        );
    }
    let Some(body) = body else {
        return client.write_all(
            b"HTTP/1.1 404 Not Found\r\ncontent-length: 9\r\nconnection: close\r\n\r\nNot Found",
        );
    };
    let rest = &body[start.unwrap_or(0).min(body.len())..];
    let status = match start {
        Some(start) => format!(
            "206 Partial Content\r\ncontent-range: bytes {start}-{}/{}",
            body.len() - 1,
            body.len()
        ),
        None => "200 OK".to_owned(),
    };
    write!(
        client,
        "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        rest.len()
    )?;
    let Some((after, interruption)) = interruption else {
        return client.write_all(rest);
    };
    client.write_all(&rest[..after])?;
    match interruption {
        Interruption::Close => Ok(()),
        Interruption::Wait(waits) => {
            let _ = waits.recv();
            client.write_all(&rest[after..])
        }
    }
}

fn asked_for(client: &TcpStream) -> std::io::Result<(String, Option<usize>)> {
    let mut lines = BufReader::new(client.try_clone()?).lines();
    let first = lines.next().transpose()?.unwrap_or_default();
    let path = first.split(' ').nth(1).unwrap_or_default().to_owned();
    let mut start = None;
    for line in lines {
        let line = line?.to_ascii_lowercase();
        if line.is_empty() {
            break;
        }
        if let Some(range) = line.strip_prefix("range: bytes=") {
            start = range.trim_end_matches('-').parse().ok();
        }
    }
    Ok((path, start))
}
