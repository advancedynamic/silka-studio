//! The ready-made players: where they are, and how to get one that is missing.

use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use ureq::tls::{RootCerts, TlsConfig};

use crate::error::{at, BuildError};
use crate::{files, Cancel, Target};

const SUMS: &str = "SHA256SUMS";
/// Far more than a player needs. It stops a wrong server from filling the disk.
const LARGEST_PLAYER: u64 = 512 << 20;
const LARGEST_SUMS: u64 = 1 << 20;
/// How often a broken download is taken up again.
const ATTEMPTS: u32 = 4;

/// How far a download is. `total` is 0 when the server does not say.
pub(crate) type OnBytes<'a> = &'a dyn Fn(u64, u64);

/// Finds the players: in the folders first, then in the cache, and at last on
/// the internet.
#[derive(Debug, Clone)]
pub struct Runtimes {
    folders: Vec<PathBuf>,
    /// Where downloads are kept, one folder per version.
    cache: Option<PathBuf>,
    /// The address of the folder with the files of this version.
    address: Option<String>,
    /// How long to wait before a broken download is taken up again.
    pause: Duration,
    /// How long a server may be silent.
    patience: Duration,
}

impl Default for Runtimes {
    fn default() -> Self {
        Self::new()
    }
}

impl Runtimes {
    /// As the Studio uses it: the folder in `SILKA_STUDIO_RUNTIMES`, the folder
    /// `runtimes` that came with the Studio, the cache of the user, and the
    /// release of the same version.
    pub fn new() -> Self {
        let mut folders = Vec::new();
        if let Some(folder) = std::env::var_os("SILKA_STUDIO_RUNTIMES") {
            if !folder.is_empty() {
                folders.push(PathBuf::from(folder));
            }
        }
        if let Some(beside) = std::env::current_exe()
            .ok()
            .and_then(|program| program.canonicalize().ok())
            .and_then(|program| Some(program.parent()?.to_path_buf()))
        {
            folders.push(beside.join("runtimes"));
            // In an `.app` such files are in Contents/Resources.
            folders.push(beside.join("../Resources/runtimes"));
        }
        Self {
            folders,
            cache: dirs::cache_dir().map(|cache| cache.join("Silka Studio").join("runtimes")),
            address: Some(format!(
                "{}/releases/download/v{}",
                env!("CARGO_PKG_REPOSITORY"),
                env!("CARGO_PKG_VERSION")
            )),
            pause: Duration::from_secs(2),
            patience: Duration::from_secs(60),
        }
    }

    /// Only this folder; nothing is downloaded.
    pub fn in_folder(folder: impl Into<PathBuf>) -> Self {
        Self {
            folders: vec![folder.into()],
            cache: None,
            address: None,
            ..Self::new()
        }
    }

    /// Only downloads: from this address into this folder. The address is that
    /// of the folder with the files `silka-player-<target>` and `SHA256SUMS`.
    pub fn from_address(address: impl Into<String>, cache: impl Into<PathBuf>) -> Self {
        Self {
            folders: Vec::new(),
            cache: Some(cache.into()),
            address: Some(address.into().trim_end_matches('/').to_string()),
            ..Self::new()
        }
    }

    /// Whether the player for this system is on this computer. If not, the
    /// first build needs a connection.
    pub fn is_here(&self, target: Target) -> bool {
        self.folders.iter().any(|f| in_folder(f, target).is_some())
            || self
                .cache_folder()
                .is_some_and(|cache| cache.join(target.release_file()).is_file())
    }

    fn cache_folder(&self) -> Option<PathBuf> {
        Some(self.cache.as_ref()?.join(env!("CARGO_PKG_VERSION")))
    }

