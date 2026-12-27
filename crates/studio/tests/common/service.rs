//! A web service and a place for secrets that live in a test.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use silka_studio::data::Store;
use studio_runtime::SecretStore;

use super::Drive;

#[derive(Debug, Clone)]
pub struct Request {
    pub line: String,
    pub head: String,
    pub body: String,
}

pub struct Service {
    pub url: String,
    seen: Arc<Mutex<Vec<Request>>>,
}

impl Service {
    pub fn new(answer: impl Fn(&Request) -> (u16, String) + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if let Some(request) = read(&stream) {
                    log.lock().unwrap().push(request.clone());
                    let (status, body) = answer(&request);
                    write_answer(stream, status, &body);
                }
            }
        });
        Self { url, seen }
    }

    pub fn seen(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }
}

pub fn read(stream: &TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut head = String::new();
    let mut length = 0;
    loop {
        let mut one = String::new();
        reader.read_line(&mut one).ok()?;
        if one.trim().is_empty() {
            break;
        }
        if let Some(value) = one.to_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().ok()?;
        }
        head.push_str(&one);
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some(Request {
        line: line.trim().into(),
        head,
        body: String::from_utf8(body).ok()?,
    })
}

pub fn write_answer(mut stream: TcpStream, status: u16, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status} Answer\r\nContent-Type: application/json\r\nContent-Length: \
         {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// Secrets for a test, which also tell what was kept.
#[derive(Default)]
pub struct Safe(pub Mutex<BTreeMap<String, String>>);

impl SecretStore for Safe {
    fn read(&self, name: &str) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().get(name).cloned())
    }

    fn write(&self, name: &str, secret: &str) -> Result<(), String> {
        self.0.lock().unwrap().insert(name.into(), secret.into());
        Ok(())
    }

    fn forget(&self, name: &str) -> Result<(), String> {
        self.0.lock().unwrap().remove(name);
        Ok(())
    }
}

pub fn keep_secrets(d: &Drive) -> Arc<Safe> {
    let safe = Arc::new(Safe::default());
    let own = safe.clone();
    d.studio
        .data
        .keep_secrets_in(Arc::new(move |_| own.clone() as Store));
    safe
}

/// Frames until the answer of a request is there.
pub fn until(d: &mut Drive, what: &str, done: impl Fn(&Drive) -> bool) {
    for _ in 0..200 {
        d.wait();
        if done(d) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("{what} never came:\n{}", d.ui.access_dump());
}
