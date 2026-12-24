//! Resident-set-size measurement of the current process (spec §7).
//!
//! - Peak RSS: Windows `GetProcessMemoryInfo` → `PeakWorkingSetSize`
//!   (`windows-sys`); Linux `/proc/self/status` `VmHWM` (std only); macOS
//!   `getrusage(RUSAGE_SELF).ru_maxrss` (bytes on macOS, via `libc`). Other
//!   targets: `None`.
//! - Current RSS: `memory-stats` `physical_mem`.
//!
//! This is the only module of the crate containing `unsafe` (FFI calls), each
//! block allowed locally with a `SAFETY` comment.

/// Bytes per reported megabyte (decimal MB, like the spec's memory budget).
pub const BYTES_PER_MB: f64 = 1_000_000.0;

/// Peak resident set size of this process since it started, in bytes.
/// `None` when the platform is unsupported or the OS call fails.
pub fn peak_rss_bytes() -> Option<u64> {
    peak_impl()
}

/// Current resident set size (working set on Windows), in bytes.
pub fn current_rss_bytes() -> Option<u64> {
    memory_stats::memory_stats().map(|m| m.physical_mem as u64)
}

/// Bytes → decimal megabytes, rounded to 0.01 MB.
pub fn to_mb(bytes: u64) -> f64 {
    (bytes as f64 / BYTES_PER_MB * 100.0).round() / 100.0
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn peak_impl() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    let cb = u32::try_from(size_of::<PROCESS_MEMORY_COUNTERS>()).ok()?;
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb,
        ..PROCESS_MEMORY_COUNTERS::default()
    };
    // SAFETY: `GetCurrentProcess` takes no arguments and returns a constant
    // pseudo-handle that needs no closing and is valid for the whole process.
    // `GetProcessMemoryInfo` writes at most `cb` bytes into `counters`, which is
    // a properly aligned, live, exclusively borrowed `PROCESS_MEMORY_COUNTERS`
    // of exactly `cb` bytes; no pointer outlives the call.
    let ok = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &raw mut counters, cb) };
    (ok != 0).then_some(counters.PeakWorkingSetSize as u64)
}

#[cfg(target_os = "linux")]
fn peak_impl() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    parse_vm_hwm(&status)
}

/// Parses the `VmHWM:  123456 kB` line of `/proc/self/status` into bytes.
#[cfg(any(target_os = "linux", test))]
fn parse_vm_hwm(status: &str) -> Option<u64> {
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    let mut parts = line["VmHWM:".len()..].split_whitespace();
    let value: u64 = parts.next()?.parse().ok()?;
    let unit = parts.next().unwrap_or("kB");
    let mult = match unit {
        "kB" | "KB" | "kb" => 1024,
        "mB" | "MB" => 1024 * 1024,
        "B" => 1,
        _ => return None,
    };
    value.checked_mul(mult)
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn peak_impl() -> Option<u64> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: `usage` points to writable memory sized and aligned for one
    // `libc::rusage`; `getrusage` fills it completely on success (return 0)
    // and does not retain the pointer.
    let rc = unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) };
    if rc != 0 {
        return None;
    }
    // SAFETY: `getrusage` returned 0, so the struct is fully initialized (it
    // was also zero-initialized, and `rusage` is plain old data).
    let usage = unsafe { usage.assume_init() };
    // macOS reports `ru_maxrss` in bytes (Linux would use KiB).
    u64::try_from(usage.ru_maxrss).ok()
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn peak_impl() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vm_hwm_parsing() {
        let s = "Name:\tx\nVmPeak:\t  2000 kB\nVmHWM:\t    1500 kB\nVmRSS:\t 1000 kB\n";
        assert_eq!(parse_vm_hwm(s), Some(1500 * 1024));
        assert_eq!(parse_vm_hwm("VmRSS: 1 kB\n"), None);
        assert_eq!(parse_vm_hwm("VmHWM: abc kB\n"), None);
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    #[test]
    fn peak_is_at_least_a_touched_allocation() {
        // Touch 64 MB so the peak is certainly above it, then compare.
        let mut v = vec![0u8; 64 << 20];
        for i in (0..v.len()).step_by(4096) {
            v[i] = 1;
        }
        std::hint::black_box(&v);
        let peak = peak_rss_bytes().expect("peak RSS available on this platform");
        assert!(peak >= 64 << 20, "peak {peak} < 64 MiB");
        let cur = current_rss_bytes().expect("current RSS");
        assert!(cur > 0);
    }
}
