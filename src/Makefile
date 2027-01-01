# Modified 2027-01-01: feature macro with custom CFLAGS, missing dependencies
CC?=gcc
CFLAGS?=-Wall -g
override CFLAGS+=-D_GNU_SOURCE
TARGETS=cpulimit
LIBS=list.o process_iterator.o process_group.o

UNAME := $(shell uname)

ifeq ($(UNAME), FreeBSD)
LIBS+=-lkvm
endif

all::	$(TARGETS) $(LIBS)

cpulimit:	cpulimit.c process_group.h process_iterator.h list.h $(LIBS)
	$(CC) -o cpulimit cpulimit.c $(LIBS) $(CFLAGS)

process_iterator.o: process_iterator.c process_iterator.h $(wildcard process_iterator_*.c)
	$(CC) -c process_iterator.c $(CFLAGS)

list.o: list.c list.h
	$(CC) -c list.c $(CFLAGS)

process_group.o: process_group.c process_group.h process_iterator.h list.h process_iterator.o list.o
	$(CC) -c process_group.c $(CFLAGS)

clean:
	rm -f *~ *.o $(TARGETS)

