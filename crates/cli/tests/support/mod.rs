//! Shared harness of the black-box suites that drive the fake Gmail (`auth_imap.rs`, `auth_leaks.rs`).
//!
//! The fake Gmail runs inside the test process on its own runtime; `whosmailing` runs as a child
//! (`CARGO_BIN_EXE_whosmailing`) with the hidden `--fake-gmail FILE` flag. Every path lives under a directory whose
//! name contains a space and is passed as a separate argument, never through a shell string. The "browser" is
//! `simulate_consent`: it GETs the authorization URL that the child printed on stderr. No test reaches the
//! Internet, opens a real browser or touches the real keyring (the credential store of the fake build is a
//! plaintext file next to the connection file).

#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::Value;
use whosmailing_auth::testing::simulate_consent;
use whosmailing_engine::{EngineConfig, FakeConnection};
use whosmailing_fake_imap::{FakeConfig, FakeGmail};
use whosmailing_net::Endpoints;

/// The longest a child of these tests may run.
pub const CHILD_TIMEOUT: Duration = Duration::from_secs(90);
/// How long to wait for the child to print the authorization URL.
pub const URL_TIMEOUT: Duration = Duration::from_secs(30);

/// A running fake Gmail, a temporary directory with a space in its name, and the paths derived from it.
pub struct Harness {
    pub rt: tokio::runtime::Runtime,
    gmail: Option<FakeGmail>,
    _tmp: tempfile::TempDir,
    /// `<tmp>/dir with space`.
    pub dir: PathBuf,
    /// The connection file written by the fake.
    pub conn: PathBuf,
    /// The database the commands use.
    pub db: PathBuf,
}

impl Harness {
    /// Starts the fake with `config` and writes its connection file.
    pub fn start(config: FakeConfig) -> Harness {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("runtime");
        let gmail = rt
            .block_on(FakeGmail::start(config))
            .expect("start the fake Gmail");
        let tmp = tempfile::tempdir().expect("tempdir");
        let dir = tmp.path().join("dir with space");
        std::fs::create_dir_all(&dir).expect("create dir");
        let conn = dir.join("fake gmail.json");
        gmail.write_connection_file(&conn).expect("connection file");
        let db = dir.join("accounts.db");
        Harness {
            rt,
            gmail: Some(gmail),
            _tmp: tmp,
            dir,
            conn,
            db,
        }
    }

    /// The fake.
    pub fn gmail(&self) -> &FakeGmail {
        self.gmail.as_ref().expect("the fake is running")
    }

    /// Stops the fake (a later command finds nothing listening).
    pub fn stop_gmail(&mut self) {
        if let Some(g) = self.gmail.take() {
            self.rt.block_on(g.shutdown());
        }
    }

    /// The directory of the plaintext test credentials, next to the connection file.
    pub fn credentials_dir(&self) -> PathBuf {
        let mut name = self.conn.as_os_str().to_owned();
        name.push(".credentials");
        PathBuf::from(name)
    }

    /// The endpoints the engine uses against this fake (to play the browser).
    pub fn endpoints(&self) -> Endpoints {
        let conn = FakeConnection::from_file(&self.conn).expect("read the connection file");
        EngineConfig::fake(&conn, &self.credentials_dir(), self.db.clone()).endpoints
    }

    /// A `whosmailing` command: `args`, then `--db` (when `with_db`) and `--fake-gmail`.
    pub fn command(&self, args: &[&str], with_db: bool) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_whosmailing"));
        cmd.args(args);
        if with_db {
            cmd.arg("--db").arg(&self.db);
        }
        cmd.arg("--fake-gmail").arg(&self.conn);
        cmd.env_remove("WHOSMAILING_GOOGLE_CLIENT_ID");
        cmd.env_remove("WHOSMAILING_GOOGLE_CLIENT_SECRET");
        cmd
    }

    /// Runs a command that talks to the fake and needs no browser; returns once it exits.
    pub fn run(&self, args: &[&str]) -> Output {
        self.command(args, true)
            .stdin(Stdio::null())
            .output()
            .expect("spawn whosmailing")
    }

    /// Spawns `auth login --email EMAIL --no-browser` (plus `extra`) with its output captured.
    pub fn spawn_login(&self, email: &str, extra: &[&str]) -> Running {
        let mut args = vec!["auth", "login", "--email", email, "--no-browser"];
        args.extend_from_slice(extra);
        let mut cmd = self.command(&args, true);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Running::spawn(cmd)
    }

    /// Spawns `auth login --email EMAIL --app-password-stdin` (plus `extra`), writes `line` and a newline on its
    /// stdin, closes it and returns the running child.
    pub fn spawn_password_login(&self, email: &str, line: &str, extra: &[&str]) -> Running {
        let mut args = vec!["auth", "login", "--email", email, "--app-password-stdin"];
        args.extend_from_slice(extra);
        let mut cmd = self.command(&args, true);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut running = Running::spawn(cmd);
        running.feed_stdin(line);
        running
    }

    /// A complete app-password login: spawn, feed the line, wait.
    pub fn login_with_password(&self, email: &str, line: &str, extra: &[&str]) -> Output {
        self.spawn_password_login(email, line, extra)
            .finish(CHILD_TIMEOUT)
    }

    /// Plays the user's browser on the authorization URL.
    pub fn consent(&self, url: &str) -> Result<(), whosmailing_auth::AuthError> {
        let url = url::Url::parse(url).expect("the child printed a valid URL");
        self.rt.block_on(simulate_consent(&url, &self.endpoints()))
    }

    /// A complete login: spawn, read the URL, consent, wait.
    pub fn login(&self, email: &str, extra: &[&str]) -> Output {
        let running = self.spawn_login(email, extra);
        let url = running
            .wait_url(URL_TIMEOUT)
            .expect("the child printed the authorization URL");
        self.consent(&url)
            .expect("the simulated browser reached the loopback");
        running.finish(CHILD_TIMEOUT)
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.stop_gmail();
    }
}

