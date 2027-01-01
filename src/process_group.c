/**
 *
 * cpulimit - a CPU limiter for Linux
 *
 * Copyright (C) 2005-2012, by:  Angelo Marletta <angelo dot marletta at gmail dot com> 
 * Modified 2027-01-01: process lookup, release and resume of lost processes
 *
 * This program is free software; you can redistribute it and/or
 * modify it under the terms of the GNU General Public License
 * as published by the Free Software Foundation; either version 2
 * of the License, or (at your option) any later version.
 *
 * This program is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
 * GNU General Public License for more details.
 *
 * You should have received a copy of the GNU General Public License
 * along with this program; if not, write to the Free Software
 * Foundation, Inc., 51 Franklin Street, Fifth Floor, Boston, MA  02110-1301, USA.
 */

#include <string.h>
#include <stdlib.h>
#include <limits.h>
#include <sys/time.h>
#include <signal.h>

#include <errno.h>
#include <stdio.h>
#include <unistd.h>

#ifdef __APPLE__
#include <libgen.h>
#endif

#include "process_iterator.h"
#include "process_group.h"
#include "list.h"

// look for a process by pid
// search_pid   : pid of the wanted process
// return:  pid of the found process, if successful
//          0, if the process does not exist
//          negative pid, if it exists but it's not possible to control it
int find_process_by_pid(pid_t pid)
{
	if (kill(pid,0)==0) return pid;
	return errno==EPERM ? -pid : 0;
}

// check whether a process is an instance of the wanted program
// name: file name or path name of the executable
static int match_process_name(struct process *proc, const char *name)
{
	if (name[0] == '\0') return 0;
	if (strchr(name, '/') == NULL)
		return strcmp(basename(proc->command), name) == 0;
	if (strcmp(proc->command, name) == 0) return 1;
#ifdef __linux__
	//the command line can hold a different path, so look at the actual executable
	char link[32], exe[PATH_MAX+1], path[PATH_MAX+1];
	snprintf(link, sizeof(link), "/proc/%d/exe", (int)proc->pid);
	ssize_t len = readlink(link, exe, sizeof(exe)-1);
	if (len < 0 || realpath(name, path) == NULL) return 0;
	exe[len] = '\0';
	return strcmp(exe, path) == 0;
#else
	return 0;
#endif
}

// look for a process with a given name
// process: the name of the wanted process. it can be an absolute path name to the executable file
//         or just the file name
// return:  pid of the found process, if it is found
//         0, if it's not found
//         negative pid, if it is found but it's not possible to control it
int find_process_by_name(const char *process_name)
{
	//pid of the target process
	pid_t pid = 0;

	//process iterator
	struct process_iterator it;
	struct process proc;
	struct process_filter filter;
	filter.pid = 0;
	filter.include_children = 0;
	init_process_iterator(&it, &filter);
	while (get_next_process(&it, &proc) != -1)
	{
		//process found
		if (match_process_name(&proc, process_name)) {
			pid_t ret = find_process_by_pid(proc.pid);
			if (ret != 0) pid = ret;
			//process is ok!
			if (ret > 0) break;
		}
	}
	if (close_process_iterator(&it) != 0) exit(1);
	return pid;
}

int init_process_group(struct process_group *pgroup, int target_pid, int include_children)
{
	//hashtable initialization
	memset(&pgroup->proctable, 0, sizeof(pgroup->proctable));
	pgroup->target_pid = target_pid;
	pgroup->include_children = include_children;
	pgroup->proclist = (struct list*)malloc(sizeof(struct list));
	init_list(pgroup->proclist, 4);
	memset(&pgroup->last_update, 0, sizeof(pgroup->last_update));
	update_process_group(pgroup);
	return 0;
}

int close_process_group(struct process_group *pgroup)
{
	int i;
	int size = sizeof(pgroup->proctable) / sizeof(struct process*);
	for (i=0; i<size; i++) {
		if (pgroup->proctable[i] != NULL) {
			//free() history for each process
			destroy_list(pgroup->proctable[i]);
			free(pgroup->proctable[i]);
			pgroup->proctable[i] = NULL;
		}
	}
	clear_list(pgroup->proclist);
	free(pgroup->proclist);
	pgroup->proclist = NULL;
	return 0;
}

