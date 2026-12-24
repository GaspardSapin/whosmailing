//! Does WebRTC send UDP from the real web view, with the shipped browser arguments? (spec 08 I47, audit S8-3)
//!
//! Windows only, run by hand: `cargo run -p whosmailing-app --example webrtc_probe` (add `--all` to also run the variant
//! with an initialization script). It is never run by a test or by `make ci`.
//!
//! It runs one child process per variant. Each child opens a real WebView2 window (through
//! `lockdown::probe_window`, which goes through `apply_browser_args_with`) on an isolated temporary profile folder,
//! loads an inline page served from the loopback listener (`data:` URLs need a Tauri feature the app does not enable) and creates an `RTCPeerConnection` that is allowed nothing but one TURN server at
//! `127.0.0.2:<port>` over UDP, with `iceTransportPolicy: 'relay'` (no host candidate, so no mDNS announcement on the
//! local network). A UDP socket bound to that address counts the datagrams that arrive for [`COUNT_SECONDS`]. The page
//! reports its progress with image requests to a loopback TCP listener (`127.0.0.1`), which proves the code really
//! ran. **Everything stays on loopback**: no STUN server, no other address, nothing leaves the machine.
//!
//! Variants:
//! - `without`: the shipped arguments minus the WebRTC flag. The positive control: it must receive datagrams, or a
//!   zero elsewhere proves nothing.
//! - `shipped`: [`WEBVIEW2_BROWSER_ARGS`] as the app uses them.
//! - `script` (with `--all`): the arguments without the flag, plus an initialization script that removes
//!   `RTCPeerConnection` before any page script, in every frame.
//!
//! The last line printed is `VERDICT ...`; the exit code is 0 when the control saw datagrams and the shipped variant
//! saw none, 1 otherwise, 2 when the probe could not run.

#[cfg(not(windows))]
fn main() {
    println!("webrtc_probe: Windows only (WebView2)");
}

#[cfg(windows)]
fn main() {
    probe::main();
}

