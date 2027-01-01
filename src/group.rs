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

//! The processes being limited, and the estimation of their cpu usage.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::process::{self, Pid, Process};
use crate::sys;

/// Weight of the last sample in the estimation of the cpu usage.
const ALPHA: f64 = 0.08;
/// Samples over a shorter time are not reliable.
const MIN_INTERVAL: Duration = Duration::from_millis(20);

struct Member {
    start_time: u64,
    cpu_time: Duration,
    /// Estimated cpu usage, where 1.0 is a whole cpu. Unknown until the 2nd sample.
    usage: Option<f64>,
}

impl Member {
    fn new(process: &Process) -> Self {
        Member {
            start_time: process.start_time,
            cpu_time: process.cpu_time,
            usage: None,
        }
    }

    /// Update the estimation, given the time elapsed since the previous one.
    fn sample(&mut self, process: &Process, elapsed: Duration) {
        let used = process.cpu_time.saturating_sub(self.cpu_time);
        let sample = used.as_secs_f64() / elapsed.as_secs_f64();
        self.usage = Some(match self.usage {
            Some(usage) => (1.0 - ALPHA) * usage + ALPHA * sample,
            None => sample,
        });
        self.cpu_time = process.cpu_time;
    }
}

/// A process and, optionally, its descendants.
///
/// Members can be stopped, but they are always resumed when they leave the group or when the
/// group is dropped.
pub struct ProcessGroup {
    target: Pid,
    include_children: bool,
    members: HashMap<Pid, Member>,
    last_update: Instant,
}

impl ProcessGroup {
    pub fn new(target: Pid, include_children: bool) -> Self {
        let mut group = ProcessGroup {
            target,
            include_children,
            members: HashMap::new(),
            last_update: Instant::now(),
        };
        group.update();
        group
    }

    /// Look for the current members, and estimate their cpu usage.
    pub fn update(&mut self) {
        let now = Instant::now();
        self.replace_members(process::family(self.target, self.include_children), now);
    }

    fn replace_members(&mut self, processes: Vec<Process>, now: Instant) {
        let elapsed = now.saturating_duration_since(self.last_update);
        let mut previous = std::mem::take(&mut self.members);
        for process in processes {
            // Never control ourselves: once stopped, nobody could resume the group
            if process.pid == sys::own_pid() {
                continue;
            }
            let member = match previous.remove(&process.pid) {
                // Otherwise the pid has been reused by a new process
                Some(mut member) if member.start_time == process.start_time => {
                    if elapsed >= MIN_INTERVAL {
                        member.sample(&process, elapsed);
                    }
                    member
                }
                _ => Member::new(&process),
            };
            self.members.insert(process.pid, member);
        }
        // These ones may be still alive, if they left the group because their parent died.
        // In that case nobody else would resume them.
        for pid in previous.into_keys() {
            let _ = sys::kill(pid, libc::SIGCONT);
        }
        if elapsed >= MIN_INTERVAL {
            self.last_update = now;
        }
    }

    pub fn len(&self) -> usize {
        self.members.len()
    }

    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    /// Estimated cpu usage of the whole group, `None` if it's still unknown.
    pub fn usage(&self) -> Option<f64> {
        self.members
            .values()
            .filter_map(|member| member.usage)
            .fold(None, |total, usage| Some(total.unwrap_or(0.0) + usage))
    }

    pub fn resume(&mut self, verbose: bool) {
        self.signal(libc::SIGCONT, "SIGCONT", verbose);
    }

    pub fn stop(&mut self, verbose: bool) {
        self.signal(libc::SIGSTOP, "SIGSTOP", verbose);
    }

    /// Send a signal to all the members, and forget the ones that can't receive it.
    fn signal(&mut self, signal: libc::c_int, name: &str, verbose: bool) {
        self.members.retain(|&pid, _| {
            let sent = sys::kill(pid, signal);
            if let Err(error) = &sent {
                if verbose {
                    err!("{name} failed for process {pid}: {error}\n");
                }
            }
            sent.is_ok()
        });
    }
}

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        self.resume(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Signals are sent to members, so use a pid that can't exist
    const PID: Pid = Pid::MAX;

    fn process(start_time: u64, cpu_ms: u64) -> Process {
        Process {
            pid: PID,
            ppid: 1,
            start_time,
            cpu_time: Duration::from_millis(cpu_ms),
            zombie: false,
        }
    }

    fn close_to(usage: Option<f64>, expected: f64) -> bool {
        usage.is_some_and(|usage| (usage - expected).abs() < 1e-9)
    }

    #[test]
    fn usage_estimation() {
        let mut group = ProcessGroup::new(PID, false);
        assert!(group.is_empty());
        let start = group.last_update;
        let at = |ms| start + Duration::from_millis(ms);

        group.replace_members(vec![process(5, 1000)], at(100));
        assert_eq!(group.usage(), None);
        group.replace_members(vec![process(5, 1050)], at(200));
        assert!(close_to(group.usage(), 0.5));
        // Too early: nothing changes, and the time isn't lost
        group.replace_members(vec![process(5, 1060)], at(210));
        assert!(close_to(group.usage(), 0.5));
        group.replace_members(vec![process(5, 1150)], at(300));
        assert!(close_to(group.usage(), 0.92 * 0.5 + 0.08 * 1.0));
        // Same pid, another process
        group.replace_members(vec![process(6, 10)], at(400));
        assert_eq!(group.usage(), None);
        group.replace_members(vec![], at(500));
        assert!(group.is_empty());
    }

    #[test]
    fn never_includes_ourselves() {
        assert!(ProcessGroup::new(sys::own_pid(), false).is_empty());
    }
}
