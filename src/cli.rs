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

//! Command line parsing, compatible with getopt_long().

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};

use crate::process::Pid;

#[derive(Debug, PartialEq)]
pub enum Target {
    Pid(Pid),
    Exe(OsString),
    /// Program and arguments, never empty.
    Command(Vec<OsString>),
}

#[derive(Debug, PartialEq)]
pub struct Config {
    pub target: Target,
    /// Allowed cpu usage, where 1.0 is a whole cpu.
    pub limit: f64,
    pub verbose: bool,
    /// Exit when the target is missing or terminates.
    pub lazy: bool,
    pub include_children: bool,
}

#[derive(Debug, PartialEq)]
pub enum Error {
    /// The help was requested.
    Help,
    /// Unknown or incomplete option.
    Option(String),
    /// Wrong value, or wrong combination of arguments.
    Argument(String),
}

const LONG_OPTIONS: [(&str, u8); 7] = [
    ("pid", b'p'),
    ("exe", b'e'),
    ("limit", b'l'),
    ("verbose", b'v'),
    ("lazy", b'z'),
    ("include-children", b'i'),
    ("help", b'h'),
];

fn takes_value(option: u8) -> bool {
    matches!(option, b'p' | b'e' | b'l')
}

pub fn usage(program: &str, ncpu: u32) -> String {
    format!(
        "Usage: {program} [OPTIONS...] TARGET
   OPTIONS
      -l, --limit=N          percentage of cpu allowed from 0 to {} (required)
      -v, --verbose          show control statistics
      -z, --lazy             exit if there is no target process, or if it dies
      -i, --include-children limit also the children processes
      -h, --help             display this help and exit
   TARGET must be exactly one of these:
      -p, --pid=N            pid of the process (implies -z)
      -e, --exe=FILE         name of the executable program file or path name
      COMMAND [ARGS]         run this command and limit it (implies -z)
",
        100 * ncpu
    )
}

/// Options as they are given, before being checked.
#[derive(Default)]
struct Raw {
    pid: Option<OsString>,
    exe: Option<OsString>,
    limit: Option<OsString>,
    verbose: bool,
    lazy: bool,
    include_children: bool,
}

impl Raw {
    fn set(&mut self, option: u8, value: Option<OsString>) -> Result<(), Error> {
        match option {
            b'p' => self.pid = value,
            b'e' => self.exe = value,
            b'l' => self.limit = value,
            b'v' => self.verbose = true,
            b'z' => self.lazy = true,
            b'i' => self.include_children = true,
            _ => return Err(Error::Help),
        }
        Ok(())
    }
}

/// Parse the arguments, without the program name.
pub fn parse(
    args: impl IntoIterator<Item = OsString>,
    ncpu: u32,
    pid_max: Pid,
) -> Result<Config, Error> {
    let mut args = args.into_iter();
    let mut raw = Raw::default();
    let mut command = Vec::new();

    // Options end at the first argument which isn't one: the rest is the command
    while let Some(arg) = args.next() {
        let bytes = arg.as_bytes();
        if bytes == b"--" {
            break;
        } else if let Some(long) = bytes.strip_prefix(b"--") {
            parse_long(long, &mut args, &mut raw)?;
        } else if bytes.len() > 1 && bytes[0] == b'-' {
            parse_short(&bytes[1..], &mut args, &mut raw)?;
        } else {
            command.push(arg);
            break;
        }
    }
    command.extend(args);
    check(raw, command, ncpu, pid_max)
}

/// Parse "name" or "name=value". Names can be abbreviated.
fn parse_long(
    arg: &[u8],
    args: &mut impl Iterator<Item = OsString>,
    raw: &mut Raw,
) -> Result<(), Error> {
    let (name, value) = match arg.iter().position(|&b| b == b'=') {
        Some(i) => (&arg[..i], Some(OsString::from_vec(arg[i + 1..].to_vec()))),
        None => (arg, None),
    };
    let shown = String::from_utf8_lossy(name);
    let mut found = LONG_OPTIONS
        .iter()
        .filter(|(long, _)| long.as_bytes().starts_with(name));
    let &(long, option) = found
        .clone()
        .find(|(long, _)| long.as_bytes() == name)
        .or_else(|| found.next())
        .ok_or_else(|| Error::Option(format!("unrecognized option '--{shown}'")))?;
    if long.as_bytes() != name && found.next().is_some() {
        return Err(Error::Option(format!("option '--{shown}' is ambiguous")));
    }

    let value = match (takes_value(option), value) {
        (false, Some(_)) => {
            return Err(Error::Option(format!(
                "option '--{long}' doesn't allow an argument"
            )))
        }
        (true, None) => Some(
            args.next()
                .ok_or_else(|| Error::Option(format!("option '--{long}' requires an argument")))?,
        ),
        (_, value) => value,
    };
    raw.set(option, value)
}