//forget the processes that were not found by the last update
static void remove_terminated_processes(struct process_group *pgroup)
{
	int i;
	int size = sizeof(pgroup->proctable) / sizeof(struct process*);
	for (i=0; i<size; i++) {
		if (pgroup->proctable[i] == NULL) continue;
		struct list_node *node = pgroup->proctable[i]->first;
		while (node != NULL) {
			struct list_node *next_node = node->next;
			struct process *p = (struct process*)(node->data);
			if (!p->alive) {
				//it may have left the group without terminating (i.e. its parent died)
				//in that case nobody else would resume it
				kill(p->pid, SIGCONT);
				destroy_node(pgroup->proctable[i], node);
			}
			else {
				p->alive = 0;
			}
			node = next_node;
		}
	}
}

//return t1-t2 in microseconds (no overflow checks, so better watch out!)
static inline unsigned long timediff(const struct timeval *t1,const struct timeval *t2)
{
	return (t1->tv_sec - t2->tv_sec) * 1000000 + (t1->tv_usec - t2->tv_usec);
}

//parameter in range 0-1
#define ALFA 0.08
#define MIN_DT 20

void update_process_group(struct process_group *pgroup)
{
	struct process_iterator it;
	struct process tmp_process;
	struct process_filter filter;
	struct timeval now;
	gettimeofday(&now, NULL);
	//time elapsed from previous sample (in ms)
	long dt = timediff(&now, &pgroup->last_update) / 1000;
	filter.pid = pgroup->target_pid;
	filter.include_children = pgroup->include_children;
	init_process_iterator(&it, &filter);
	clear_list(pgroup->proclist);
	init_list(pgroup->proclist, 4);

	while (get_next_process(&it, &tmp_process) != -1)
	{
//		struct timeval t;
//		gettimeofday(&t, NULL);
//		printf("T=%ld.%ld PID=%d PPID=%d START=%d CPUTIME=%d\n", t.tv_sec, t.tv_usec, tmp_process.pid, tmp_process.ppid, tmp_process.starttime, tmp_process.cputime);
		//never control ourselves: once stopped, nobody could resume the group
		if (tmp_process.pid == getpid()) continue;
		tmp_process.alive = 1;
		int hashkey = pid_hashfn(tmp_process.pid);
		if (pgroup->proctable[hashkey] == NULL)
		{
			//empty bucket
			pgroup->proctable[hashkey] = malloc(sizeof(struct list));
			struct process *new_process = malloc(sizeof(struct process));
			tmp_process.cpu_usage = -1;
			memcpy(new_process, &tmp_process, sizeof(struct process));
			init_list(pgroup->proctable[hashkey], 4);
			add_elem(pgroup->proctable[hashkey], new_process);
			add_elem(pgroup->proclist, new_process);
		}
		else
		{
			//existing bucket
			struct process *p = (struct process*)locate_elem(pgroup->proctable[hashkey], &tmp_process);
			if (p == NULL)
			{
				//process is new. add it
				struct process *new_process = malloc(sizeof(struct process));
				tmp_process.cpu_usage = -1;
				memcpy(new_process, &tmp_process, sizeof(struct process));
				add_elem(pgroup->proctable[hashkey], new_process);
				add_elem(pgroup->proclist, new_process);
			}
			else
			{
				add_elem(pgroup->proclist, p);
				p->alive = 1;
				if (tmp_process.starttime != p->starttime || tmp_process.cputime < p->cputime) {
					//the pid has been reused by a new process
					tmp_process.cpu_usage = -1;
					memcpy(p, &tmp_process, sizeof(struct process));
					continue;
				}
				if (dt < MIN_DT) continue;
				//process exists. update CPU usage
				double sample = 1.0 * (tmp_process.cputime - p->cputime) / dt;
				if (p->cpu_usage == -1) {
					//initialization
					p->cpu_usage = sample;
				}
				else {
					//usage adjustment
					p->cpu_usage = (1.0-ALFA) * p->cpu_usage + ALFA * sample;
				}
				p->cputime = tmp_process.cputime;
			}
		}
	}
	close_process_iterator(&it);
	remove_terminated_processes(pgroup);
	if (dt < MIN_DT) return;
	pgroup->last_update = now;
}

int remove_process(struct process_group *pgroup, int pid)
{
	int hashkey = pid_hashfn(pid);
	if (pgroup->proctable[hashkey] == NULL) return 1; //nothing to delete
	struct list_node *node = (struct list_node*)locate_node(pgroup->proctable[hashkey], &pid);
	if (node == NULL) return 2;
	destroy_node(pgroup->proctable[hashkey], node);
	return 0;
}
