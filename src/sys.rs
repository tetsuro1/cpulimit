// cpulimit - a CPU usage limiter
//
// Copyright (C) 2005-2012, by:  Angelo Marletta <angelo dot marletta at gmail dot com>
// Rewritten in Rust on 2027-01-01, based on the original C sources.
//
// This program is free software; you can redistribute it and/or
// modify it under the terms of the GNU General Public License
// as published by the Free Software Foundation; either version 2
// of the License, or (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.

//! Safe wrappers of the system calls missing from the standard library.

use std::time::Duration;

use crate::process::Pid;

/// The nice value we try to reach.
const BEST_PRIORITY: libc::c_int = -10;

pub fn own_pid() -> Pid {
    std::process::id() as Pid
}

/// Number of online cpus.
pub fn cpu_count() -> u32 {
    // SAFETY: no pointers involved.
    let count = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
    u32::try_from(count).unwrap_or(1).max(1)
}

/// Pids are lower than this value.
pub fn pid_max() -> Pid {
    if cfg!(target_os = "linux") {
        std::fs::read_to_string("/proc/sys/kernel/pid_max")
            .ok()
            .and_then(|max| max.trim().parse().ok())
            .unwrap_or(Pid::MAX)
    } else {
        100_000
    }
}

/// Send a signal, or just check whether it could be sent if `signal` is 0.
pub fn kill(pid: Pid, signal: libc::c_int) -> std::io::Result<()> {
    // Zero and negative values would address whole groups of processes
    assert!(pid > 0, "invalid pid {pid}");
    // SAFETY: no pointers involved.
    match unsafe { libc::kill(pid, signal) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

/// Like std::thread::sleep(), but it returns early when a signal is caught.
pub fn sleep(duration: Duration) {
    let time = libc::timespec {
        tv_sec: duration.as_secs() as _,
        tv_nsec: duration.subsec_nanos() as _,
    };
    // SAFETY: the pointer is valid, and the remaining time isn't requested.
    unsafe { libc::nanosleep(&time, std::ptr::null_mut()) };
}

/// Get the best available priority for ourselves. Return it if it was improved.
pub fn increase_priority() -> Option<libc::c_int> {
    // SAFETY: no pointers involved.
    let initial = unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) };
    let mut priority = initial;
    while priority > BEST_PRIORITY
        // SAFETY: no pointers involved.
        && unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, priority - 1) } == 0
    {
        priority -= 1;
    }
    (priority != initial).then_some(priority)
}
