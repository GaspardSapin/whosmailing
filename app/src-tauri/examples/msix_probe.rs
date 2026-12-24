//! The probe of the MSIX unknowns (spec `docs/specs/10-public-release.md` D6, U1 to U3). Windows only, run by hand in a
//! throwaway machine (Windows Sandbox) from the package `scripts/msix.py --probe` lays out. **Never a release file**, never
//! run by a test, by `make ci` or by an agent.
//!
//! It touches only names of its own: a keyring service `WhosMailing.test.*`, the folder `WhosMailing.msix-probe` under
//! `%APPDATA%` and `%LOCALAPPDATA%`, `%USERPROFILE%\msix-probe-report.txt` and a listener on `127.0.0.1`. It opens no
//! WhosMailing database, reads no real entry and signs in nowhere.
//!
//! - `seed` (outside the package, **before** registering it): creates `seed.txt` in both folders, so that the run inside
//!   the package shows what happens to a file that existed before it.
//! - no argument (what starting the app from the Start menu does): the report. Identity and location of the process,
//!   a keyring round trip, the writes under AppData and where they landed, the loopback listener reached by the default
//!   browser (opened as the app opens pages), and the connections this process owns.
//! - `check` (after uninstalling, outside the package): is the kept keyring entry still there, what remains on disk.
//! - `clean`: removes the probe's keyring entry and its own files.

#[cfg(not(windows))]
fn main() {
    println!("msix_probe: Windows only");
}

#[cfg(windows)]
fn main() {
    probe::main();
}