#[cfg(windows)]
mod probe {
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener, UdpSocket};
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use whosmailing_app::lockdown::{WEBRTC_POLICY_FLAG, WEBVIEW2_BROWSER_ARGS, probe_window};

    /// How long the child counts datagrams after the window is built.
    const COUNT_SECONDS: u64 = 8;
    /// The loopback address of the fake TURN server (127.0.0.0/8 is all loopback; `.2` is not `localhost`).
    const TURN_HOST: &str = "127.0.0.2";
    /// The script of the `script` variant: no `RTCPeerConnection` in any frame.
    const REMOVE_WEBRTC_SCRIPT: &str = "for (const n of ['RTCPeerConnection','webkitRTCPeerConnection','RTCDataChannel','RTCSessionDescription']) { try { Object.defineProperty(window, n, { value: undefined, configurable: false, writable: false }); } catch (e) {} }";
    /// The prefix of the temporary profile folders (removed by the parent after each child).
    const PROFILE_PREFIX: &str = "whosmailing-webrtc-probe-";

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if let Some(at) = args.iter().position(|a| a == "--child") {
            let (Some(variant), Some(dir)) = (args.get(at + 1), args.get(at + 2)) else {
                eprintln!("--child needs a variant and a folder");
                std::process::exit(2);
            };
            child(variant, PathBuf::from(dir));
            return;
        }
        parent(args.iter().any(|a| a == "--all"));
    }

    fn parent(all: bool) {
        let mut variants = vec!["without", "shipped"];
        if all {
            variants.push("script");
        }
        let exe = std::env::current_exe().expect("current exe");
        let mut counts: Vec<(&str, Option<u64>)> = Vec::new();
        for variant in variants {
            let dir = std::env::temp_dir()
                .join(format!("{PROFILE_PREFIX}{}-{variant}", std::process::id()));
            let _ = std::fs::create_dir_all(&dir);
            let out = Command::new(&exe)
                .args(["--child", variant])
                .arg(&dir)
                .env_remove("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS")
                .stdin(Stdio::null())
                .stderr(Stdio::inherit())
                .output();
            // Only the folder this run created, inside the temporary folder, with the probe's own prefix.
            if dir.starts_with(std::env::temp_dir())
                && dir
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with(PROFILE_PREFIX))
            {
                // WebView2 may still hold files for a moment after the child exits: retry a few times.
                for _ in 0..10 {
                    if std::fs::remove_dir_all(&dir).is_ok() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
            }
            let text = out
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default();
            let line = text
                .lines()
                .rev()
                .find(|l| l.starts_with("RESULT "))
                .unwrap_or("");
            println!("{variant}: {line}");
            let datagrams = line
                .split_whitespace()
                .find_map(|w| w.strip_prefix("datagrams="))
                .and_then(|n| n.parse::<u64>().ok());
            let ran = line.contains("ran=yes");
            counts.push((variant, if ran { datagrams } else { None }));
        }
        let get = |name: &str| {
            counts
                .iter()
                .find(|(v, _)| *v == name)
                .and_then(|(_, n)| *n)
        };
        let (control, shipped) = (get("without"), get("shipped"));
        let verdict = match (control, shipped) {
            (Some(c), Some(0)) if c > 0 => {
                "PROVEN: the control received datagrams and the shipped arguments none"
            }
            (Some(0), _) => {
                "NOT PROVEN: the control received no datagram, so a zero proves nothing"
            }
            (Some(_), Some(_)) => {
                "FLAG DOES NOT STOP WEBRTC: the shipped arguments received datagrams"
            }
            _ => "PROBE COULD NOT RUN: a page did not report that its code ran",
        };
        println!("VERDICT {verdict}");
        let code = match (control, shipped) {
            (Some(c), Some(0)) if c > 0 => 0,
            (Some(_), Some(_)) => 1,
            _ => 2,
        };
        std::process::exit(code);
    }

    fn page(turn_port: u16) -> String {
        let script = format!(
            "const report=(k,v)=>{{new Image().src='/r?'+k+'='+encodeURIComponent(v)+'&n='+Math.random();}};\
             try{{ if(typeof RTCPeerConnection==='undefined'){{report('rtc','undefined');}} else {{\
             const pc=new RTCPeerConnection({{iceTransportPolicy:'relay',iceServers:[{{urls:'turn:{TURN_HOST}:{turn_port}?transport=udp',username:'u',credential:'c'}}]}});\
             report('rtc','created');\
             pc.onicegatheringstatechange=()=>report('gathering',pc.iceGatheringState);\
             pc.onicecandidateerror=e=>report('candidateerror',String(e.errorCode));\
             pc.createDataChannel('d');\
             pc.createOffer().then(o=>pc.setLocalDescription(o)).then(()=>report('offer','set')).catch(e=>report('error',String(e)));\
             }} }}catch(e){{report('exception',String(e));}}"
        );
        format!("<!doctype html><title>probe</title><script>{script}</script>")
    }

    fn child(variant: &str, dir: PathBuf) {
        // The flag is followed by a space in the constant; the quoted resolver rule keeps its own spaces.
        let args = match variant {
            "shipped" => WEBVIEW2_BROWSER_ARGS.to_owned(),
            "without" | "script" => {
                WEBVIEW2_BROWSER_ARGS.replace(&format!("{WEBRTC_POLICY_FLAG} "), "")
            }
            other => {
                eprintln!("unknown variant {other}");
                std::process::exit(2);
            }
        };
        assert_eq!(args.contains(WEBRTC_POLICY_FLAG), variant == "shipped");
        let script = (variant == "script").then_some(REMOVE_WEBRTC_SCRIPT);

        let udp = UdpSocket::bind((TURN_HOST, 0)).expect("bind the fake TURN socket on loopback");
        udp.set_read_timeout(Some(Duration::from_millis(200)))
            .expect("timeout");
        let turn_port = udp.local_addr().expect("addr").port();
        let tcp =
            TcpListener::bind(("127.0.0.1", 0)).expect("bind the report listener on loopback");
        let report_port = tcp.local_addr().expect("addr").port();
        assert!(matches!(udp.local_addr(), Ok(SocketAddr::V4(a)) if a.ip().is_loopback()));

        let html = page(turn_port);
        let reports: Arc<Mutex<Vec<String>>> = Arc::default();
        let sink = Arc::clone(&reports);
        std::thread::spawn(move || {
            for stream in tcp.incoming().flatten() {
                let sink = Arc::clone(&sink);
                let html = html.clone();
                std::thread::spawn(move || {
                    let mut stream = stream;
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]);
                    if let Some(first) = head.lines().next()
                        && let Some(query) = first.split(" /r?").nth(1)
                    {
                        let pair = query.split(['&', ' ']).next().unwrap_or("");
                        if let Ok(mut v) = sink.lock() {
                            v.push(pair.to_owned());
                        }
                    }
                    let reply = if head.starts_with("GET / ") {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                            html.len()
                        )
                    } else {
                        "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n".to_owned()
                    };
                    let _ = stream.write_all(reply.as_bytes());
                });
            }
        });

        let datagrams = Arc::new(AtomicU32::new(0));
        let counter = Arc::clone(&datagrams);
        let deadline_secs = COUNT_SECONDS;
        let reports_for_end = Arc::clone(&reports);
        let variant_name = variant.to_owned();

        let url: tauri::Url = format!("http://127.0.0.1:{report_port}/")
            .parse()
            .expect("loopback url");

        tauri::Builder::default()
            .setup(move |app| {
                let handle = app.handle().clone();
                let _window = probe_window(&handle, &args, dir.clone(), url.clone(), script)?;
                let started = Instant::now();
                let udp = udp.try_clone()?;
                std::thread::spawn(move || {
                    let mut buf = [0u8; 2048];
                    while started.elapsed() < Duration::from_secs(deadline_secs) {
                        if udp.recv_from(&mut buf).is_ok() {
                            counter.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                    let seen = reports_for_end
                        .lock()
                        .map(|v| v.clone())
                        .unwrap_or_default();
                    let ran = seen.iter().any(|r| r.starts_with("rtc="));
                    println!(
                        "RESULT variant={variant_name} datagrams={} ran={} page=[{}]",
                        datagrams.load(Ordering::SeqCst),
                        if ran { "yes" } else { "no" },
                        seen.join(",")
                    );
                    let _ = std::io::stdout().flush();
                    handle.exit(0);
                });
                Ok(())
            })
            .run(tauri::generate_context!())
            .expect("run the probe window");
    }
}
