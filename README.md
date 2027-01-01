CPULIMIT
========

Cpulimit is a tool which limits the CPU usage of a process (expressed in percentage, not in CPU time). It is useful to control batch jobs, when you don't want them to eat too many CPU cycles. The goal is prevent a process from running for more than a specified time ratio. It does not change the nice value or other scheduling priority settings, but the real CPU usage. Also, it is able to adapt itself to the overall system load, dynamically and quickly.
The control of the used CPU amount is done sending SIGSTOP and SIGCONT POSIX signals to processes.
All the threads of the specified process and, with `-i`, all its descendants will share the same percentage of CPU.

Developed by Angelo Marletta: https://github.com/opsengine/cpulimit

This is a modified version, rewritten in Rust on 2027-01-01.


Install instructions
--------------------

You need [Rust](https://www.rust-lang.org/tools/install) 1.74 or later.

    $ cargo build --release
    # cp target/release/cpulimit /usr/bin

Linux, macOS and FreeBSD are supported. The macOS and FreeBSD versions have only been checked by the compiler, never run.


Usage
-----

    $ cpulimit -l 50 -p 1234              # limit a process to half a CPU
    $ cpulimit -l 50 -i -p 1234           # ... together with its descendants
    $ cpulimit -l 50 -e ffmpeg            # wait for a program and limit it
    $ cpulimit -l 50 -- make -j4          # run a command and limit it

See `cpulimit --help` for all the options.


Differences from the C version
------------------------------

- The target is never left stopped when cpulimit terminates, or when the parent of a limited process dies.
- `-e` matches the whole file name, not its beginning. Paths work too.
- Malformed numbers, such as `-l 50%`, are rejected.
- When a command is run, cpulimit is a single process. If it is terminated, the command goes on without limits.


Tests
-----

    $ cargo test

It takes about 30 seconds. The end-to-end tests only run on Linux.
