# examples

`confirm_window.rs` shows the native confirmation window of a real Trash move move with a fixed fake fact sheet and
prints `confirmed` or `declined` (spec `docs/specs/07-trash.md` section 18, step 0). It opens no database, no
network and no webview. It is built by `cargo build -p whosmailing-app --example confirm_window` and **run by hand**, never
by a test or an agent: `cargo run -p whosmailing-app --example confirm_window -- [--language fr|en] [--rtl | --long] [--gone] [--resumed] [--sent | --sent-one]`
(French by default; an unknown code prints `declined`). The English window has not been seen by a person yet.

Check on each OS: Enter gives `declined` (the first button is the safe one), Escape and the close box give `declined`,
only a click on the second button gives `confirmed`.

`webrtc_probe.rs` (Windows only, run by hand: `cargo run -p whosmailing-app --example webrtc_probe [-- --all]`) measures whether WebRTC sends UDP from the real web view with and without the WebRTC browser flag, strictly on loopback (a TURN server address `127.0.0.2`, relay policy, a UDP socket that counts datagrams, a page served from `127.0.0.1`, an isolated temporary profile folder removed afterwards). It needs its own control: the variant without the flag must receive datagrams, or the zero proves nothing. Exit 0 proven, 1 the flag does not stop it, 2 could not run.

`msix_probe.rs` (Windows only) is the probe of spec 10 D6, the program of the package `python scripts/msix.py --probe` builds
(never a release file). It is **run by hand by the user in Windows Sandbox**, never by a test or an agent: `seed` before
registering the package, no argument from the Start menu inside it, `check` after uninstalling, `clean` at the end. It
touches only names of its own (keyring services `WhosMailing.test.*`, folders `WhosMailing.msix-probe`,
`%USERPROFILE%\msix-probe-report.txt`, a `127.0.0.1` listener). Steps: `scripts/msix/README.md`.
