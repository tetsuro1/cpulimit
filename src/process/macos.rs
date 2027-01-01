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
use std::mem::{size_of, MaybeUninit};
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use super::{Pid, Process};

pub fn get(pid: Pid) -> Option<Process> {
    let mut info = MaybeUninit::<libc::proc_taskallinfo>::uninit();
    let size = size_of::<libc::proc_taskallinfo>() as libc::c_int;
    // SAFETY: the buffer is valid for `size` bytes.
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTASKALLINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    // It fails for zombies and, unless we are root, for the processes of other users
    if written != size {
        return None;
    }
    // SAFETY: it has been completely written.
    let info = unsafe { info.assume_init() };
    Some(Process {
        pid,
        ppid: info.pbsd.pbi_ppid as Pid,
        start_time: info.pbsd.pbi_start_tvsec * 1_000_000 + info.pbsd.pbi_start_tvusec,
        cpu_time: from_mach_time(info.ptinfo.pti_total_user + info.ptinfo.pti_total_system),
        zombie: info.pbsd.pbi_status == libc::SZOMB,
    })
}

pub fn all() -> Vec<Process> {
    // SAFETY: with no buffer, it returns the number of processes.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    // Leave some room for the processes created in the meantime
    let mut pids: Vec<Pid> = vec![0; usize::try_from(count).unwrap_or(0) + 64];
    let size = (pids.len() * size_of::<Pid>()) as libc::c_int;
    // SAFETY: the buffer is valid for `size` bytes.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
    pids.truncate(usize::try_from(count).unwrap_or(0));
    pids.into_iter()
        .filter(|&pid| pid > 0)
        .filter_map(get)
        .collect()
}

pub fn command(pid: Pid) -> Option<OsString> {
    executable(pid).map(PathBuf::into_os_string)
}

pub fn executable(pid: Pid) -> Option<PathBuf> {
    let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is valid for the given size.
    let length = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
    path.truncate(usize::try_from(length).ok().filter(|&length| length > 0)?);
    Some(OsString::from_vec(path).into())
}

/// The unit of the cpu times is not the nanosecond on every architecture.
#[allow(deprecated)] // the suggested replacement is a whole crate
fn from_mach_time(time: u64) -> Duration {
    static TIMEBASE: OnceLock<(u32, u32)> = OnceLock::new();
    let &(numer, denom) = TIMEBASE.get_or_init(|| {
        let mut info = libc::mach_timebase_info { numer: 0, denom: 0 };
        // SAFETY: the pointer is valid.
        let result = unsafe { libc::mach_timebase_info(&mut info) };
        if result == 0 && info.denom != 0 {
            (info.numer, info.denom)
        } else {
            (1, 1)
        }
    });
    Duration::from_nanos((u128::from(time) * u128::from(numer) / u128::from(denom)) as u64)
}