    /// The bytes of the player, downloaded first if needed. They always match
    /// the published checksum, if there is one beside them.
    pub(crate) fn player(
        &self,
        target: Target,
        cancel: &Cancel,
        progress: OnBytes,
    ) -> Result<Vec<u8>, BuildError> {
        for folder in &self.folders {
            let Some((path, name)) = in_folder(folder, target) else {
                continue;
            };
            let bytes = fs::read(&path).map_err(at(&path))?;
            let sums = fs::read_to_string(folder.join(SUMS)).unwrap_or_default();
            let expected = sum_of(&sums, &name);
            if expected.is_some_and(|sum| sum != hex(&Sha256::digest(&bytes)))
                || !target.fits(&bytes)
            {
                return Err(BuildError::Runtime {
                    message: format!(
                        "The ready-made program for {} is damaged. Reinstall Silka Studio.",
                        target.title()
                    ),
                    details: format!("{} does not match {SUMS} or its system", path.display()),
                });
            }
            return Ok(bytes);
        }
        let (Some(cache), Some(address)) = (self.cache_folder(), &self.address) else {
            return Err(BuildError::Runtime {
                message: format!(
                    "The ready-made program for {} is missing. Reinstall Silka Studio.",
                    target.title()
                ),
                details: format!("no silka-player in {:?}", self.folders),
            });
        };
        let file = cache.join(target.release_file());
        if let Some(bytes) = cached(&cache, &file, target) {
            return Ok(bytes);
        }
        self.download(target, &cache, address, cancel, progress)
    }

