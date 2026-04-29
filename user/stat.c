#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>

static int do_newfstatat(const char *path, struct stat *st) {
    return syscall(SYS_newfstatat, AT_FDCWD, path, st, 0);
}

static const char *type_string(mode_t mode) {
    switch (mode & S_IFMT) {
        case S_IFREG: return "regular file";
        case S_IFDIR: return "directory";
        case S_IFCHR: return "character special file";
        case S_IFBLK: return "block special file";
        case S_IFIFO: return "fifo";
        case S_IFLNK: return "symbolic link";
        case S_IFSOCK: return "socket";
        default: return "unknown";
    }
}

static void build_perm_string(mode_t mode, char buf[11]) {
    buf[0] = S_ISDIR(mode) ? 'd' :
             S_ISLNK(mode) ? 'l' :
             S_ISCHR(mode) ? 'c' :
             S_ISBLK(mode) ? 'b' :
             S_ISFIFO(mode) ? 'p' :
             S_ISSOCK(mode) ? 's' : '-';

    const char table[] = {'r', 'w', 'x'};
    for (int i = 0; i < 9; ++i) {
        buf[i + 1] = (mode & (1 << (8 - i))) ? table[i % 3] : '-';
    }

    if (mode & S_ISUID) buf[3] = (buf[3] == '-') ? 'S' : 's';
    if (mode & S_ISGID) buf[6] = (buf[6] == '-') ? 'S' : 's';
    if (mode & S_ISVTX) buf[9] = (buf[9] == '-') ? 'T' : 't';
    buf[10] = '\0';
}

static void print_time(const char *label, const struct timespec *ts) {
    char buf[64];
    struct tm tm;
    localtime_r(&ts->tv_sec, &tm);
    strftime(buf, sizeof(buf), "%Y-%m-%d %H:%M:%S %z", &tm);
    printf("%s: %s.%09ld\n", label, buf, ts->tv_nsec);
}

static void print_stat_report(const char *path, const struct stat *st) {
    char perm[11];
    build_perm_string(st->st_mode, perm);

    printf("File: %s\n\n", path);
    const char *type = type_string(st->st_mode);
    const char *empty = (st->st_size == 0) ? " empty file" : "";
    printf(" Size: %lld Blocks: %lld IO Block: %ld %s%s\n",
           (long long)st->st_size,
           (long long)st->st_blocks,
           (long)st->st_blksize,
           type,
           empty);
    printf("Device: %llXh/%lldd Inode: %llu Links: %lu\n",
           (unsigned long long)st->st_dev,
           (unsigned long long)st->st_dev,
           (unsigned long long)st->st_ino,
           (unsigned long)st->st_nlink);
    printf("Access: (%04o/%s) Uid: (%4u/ %s) Gid: (%4u/ %s)\n",
           st->st_mode & 0x0FFF,
           perm,
           st->st_uid, (st->st_uid == 0 ? "root" : "user"),
           st->st_gid, (st->st_gid == 0 ? "root" : "group"));
    print_time("Access", &st->st_atim);
    print_time("Modify", &st->st_mtim);
    print_time("Change", &st->st_ctim);
    printf(" Birth: -\n\n");
}

int main(int argc, char *argv[]) {
    if (argc != 2) {
        fprintf(stderr, "Usage: %s <path>\n", argv[0]);
        return 1;
    }

    const char *path = argv[1];
    struct stat st;
    int ret = do_newfstatat(path, &st);
    if (ret == 0) {
        print_stat_report(path, &st);
        return 0;
    }

    fprintf(stderr, "stat failed for %s: %s (errno=%d)\n", path, strerror(errno), errno);
    return 1;
}