/// A spawned child with its output drained by threads, so that the test can read the URL line while the
/// child is still waiting for the browser.
pub struct Running {
    child: Child,
    out: Option<JoinHandle<Vec<u8>>>,
    err: Option<JoinHandle<Vec<u8>>>,
    lines: Receiver<String>,
}

impl Running {
    fn spawn(mut cmd: Command) -> Running {
        let mut child = cmd.spawn().expect("spawn whosmailing");
        let mut stdout = child.stdout.take().expect("piped stdout");
        let stderr = child.stderr.take().expect("piped stderr");
        let (tx, lines) = mpsc::channel();
        let out = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout.read_to_end(&mut buf);
            buf
        });
        let err = std::thread::spawn(move || {
            let mut all = Vec::new();
            let mut reader = BufReader::new(stderr);
            let mut line = Vec::new();
            while matches!(reader.read_until(b'\n', &mut line), Ok(n) if n > 0) {
                all.extend_from_slice(&line);
                let _ = tx.send(String::from_utf8_lossy(&line).into_owned());
                line.clear();
            }
            all
        });
        Running {
            child,
            out: Some(out),
            err: Some(err),
            lines,
        }
    }

    /// Writes `line` and a newline to the child's stdin, then closes it (a child spawned with a piped stdin).
    pub fn feed_stdin(&mut self, line: &str) {
        use std::io::Write as _;
        if let Some(mut stdin) = self.child.stdin.take() {
            let _ = stdin.write_all(line.as_bytes());
            let _ = stdin.write_all(b"\n");
        }
    }

    /// Kills the child (a crash) and returns what it had written.
    pub fn kill(mut self) -> Output {
        let _ = self.child.kill();
        let status = self.child.wait().expect("wait after kill");
        self.collect(status)
    }

    /// The process id (for a signal).
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Waits for the line holding the authorization URL and returns the URL.
    pub fn wait_url(&self, timeout: Duration) -> Option<String> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.checked_duration_since(Instant::now())?;
            let line = self.lines.recv_timeout(left).ok()?;
            if let Some(url) = url_of_line(&line) {
                return Some(url);
            }
        }
    }

    /// Waits for the exit (killing the child after `timeout`) and returns everything it wrote.
    pub fn finish(mut self, timeout: Duration) -> Output {
        let deadline = Instant::now() + timeout;
        let status = loop {
            match self.child.try_wait().expect("wait") {
                Some(s) => break s,
                None if Instant::now() >= deadline => {
                    let _ = self.child.kill();
                    let s = self.child.wait().expect("wait after kill");
                    let out = self.collect(s);
                    panic!(
                        "whosmailing did not exit in {timeout:?}; stderr: {}",
                        String::from_utf8_lossy(&out.stderr)
                    );
                }
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        };
        self.collect(status)
    }

    fn collect(&mut self, status: std::process::ExitStatus) -> Output {
        let stdout = self
            .out
            .take()
            .map(|h| h.join().unwrap_or_default())
            .unwrap_or_default();
        let stderr = self
            .err
            .take()
            .map(|h| h.join().unwrap_or_default())
            .unwrap_or_default();
        Output {
            status,
            stdout,
            stderr,
        }
    }
}

/// The URL on a stderr line: the `url` of the JSON event, or the text after the last `: ` of the sentence.
fn url_of_line(line: &str) -> Option<String> {
    let line = line.trim();
    if line.starts_with('{') {
        let v: Value = serde_json::from_str(line).ok()?;
        return (v["event"] == "authUrl")
            .then(|| v["url"].as_str().map(str::to_owned))
            .flatten();
    }
    if line.starts_with("Open this URL") {
        return line.rsplit_once(": ").map(|(_, url)| url.trim().to_owned());
    }
    None
}

/// The exit code of an output.
pub fn code(o: &Output) -> i32 {
    o.status.code().expect("exit code")
}

/// Stdout as one JSON document; fails the test with the stderr text when the exit code is not 0.
pub fn ok_json(o: &Output) -> Value {
    assert_eq!(code(o), 0, "stderr: {}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout is not one JSON document ({e}): {}",
            String::from_utf8_lossy(&o.stdout)
        )
    })
}

/// The `code` of the error JSON on stderr (its last non-empty line), checking `exitCode` against the process.
pub fn err_code(o: &Output) -> String {
    let text = String::from_utf8_lossy(&o.stderr);
    let last = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("");
    let v: Value = serde_json::from_str(last)
        .unwrap_or_else(|e| panic!("last stderr line is not JSON ({e}): {text}"));
    assert_eq!(
        v["error"]["exitCode"].as_i64(),
        Some(i64::from(code(o))),
        "{text}"
    );
    v["error"]["code"].as_str().expect("error code").to_owned()
}

/// Every regular file under `root`, recursively.
pub fn files_under(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}