    fn download(
        &self,
        target: Target,
        cache: &Path,
        address: &str,
        cancel: &Cancel,
        progress: OnBytes,
    ) -> Result<Vec<u8>, BuildError> {
        files::create_folder(cache)?;
        let name = target.release_file();
        let file = cache.join(&name);
        // Two builds must not write into the same half file.
        let lock_path = cache.join(format!("{name}.lock"));
        let lock = fs::File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(at(&lock_path))?;
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(fs::TryLockError::WouldBlock) => {
                    cancel.check()?;
                    thread::sleep(Duration::from_millis(100));
                }
                // Some network folders cannot lock. The checksum still finds a
                // file that two builds have mixed up.
                Err(fs::TryLockError::Error(_)) => break,
            }
        }
        if let Some(bytes) = cached(cache, &file, target) {
            return Ok(bytes);
        }

        let mut sums = Vec::new();
        self.persist(target, cancel, |_| {
            sums.clear();
            self.fetch(
                &format!("{address}/{SUMS}"),
                0,
                LARGEST_SUMS,
                cancel,
                &mut |event| {
                    if let Event::Bytes(bytes) = event {
                        sums.extend_from_slice(bytes);
                    }
                    Ok(())
                },
            )
        })?;
        let sums = String::from_utf8_lossy(&sums).into_owned();
        let Some(expected) = sum_of(&sums, &name) else {
            return Err(BuildError::Runtime {
                message: not_published(target),
                details: format!("{address}/{SUMS} does not list {name}"),
            });
        };

        // The name has the checksum in it, so a half file of another release
        // is never continued.
        let part = cache.join(format!("{name}.{}.part", &expected[..16]));
        let url = format!("{address}/{name}");
        self.persist(target, cancel, |again| {
            let result = self.fetch_part(&url, &part, cancel, progress);
            if let Err(Trouble::Disk(_) | Trouble::Broken(_)) = &result {
                return result;
            }
            result?;
            let bytes = fs::read(&part).map_err(Trouble::Disk)?;
            if hex(&Sha256::digest(&bytes)) != expected || !target.fits(&bytes) {
                fs::remove_file(&part).map_err(Trouble::Disk)?;
                // Once more from the beginning: what was continued may have
                // been damaged. After that the server has a wrong file.
                let reason = "the checksum is wrong".to_string();
                return Err(if again {
                    Trouble::Refused(reason)
                } else {
                    Trouble::Broken(reason)
                });
            }
            Ok(())
        })?;
        #[cfg(unix)]
        files::make_executable(&part)?;
        // The list of checksums first: a player without one is not used.
        files::place_bytes(&cache.join(SUMS), sums.as_bytes())?;
        fs::rename(&part, &file).map_err(at(&file))?;
        fs::read(&file).map_err(at(&file))
    }

    /// Tries again when the connection breaks, and turns what is left into an
    /// error for the user.
    fn persist(
        &self,
        target: Target,
        cancel: &Cancel,
        mut attempt: impl FnMut(bool) -> Result<(), Trouble>,
    ) -> Result<(), BuildError> {
        let mut count = 0;
        loop {
            count += 1;
            let details = match attempt(count > 1) {
                Ok(()) => return Ok(()),
                Err(Trouble::Cancelled) => return Err(BuildError::Cancelled),
                Err(Trouble::Disk(error)) => {
                    let path = self.cache.clone().unwrap_or_default();
                    return Err(BuildError::File { path, error });
                }
                Err(Trouble::Missing(details)) => {
                    return Err(BuildError::Runtime {
                        message: not_published(target),
                        details,
                    })
                }
                Err(Trouble::Refused(details)) => {
                    return Err(BuildError::Runtime {
                        message: format!(
                            "The files for {} arrived damaged. Try again later.",
                            target.title()
                        ),
                        details,
                    })
                }
                Err(Trouble::Broken(details)) => details,
            };
            if count >= ATTEMPTS {
                return Err(BuildError::Runtime {
                    message: format!(
                        "The files for {} could not be downloaded. Check the connection to the \
                         internet and build again; the download continues where it stopped.",
                        target.title()
                    ),
                    details,
                });
            }
            let until = Instant::now() + self.pause * count;
            while Instant::now() < until {
                cancel.check()?;
                thread::sleep(Duration::from_millis(20));
            }
        }
    }

    /// Continues a half file, or starts one.
    fn fetch_part(
        &self,
        url: &str,
        part: &Path,
        cancel: &Cancel,
        progress: OnBytes,
    ) -> Result<(), Trouble> {
        let mut file = fs::File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .open(part)
            .map_err(Trouble::Disk)?;
        let have = file.seek(SeekFrom::End(0)).map_err(Trouble::Disk)?;
        let (mut done, mut total) = (have, 0);
        let result = self.fetch(url, have, LARGEST_PLAYER, cancel, &mut |event| {
            match event {
                Event::Start { from, length } => {
                    // A server that cannot continue sends everything again.
                    file.set_len(from)?;
                    file.seek(SeekFrom::Start(from))?;
                    done = from;
                    total = length.map_or(0, |length| from.saturating_add(length));
                }
                Event::Bytes(bytes) => {
                    file.write_all(bytes)?;
                    done += bytes.len() as u64;
                }
            }
            progress(done, total);
            Ok(())
        });
        // What has arrived is kept for the next time.
        file.sync_all().map_err(Trouble::Disk)?;
        result?;
        if total != 0 && done != total {
            return Err(Trouble::Broken(format!("{done} of {total} bytes arrived")));
        }
        Ok(())
    }

    /// Downloads on another thread, so that stopping works at once, also while
    /// a server says nothing.
    fn fetch(
        &self,
        url: &str,
        from: u64,
        limit: u64,
        cancel: &Cancel,
        take: &mut dyn FnMut(Event) -> io::Result<()>,
    ) -> Result<(), Trouble> {
        let (send, receive) = mpsc::sync_channel(4);
        let address = url.to_string();
        thread::spawn(move || {
            let result = request(&address, from, &send);
            // Nobody listens any more after a stop.
            let _ = send.send(Message::End(result));
        });
        let mut position = 0;
        let mut heard = Instant::now();
        loop {
            if cancel.is_cancelled() {
                return Err(Trouble::Cancelled);
            }
            let message = match receive.recv_timeout(Duration::from_millis(50)) {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) if heard.elapsed() < self.patience => continue,
                Err(_) => return Err(Trouble::Broken(format!("{url} does not answer"))),
            };
            heard = Instant::now();
            let event = match &message {
                Message::End(_) => {
                    let Message::End(result) = message else {
                        unreachable!()
                    };
                    return result;
                }
                Message::Start { from, length } => {
                    position = *from;
                    Event::Start {
                        from: *from,
                        length: *length,
                    }
                }
                Message::Bytes(bytes) => {
                    position += bytes.len() as u64;
                    Event::Bytes(bytes)
                }
            };
            if position > limit {
                return Err(Trouble::Refused(format!("{url} is too large")));
            }
            take(event).map_err(Trouble::Disk)?;
        }
    }
}

