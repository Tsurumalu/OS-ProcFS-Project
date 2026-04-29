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
    int ret = syscall(SYS_newfstatat, AT_FDCWD, path, st, 0);
    // 不在这里打印错误，让调用者处理
    return ret;
}

static const char *type_string(mode_t mode) {
    switch (mode & S_IFMT) {
        case S_IFREG:
            return "regular file";
        case S_IFDIR:
            return "directory";
        case S_IFCHR:
            return "character special file";
        case S_IFBLK:
            return "block special file";
        case S_IFIFO:
            return "fifo";
        case S_IFLNK:
            return "symbolic link";
        case S_IFSOCK:
            return "socket";
        default:
            return "unknown";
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

    if (mode & S_ISUID)
        buf[3] = (buf[3] == '-') ? 'S' : 's';
    if (mode & S_ISGID)
        buf[6] = (buf[6] == '-') ? 'S' : 's';
    if (mode & S_ISVTX)
        buf[9] = (buf[9] == '-') ? 'T' : 't';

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

static void dump_proc_version_content(void) {
    const char *path = "/proc/version";
    int fd = open(path, O_RDONLY);
    if (fd < 0) {
        perror("open /proc/version");
        return;
    }
    printf("==== /proc/version content ====\n");
    char buf[256];
    ssize_t n = read(fd, buf, sizeof(buf) - 1);
    if (n < 0) {
        perror("read /proc/version");
    } else {
        buf[n] = '\0';
        printf("%s\n", buf);
    }
    close(fd);
}

static int write_and_check_file(const char *path, const char *payload) {
    int fd = open(path, O_CREAT | O_RDWR | O_TRUNC, 0644);
    if (fd < 0) {
        // 静默失败，不输出错误信息（会在调用处处理）
        return -1;
    }
    size_t len = strlen(payload);
    ssize_t written = write(fd, payload, len);
    if (written != (ssize_t)len) {
        close(fd);
        return -1;
    }
    /* 由于内核暂未实现 lseek，这里通过重新打开文件进行读回测试 */
    close(fd);

    fd = open(path, O_RDONLY);
    if (fd < 0) {
        return -1;
    }

    char buf[128] = {0};
    ssize_t read_len = read(fd, buf, sizeof(buf) - 1);
    if (read_len < 0) {
        close(fd);
        return -1;
    }
    printf("Read back from %s: %s\n", path, buf);
    close(fd);
    return 0;
}

typedef enum {
    EXPECT_DIR,
    EXPECT_REG,
} expect_kind_t;

static const char *kind_str(expect_kind_t k) {
    return k == EXPECT_DIR ? "directory" : "regular file";
}

static int check_kind(const struct stat *st, expect_kind_t expect) {
    int is_dir = S_ISDIR(st->st_mode);
    int is_reg = S_ISREG(st->st_mode);
    if (expect == EXPECT_DIR && is_dir) return 0;
    if (expect == EXPECT_REG && is_reg) return 0;
    return -1;
}

static void test_path(const char *path, const char *description, expect_kind_t expect) {
    printf("\n=== Testing: %s ===\n", description);
    printf("Path: %s\n", path);
    
    struct stat st;
    int ret = do_newfstatat(path, &st);
    
    if (ret == 0) {
        print_stat_report(path, &st);
        if (check_kind(&st, expect) == 0) {
            printf("EXPECT kind: %s => OK\n", kind_str(expect));
        } else {
            printf("EXPECT kind: %s => MISMATCH\n", kind_str(expect));
        }
        // 针对 proc 特定文件做简要字段检查
        if (expect == EXPECT_REG) {
            printf("CHECK nlink == 1: %s\n", (st.st_nlink == 1) ? "OK" : "MISMATCH");
        } else {
            printf("CHECK nlink >= 1: %s\n", (st.st_nlink >= 1) ? "OK" : "MISMATCH");
        }
        // 如果是 /proc/version，额外打印内容
        if (strcmp(path, "/proc/version") == 0) {
            dump_proc_version_content();
        }
    } else {
        printf("FAILED: stat() returned error (errno=%d: %s)\n", errno, strerror(errno));
    }
}

static void test_invalid_path(const char *path, const char *description) {
    printf("\n=== Testing Invalid Path: %s ===\n", description);
    printf("Path: %s\n", path);
    
    struct stat st;
    errno = 0;  // 清除之前的错误码
    int ret = do_newfstatat(path, &st);
    
    if (ret == 0) {
        printf("UNEXPECTED: stat() succeeded (should have failed)\n");
        printf("  File type: %s, Size: %lld\n", 
               type_string(st.st_mode), (long long)st.st_size);
    } else {
        printf("EXPECTED: stat() failed with error: %s (errno=%d)\n", 
               strerror(errno), errno);
    }
}

int main(void) {

    // 1. /proc 根目录
    test_path("/proc", "ProcFS root directory", EXPECT_DIR);

    // 2. /proc/self 目录
    test_path("/proc/self", "ProcFS self directory", EXPECT_DIR);

    // 3. /proc/2 目录（假定 PID 2 存在）
    test_path("/proc/2", "ProcFS pid 2 directory", EXPECT_DIR);

    // 4. /proc/version 文件
    test_path("/proc/version", "ProcFS version file", EXPECT_REG);

    // 5. /proc/meminfo 文件
    test_path("/proc/meminfo", "ProcFS meminfo file", EXPECT_REG);


    return 0;
}