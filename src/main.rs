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

/// Print to stdout, ignoring errors: a closed pipe must not make us panic.
macro_rules! out {
    ($($arg:tt)*) => {{
        use std::io::Write;
        let _ = write!(std::io::stdout(), $($arg)*);
    }};
}

/// Same as above, for stderr.
macro_rules! err {
    ($($arg:tt)*) => {{
        use std::io::Write;
        let _ = write!(std::io::stderr(), $($arg)*);
    }};
}

mod cli;
mod group;
mod limiter;
mod process;
mod signals;
mod sys;

use std::ffi::{OsStr, OsString};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{exit, Command};
use std::time::Duration;

use cli::{Config, Target};
use limiter::Outcome;
use process::{Lookup, Pid};

/// How often to look for a program that isn't running.
const SEARCH_INTERVAL: Duration = Duration::from_secs(2);

fn main() {
    let mut args = std::env::args_os();
    let argv0 = args.next().unwrap_or_else(|| "cpulimit".into());
    let program = Path::new(&argv0)
        .file_name()
        .unwrap_or(&argv0)
        .to_string_lossy()
        .into_owned();
    let ncpu = sys::cpu_count();

    let config = match cli::parse(args, ncpu, sys::pid_max()) {
        Ok(config) => config,
        Err(cli::Error::Help) => {
            out!("{}", cli::usage(&program, ncpu));
            exit(1);
        }
        Err(cli::Error::Option(message)) => {
            err!("{program}: {message}\n{}", cli::usage(&program, ncpu));
            exit(1);
        }
        Err(cli::Error::Argument(message)) => {
            err!("Error: {message}\n{}", cli::usage(&program, ncpu));
            exit(1);
        }
    };

    signals::install();
    if config.verbose {
        out!("{ncpu} cpu detected\n");
    }
    exit(match &config.target {
        Target::Command(command) => run_command(command, &config),
        Target::Pid(pid) => limit_running(|| process::find_by_pid(*pid), &config),
        Target::Exe(name) => limit_running(|| process::find_by_name(name), &config),
    });
}

/// Run a command and limit it until it terminates. Return our exit status.
fn run_command(command: &[OsString], config: &Config) -> i32 {
    if config.verbose {
        let line = command.join(OsStr::new(" "));
        out!("Running command: '{}'\n", line.to_string_lossy());
    }
    let mut child = match Command::new(&command[0]).args(&command[1..]).spawn() {
        Ok(child) => child,
        Err(error) => {
            err!("Error: {error}\n");
            return 255;
        }
    };
    let pid = child.id() as Pid;
    if config.verbose {
        out!("Limiting process {pid}\n");
    }
    if limiter::limit(pid, config) == Outcome::Interrupted {
        return quit();
    }

    // Nothing is left to be resumed, so signals can terminate us as usual
    signals::restore();
    let status = match child.wait() {
        Ok(status) => status,
        Err(error) => {
            err!("Error: {error}\n");
            return 1;
        }
    };
    match status.code() {
        Some(code) => {
            if config.verbose {
                out!("Process {pid} terminated with exit status {code}\n");
            }
            code
        }
        None => {
            out!("Process {pid} terminated abnormally\n");
            status.into_raw() & 0xff
        }
    }
}

/// Limit a process that already exists, or wait for it. Return our exit status.
fn limit_running(find: impl Fn() -> Lookup, config: &Config) -> i32 {
    loop {
        match find() {
            Lookup::NotFound => out!("No process found\n"),
            Lookup::NotAllowed => out!("Process found but you aren't allowed to control it\n"),
            Lookup::Found(pid) if pid == sys::own_pid() => {
                out!(
                    "Target process {pid} is cpulimit itself! Aborting because it makes no sense\n"
                );
                return 1;
            }
            Lookup::Found(pid) => {
                out!("Process {pid} found\n");
                if limiter::limit(pid, config) == Outcome::Interrupted {
                    return quit();
                }
            }
        }
        if config.lazy {
            return 0;
        }
        if !signals::quit_requested() {
            sys::sleep(SEARCH_INTERVAL);
        }
        if signals::quit_requested() {
            return quit();
        }
    }
}

fn quit() -> i32 {
    // Overwrite the "^C" shown by the terminal
    out!("\r");
    let _ = std::io::Write::flush(&mut std::io::stdout());
    0
}
