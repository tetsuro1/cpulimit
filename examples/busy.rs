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

//! Helper of the tests: a program that keeps the cpu busy.
//!
//! Usage: busy [THREADS]   or   busy --exec, to call exec() on itself over and over

use std::os::unix::process::CommandExt;
use std::process::Command;

fn spin() -> ! {
    loop {
        std::hint::spin_loop();
    }
}

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_else(|| "1".into());
    if arg == "--exec" {
        panic!("{}", Command::new("/proc/self/exe").arg(arg).exec());
    }
    for _ in 1..arg.parse().expect("invalid number of threads") {
        std::thread::spawn(|| spin());
    }
    spin();
}
