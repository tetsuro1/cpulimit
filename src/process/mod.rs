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

//! Information about the running processes.
//!
//! Every platform module provides:
//! - `get(pid)`: information about a process, `None` if it doesn't exist;
//! - `all()`: information about all the processes;
//! - `command(pid)`: the name or path used to start a process;
//! - `executable(pid)`: the path of its executable file.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

use crate::sys;

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(target_os = "freebsd")]
#[path = "freebsd.rs"]
mod platform;
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "freebsd")))]
compile_error!("Platform not supported");

pub type Pid = libc::pid_t;

#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub pid: Pid,
    pub ppid: Pid,
    /// In a unit that depends on the platform. It tells apart processes that reuse a pid.
    pub start_time: u64,
    pub cpu_time: Duration,
    /// Already terminated, but not yet waited by its parent.
    pub zombie: bool,
}

/// Result of the search of a process.
#[derive(Debug, PartialEq)]
pub enum Lookup {
    Found(Pid),
    /// It exists, but we can't send signals to it.
    NotAllowed,
    NotFound,
}

pub fn find_by_pid(pid: Pid) -> Lookup {
    match sys::kill(pid, 0) {
        Ok(()) => Lookup::Found(pid),
        Err(error) if error.raw_os_error() == Some(libc::EPERM) => Lookup::NotAllowed,
        Err(_) => Lookup::NotFound,
    }
}

/// Find an instance of a program, given its file name or its path.
/// The ones we are allowed to control are preferred.
pub fn find_by_name(name: &OsStr) -> Lookup {
    let mut result = Lookup::NotFound;
    for process in platform::all() {
        if process.zombie || !matches_name(process.pid, name) {
            continue;
        }
        match find_by_pid(process.pid) {
            Lookup::Found(pid) => return Lookup::Found(pid),
            Lookup::NotAllowed => result = Lookup::NotAllowed,
            Lookup::NotFound => {}
        }
    }
    result
}

fn matches_name(pid: Pid, name: &OsStr) -> bool {
    let command = platform::command(pid);
    if !name.as_bytes().contains(&b'/') {
        return command.is_some_and(|command| Path::new(&command).file_name() == Some(name));
    }
    // The process can be started with a different path, so look at the actual executable too
    command.is_some_and(|command| command == name)
        || match (platform::executable(pid), std::fs::canonicalize(name)) {
            (Some(executable), Ok(path)) => executable == path,
            _ => false,
        }
}

/// The given process and, if requested, all its descendants. Terminated processes are left out.
pub fn family(pid: Pid, include_children: bool) -> Vec<Process> {
    let mut family = if include_children {
        descendants(pid, platform::all())
    } else {
        platform::get(pid).into_iter().collect()
    };
    family.retain(|process| !process.zombie);
    family
}

/// Extract a process and its descendants.
fn descendants(root: Pid, all: Vec<Process>) -> Vec<Process> {
    let mut children: HashMap<Pid, Vec<Pid>> = HashMap::new();
    for process in &all {
        children.entry(process.ppid).or_default().push(process.pid);
    }
    let mut found = HashSet::from([root]);
    let mut pending = vec![root];
    while let Some(pid) = pending.pop() {
        for &child in children.get(&pid).into_iter().flatten() {
            if found.insert(child) {
                pending.push(child);
            }
        }
    }
    all.into_iter()
        .filter(|process| found.contains(&process.pid))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn process(pid: Pid, ppid: Pid) -> Process {
        Process {
            pid,
            ppid,
            start_time: 0,
            cpu_time: Duration::ZERO,
            zombie: false,
        }
    }

    #[test]
    fn descendants_at_any_depth() {
        let all = vec![
            process(1, 0),
            process(30, 20), // listed before its parent
            process(10, 1),
            process(20, 10),
            process(21, 10),
            process(40, 1),
        ];
        let mut pids: Vec<Pid> = descendants(10, all).iter().map(|p| p.pid).collect();
        pids.sort_unstable();
        assert_eq!(pids, [10, 20, 21, 30]);
    }

    #[test]
    fn descendants_ends_on_loops() {
        // It can happen, as the list isn't read atomically
        let all = vec![process(10, 11), process(11, 10)];
        assert_eq!(descendants(10, all).len(), 2);
    }

    #[test]
    fn own_process() {
        let own = family(sys::own_pid(), false);
        assert_eq!(own.len(), 1);
        assert_eq!(own[0].pid, sys::own_pid());
        assert_eq!(own[0].ppid as u32, std::os::unix::process::parent_id());
        assert!(own[0].start_time > 0);
        assert!(platform::all().iter().any(|p| p.pid == own[0].pid));
    }

    #[test]
    fn child_until_it_terminates() {
        let mut child = Command::new("sleep").arg("60").spawn().unwrap();
        let pid = child.id() as Pid;
        let listed = || family(sys::own_pid(), true).iter().any(|p| p.pid == pid);
        assert!(listed());
        assert_eq!(find_by_pid(pid), Lookup::Found(pid));
        child.kill().unwrap();
        // Now it becomes a zombie
        while !family(pid, false).is_empty() {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(!listed());
        child.wait().unwrap();
        assert_eq!(find_by_pid(pid), Lookup::NotFound);
    }

    #[test]
    fn name_of_own_process() {
        let path = std::env::current_exe().unwrap();
        let name = path.file_name().unwrap();
        assert!(matches_name(sys::own_pid(), path.as_os_str()));
        assert!(matches_name(sys::own_pid(), name));
        let prefix = OsStr::from_bytes(&name.as_bytes()[..name.len() - 1]);
        assert!(!matches_name(sys::own_pid(), prefix));
        assert!(!matches_name(sys::own_pid(), OsStr::new("")));
    }
}
