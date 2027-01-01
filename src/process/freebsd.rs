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
use std::time::Duration;

use super::{Pid, Process};

/// Read a variable made of an unknown number of elements.
fn sysctl<T>(name: &[libc::c_int]) -> Option<Vec<T>> {
    loop {
        let mut size = 0;
        // SAFETY: with no buffer, only the needed size is written.
        let result = unsafe {
            libc::sysctl(
                name.as_ptr(),
                name.len() as libc::c_uint,
                std::ptr::null_mut(),
                &mut size,
                std::ptr::null(),
                0,
            )
        };
        if result != 0 {
            return None;
        }
        // The value can grow in the meantime, so leave some room
        let capacity = size / size_of::<T>() + 16;
        let mut buffer: Vec<MaybeUninit<T>> = Vec::with_capacity(capacity);
        size = capacity * size_of::<T>();
        // SAFETY: the buffer is valid for `size` bytes.
        let result = unsafe {
            libc::sysctl(
                name.as_ptr(),
                name.len() as libc::c_uint,
                buffer.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null(),
                0,
            )
        };
        if result == 0 {
            let count = size / size_of::<T>();
            // SAFETY: the first `count` elements have been written by the kernel, and only
            // plain C data is requested in this module.
            return Some(
                (0..count)
                    .map(|i| unsafe { buffer.as_ptr().add(i).read().assume_init() })
                    .collect(),
            );
        }
        if std::io::Error::last_os_error().raw_os_error() != Some(libc::ENOMEM) {
            return None;
        }
    }
}

fn convert(info: &libc::kinfo_proc) -> Process {
    Process {
        pid: info.ki_pid,
        ppid: info.ki_ppid,
        start_time: info.ki_start.tv_sec as u64 * 1_000_000 + info.ki_start.tv_usec as u64,
        cpu_time: Duration::from_micros(info.ki_runtime),
        zombie: info.ki_stat == libc::SZOMB,
    }
}

pub fn get(pid: Pid) -> Option<Process> {
    let name = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PID, pid];
    sysctl::<libc::kinfo_proc>(&name)?.first().map(convert)
}

pub fn all() -> Vec<Process> {
    let name = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PROC];
    sysctl::<libc::kinfo_proc>(&name)
        .unwrap_or_default()
        .iter()
        // Skip system processes
        .filter(|info| info.ki_flag & libc::c_long::from(libc::P_SYSTEM) == 0)
        .map(convert)
        .collect()
}

/// Read a variable of a process made of NUL terminated strings, and return the first one.
fn first_string(variable: libc::c_int, pid: Pid) -> Option<OsString> {
    let mut value = sysctl::<u8>(&[libc::CTL_KERN, libc::KERN_PROC, variable, pid])?;
    let end = value.iter().position(|&b| b == 0).unwrap_or(value.len());
    value.truncate(end);
    (!value.is_empty()).then(|| OsString::from_vec(value))
}

pub fn command(pid: Pid) -> Option<OsString> {
    first_string(libc::KERN_PROC_ARGS, pid)
}

pub fn executable(pid: Pid) -> Option<PathBuf> {
    first_string(libc::KERN_PROC_PATHNAME, pid).map(PathBuf::from)
}
