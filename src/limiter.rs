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

//! The control loop: processes are periodically stopped and resumed.

use std::time::Duration;

use crate::cli::Config;
use crate::group::ProcessGroup;
use crate::process::Pid;
use crate::{signals, sys};

/// Time is split in slots, and every slot in a working slice and a sleeping slice.
const TIME_SLOT: Duration = Duration::from_millis(100);

#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// There is nothing left to limit.
    Terminated,
    /// We have been asked to quit.
    Interrupted,
}

/// Compute the fraction of the slot in which the processes can run, given the previous one.
fn next_rate(previous: f64, usage: Option<f64>, limit: f64) -> f64 {
    let rate = match usage {
        // The usage of an idle process is 0, avoid the division by zero
        Some(usage) => previous / usage.max(1e-9) * limit,
        None => limit,
    };
    // The limit can be over 1 on multiprocessor systems, but the slot can't be exceeded
    rate.min(1.0)
}

/// Limit a process until it terminates, or until we are asked to quit.
/// The process is never left stopped.
pub fn limit(pid: Pid, config: &Config) -> Outcome {
    let verbose = config.verbose;
    match sys::increase_priority() {
        _ if !verbose => {}
        Some(priority) => out!("Priority changed to {priority}\n"),
        None => out!("Warning: Cannot change priority. Run as root or renice for best results.\n"),
    }

    let mut group = ProcessGroup::new(pid, config.include_children);
    if verbose {
        out!(
            "Members in the process group owned by {pid}: {}\n",
            group.len()
        );
    }

    let mut rate = config.limit;
    for cycle in 0u64.. {
        if signals::quit_requested() {
            return Outcome::Interrupted;
        }
        group.update();
        if group.is_empty() {
            break;
        }

        let usage = group.usage();
        rate = next_rate(rate, usage, config.limit);
        let work = TIME_SLOT.mul_f64(rate);
        let sleep = TIME_SLOT.saturating_sub(work);
        if verbose {
            if cycle % 200 == 0 {
                out!("\n%CPU\twork quantum\tsleep quantum\tactive rate\n");
            }
            if cycle % 10 == 0 && cycle > 0 {
                out!(
                    "{:.2}%\t{:6} us\t{:6} us\t{:.2}%\n",
                    usage.unwrap_or(config.limit) * 100.0,
                    work.as_micros(),
                    sleep.as_micros(),
                    rate * 100.0
                );
            }
        }

        group.resume(verbose);
        sys::sleep(work);
        if !sleep.is_zero() {
            group.stop(verbose);
            sys::sleep(sleep);
        }
    }
    if verbose {
        out!("No more processes.\n");
    }
    Outcome::Terminated
}

#[cfg(test)]
mod tests {
    use super::next_rate;

    #[test]
    fn rate_follows_the_usage() {
        assert_eq!(next_rate(0.5, Some(1.0), 0.5), 0.25);
        assert_eq!(next_rate(0.5, Some(0.25), 0.5), 1.0);
        assert_eq!(next_rate(0.5, Some(0.1), 0.5), 1.0);
    }

    #[test]
    fn rate_is_always_valid() {
        assert_eq!(next_rate(4.0, None, 4.0), 1.0); // more than a cpu
        assert_eq!(next_rate(0.5, Some(0.0), 0.5), 1.0); // idle
        assert_eq!(next_rate(0.0, Some(0.0), 0.0), 0.0); // idle, limit 0
        assert_eq!(next_rate(0.0, None, 0.0), 0.0);
    }
}
