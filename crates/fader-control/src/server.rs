//! The control port inside the running app. It listens on 127.0.0.1 only,
//! on a port the system picks, and answers only requests carrying the
//! random token it writes to a file only this user can read.

use crate::protocol::{Op, Request, Response, MAX_REQUEST_BYTES};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long a request may wait for the app to get to it.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);
/// How long an idle connection is kept open once it has shown the token.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a new connection has to send its first, authenticated request.
const AUTH_TIMEOUT: Duration = Duration::from_secs(5);
/// Most connections served at once; more are refused.
const MAX_CONNECTIONS: usize = 8;

/// Where to reach the app; saved to the control file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ControlInfo {
    pub port: u16,
    pub token: String,
}

/// The control file: `fader/control.json` in the user's config folder.
pub fn info_path() -> Option<PathBuf> {
    // An empty variable counts as unset, or the token would land in
    // whatever folder the program was started from.
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    let base = var("XDG_CONFIG_HOME")
        .or_else(|| var("APPDATA"))
        .map(PathBuf::from)
        .or_else(|| {
            var("HOME")
                .or_else(|| var("USERPROFILE"))
                .map(|home| PathBuf::from(home).join(".config"))
        })?;
    base.is_absolute()
        .then(|| base.join("fader").join("control.json"))
}

/// A request waiting for the app, and where its answer goes.
pub struct Job {
    pub op: Op,
    reply: Sender<Response>,
    /// After this the caller has been told it failed, so the job must not
    /// run: the caller may already be retrying it.
    deadline: Instant,
}

impl Job {
    pub fn is_stale(&self) -> bool {
        Instant::now() >= self.deadline
    }

    pub fn answer(self, response: Response) {
        // The caller may have given up waiting; nothing more to do then.
        let _ = self.reply.send(response);
    }
}

/// A running control port. Dropping it removes the control file, so
/// controllers can tell the app has closed.
pub struct ControlServer {
    pub info: ControlInfo,
    pub jobs: Receiver<Job>,
    file: Option<PathBuf>,
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        // Leave the file alone if a newer Fader has written its own there.
        let Some(file) = &self.file else {
            return;
        };
        let ours = std::fs::read(file)
            .ok()
            .and_then(|text| serde_json::from_slice::<ControlInfo>(&text).ok())
            .is_some_and(|saved| saved == self.info);
        if ours {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// Opens the control port and writes the control file to `info_file`.
/// `wake` is called whenever a job arrives, to nudge the app's loop.
pub fn start(
    info_file: Option<&Path>,
    wake: impl Fn() + Send + Sync + 'static,
) -> io::Result<ControlServer> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let info = ControlInfo {
        port: listener.local_addr()?.port(),
        token: new_token(),
    };
    if let Some(file) = info_file {
        write_private(file, &serde_json::to_vec(&info)?)?;
    }
    let (sender, jobs) = channel();
    let token = info.token.clone();
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
    let open = Arc::new(AtomicUsize::new(0));
    std::thread::Builder::new()
        .name("fader-control".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                if open.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                    open.fetch_sub(1, Ordering::SeqCst);
                    continue; // Dropping the stream refuses it.
                }
                let (token, sender, wake) = (token.clone(), sender.clone(), Arc::clone(&wake));
                let count = Arc::clone(&open);
                let spawned = std::thread::Builder::new()
                    .name("fader-control-client".into())
                    .spawn(move || {
                        serve(stream, &token, &sender, wake.as_ref());
                        count.fetch_sub(1, Ordering::SeqCst);
                    });
                if spawned.is_err() {
                    open.fetch_sub(1, Ordering::SeqCst);
                }
            }
        })?;
    Ok(ControlServer {
        info,
        jobs,
        file: info_file.map(Path::to_path_buf),
    })
}

/// Answers the requests on one connection, one per line, until it closes.
/// The first request must arrive quickly and carry the token; any request
/// that is malformed or unauthorised ends the connection.
fn serve(stream: TcpStream, token: &str, jobs: &Sender<Job>, wake: &dyn Fn()) {
    if stream.set_read_timeout(Some(AUTH_TIMEOUT)).is_err() {
        return;
    }
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    loop {
        let mut line = String::new();
        let limit = (MAX_REQUEST_BYTES + 1) as u64;
        match (&mut reader).take(limit).read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(n) if n > MAX_REQUEST_BYTES => {
                let _ = reply(&mut writer, &Response::failure("request too large"));
                return;
            }
            Ok(_) => {}
        }
        let request = match serde_json::from_str::<Request>(&line) {
            Err(e) => {
                let _ = reply(
                    &mut writer,
                    &Response::failure(format!("not a valid request: {e}")),
                );
                return;
            }
            Ok(request) if !same(&request.token, token) => {
                let _ = reply(&mut writer, &Response::failure("wrong token"));
                return;
            }
            Ok(request) => request,
        };
        let _ = writer.set_read_timeout(Some(IDLE_TIMEOUT));
        if reply(&mut writer, &ask_app(request.op, jobs, wake)).is_err() {
            return;
        }
    }
}