/// Parse a cluster of short options, such as "vzl50".
fn parse_short(
    cluster: &[u8],
    args: &mut impl Iterator<Item = OsString>,
    raw: &mut Raw,
) -> Result<(), Error> {
    for (i, &option) in cluster.iter().enumerate() {
        let shown = option as char;
        if !LONG_OPTIONS.iter().any(|&(_, short)| short == option) {
            return Err(Error::Option(format!("invalid option -- '{shown}'")));
        }
        if !takes_value(option) {
            raw.set(option, None)?;
            continue;
        }
        let attached = &cluster[i + 1..];
        let value = if attached.is_empty() {
            args.next()
                .ok_or_else(|| Error::Option(format!("option requires an argument -- '{shown}'")))?
        } else {
            OsStr::from_bytes(attached).to_owned()
        };
        return raw.set(option, Some(value));
    }
    Ok(())
}

fn check(raw: Raw, command: Vec<OsString>, ncpu: u32, pid_max: Pid) -> Result<Config, Error> {
    let error = |message: &str| Error::Argument(message.to_owned());
    let number = |value: &OsString| value.to_str()?.parse::<i32>().ok();

    let pid = match &raw.pid {
        Some(value) => Some(
            number(value)
                .filter(|&pid| pid > 1 && pid < pid_max)
                .ok_or_else(|| error("Invalid value for argument PID"))?,
        ),
        None => None,
    };
    let limit = raw
        .limit
        .as_ref()
        .ok_or_else(|| error("You must specify a cpu limit percentage"))?;
    let limit = number(limit)
        .map(|percentage| f64::from(percentage) / 100.0)
        .filter(|limit| (0.0..=f64::from(ncpu)).contains(limit))
        .ok_or_else(|| error(&format!("limit must be in the range 0-{}", 100 * ncpu)))?;

    let target =
        match (pid, raw.exe, command.is_empty()) {
            (Some(pid), None, true) => Target::Pid(pid),
            (None, Some(exe), true) => Target::Exe(exe),
            (None, None, false) => Target::Command(command),
            (None, None, true) => {
                return Err(error(
                    "You must specify one target process, either by name, pid, or command line",
                ))
            }
            _ => return Err(error(
                "You must specify exactly one target process, either by name, pid, or command line",
            )),
        };
    Ok(Config {
        lazy: raw.lazy || pid.is_some(),
        target,
        limit,
        verbose: raw.verbose,
        include_children: raw.include_children,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(line: &str) -> Result<Config, Error> {
        parse(line.split_whitespace().map(OsString::from), 4, 32768)
    }

    #[test]
    fn equivalent_forms() {
        let expected = Config {
            target: Target::Pid(42),
            limit: 0.5,
            verbose: true,
            lazy: true,
            include_children: true,
        };
        for line in [
            "-v -i -l 50 -p 42",
            "-vil50 -p42",
            "-vil 50 --pid 42",
            "--verbose --include-children --limit=50 --pid=42",
            "--verb --inc --lim 50 --pi=42 --",
        ] {
            assert_eq!(run(line).as_ref(), Ok(&expected), "{line}");
        }
    }

    #[test]
    fn options_of_the_command_are_not_ours() {
        for line in ["-l 50 ls -l --pid", "-l 50 -- ls -l --pid"] {
            let config = run(line).unwrap();
            let command = ["ls", "-l", "--pid"].map(OsString::from).to_vec();
            assert_eq!(config.target, Target::Command(command));
            assert!(!config.lazy);
        }
    }

    #[test]
    fn limit_range() {
        assert_eq!(run("-l 0 ls").unwrap().limit, 0.0);
        assert_eq!(run("-l 400 ls").unwrap().limit, 4.0);
        for limit in ["-1", "401", "abc", "10x", "50%", "", "99999999999"] {
            let args = ["-l", limit, "ls"].map(OsString::from);
            let result = parse(args, 4, 32768);
            assert!(matches!(result, Err(Error::Argument(_))), "{limit}");
        }
    }

    #[test]
    fn wrong_arguments() {
        for line in [
            "-l 50",
            "ls",
            "-l 50 -p 1",
            "-l 50 -p 32768",
            "-l 50 -p 42x",
            "-l 50 -p 42 ls",
            "-l 50 -p 42 -e ls",
        ] {
            assert!(matches!(run(line), Err(Error::Argument(_))), "{line}");
        }
        for line in ["-x", "--nope", "--l 50 ls", "--lazy=1", "-l", "--exe"] {
            assert!(matches!(run(line), Err(Error::Option(_))), "{line}");
        }
        assert_eq!(run("-l 50 -h"), Err(Error::Help));
    }
}
