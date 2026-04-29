#define _GNU_SOURCE
#include <dirent.h>     /* Defines DT_* constants */
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/syscall.h>
#include <sys/types.h>
#include <unistd.h>

// 与内核约定的 linux_dirent64 结构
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

static void list_dir(const char *path)
{
    printf("=== ls %s ===\n", path);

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
            break; // end
        }

        long bpos = 0;
        while (bpos < nread) {
            struct linux_dirent64 *d = (struct linux_dirent64 *)(buf + bpos);
            printf("ino=%lu off=%ld reclen=%u type=%-4s name=%s",
                   (unsigned long)d->d_ino,
                   (long)d->d_off,
                   d->d_reclen,
                   dtype_name(d->d_type),
                   d->d_name);

            // 如果是符号链接，尝试通过 readlinkat 打印其目标
            if (d->d_type == DT_LNK) {
                char fullpath[256];
                if (path[0] == '/' || strcmp(path, ".") == 0) {
                    snprintf(fullpath, sizeof(fullpath), "%s/%s", path, d->d_name);
                } else {
                    // 相对路径时，也简单拼接
                    snprintf(fullpath, sizeof(fullpath), "%s/%s", path, d->d_name);
                }

                char target[256] = {0};
                ssize_t r = syscall(SYS_readlinkat, AT_FDCWD, fullpath, target, sizeof(target) - 1);
                if (r >= 0) {
                    target[r] = '\0';
                    printf(" -> %s", target);
                } else {
                    printf(" -> (readlink failed)");
                }
            }
            printf("\n");
            bpos += d->d_reclen;
        }
    }

    close(fd);
    printf("\n");
}

int main(int argc, char *argv[])
{
    if (argc < 2) {
        list_dir(".");
    } else {
        for (int i = 1; i < argc; i++) {
            list_dir(argv[i]);
        }
    }
    return 0;
}