fn ask_app(op: Op, jobs: &Sender<Job>, wake: &dyn Fn()) -> Response {
    let (reply, answer) = channel();
    let job = Job {
        op,
        reply,
        deadline: Instant::now() + ANSWER_TIMEOUT,
    };
    if jobs.send(job).is_err() {
        return Response::failure("Fader is closing");
    }
    wake();
    answer
        .recv_timeout(ANSWER_TIMEOUT)
        .unwrap_or_else(|_| Response::failure("Fader did not answer in time"))
}

fn reply(writer: &mut TcpStream, response: &Response) -> io::Result<()> {
    let mut text = serde_json::to_vec(response)?;
    text.push(b'\n');
    writer.write_all(&text)?;
    writer.flush()
}

/// Compares tokens without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// 128 random bits as hex, from the system's random source.
fn new_token() -> String {
    let mut bytes = [0u8; 16];
    let from_os = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut bytes));
    if from_os.is_err() {
        // Windows has no /dev/urandom; std's hasher keys are random per process.
        use std::hash::{BuildHasher, Hasher};
        for chunk in bytes.chunks_mut(8) {
            let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
            hasher.write_u128(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos()),
            );
            chunk.copy_from_slice(&hasher.finish().to_le_bytes());
        }
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Writes a file only the current user can read, replacing any old one.
fn write_private(path: &Path, contents: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let partial = path.with_extension("json.part");
    let _ = std::fs::remove_file(&partial);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&partial)?;
    file.write_all(contents)?;
    file.sync_all()?;
    std::fs::rename(&partial, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::send_to;
    use serde_json::json;

    /// Answers the one request that gets through (the bad token never does).
    fn answer_jobs(server: &ControlServer) {
        if let Ok(job) = server.jobs.recv_timeout(Duration::from_secs(5)) {
            let reply = match &job.op {
                Op::SetTempo { bpm } => Response::success(json!({ "bpm": bpm })),
                _ => Response::failure("unexpected"),
            };
            job.answer(reply);
        }
    }

    #[test]
    fn a_request_with_the_token_reaches_the_app_and_comes_back() {
        let dir = std::env::temp_dir().join(format!("fader-control-{}", std::process::id()));
        let file = dir.join("control.json");
        let server = start(Some(&file), || {}).expect("starts");
        let saved: ControlInfo =
            serde_json::from_slice(&std::fs::read(&file).expect("file")).expect("json");
        assert_eq!(saved, server.info);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).expect("meta").permissions().mode();
            assert_eq!(mode & 0o077, 0, "others can read the token");
        }
        let info = server.info.clone();
        let client = std::thread::spawn(move || {
            let good = send_to(info.port, &info.token, &Op::SetTempo { bpm: 128.0 });
            let bad = send_to(info.port, "nope", &Op::SetTempo { bpm: 128.0 });
            (good, bad)
        });
        answer_jobs(&server);
        let (good, bad) = client.join().expect("client");
        assert_eq!(good, Ok(json!({ "bpm": 128.0 })));
        assert_eq!(bad, Err("wrong token".to_string()));
        drop(server);
        assert!(!file.exists(), "control file left behind");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn jobs_go_stale_once_their_caller_has_given_up() {
        let (reply, _answer) = channel();
        let fresh = Job {
            op: Op::Stop,
            reply: reply.clone(),
            deadline: Instant::now() + Duration::from_secs(5),
        };
        let stale = Job {
            op: Op::Stop,
            reply,
            deadline: Instant::now(),
        };
        assert!(!fresh.is_stale() && stale.is_stale());
    }

    #[test]
    fn a_malformed_request_closes_the_connection() {
        let server = start(None, || {}).expect("starts");
        let mut stream =
            TcpStream::connect((Ipv4Addr::LOCALHOST, server.info.port)).expect("connects");
        stream.write_all(b"not json\n").expect("writes");
        let mut text = String::new();
        stream.read_to_string(&mut text).expect("reads to the end");
        assert!(text.contains("not a valid request"));
    }

    #[test]
    fn closing_leaves_a_newer_apps_control_file_alone() {
        let dir = std::env::temp_dir().join(format!("fader-control-newer-{}", std::process::id()));
        let file = dir.join("control.json");
        let first = start(Some(&file), || {}).expect("first");
        let second = start(Some(&file), || {}).expect("second");
        drop(first);
        assert!(file.exists(), "the first app removed the second's file");
        drop(second);
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn tokens_are_long_and_differ() {
        let (a, b) = (new_token(), new_token());
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
        assert!(same(&a, &a) && !same(&a, &b) && !same(&a, "short"));
    }
}
