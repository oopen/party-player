//! Background scheduling helpers for CPU-intensive analysis work.

/// Nice value applied to background analysis threads on Unix hosts.
pub const BACKGROUND_NICE: i32 = 10;

/// Best-effort lowering of the calling thread's CPU scheduling priority.
///
/// Linux/Android identify tasks by thread ID for `PRIO_PROCESS`, so this only affects the
/// current analysis worker or Rayon inference thread and never lowers the audio, UI or main
/// process priority. Returns `true` when the priority was lowered (or was already lowered);
/// other platforms are a no-op returning `false`.
pub fn lower_current_thread_priority() -> bool {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let tid = rustix::thread::gettid();
        match rustix::process::getpriority_process(Some(tid)) {
            Ok(current) if current >= BACKGROUND_NICE => true,
            _ => rustix::process::setpriority_process(Some(tid), BACKGROUND_NICE).is_ok(),
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn lowers_current_thread_priority_without_affecting_the_process() {
        let parent_tid = rustix::thread::gettid();
        let parent_before =
            rustix::process::getpriority_process(Some(parent_tid)).expect("read parent priority");
        let (before, after, lowered) = std::thread::spawn(|| {
            let tid = rustix::thread::gettid();
            let before =
                rustix::process::getpriority_process(Some(tid)).expect("read thread priority");
            let lowered = lower_current_thread_priority();
            let after =
                rustix::process::getpriority_process(Some(tid)).expect("read lowered priority");
            (before, after, lowered)
        })
        .join()
        .expect("priority test thread");
        assert!(lowered, "lowering a fresh thread priority should succeed");
        assert!(after >= before);
        assert!(after >= BACKGROUND_NICE);
        let parent_after = rustix::process::getpriority_process(Some(parent_tid))
            .expect("read parent priority after");
        assert_eq!(parent_after, parent_before);
    }
}
