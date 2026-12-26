//! Process memory counters for diagnostics and the app-level benchmark.

use std::mem::size_of;

use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::GetCurrentProcess;

/// Memory counters of the current process reported by [`process_memory_counters`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessMemory {
    /// Current working set (resident memory) in bytes.
    pub working_set_bytes: u64,
    /// Peak working set in bytes since process start.
    pub peak_working_set_bytes: u64,
    /// Current committed private/pagefile bytes.
    pub pagefile_bytes: u64,
    /// Peak committed private/pagefile bytes.
    pub peak_pagefile_bytes: u64,
}

/// Reads current and peak working-set/commit counters for the current process.
///
/// Uses `K32GetProcessMemoryInfo` (kernel32, Windows 7+). Returns `None` when the query fails.
pub fn process_memory_counters() -> Option<ProcessMemory> {
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: u32::try_from(size_of::<PROCESS_MEMORY_COUNTERS>()).ok()?,
        ..PROCESS_MEMORY_COUNTERS::default()
    };
    // SAFETY: GetCurrentProcess returns a valid pseudo handle that needs no closing, and
    // `counters` is a writable PROCESS_MEMORY_COUNTERS with `cb` set to its byte size.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    if !ok.as_bool() {
        return None;
    }
    Some(ProcessMemory {
        working_set_bytes: u64::try_from(counters.WorkingSetSize).ok()?,
        peak_working_set_bytes: u64::try_from(counters.PeakWorkingSetSize).ok()?,
        pagefile_bytes: u64::try_from(counters.PagefileUsage).ok()?,
        peak_pagefile_bytes: u64::try_from(counters.PeakPagefileUsage).ok()?,
    })
}

/// Current working set of this process in bytes, or `None` when unavailable.
pub fn process_working_set_bytes() -> Option<u64> {
    process_memory_counters().map(|memory| memory.working_set_bytes)
}
