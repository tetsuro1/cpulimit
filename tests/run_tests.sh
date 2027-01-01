#!/bin/bash
#
# End-to-end regression tests for cpulimit (Linux).
# Usage: tests/run_tests.sh [path/to/cpulimit]
#

HERE=$(cd "$(dirname "$0")" && pwd)
CPULIMIT=$(readlink -f "${1:-$HERE/../src/cpulimit}")
BUSY=$HERE/busy
TMP=$(mktemp -d) || exit 1
PIDS=()
FAILED=0

trap 'rm -rf "$TMP"' EXIT

kill_all() {
	local p
	for p in "${PIDS[@]}"; do kill -KILL "$p"; done 2>/dev/null
}

# Each test runs its own copy of "busy", so that lookups by name only see it
new_busy() { cp "$BUSY" "$TMP/$1"; }
# The fields of /proc/PID/stat following the command name
stat_of() { sed 's/.*) //' "/proc/$1/stat" 2>/dev/null; }
state_of() { stat_of "$1" | cut -d' ' -f1; }
ticks_of() { stat_of "$1" | awk '{print $12+$13}'; }
# cpu usage (%) of process $1 during $2 seconds
usage_of() {
	local a b
	a=$(ticks_of "$1"); sleep "$2"; b=$(ticks_of "$1")
	echo $(( (b - a) * 100 / ($2 * $(getconf CLK_TCK)) ))
}
# A process is frozen if it is still stopped after a while
is_frozen() { sleep 0.3; [ "$(state_of "$1")" = T ]; }

# Start a test in the background; its result is printed by "finish"
JOBS=0
check() {
	local name=$1; shift
	JOBS=$((JOBS + 1))
	(
		trap kill_all EXIT
		if "$@"; then echo "ok   - $name"; else echo "FAIL - $name"; fi
	) >"$TMP/result.$JOBS" 2>/dev/null &
}
# Wait for the running tests
finish() {
	local i
	wait
	for i in $(seq $JOBS); do
		cat "$TMP/result.$i"
		grep -q "^ok " "$TMP/result.$i" || FAILED=1
	done
	JOBS=0
}

t_limit_pid() {
	"$BUSY" & local p=$!; PIDS+=($p)
	"$CPULIMIT" -l 20 -p $p >/dev/null & PIDS+=($!)
	sleep 2
	local u; u=$(usage_of $p 4)
	kill -KILL $p
	[ "$u" -ge 12 ] && [ "$u" -le 28 ] || { echo "     usage: $u%"; return 1; }
}

t_limit_odd_name() {
	new_busy 'od) S 1 d'
	"$TMP/od) S 1 d" & local p=$!; PIDS+=($p)
	"$CPULIMIT" -l 20 -p $p >/dev/null & PIDS+=($!)
	sleep 2
	local u; u=$(usage_of $p 4)
	kill -KILL $p
	[ "$u" -ge 12 ] && [ "$u" -le 28 ] || { echo "     usage: $u%"; return 1; }
}

t_limit_zero() {
	"$BUSY" & local p=$!; PIDS+=($p)
	"$CPULIMIT" -l 0 -p $p >/dev/null & PIDS+=($!)
	sleep 1
	local u; u=$(usage_of $p 3)
	kill -KILL $p
	[ "$u" -le 3 ] || { echo "     usage: $u%"; return 1; }
}

t_limit_children() {
	sh -c "'$BUSY' & '$BUSY' & wait" & local p=$!; PIDS+=($p)
	"$CPULIMIT" -l 40 -i -p $p >/dev/null & PIDS+=($!)
	sleep 2
	local c u=0
	local kids; kids=$(pgrep -P $p); PIDS+=($kids)
	for c in $kids; do usage_of "$c" 4 >"$TMP/u.$c" & done
	sleep 4.5
	for c in $kids; do u=$((u + $(cat "$TMP/u.$c"))); done
	kill -KILL $kids
	[ "$u" -ge 25 ] && [ "$u" -le 55 ] || { echo "     usage: $u%"; return 1; }
}

t_name_is_not_a_prefix() {
	new_busy clt_prefix_long
	"$TMP/clt_prefix_long" & PIDS+=($!)
	sleep 0.2
	timeout 2 "$CPULIMIT" -l 50 -z -e clt_prefix | grep -q "No process found"
}

t_name_found() {
	new_busy clt_name
	"$TMP/clt_name" & local p=$!; PIDS+=($p)
	sleep 0.2
	timeout 2 stdbuf -oL "$CPULIMIT" -l 50 -z -e clt_name | grep -q "Process $p found"
}

t_path_found() {
	new_busy clt_path
	"$TMP/clt_path" & local p=$!; PIDS+=($p)
	sleep 0.2
	timeout 2 stdbuf -oL "$CPULIMIT" -l 50 -z -e "$TMP/clt_path" | grep -q "Process $p found"
}

# argv[0] is not the path of the executable file
t_path_found_bare_argv0() {
	new_busy clt_bare
	(exec -a clt_bare "$TMP/clt_bare") & local p=$!; PIDS+=($p)
	sleep 0.2
	timeout 2 stdbuf -oL "$CPULIMIT" -l 50 -z -e "$TMP/clt_bare" | grep -q "Process $p found"
}

t_bystander_not_resumed() {
	new_busy clt_target
	sleep 60 & local b=$!; PIDS+=($b)
	kill -STOP $b
	"$TMP/clt_target" & PIDS+=($!)
	sleep 0.2
	timeout 1 "$CPULIMIT" -l 50 -z -e clt_target >/dev/null
	[ "$(state_of $b)" = T ]
}

