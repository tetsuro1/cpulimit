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

//! End-to-end tests, they run the actual program on actual processes.

#![cfg(target_os = "linux")]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::thread::sleep;
use std::time::{Duration, Instant};

const CPULIMIT: &str = env!("CARGO_BIN_EXE_cpulimit");

/// A child process, killed at the end of the test.
struct Proc(Child);

impl Proc {
    fn spawn(command: &mut Command) -> Self {
        Proc(command.stdout(Stdio::null()).spawn().unwrap())
    }
    fn pid(&self) -> u32 {
        self.0.id()
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A process which is not our child, killed at the end of the test.
struct Other(u32);

impl Drop for Other {
    fn drop(&mut self) {
        kill(self.0, libc::SIGKILL);
    }
}

fn kill(pid: u32, signal: i32) {
    unsafe { libc::kill(pid as i32, signal) };
}

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

fn busy_path() -> PathBuf {
    let path = Path::new(CPULIMIT).with_file_name("examples/busy");
    assert!(path.exists(), "missing helper, run: cargo build --examples");
    path
}

fn busy() -> Proc {
    Proc::spawn(&mut Command::new(busy_path()))
}

/// A copy of the helper with its own name, so that searches by name find it alone.
struct NamedBusy {
    path: PathBuf,
    dir: PathBuf,
}

impl NamedBusy {
    fn new(name: &str) -> Self {
        let unique = format!("cpulimit-test-{}-{}", std::process::id(), name.len());
        let dir = std::env::temp_dir().join(unique + &name.replace(' ', "_"));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        // By another process: a file being written by us can be inherited by the children of
        // other tests, and then it can't be executed
        let copied = Command::new("cp").arg(busy_path()).arg(&path).status();
        assert!(copied.unwrap().success());
        NamedBusy { path, dir }
    }
}

impl Drop for NamedBusy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn cpulimit(args: &[&str]) -> Command {
    let mut command = Command::new(CPULIMIT);
    command.args(args);
    command
}

fn output(args: &[&str]) -> (Option<i32>, String, String) {
    let Output {
        status,
        stdout,
        stderr,
    } = cpulimit(args).output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (status.code(), text(stdout), text(stderr))
}

/// First line printed by cpulimit, which is then terminated.
fn first_line(args: &[&str]) -> String {
    let mut child = cpulimit(args).stdout(Stdio::piped()).spawn().unwrap();
    let mut line = String::new();
    let stdout = child.stdout.take().unwrap();
    BufReader::new(stdout).read_line(&mut line).unwrap();
    kill(child.id(), libc::SIGTERM);
    child.wait().unwrap();
    line
}

/// Field of /proc/PID/stat, numbered as in the manual.
fn stat(pid: u32, number: usize) -> String {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let (_, fields) = stat.rsplit_once(") ").unwrap();
    fields.split(' ').nth(number - 3).unwrap().to_owned()
}

fn is_stopped(pid: u32) -> bool {
    stat(pid, 3) == "T"
}

/// Used cpu, as a percentage of the elapsed time.
fn usage(pids: &[u32], time: Duration) -> f64 {
    let ticks = || -> u64 {
        let of = |pid: &u32| -> u64 {
            stat(*pid, 14).parse::<u64>().unwrap() + stat(*pid, 15).parse::<u64>().unwrap()
        };
        pids.iter().map(of).sum()
    };
    let per_second = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
    let (start, before) = (Instant::now(), ticks());
    sleep(time);
    100.0 * (ticks() - before) as f64 / per_second / start.elapsed().as_secs_f64()
}

fn children(pid: u32) -> Vec<u32> {
    let path = format!("/proc/{pid}/task/{pid}/children");
    let list = fs::read_to_string(path).unwrap();
    list.split_whitespace()
        .map(|p| p.parse().unwrap())
        .collect()
}

/// Wait for a shell to start the expected number of background processes.
fn wait_children(pid: u32, count: usize) -> Vec<u32> {
    for _ in 0..200 {
        let children = children(pid);
        if children.len() == count {
            return children;
        }
        sleep(ms(10));
    }
    panic!("the children of {pid} did not start");
}

/// Tests that keep a cpu busy or measure its usage don't run at the same time.
fn use_cpu() -> MutexGuard<'static, ()> {
    static CPU: Mutex<()> = Mutex::new(());
    CPU.lock().unwrap_or_else(|error| error.into_inner())
}

#[test]
fn limits_a_process() {
    let _cpu = use_cpu();
    // Also with a name that makes /proc/PID/stat tricky to parse
    let odd = NamedBusy::new("od) S 1 d");
    let targets = [busy(), Proc::spawn(&mut Command::new(&odd.path))];
    let pids = targets.each_ref().map(Proc::pid);
    let _limiters =
        pids.map(|pid| Proc::spawn(&mut cpulimit(&["-l", "20", "-p", &pid.to_string()])));
    sleep(ms(2000));
    std::thread::scope(|scope| {
        for pid in pids {
            scope.spawn(move || {
                let usage = usage(&[pid], ms(4000));
                assert!((12.0..=28.0).contains(&usage), "{pid}: {usage}%");
            });
        }
    });
}

#[test]
fn limits_all_threads_and_children_together() {
    let _cpu = use_cpu();
    let busy = busy_path();
    let script = format!("'{0}' 2 & '{0}' & wait", busy.display());
    let shell = Proc::spawn(Command::new("sh").args(["-c", &script]));
    let pids = wait_children(shell.pid(), 2);
    let _pids = [Other(pids[0]), Other(pids[1])];
    let pid = shell.pid().to_string();
    let _limiter = Proc::spawn(&mut cpulimit(&["-l", "60", "-i", "-p", &pid]));
    sleep(ms(3000));
    let usage = usage(&pids, ms(4000));
    assert!((42.0..=78.0).contains(&usage), "{usage}%");
}

#[test]
fn limit_zero() {
    let _cpu = use_cpu();
    let target = busy();
    let pid = target.pid().to_string();
    let _limiter = Proc::spawn(&mut cpulimit(&["-l", "0", "-p", &pid]));
    sleep(ms(1000));
    let usage = usage(&[target.pid()], ms(2000));
    assert!(usage <= 3.0, "{usage}%");
}

#[test]
fn finds_by_name_or_path() {
    let program = NamedBusy::new("clt_named_long");
    let path = program.path.to_str().unwrap();
    let absent = |name| output(&["-l", "50", "-z", "-e", name]).1 == "No process found\n";
    assert!(absent("clt_named_long"));
    assert!(absent(path));

    // argv[0] isn't always the path
    for argv0 in [path, "clt_named_long"] {
        let target = Proc::spawn(Command::new(path).arg0(argv0));
        let found = format!("Process {} found\n", target.pid());
        assert_eq!(first_line(&["-l", "50", "-e", "clt_named_long"]), found);
        assert_eq!(first_line(&["-l", "50", "-e", path]), found);
        assert!(absent("clt_named"), "it must not be a prefix");
        assert!(absent(""));
    }
}

#[test]
fn waits_for_the_program() {
    let program = NamedBusy::new("clt_awaited");
    let mut limiter = cpulimit(&["-l", "50", "-e", "clt_awaited"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(limiter.stdout.take().unwrap()).lines();
    assert_eq!(lines.next().unwrap().unwrap(), "No process found");
    let target = Proc::spawn(&mut Command::new(&program.path));
    let found = format!("Process {} found", target.pid());
    let line = lines.map(Result::unwrap).find(|l| l != "No process found");
    assert_eq!(line, Some(found));
    drop(target);
    // It goes back to waiting, and a signal interrupts the wait
    sleep(ms(500));
    let start = Instant::now();
    kill(limiter.id(), libc::SIGTERM);
    assert_eq!(limiter.wait().unwrap().code(), Some(0));
    assert!(start.elapsed() < ms(1000));
}

#[test]
fn does_not_resume_unrelated_processes() {
    let program = NamedBusy::new("clt_related");
    let bystander = Proc::spawn(Command::new("sleep").arg("60"));
    kill(bystander.pid(), libc::SIGSTOP);
    let _target = Proc::spawn(&mut Command::new(&program.path));
    first_line(&["-l", "50", "-e", "clt_related"]);
    assert!(is_stopped(bystander.pid()));
}

#[test]
fn missing_pid() {
    let mut child = Command::new("true").spawn().unwrap();
    child.wait().unwrap();
    let (code, stdout, _) = output(&["-l", "50", "-p", &child.id().to_string()]);
    assert_eq!((code, &*stdout), (Some(0), "No process found\n"));
}

#[test]
fn wrong_arguments() {
    for args in [
        &["-l", "abc", "true"][..],
        &["-l", "50", "-p", "12x"],
        &["-l", "50"],
        &["true"],
    ] {
        let (code, stdout, stderr) = output(args);
        assert_eq!((code, &*stdout), (Some(1), ""), "{args:?}");
        assert!(stderr.starts_with("Error: "), "{args:?}: {stderr}");
        assert!(stderr.contains("Usage: cpulimit "), "{args:?}: {stderr}");
    }
}

/// Whenever cpulimit is terminated, the target must be left running.
fn signal_leaves_target_running(signal: i32) {
    let target = busy();
    let pid = target.pid().to_string();
    for i in 0..30 {
        let mut limiter = cpulimit(&["-l", "5", "-i", "-p", &pid])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        // Cover the whole time slot
        sleep(ms(100 + i * 37 % 100));
        kill(limiter.id(), signal);
        assert_eq!(limiter.wait().unwrap().code(), Some(0));
        assert!(!is_stopped(target.pid()), "stopped at the attempt {i}");
    }
}

#[test]
fn sigterm_leaves_target_running() {
    signal_leaves_target_running(libc::SIGTERM);
}

#[test]
fn sighup_leaves_target_running() {
    signal_leaves_target_running(libc::SIGHUP);
}

#[test]
fn closed_pipe_leaves_target_running() {
    let target = busy();
    let pid = target.pid().to_string();
    let mut limiter = cpulimit(&["-v", "-l", "5", "-p", &pid])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    drop(limiter.stdout.take());
    assert_eq!(limiter.wait().unwrap().code(), Some(0));
    assert!(!is_stopped(target.pid()));
}

#[test]
fn orphans_are_left_running() {
    let script = format!("'{}' & read line", busy_path().display());
    let mut shell = Command::new("sh")
        .args(["-c", &script])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let orphan = Other(wait_children(shell.id(), 1)[0]);
    let pid = shell.id().to_string();
    let mut limiter = cpulimit(&["-l", "10", "-i", "-p", &pid])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    sleep(ms(500));
    drop(shell.stdin.take());
    shell.wait().unwrap();
    assert!(limiter.wait().unwrap().success());
    assert!(!is_stopped(orphan.0));
}

#[test]
fn does_not_stop_itself() {
    let script = format!("'{CPULIMIT}' -l 50 -i -p $$ & sleep 60 & wait");
    let shell = Proc::spawn(Command::new("sh").args(["-c", &script]).process_group(0));
    let pids = wait_children(shell.pid(), 2);
    let _pids = [Other(pids[0]), Other(pids[1])];
    sleep(ms(500));
    for _ in 0..30 {
        assert!(!is_stopped(pids[0]));
        sleep(ms(7));
    }
}

/// The command line is empty for a moment during exec().
#[test]
fn exec_is_not_termination() {
    let target = Proc::spawn(Command::new(busy_path()).arg("--exec"));
    let pid = target.pid().to_string();
    for options in ["-p", "-ip"] {
        for _ in 0..40 {
            let mut limiter = cpulimit(&["-l", "50", options, &pid])
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            sleep(ms(50));
            assert_eq!(limiter.try_wait().unwrap(), None, "{options}: it gave up");
            kill(limiter.id(), libc::SIGTERM);
            limiter.wait().unwrap();
        }
    }
}

#[test]
fn runs_a_command() {
    let (code, stdout, stderr) = output(&["-l", "50", "sh", "-c", "echo hello; exit 7"]);
    assert_eq!((code, &*stdout, &*stderr), (Some(7), "hello\n", ""));
    let (code, stdout, _) = output(&["-l", "50", "sh", "-c", "kill -9 $$"]);
    assert_eq!(code, Some(9));
    assert!(stdout.ends_with("terminated abnormally\n"), "{stdout}");
    let (code, _, stderr) = output(&["-l", "50", "/nonexistent"]);
    assert_eq!(code, Some(255));
    assert!(stderr.starts_with("Error: No such file"), "{stderr}");
}

#[test]
fn verbose_output() {
    let (code, stdout, _) = output(&["-v", "-l", "50", "sleep", "1.5"]);
    assert_eq!(code, Some(0));
    for text in [
        "Running command: 'sleep 1.5'\n",
        "\n%CPU\twork quantum\tsleep quantum\tactive rate\n",
        "No more processes.\n",
        "terminated with exit status 0\n",
    ] {
        assert_eq!(stdout.matches(text).count(), 1, "{text:?} in {stdout}");
    }
}

/// Short lived children must not pile up in memory.
#[test]
fn memory_does_not_grow() {
    let _cpu = use_cpu();
    let script = "f() { while kill -0 $$; do /bin/true; done; }; f & f & f & f & wait";
    let shell = Proc::spawn(
        Command::new("sh")
            .args(["-c", script])
            .stderr(Stdio::null()),
    );
    let pid = shell.pid().to_string();
    let limiter = Proc::spawn(&mut cpulimit(&["-l", "90", "-i", "-p", &pid]));
    let memory = || -> u64 {
        let status = fs::read_to_string(format!("/proc/{}/status", limiter.pid())).unwrap();
        let line = status.lines().find(|l| l.starts_with("VmData:")).unwrap();
        line.split_whitespace().nth(1).unwrap().parse().unwrap()
    };
    sleep(ms(2000));
    let before = memory();
    sleep(ms(6000));
    let after = memory();
    assert!(after <= before + 140, "from {before} to {after} kB");
}
