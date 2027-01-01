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

//! Termination requests.
//!
//! The handler only sets a flag. The target could be stopped when a signal arrives, so it's up
//! to the main loop to resume it before leaving.

use std::sync::atomic::{AtomicBool, Ordering};

static QUIT: AtomicBool = AtomicBool::new(false);

const SIGNALS: [libc::c_int; 5] = [
    libc::SIGINT,
    libc::SIGTERM,
    libc::SIGHUP,
    libc::SIGQUIT,
    libc::SIGPIPE,
];

extern "C" fn request_quit(_signal: libc::c_int) {
    QUIT.store(true, Ordering::Relaxed);
}

pub fn quit_requested() -> bool {
    QUIT.load(Ordering::Relaxed)
}

fn set_handler(handler: libc::sighandler_t) {
    for signal in SIGNALS {
        // SAFETY: sigaction is plain data for which zero is valid, the pointers are valid, and
        // the handler is async-signal-safe.
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            // Don't catch SIGHUP if we are running under nohup
            if signal == libc::SIGHUP
                && libc::sigaction(signal, std::ptr::null(), &mut action) == 0
                && action.sa_sigaction == libc::SIG_IGN
            {
                continue;
            }
            action = std::mem::zeroed();
            action.sa_sigaction = handler;
            libc::sigemptyset(&mut action.sa_mask);
            libc::sigaction(signal, &action, std::ptr::null_mut());
        }
    }
}

/// Turn the signals that would terminate us into a request to quit.
pub fn install() {
    set_handler(request_quit as extern "C" fn(libc::c_int) as libc::sighandler_t);
}

/// Let the signals terminate us again.
pub fn restore() {
    set_handler(libc::SIG_DFL);
}
