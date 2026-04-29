#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <sys/wait.h>
#include <sched.h>

#define BUF 1024

static void cat_file(const char *path, const char *label) {
    char buf[BUF];
    int fd = open(path, O_RDONLY);
    if (fd < 0) {
        printf("[%s] open failed: %s\n", label, path);
        return;
    }
    ssize_t n = read(fd, buf, BUF - 1);
    if (n < 0) {
        printf("[%s] read failed: %s\n", label, path);
        close(fd);
        return;
    }
    buf[n] = '\0';
    printf("\n=== %s (%s) ===\n%.*s\n", label, path, (int)n, buf);
    close(fd);
}

static int is_execved_child(void) {
    // 先看 argv
    extern char **environ;
    // 从 /proc/self/cmdline 再确认一次，避免 argv 被清空
    int fd = open("/proc/self/cmdline", O_RDONLY);
    if (fd >= 0) {
        char buf[BUF];
        ssize_t n = read(fd, buf, BUF - 1);
        close(fd);
        if (n > 0) {
            buf[n] = '\0';
            // cmdline 是 NUL 分隔
            const char *p = buf;
            while (p < buf + n) {
                if (strcmp(p, "--execved") == 0) return 1;
                p += strlen(p) + 1;
            }
        }
    }
    return 0;
}

int main(int argc, char *argv[], char *envp[]) {
    setvbuf(stdout, NULL, _IONBF, 0);

    if (is_execved_child()) {
        printf("[execved child] pid=%d\n", getpid());
        cat_file("/proc/self/status", "child /proc/self/status");
        return 0;
    }

    printf("[parent] pid=%d\n", getpid());
    cat_file("/proc/self/status", "parent /proc/self/status");

    printf("\n[parent] fork child...\n");
    pid_t pid = fork();
    if (pid < 0) {
        printf("fork failed\n");
        return 1;
    }
    if (pid == 0) {
        // child: exec self with marker argv/env
        char *nargv[] = {"status", "--execved", NULL};
        char *nenvp[] = {"STATUS_STAGE=child", "CHILD_ENV=1", NULL};
        execve("status", nargv, nenvp);
        printf("[child] execve failed\n");
        _exit(1);
    }

    // parent: wait for child to exec and read /proc/[pid]/status
    char path[64];
    snprintf(path, sizeof(path), "/proc/%d/status", pid);
    // poll a bit to ensure exec done
    for (int i = 0; i < 20; i++) {
        int fd = open(path, O_RDONLY);
        if (fd >= 0) {
            char tmp[16];
            ssize_t n = read(fd, tmp, sizeof(tmp));
            close(fd);
            if (n > 0) break;
        }
        sched_yield();
    }

    cat_file(path, "child /proc/[pid]/status");

    int status;
    wait(&status);
    printf("\n[parent] child exit status=%d\n", status);

    return 0;
}

