/**
 *
 * cpulimit - a CPU limiter for Linux
 *
 * Copyright (C) 2005-2012, by:  Angelo Marletta <angelo dot marletta at gmail dot com> 
 * Modified 2027-01-01: rewritten parsing of /proc/PID/stat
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

#include <sys/vfs.h>

static int get_boot_time()
{
	int uptime = 0;
	FILE *fp = fopen ("/proc/uptime", "r");
	if (fp != NULL)
	{
		char buf[BUFSIZ];
		char *b = fgets(buf, BUFSIZ, fp);
		if (b == buf)
		{
			char *end_ptr;
			double upsecs = strtod(buf, &end_ptr);
			uptime = (int)upsecs;
		}
		fclose (fp);
	}
	time_t now = time(NULL);
	return now - uptime;
}

static int check_proc()
{
	struct statfs mnt;
	if (statfs("/proc", &mnt) < 0)
		return 0;
	if (mnt.f_type!=0x9fa0)
		return 0;
	return 1;
}

int init_process_iterator(struct process_iterator *it, struct process_filter *filter)
{
	if (!check_proc()) {
		fprintf(stderr, "procfs is not mounted!\nAborting\n");
		exit(-2);
	}
	//open a directory stream to /proc directory
	if ((it->dip = opendir("/proc")) == NULL)
	{
		perror("opendir");
		return -1;
	}
	it->filter = filter;
	it->boot_time = get_boot_time();
	return 0;
}

//read /proc/<pid>/stat and split it after the command name
//the name is enclosed in parentheses and can contain anything, even spaces and parentheses
//return: pointer to the 3rd field (state) inside buffer, NULL on error
static char *read_stat(pid_t pid, char *buffer, size_t size)
{
	char statfile[32];
	snprintf(statfile, sizeof(statfile), "/proc/%d/stat", (int)pid);
	FILE *fd = fopen(statfile, "r");
	if (fd==NULL) return NULL;
	size_t len = fread(buffer, 1, size-1, fd);
	fclose(fd);
	buffer[len] = '\0';
	char *end = strrchr(buffer, ')');
	if (end==NULL || end[1]!=' ') return NULL;
	return end + 2;
}

static int read_process_info(pid_t pid, struct process *p)
{
	char buffer[1024];
	char cmdfile[32];
	int ppid;
	char state;
	unsigned long long utime, stime, starttime;
	p->pid = pid;
	//read stat file
	char *stat = read_stat(pid, buffer, sizeof(buffer));
	if (stat==NULL) return -1;
	//fields: 3=state 4=ppid 14=utime 15=stime 22=starttime
	if (sscanf(stat, "%c %d %*s %*s %*s %*s %*s %*s %*s %*s %*s %llu %llu %*s %*s %*s %*s %*s %*s %llu",
			&state, &ppid, &utime, &stime, &starttime) != 5) return -1;
	//zombies are already terminated
	if (state=='Z' || state=='X') return -1;
	p->ppid = ppid;
	p->cputime = (utime + stime) * 1000 / HZ;
	p->starttime = starttime / HZ;
	//read command line
	snprintf(cmdfile, sizeof(cmdfile), "/proc/%d/cmdline", (int)pid);
	FILE *fd = fopen(cmdfile, "r");
	if (fd==NULL) return -1;
	//it's empty for kernel threads, and for a moment while a process is calling exec()
	if (fgets(buffer, sizeof(buffer), fd)==NULL) buffer[0] = '\0';
	fclose(fd);
	strcpy(p->command, buffer);
	return 0;
}

static pid_t getppid_of(pid_t pid)
{
	char buffer[1024];
	int ppid;
	char *stat = read_stat(pid, buffer, sizeof(buffer));
	if (stat==NULL || sscanf(stat, "%*c %d", &ppid) != 1) return -1;
	return ppid;
}

static int is_child_of(pid_t child_pid, pid_t parent_pid)
{
	int ppid = child_pid;
	while(ppid > 1 && ppid != parent_pid) {
		ppid = getppid_of(ppid);
	}
	return ppid == parent_pid;
}

int get_next_process(struct process_iterator *it, struct process *p)
{
	if (it->dip == NULL)
	{
		//end of processes
		return -1;
	}
	if (it->filter->pid != 0 && !it->filter->include_children)
	{
		int ret = read_process_info(it->filter->pid, p);
		//p->starttime += it->boot_time;
		closedir(it->dip);
		it->dip = NULL;
		if (ret != 0) return -1;
		return 0;
	}
	struct dirent *dit = NULL;
	//read in from /proc and seek for process dirs
	while ((dit = readdir(it->dip)) != NULL) {
		if(strtok(dit->d_name, "0123456789") != NULL)
			continue;
		p->pid = atoi(dit->d_name);
		if (it->filter->pid != 0 && it->filter->pid != p->pid && !is_child_of(p->pid, it->filter->pid)) continue;
		//skip zombies and processes terminated in the meantime
		if (read_process_info(p->pid, p) != 0) continue;
		//p->starttime += it->boot_time;
		break;
	}
	if (dit == NULL)
	{
		//end of processes
		closedir(it->dip);
		it->dip = NULL;
		return -1;
	}
	return 0;
}

int close_process_iterator(struct process_iterator *it) {
	if (it->dip != NULL && closedir(it->dip) == -1) {
		perror("closedir");
		return 1;
	}
	it->dip = NULL;
	return 0;
}
