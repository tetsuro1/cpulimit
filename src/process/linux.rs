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

use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use super::{Pid, Process};

pub fn get(pid: Pid) -> Option<Process> {
    parse_stat(pid, &fs::read(format!("/proc/{pid}/stat")).ok()?)
}

pub fn all() -> Vec<Process> {
    let entries = match fs::read_dir("/proc") {
        Ok(entries) => entries,
        Err(error) => {
            err!("/proc: {error}\n");
            return Vec::new();
        }
    };
    entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .filter_map(get)
        .collect()
}

/// It's `None` for kernel threads, and for a moment while a process is calling exec().
pub fn command(pid: Pid) -> Option<OsString> {
    let mut line = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let end = line.iter().position(|&b| b == 0).unwrap_or(line.len());
    line.truncate(end);
    (!line.is_empty()).then(|| OsString::from_vec(line))
}

pub fn executable(pid: Pid) -> Option<PathBuf> {
    fs::read_link(format!("/proc/{pid}/exe")).ok()
}

fn ticks_per_second() -> u64 {
    static TICKS: OnceLock<u64> = OnceLock::new();
    *TICKS.get_or_init(|| {
        // SAFETY: no pointers involved.
        let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        u64::try_from(ticks).ok().filter(|&t| t > 0).unwrap_or(100)
    })
}

/// Parse the content of /proc/PID/stat, see proc_pid_stat(5).
fn parse_stat(pid: Pid, stat: &[u8]) -> Option<Process> {
    // The 2nd field is the command name in parentheses. It can contain anything, even spaces
    // and parentheses, so skip it all.
    let name_end = stat.iter().rposition(|&b| b == b')')?;
    let rest = std::str::from_utf8(&stat[name_end + 1..]).ok()?;
    let fields: Vec<&str> = rest.split_ascii_whitespace().collect();
    // Fields are numbered as in the manual
    let field = |number: usize| fields.get(number - 3).copied();
    let number = |n: usize| field(n)?.parse::<u64>().ok();

    let ticks = number(14)?.checked_add(number(15)?)?;
    Some(Process {
        pid,
        ppid: field(4)?.parse().ok()?,
        start_time: number(22)?,
        cpu_time: Duration::from_secs_f64(ticks as f64 / ticks_per_second() as f64),
        zombie: matches!(field(3)?, "Z" | "X"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stat(name: &str, state: char, utime: u64) -> Vec<u8> {
        format!(
            "42 ({name}) {state} 7 42 42 0 -1 4194304 1 2 3 4 {utime} 50 600 700 20 0 1 0 \
             987654321000 1 2 3\n"
        )
        .into_bytes()
    }

    #[test]
    fn any_command_name() {
        for name in ["sh", "", "a b", "a) S 1 2", "((", "x\ny"] {
            let process = parse_stat(42, &stat(name, 'R', 100)).unwrap();
            assert_eq!(process.ppid, 7, "{name}");
            assert_eq!(process.start_time, 987_654_321_000);
            assert!(!process.zombie);
        }
    }

    #[test]
    fn long_cpu_time() {
        // 32 bits are not enough
        let process = parse_stat(42, &stat("sh", 'R', 50_000_000_000)).unwrap();
        let seconds = 50_000_000_050 / ticks_per_second();
        assert_eq!(process.cpu_time.as_secs(), seconds);
    }

    #[test]
    fn zombie_and_malformed() {
        assert!(parse_stat(42, &stat("sh", 'Z', 1)).unwrap().zombie);
        for stat in ["", "42 (sh", "42 (sh)", "42 (sh) R 7 42"] {
            assert_eq!(parse_stat(42, stat.as_bytes()), None, "{stat}");
        }
    }
}