enum Event<'a> {
    Start { from: u64, length: Option<u64> },
    Bytes(&'a [u8]),
}

enum Message {
    Start { from: u64, length: Option<u64> },
    Bytes(Vec<u8>),
    End(Result<(), Trouble>),
}

/// Why a download did not work.
#[derive(Debug)]
enum Trouble {
    /// The connection; worth another attempt.
    Broken(String),
    /// The file is not there.
    Missing(String),
    /// What arrived is wrong and will be wrong again.
    Refused(String),
    Disk(io::Error),
    Cancelled,
}

fn request(url: &str, from: u64, send: &SyncSender<Message>) -> Result<(), Trouble> {
    let broken = |error: &dyn std::fmt::Display| Trouble::Broken(format!("{url}: {error}"));
    let tls = TlsConfig::builder()
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        // A redirect may not leave HTTPS. Plain HTTP is only for tests.
        .https_only(url.starts_with("https:"))
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(20)))
        .tls_config(tls)
        .build()
        .into();
    let mut request = agent.get(url);
    if from > 0 {
        request = request.header("Range", format!("bytes={from}-"));
    }
    let mut answer = request.call().map_err(|error| broken(&error))?;
    let status = answer.status().as_u16();
    let header = |name: &str| answer.headers().get(name)?.to_str().ok();
    let length = header("Content-Length").and_then(|length| length.parse().ok());
    let start = match status {
        200 => 0,
        // `bytes 100-999/1000`
        206 if header("Content-Range")
            .and_then(|range| range.strip_prefix("bytes ")?.split('-').next())
            .is_some_and(|start| start.parse() == Ok(from)) =>
        {
            from
        }
        // There is nothing after what we have: it was complete, or it is wrong,
        // which the checksum finds out.
        416 if from > 0 => return Ok(()),
        404 | 410 => return Err(Trouble::Missing(format!("{url}: {status}"))),
        _ => return Err(broken(&format!("the server answers {status}"))),
    };
    let start = Message::Start {
        from: start,
        length,
    };
    if send.send(start).is_err() {
        return Ok(());
    }
    let mut body = answer.body_mut().as_reader();
    let mut buffer = vec![0; 64 << 10];
    loop {
        let count = body.read(&mut buffer).map_err(|error| broken(&error))?;
        if count == 0 || send.send(Message::Bytes(buffer[..count].to_vec())).is_err() {
            return Ok(());
        }
    }
}

fn not_published(target: Target) -> String {
    format!(
        "The files for {} are not published for this version of Silka Studio ({}). Update Silka \
         Studio and build again.",
        target.title(),
        env!("CARGO_PKG_VERSION")
    )
}

/// The player in a folder, and its name in the list of checksums. A folder is
/// as `scripts/build-runtimes.sh` makes it, or has the files of a release.
fn in_folder(folder: &Path, target: Target) -> Option<(PathBuf, String)> {
    [
        format!("{}/{}", target.key(), target.player()),
        target.release_file(),
    ]
    .into_iter()
    .map(|name| (folder.join(&name), name))
    .find(|(path, _)| path.is_file())
}

/// A player downloaded earlier, if it is still whole.
fn cached(cache: &Path, file: &Path, target: Target) -> Option<Vec<u8>> {
    let sums = fs::read_to_string(cache.join(SUMS)).ok()?;
    let expected = sum_of(&sums, &target.release_file())?;
    let bytes = fs::read(file).ok()?;
    (hex(&Sha256::digest(&bytes)) == expected && target.fits(&bytes)).then_some(bytes)
}