#[cfg(windows)]
mod probe {
    use std::io::{ErrorKind, Read, Write};
    use std::net::TcpListener;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, Instant};

    use whosmailing_auth::{AccountEmail, CredentialStore, KeyringStore};
    use whosmailing_net::Secret;

    /// The identity name `scripts/msix.py` gives the probe package: its storage folder starts with it.
    const PROBE_IDENTITY_NAME: &str = "WhosMailing.Probe";
    /// The keyring service of the entry that is kept, to see whether it survives the uninstall.
    const KEPT_SERVICE: &str = "WhosMailing.test.msix-probe";
    /// Not an address of anyone: `example.com` is reserved.
    const PROBE_ADDRESS: &str = "probe@example.com";
    /// The value written to the keyring. Not a secret.
    const PROBE_VALUE: &str = "msix-probe-value";
    /// The folder of the probe under each AppData root.
    const PROBE_FOLDER: &str = "WhosMailing.msix-probe";
    /// The file `seed` creates outside the package.
    const SEED_FILE: &str = "seed.txt";
    /// A file the run creates next to it, as SQLite creates its `-wal` next to an existing database.
    const SIDECAR_FILE: &str = "seed.txt-wal";
    /// The report, in the user's folder: not under AppData, so it is never redirected.
    const REPORT_FILE: &str = "msix-probe-report.txt";
    /// The variable that carries the address to PowerShell, so that it is never on a command line.
    const URL_VARIABLE: &str = "WHOSMAILING_PROBE_URL";
    /// How long the listener waits for the browser.
    const BROWSER_WAIT: Duration = Duration::from_secs(90);

    /// The AppData roots: the environment variable and the folder under the package's `LocalCache`.
    const ROOTS: [(&str, &str); 2] = [("APPDATA", "Roaming"), ("LOCALAPPDATA", "Local")];

    pub fn main() {
        let mode = std::env::args().nth(1);
        let mut report = Report::default();
        match mode.as_deref() {
            None => run(&mut report),
            Some("seed") => seed(&mut report),
            Some("check") => check(&mut report),
            Some("clean") => clean(&mut report),
            Some(_) => {
                println!("usage: msix_probe [seed | check | clean]");
                std::process::exit(2);
            }
        }
        report.save();
        if mode.is_none() {
            println!("Press Enter to close.");
            let _ = std::io::stdin().read_line(&mut String::new());
        }
    }

    /// The lines of the report, printed as they come.
    #[derive(Default)]
    struct Report(String);

    impl Report {
        fn line(&mut self, text: &str) {
            println!("{text}");
            self.0.push_str(text);
            self.0.push('\n');
        }

        fn save(&self) {
            if let Some(path) = variable("USERPROFILE").map(|home| home.join(REPORT_FILE)) {
                match std::fs::write(&path, &self.0) {
                    Ok(()) => println!("Report: %USERPROFILE%\\{REPORT_FILE}"),
                    Err(error) => println!("The report was not written ({:?})", error.kind()),
                }
            }
        }
    }

    fn variable(name: &str) -> Option<PathBuf> {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    }

    /// A path with the user's folder written as `%USERPROFILE%`, so that a report can be passed on.
    fn shown(path: &Path) -> String {
        match variable("USERPROFILE").and_then(|home| path.strip_prefix(home).ok()) {
            Some(rest) => format!("%USERPROFILE%\\{}", rest.display()),
            None => path.display().to_string(),
        }
    }

    fn yes(value: bool) -> &'static str {
        if value { "yes" } else { "no" }
    }

    /// The package's storage folders, present once the package has run.
    fn package_folders() -> Vec<PathBuf> {
        let Some(packages) = variable("LOCALAPPDATA").map(|local| local.join("Packages")) else {
            return Vec::new();
        };
        let prefix = format!("{PROBE_IDENTITY_NAME}_");
        std::fs::read_dir(packages)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(&prefix))
            .map(|entry| entry.path())
            .collect()
    }

    fn kept_entry() -> Option<(KeyringStore, AccountEmail)> {
        let account = AccountEmail::parse(PROBE_ADDRESS).ok()?;
        Some((KeyringStore::with_service(KEPT_SERVICE), account))
    }

    fn seed(report: &mut Report) {
        for (name, _) in ROOTS {
            let Some(folder) = variable(name).map(|root| root.join(PROBE_FOLDER)) else {
                report.line(&format!("seed {name}: the variable is not set"));
                continue;
            };
            let done = std::fs::create_dir_all(&folder)
                .and_then(|()| std::fs::write(folder.join(SEED_FILE), "seed\n"));
            report.line(&format!("seed {name}: {}", yes(done.is_ok())));
        }
    }

    fn run(report: &mut Report) {
        match std::env::current_exe() {
            Ok(exe) => {
                report.line(&format!("executable: {}", shown(&exe)));
                let installed = exe.to_string_lossy().contains("\\WindowsApps\\");
                report.line(&format!("under WindowsApps: {}", yes(installed)));
            }
            Err(error) => report.line(&format!("executable: unknown ({:?})", error.kind())),
        }
        report.line(&format!(
            "package storage folders: {}",
            package_folders().len()
        ));
        keyring(report);
        app_data(report);
        loopback(report);
    }

    /// Set, read back and delete under a service of this process, then leave one entry for `check`.
    fn keyring(report: &mut Report) {
        let service = format!("WhosMailing.test.{}", std::process::id());
        let Ok(account) = AccountEmail::parse(PROBE_ADDRESS) else {
            report.line("keyring: the probe address was refused");
            return;
        };
        let store = KeyringStore::with_service(service);
        let value = Secret::new(PROBE_VALUE);
        let set = store.set(&account, &value).is_ok();
        let read = matches!(store.get(&account), Ok(Some(found)) if found.ct_eq(PROBE_VALUE));
        let deleted = matches!(store.delete(&account), Ok(true));
        report.line(&format!(
            "keyring round trip: set {}, read back {}, deleted {}",
            yes(set),
            yes(read),
            yes(deleted)
        ));
        if let Some((kept, account)) = kept_entry() {
            let before = matches!(kept.get(&account), Ok(Some(_)));
            let written = kept.set(&account, &value).is_ok();
            report.line(&format!(
                "kept keyring entry: there before {}, written {}",
                yes(before),
                yes(written)
            ));
        }
    }

    /// Appends to the seeded file, creates new files, and says which of them are in the package's storage.
    fn app_data(report: &mut Report) {
        for (name, cache) in ROOTS {
            let Some(folder) = variable(name).map(|root| root.join(PROBE_FOLDER)) else {
                report.line(&format!("{name}: the variable is not set"));
                continue;
            };
            let seeded = folder.join(SEED_FILE);
            let existed = seeded.is_file();
            let made = std::fs::create_dir_all(&folder).is_ok();
            let appended = existed
                && std::fs::OpenOptions::new()
                    .append(true)
                    .open(&seeded)
                    .and_then(|mut file| file.write_all(b"appended inside\n"))
                    .is_ok();
            let created = made
                && std::fs::write(folder.join("new.txt"), "new\n").is_ok()
                && std::fs::write(folder.join(SIDECAR_FILE), "sidecar\n").is_ok();
            let read = std::fs::read_to_string(folder.join("new.txt")).is_ok_and(|t| t == "new\n");
            report.line(&format!(
                "{name}: seed there {}, appended {}, created {}, read back {}",
                yes(existed),
                yes(appended),
                yes(created),
                yes(read)
            ));
            for file in [SEED_FILE, "new.txt", SIDECAR_FILE] {
                let redirected = package_folders().iter().any(|package| {
                    package
                        .join("LocalCache")
                        .join(cache)
                        .join(PROBE_FOLDER)
                        .join(file)
                        .is_file()
                });
                report.line(&format!(
                    "{name}: {file} in the package storage {}",
                    yes(redirected)
                ));
            }
        }
    }

    /// Listens on `127.0.0.1`, asks the default browser to open the address and waits for it.
    fn loopback(report: &mut Report) {
        let listener = match TcpListener::bind(("127.0.0.1", 0)) {
            Ok(listener) => listener,
            Err(error) => {
                report.line(&format!("loopback: cannot listen ({:?})", error.kind()));
                return;
            }
        };
        let port = match (listener.local_addr(), listener.set_nonblocking(true)) {
            (Ok(address), Ok(())) => address.port(),
            _ => {
                report.line("loopback: the listener cannot be set up");
                return;
            }
        };
        let opened = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(format!("Start-Process $env:{URL_VARIABLE}"))
            .env(URL_VARIABLE, format!("http://127.0.0.1:{port}/"))
            .status()
            .is_ok_and(|status| status.success());
        report.line(&format!("loopback: browser asked to open {}", yes(opened)));
        println!(
            "Waiting for the browser at http://127.0.0.1:{port}/ (open it by hand if needed)."
        );
        let deadline = Instant::now() + BROWSER_WAIT;
        let mut reached = false;
        while !reached && Instant::now() < deadline {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut request = [0u8; 2048];
                    let length = stream.read(&mut request).unwrap_or(0);
                    reached = request[..length].starts_with(b"GET ");
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 9\r\nConnection: close\r\n\r\nprobe ok\n",
                    );
                    connections(report);
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(error) => {
                    report.line(&format!("loopback: accept failed ({:?})", error.kind()));
                    return;
                }
            }
        }
        report.line(&format!(
            "loopback: the browser reached it {}",
            yes(reached)
        ));
        if !reached {
            connections(report);
        }
    }

    /// The TCP lines of `netstat -ano` owned by this process.
    fn connections(report: &mut Report) {
        let own = std::process::id().to_string();
        match Command::new("netstat").arg("-ano").output() {
            Ok(output) => {
                let text = String::from_utf8_lossy(&output.stdout).into_owned();
                let mine: Vec<&str> = text
                    .lines()
                    .filter(|line| line.split_whitespace().last() == Some(own.as_str()))
                    .collect();
                report.line(&format!("connections of this process: {}", mine.len()));
                for line in mine {
                    report.line(&format!("  {}", line.trim()));
                }
            }
            Err(error) => report.line(&format!("connections: netstat failed ({:?})", error.kind())),
        }
    }

    fn check(report: &mut Report) {
        if let Some((kept, account)) = kept_entry() {
            let there = matches!(kept.get(&account), Ok(Some(_)));
            report.line(&format!("kept keyring entry still there: {}", yes(there)));
        }
        report.line(&format!(
            "package storage folders: {}",
            package_folders().len()
        ));
        for (name, _) in ROOTS {
            let Some(folder) = variable(name).map(|root| root.join(PROBE_FOLDER)) else {
                continue;
            };
            for file in [SEED_FILE, "new.txt", SIDECAR_FILE] {
                let text = std::fs::read_to_string(folder.join(file));
                let what = match &text {
                    Ok(text) => format!("there, {} line(s)", text.lines().count()),
                    Err(_) => "absent".to_owned(),
                };
                report.line(&format!("{name} (real): {file} {what}"));
            }
        }
    }

    fn clean(report: &mut Report) {
        if let Some((kept, account)) = kept_entry() {
            let removed = matches!(kept.delete(&account), Ok(true));
            report.line(&format!("kept keyring entry removed: {}", yes(removed)));
        }
        for (name, _) in ROOTS {
            let Some(folder) = variable(name).map(|root| root.join(PROBE_FOLDER)) else {
                continue;
            };
            for file in [SEED_FILE, "new.txt", SIDECAR_FILE] {
                let _ = std::fs::remove_file(folder.join(file));
            }
            // Only succeeds when nothing else is in it.
            let gone = std::fs::remove_dir(&folder).is_ok();
            report.line(&format!("{name}: probe folder removed {}", yes(gone)));
        }
    }
}
