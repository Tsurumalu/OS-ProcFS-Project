#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <fcntl.h>
#include <unistd.h>
#include <sys/types.h>
#include <sys/syscall.h>
#include <dirent.h>
#include <stdint.h>

// 参考 man getdents(2)，定义 linux_dirent64
struct linux_dirent64 {
    uint64_t        d_ino;
    int64_t         d_off;
    unsigned short  d_reclen;
    unsigned char   d_type;
    char            d_name[];
};

#define BUF_SIZE 4096

static const char *dtype_name(unsigned char t)
{
    switch (t) {
    case DT_REG: return "REG";
    case DT_DIR: return "DIR";
    case DT_FIFO: return "FIFO";
    case DT_SOCK: return "SOCK";
    case DT_LNK: return "LNK";
    case DT_CHR: return "CHR";
    case DT_BLK: return "BLK";
    case DT_UNKNOWN: return "UNK";
    default: return "?";
    }
}

static void dump_dir(const char *path)
{
    printf("=== getdents64 on %s ===\n", path);

    int fd = open(path, O_RDONLY | O_DIRECTORY);
    if (fd < 0) {
        perror("open");
        return;
    }

    char buf[BUF_SIZE];
    for (;;) {
        long nread = syscall(SYS_getdents64, fd, buf, BUF_SIZE);
        if (nread < 0) {
            perror("getdents64");
            break;
        }
        if (nread == 0) {
            // End of directory
            break;
        }

        long bpos = 0;
        while (bpos < nread) {
            struct linux_dirent64 *d = (struct linux_dirent64 *)(buf + bpos);
            printf("ino=%lu off=%ld reclen=%u type=%-4s name=%s\n",
                   (unsigned long)d->d_ino,
                   (long)d->d_off,
                   d->d_reclen,
                   dtype_name(d->d_type),
                   d->d_name);
            bpos += d->d_reclen;
        }
    }

    close(fd);
    printf("\n");
}

int main(void)
{
    dump_dir("/proc");
    dump_dir("/proc/self");
    dump_dir("/proc/2");
    return 0;
}