/// The checksum of a file in a list such as `sha256sum` writes.
fn sum_of(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (sum, file) = line.trim_end().split_once(' ')?;
        // A star marks binary files on some systems.
        let file = file.trim_start().trim_start_matches('*');
        let valid = sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit());
        (valid && file == name).then(|| sum.to_ascii_lowercase())
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::WorkFolder;
    use crate::testing::fake_player;
    use std::io::{BufRead, BufReader};
    use std::net::{TcpListener, TcpStream};
    use std::sync::{Arc, Mutex};

    const TARGET: Target = Target::LinuxX64;

    /// Answers one request after the other with what the test says, and
    /// remembers path and range.
    struct Server {
        address: String,
        asked: Arc<Mutex<Vec<String>>>,
    }

    impl Server {
        fn new(answer: impl Fn(&str, Option<u64>, &mut TcpStream) + Send + 'static) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = format!("http://{}/v1", listener.local_addr().unwrap());
            let asked = Arc::new(Mutex::new(Vec::new()));
            let log = asked.clone();
            thread::spawn(move || {
                for stream in listener.incoming() {
                    let mut stream = stream.unwrap();
                    let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                    let Some(Ok(first)) = lines.next() else {
                        continue;
                    };
                    let path = first.split(' ').nth(1).unwrap().to_string();
                    let mut from = None;
                    for line in lines.map_while(Result::ok).take_while(|l| !l.is_empty()) {
                        if let Some(range) = line.to_lowercase().strip_prefix("range: bytes=") {
                            from = range.trim_end_matches('-').parse().ok();
                        }
                    }
                    log.lock().unwrap().push(format!("{path} {from:?}"));
                    answer(path.trim_start_matches("/v1/"), from, &mut stream);
                }
            });
            Self { address, asked }
        }

        fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().clone()
        }
    }

    fn reply(stream: &mut TcpStream, head: &str, length: usize, body: &[u8]) {
        let _ = write!(
            stream,
            "HTTP/1.1 {head}\r\nConnection: close\r\nContent-Length: {length}\r\n\r\n"
        );
        let _ = stream.write_all(body);
    }

    fn sums(player: &[u8]) -> String {
        format!("{}  silka-player-linux-x64\n", hex(&Sha256::digest(player)))
    }

    /// A player long enough to be cut in pieces.
    fn long_player() -> Vec<u8> {
        let mut player = fake_player(TARGET);
        player.extend((0..300_000_u32).map(|i| (i % 251) as u8));
        player
    }

    fn quick(address: &str, cache: &Path) -> Runtimes {
        Runtimes {
            pause: Duration::ZERO,
            patience: Duration::from_millis(600),
            ..Runtimes::from_address(address, cache)
        }
    }

    fn get(runtimes: &Runtimes) -> Result<Vec<u8>, BuildError> {
        runtimes.player(TARGET, &Cancel::default(), &|_, _| {})
    }

    #[test]
    fn a_broken_download_goes_on_where_it_stopped() {
        let player = long_player();
        let expected = player.clone();
        let server = Server::new(move |path, from, stream| match (path, from) {
            (SUMS, _) => {
                let sums = sums(&player);
                reply(stream, "200 OK", sums.len(), sums.as_bytes());
            }
            // As GitHub does it: the files are on another server.
            ("silka-player-linux-x64", _) => {
                reply(stream, "302 Found\r\nLocation: /v1/moved", 0, b"");
            }
            // Only the first part, although it promises all.
            (_, None) => reply(stream, "200 OK", player.len(), &player[..100_000]),
            (_, Some(from)) => {
                let rest = &player[from as usize..];
                let head = format!(
                    "206 Partial Content\r\nContent-Range: bytes {from}-{}/{}",
                    player.len() - 1,
                    player.len()
                );
                reply(stream, &head, rest.len(), rest);
            }
        });
        let work = WorkFolder::new().unwrap();
        let runtimes = quick(&server.address, work.path());
        assert!(!runtimes.is_here(TARGET));
        let seen = Mutex::new((0, 0));
        let bytes = runtimes
            .player(TARGET, &Cancel::default(), &|done, total| {
                *seen.lock().unwrap() = (done, total);
            })
            .unwrap();
        assert_eq!(bytes, expected);
        let length = expected.len() as u64;
        assert_eq!(*seen.lock().unwrap(), (length, length));
        let asked = server.asked();
        assert_eq!(asked.len(), 5, "{asked:?}");
        assert_eq!(asked[4], "/v1/moved Some(100000)");

        // From now on the cache is enough, and it is executable.
        assert!(runtimes.is_here(TARGET));
        assert_eq!(get(&runtimes).unwrap(), expected);
        assert_eq!(server.asked().len(), 5);
        let folder = runtimes.cache_folder().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let info = fs::metadata(folder.join("silka-player-linux-x64")).unwrap();
            assert_eq!(info.permissions().mode() & 0o777, 0o755);
        }
        let left: Vec<_> = fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with(".part"))
            .collect();
        assert!(left.is_empty(), "{left:?}");

        // A damaged file in the cache is replaced.
        fs::write(folder.join("silka-player-linux-x64"), b"broken").unwrap();
        assert_eq!(get(&runtimes).unwrap(), expected);
    }

    #[test]
    fn a_server_that_cannot_continue_starts_again() {
        let player = long_player();
        let expected = player.clone();
        let server = Server::new(move |path, _, stream| {
            if path == SUMS {
                let sums = sums(&player);
                reply(stream, "200 OK", sums.len(), sums.as_bytes());
            } else {
                reply(stream, "200 OK", player.len(), &player);
            }
        });
        let work = WorkFolder::new().unwrap();
        let runtimes = quick(&server.address, work.path());
        let folder = runtimes.cache_folder().unwrap();
        let sum = hex(&Sha256::digest(&expected));
        let part = folder.join(format!("silka-player-linux-x64.{}.part", &sum[..16]));
        files::write(&part, &[9; 500]).unwrap();
        assert_eq!(get(&runtimes).unwrap(), expected);
        assert!(server.asked()[1].ends_with("Some(500)"));
    }

    #[test]
    fn a_server_that_promises_too_much_is_an_error_and_not_a_crash() {
        let player = long_player();
        let expected = player.clone();
        let server = Server::new(move |path, from, stream| {
            if path == SUMS {
                let sums = sums(&player);
                reply(stream, "200 OK", sums.len(), sums.as_bytes());
            } else {
                let from = from.unwrap_or(0) as usize;
                let head = format!("206 Partial Content\r\nContent-Range: bytes {from}-");
                reply(stream, &head, usize::MAX, &player[from..from + 100]);
            }
        });
        let work = WorkFolder::new().unwrap();
        let runtimes = quick(&server.address, work.path());
        let sum = hex(&Sha256::digest(&expected));
        let folder = runtimes.cache_folder().unwrap();
        let part = folder.join(format!("silka-player-linux-x64.{}.part", &sum[..16]));
        files::write(&part, &expected[..500]).unwrap();
        assert!(get(&runtimes).is_err());
        assert!(!runtimes.is_here(TARGET));
    }

    #[test]
    fn a_damaged_half_file_is_thrown_away_once() {
        let player = long_player();
        let expected = player.clone();
        let server = Server::new(move |path, from, stream| match (path, from) {
            (SUMS, _) => {
                let sums = sums(&player);
                reply(stream, "200 OK", sums.len(), sums.as_bytes());
            }
            (_, None) => reply(stream, "200 OK", player.len(), &player),
            (_, Some(_)) => reply(stream, "416 Range Not Satisfiable", 0, b""),
        });
        let work = WorkFolder::new().unwrap();
        let runtimes = quick(&server.address, work.path());
        let sum = hex(&Sha256::digest(&expected));
        let part = runtimes
            .cache_folder()
            .unwrap()
            .join(format!("silka-player-linux-x64.{}.part", &sum[..16]));
        files::write(&part, &vec![9; expected.len()]).unwrap();
        assert_eq!(get(&runtimes).unwrap(), expected);
    }

    #[test]
    fn a_wrong_file_never_becomes_a_player() {
        let player = long_player();
        let server = Server::new(move |path, _, stream| {
            if path == SUMS {
                let sums = sums(b"something else");
                reply(stream, "200 OK", sums.len(), sums.as_bytes());
            } else {
                reply(stream, "200 OK", player.len(), &player);
            }
        });
        let work = WorkFolder::new().unwrap();
        let runtimes = quick(&server.address, work.path());
        let error = get(&runtimes).unwrap_err();
        assert!(error.to_string().contains("damaged"), "{error}");
        assert_eq!(server.asked().len(), 3, "tried twice");
        assert!(!runtimes.is_here(TARGET));
    }

    #[test]
    fn a_version_without_files_and_a_dead_server() {
        let server = Server::new(|_, _, stream| reply(stream, "404 Not Found", 0, b""));
        let work = WorkFolder::new().unwrap();
        let error = get(&quick(&server.address, work.path())).unwrap_err();
        assert!(error.to_string().contains("not published"), "{error}");
        assert_eq!(server.asked().len(), 1, "asking again would not help");

        let error = get(&quick("http://127.0.0.1:9", work.path())).unwrap_err();
        assert!(
            error.to_string().contains("Check the connection"),
            "{error}"
        );
        assert!(error.details().is_some());
    }

    #[test]
    fn a_silent_server_can_be_stopped_and_is_given_up() {
        let server = Server::new(|_, _, stream| {
            let stream = stream.try_clone().unwrap();
            thread::spawn(move || {
                thread::sleep(Duration::from_secs(20));
                drop(stream);
            });
        });
        let work = WorkFolder::new().unwrap();
        let mut runtimes = quick(&server.address, work.path());
        let error = get(&runtimes).unwrap_err();
        assert!(error.details().unwrap().contains("does not answer"));

        runtimes.patience = Duration::from_secs(60);
        let cancel = Cancel::default();
        let stop = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(150));
            stop.cancel();
        });
        let start = Instant::now();
        let result = runtimes.player(TARGET, &cancel, &|_, _| {});
        assert!(matches!(result, Err(BuildError::Cancelled)));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn both_kinds_of_folder_and_their_checksums() {
        let player = fake_player(TARGET);
        for name in ["linux-x64/silka-player", "silka-player-linux-x64"] {
            let work = WorkFolder::new().unwrap();
            files::write(&work.path().join(name), &player).unwrap();
            let runtimes = Runtimes::in_folder(work.path());
            assert_eq!(get(&runtimes).unwrap(), player);
            let line = format!("{} *{name}\r\n", hex(&Sha256::digest(&player)));
            fs::write(work.path().join(SUMS), line).unwrap();
            assert_eq!(get(&runtimes).unwrap(), player);
            fs::write(
                work.path().join(SUMS),
                format!("{}  {name}\n", "0".repeat(64)),
            )
            .unwrap();
            assert!(get(&runtimes).unwrap_err().to_string().contains("damaged"));
        }
        let work = WorkFolder::new().unwrap();
        assert!(get(&Runtimes::in_folder(work.path()))
            .unwrap_err()
            .to_string()
            .contains("missing"));
        // A program for another system under this name.
        let wrong = fake_player(Target::LinuxArm64);
        files::write(&work.path().join("linux-x64/silka-player"), &wrong).unwrap();
        assert!(get(&Runtimes::in_folder(work.path())).is_err());
    }
}