t_missing_pid() {
	sleep 0 & local p=$!; wait $p
	"$CPULIMIT" -l 50 -p $p | grep -q "No process found"
}

t_bad_numbers() {
	"$BUSY" & local p=$!; PIDS+=($p)
	local args
	for args in "-l abc -p $p" "-l 10x -p $p" "-l 50 -p ${p}x" "-l -1 -p $p"; do
		timeout 1 "$CPULIMIT" $args 2>&1 >/dev/null | grep -q "^Error" || { echo "     accepted: $args"; return 1; }
	done
}

# Whenever cpulimit is terminated, the target must be left running
t_signal_leaves_running() {
	"$BUSY" & local p=$!; PIDS+=($p)
	local i l n=0
	for i in $(seq 40); do
		"$CPULIMIT" -l 5 -i -p $p >/dev/null & l=$!
		sleep 0.1$((RANDOM % 1000))
		kill -$1 $l; wait $l 2>/dev/null
		if is_frozen $p; then n=$((n + 1)); kill -CONT $p; fi
	done
	kill -KILL $p
	[ $n -eq 0 ] || { echo "     frozen $n times out of 40"; return 1; }
}

t_sigpipe_leaves_running() {
	"$BUSY" & local p=$!; PIDS+=($p)
	timeout 5 stdbuf -oL "$CPULIMIT" -v -l 5 -p $p | head -n 3 >/dev/null
	! is_frozen $p
}

# The children outlive the target: they must not remain stopped
t_orphans_left_running() {
	sh -c "'$BUSY' & echo \$! >'$TMP/orphan'; exec sleep 1" & local p=$!; PIDS+=($p)
	sleep 0.2
	local o; o=$(cat "$TMP/orphan"); PIDS+=($o)
	timeout 5 "$CPULIMIT" -l 10 -i -p $p >/dev/null
	! is_frozen $o
}

# cpulimit is a descendant of its own target
t_does_not_stop_itself() {
	setsid sh -c "'$CPULIMIT' -l 50 -i -p \$\$ >/dev/null & echo \$! >'$TMP/self'; '$BUSY' & echo \$! >'$TMP/selfbusy'; wait" &
	local p=$!; PIDS+=($p)
	sleep 1
	local l b i; l=$(cat "$TMP/self"); b=$(cat "$TMP/selfbusy"); PIDS+=($l $b)
	local seen=0
	for i in 1 2 3 4 5; do [ "$(state_of $l)" = T ] && seen=1; sleep 0.1; done
	kill -KILL $l $b; kill -CONT $p
	[ $seen -eq 0 ]
}

# The command line is empty for a moment during exec()
t_exec_is_not_termination() {
	printf '%s\n' '#include <unistd.h>' \
		'int main(int c, char **v) { execv("/proc/self/exe", v); return 1; }' >"$TMP/reexec.c"
	${CC:-cc} -o "$TMP/reexec" "$TMP/reexec.c" || return 1
	"$TMP/reexec" & local p=$!; PIDS+=($p)
	local i n=0
	for i in $(seq 80); do
		timeout 0.1 "$CPULIMIT" -l 50 $1 -p $p >/dev/null
		[ $? -eq 124 ] || n=$((n + 1))
	done
	[ $n -eq 0 ] || { echo "     gave up $n times out of 80"; return 1; }
}

t_no_duplicated_output() {
	[ "$("$CPULIMIT" -v -l 50 true | grep -c "Running command")" -eq 1 ]
}

t_exit_status() {
	"$CPULIMIT" -l 50 sh -c 'exit 7'
	[ $? -eq 7 ]
}

# Short lived children must not pile up in memory
t_no_leak() {
	sh -c 'while :; do /bin/true; done' & local p=$!; PIDS+=($p)
	"$CPULIMIT" -l 90 -i -p $p >/dev/null & local l=$!; PIDS+=($l)
	sleep 2
	local a b
	a=$(awk '/VmData/{print $2}' /proc/$l/status); sleep 8
	b=$(awk '/VmData/{print $2}' /proc/$l/status)
	kill -KILL $p
	[ $((b - a)) -le 140 ] || { echo "     grown by $((b - a)) kB in 8 s"; return 1; }
}

# Tests measuring the cpu usage: run few of them at once
check "limits a process by pid"                t_limit_pid
check "limits a process with an odd name"      t_limit_odd_name
check "limits the children too"                t_limit_children
check "limit 0 is honoured"                    t_limit_zero
finish
check "SIGTERM leaves the target running"      t_signal_leaves_running TERM
check "SIGHUP leaves the target running"       t_signal_leaves_running HUP
check "SIGPIPE leaves the target running"      t_sigpipe_leaves_running
check "memory does not grow"                   t_no_leak
finish
check "orphaned children are left running"     t_orphans_left_running
check "does not stop itself"                   t_does_not_stop_itself
check "finds a process by name"                t_name_found
check "finds a process by path"                t_path_found
finish
check "finds a process by path, bare argv[0]"  t_path_found_bare_argv0
check "name is not matched as a prefix"        t_name_is_not_a_prefix
check "does not resume unrelated processes"    t_bystander_not_resumed
check "rejects malformed numbers"              t_bad_numbers
finish
check "survives exec() of the target"          t_exec_is_not_termination
check "survives exec() of the target, with -i" t_exec_is_not_termination -i
check "reports a missing pid"                  t_missing_pid
check "verbose output is not duplicated"       t_no_duplicated_output
check "returns the exit status of the command" t_exit_status
finish
exit $FAILED
