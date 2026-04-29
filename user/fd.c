#define _GNU_SOURCE
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <fcntl.h>
#include <unistd.h>
#include <sys/types.h>
#include <sys/syscall.h>
#include <dirent.h>
#include <stdint.h>

// 从 man getdents(2) 拷贝的目录项结构
struct linux_dirent64 {
    uint64_t        d_ino;
    int64_t         d_off;
    unsigned short  d_reclen;
    unsigned char   d_type;
    char            d_name[];
};

#define BUF_SIZE 4096

static void dump_fd_dir(const char *path)
{
    printf("=== list %s ===\n", path);

    int dirfd = open(path, O_RDONLY | O_DIRECTORY);
    if (dirfd < 0) {
        perror("open fd dir");
        return;
    }

    char buf[BUF_SIZE];
    for (;;) {
        long nread = syscall(SYS_getdents64, dirfd, buf, BUF_SIZE);
        if (nread < 0) {
            perror("getdents64");
            break;
        }
        if (nread == 0) {
            // 目录结束
            break;
        }

        long bpos = 0;
        while (bpos < nread) {
            struct linux_dirent64 *d = (struct linux_dirent64 *)(buf + bpos);
            const char *name = d->d_name;

            // 跳过 . 和 ..
            if (strcmp(name, ".") != 0 && strcmp(name, "..") != 0) {
                char fd_path[64];
                snprintf(fd_path, sizeof(fd_path), "%s/%s", path, name);

                char target[256] = {0};
                ssize_t r = syscall(SYS_readlinkat, AT_FDCWD, fd_path, target, sizeof(target) - 1);
                if (r < 0) {
                    perror("readlinkat");
                    strcpy(target, "(readlink failed)");
                } else {
                    target[r] = '\0';
                }

                printf("fd=%s target=\"%s\"\n", name, target);
            }

            bpos += d->d_reclen;
        }
    }

    close(dirfd);
    printf("\n");
}

int main(void)
{
    dump_fd_dir("/proc/self/fd");
    return 0;
}


