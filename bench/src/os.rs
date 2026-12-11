//! What the operating system tells a process about itself: CPU time and
//! peak resident memory. Memory readings need Linux; elsewhere they are
//! unavailable, never zero.

/// CPU time this process has used, user and system together, in
/// nanoseconds.
pub fn cpu_time_ns() -> Option<u64> {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `ts` is a valid, writable timespec.
    let r = unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts) };
    if r != 0 {
        return None;
    }
    let secs = u64::try_from(ts.tv_sec).ok()?;
    let nanos = u64::try_from(ts.tv_nsec).ok()?;
    Some(secs * 1_000_000_000 + nanos)
}

/// Resets the peak resident memory to the current one. False if the
/// kernel refused or this isn't Linux.
pub fn reset_peak_rss() -> bool {
    cfg!(target_os = "linux") && std::fs::write("/proc/self/clear_refs", "5").is_ok()
}

/// The peak resident memory since the start or the last reset, in bytes.
pub fn peak_rss_bytes() -> Option<u64> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let kb = field(&status, "VmHWM:")?.strip_suffix("kB")?.trim().parse::<u64>().ok()?;
    Some(kb * 1024)
}

/// The processor's model name.
pub fn cpu_model() -> Option<String> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let info = std::fs::read_to_string("/proc/cpuinfo").ok()?;
    field(&info, "model name").map(|v| v.trim_start_matches(':').trim().to_string())
}

/// The rest of the first line of `text` that starts with `key`, trimmed.
fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|l| l.strip_prefix(key)).map(str::trim)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::alone::alone;

    #[test]
    fn cpu_clock_advances() {
        alone("os::tests::cpu_clock_advances", || {
            let a = cpu_time_ns().unwrap();
            let mut x = 0u64;
            for i in 0..5_000_000u64 {
                x = std::hint::black_box(x.wrapping_add(i));
            }
            assert!(cpu_time_ns().unwrap() > a);
        });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn peak_resets_and_grows() {
        alone("os::tests::peak_resets_and_grows", || {
            assert!(reset_peak_rss());
            let before = peak_rss_bytes().unwrap();
            let v = vec![1u8; 64 << 20];
            std::hint::black_box(&v);
            assert!(peak_rss_bytes().unwrap() >= before + (60 << 20));
        });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cpu_model_is_known() {
        assert!(cpu_model().is_some());
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn memory_readings_are_unavailable_off_linux() {
        assert!(!reset_peak_rss());
        assert_eq!(peak_rss_bytes(), None);
    }
}
