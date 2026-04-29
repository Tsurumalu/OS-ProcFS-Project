#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <sys/wait.h>
#include <sched.h>
#include <errno.h>

#define BUFFER_SIZE 4096

// 读取文件内容并打印
void read_and_print(const char *path, const char *description) {
    printf("\n=== %s ===\n", description);
    printf("Path: %s\n", path);
    
    int fd = open(path, O_RDONLY);
    if (fd < 0) {
        printf("Error: Failed to open %s\n", path);
        return;
    }
    
    char buffer[BUFFER_SIZE];
    memset(buffer, 0, BUFFER_SIZE);
    
    ssize_t bytes_read = read(fd, buffer, BUFFER_SIZE - 1);
    if (bytes_read < 0) {
        printf("Error: Failed to read %s\n", path);
    } else if (bytes_read == 0) {
        printf("Warning: File %s is empty\n", path);
    } else {
        printf("Bytes read: %zd\n", bytes_read);
        printf("Content (as strings, null-separated):\n");
        char *ptr = buffer;
        int count = 0;
        while (ptr < buffer + bytes_read && *ptr != '\0') {
            printf("  [%d] %s\n", count++, ptr);
            ptr += strlen(ptr) + 1;
        }
        if (count == 0) {
            printf("  (empty - only null terminator)\n");
        }
    }
    
    close(fd);
}

// 测试 /proc/self/environ 和 /proc/self/cmdline
void test_self() {
    printf("\n========== Testing /proc/self ==========\n");
    read_and_print("/proc/self/cmdline", "Testing /proc/self/cmdline");
    read_and_print("/proc/self/environ", "Testing /proc/self/environ");
}

// 测试 /proc/[pid]/environ 和 /proc/[pid]/cmdline
void test_pid(pid_t pid) {
    printf("\n========== Testing /proc/[%d] ==========\n", pid);
    char path[256];
    
    snprintf(path, sizeof(path), "/proc/%d/cmdline", pid);
    read_and_print(path, "Testing /proc/[pid]/cmdline");
    
    snprintf(path, sizeof(path), "/proc/%d/environ", pid);
    read_and_print(path, "Testing /proc/[pid]/environ");
}

// 从 /proc/self/cmdline 读取命令行参数
int read_cmdline_from_proc(char *argv_buffer[], int max_args) {
    int fd = open("/proc/self/cmdline", O_RDONLY);
    if (fd < 0) {
        return 0;
    }
    
    char buffer[BUFFER_SIZE];
    memset(buffer, 0, BUFFER_SIZE);
    ssize_t bytes_read = read(fd, buffer, BUFFER_SIZE - 1);
    close(fd);
    
    if (bytes_read <= 0) {
        return 0;
    }
    
    int argc = 0;
    char *ptr = buffer;
    while (ptr < buffer + bytes_read && *ptr != '\0' && argc < max_args) {
        argv_buffer[argc++] = ptr;
        ptr += strlen(ptr) + 1;
    }
    
    return argc;
}

// 主程序：测试 /proc/self 和 /proc/[pid]
int main(int argc, char *argv[], char *envp[]) {
    // 禁用stdout缓冲
    setvbuf(stdout, NULL, _IONBF, 0);
    
    // 检查是否是被 execve 执行的情况
    // 由于execve后argv可能为空，我们从/proc/self/cmdline读取参数
    char *proc_argv[64];
    int proc_argc = read_cmdline_from_proc(proc_argv, 64);
    
    // 检查是否是被 execve 执行的情况（通过 --execved 标记）
    // 这个检查必须在最前面，确保被 execve 执行的程序不会再次 fork
    if (proc_argc > 1 && strcmp(proc_argv[1], "--execved") == 0) {
        // 被 execve 执行的情况 - 直接执行测试并退出，不会再次 fork
        printf("\n========== Execved Process ==========\n");
        printf("[Execved Process] PID: %d\n", getpid());
        printf("[Execved Process] argc: %d\n", proc_argc - 2);  // 减去程序名和 --execved 标记
        printf("[Execved Process] argv:\n");
        for (int i = 2; i < proc_argc; i++) {
            printf("  argv[%d] = %s\n", i - 2, proc_argv[i]);
        }
        
        printf("[Execved Process] First few environment variables:\n");
        int env_count = 0;
        for (int i = 0; i < 10 && envp[i] != NULL; i++) {
            printf("  envp[%d] = %s\n", i, envp[i]);
            env_count++;
        }
        printf("  (total: %d environment variables)\n", env_count);
        
        // 测试 /proc/self
        printf("\n========== Testing /proc/self in Execved Process ==========\n");
        read_and_print("/proc/self/cmdline", "Testing /proc/self/cmdline");
        read_and_print("/proc/self/environ", "Testing /proc/self/environ");
        
        // 等待一段时间，让父进程有时间读取 /proc/[pid]
        printf("\n[Execved Process] Waiting 2 seconds before exit...\n");
        sleep(2);
        
        // 直接返回，不会执行后面的 fork 逻辑
        return 0;
    }
    
    // 主程序逻辑
    printf("========== Test Environ and Cmdline ==========\n");
    printf("[Main Process] PID: %d\n", getpid());
    printf("[Main Process] argc: %d\n", argc);
    printf("[Main Process] argv:\n");
    for (int i = 0; i < argc; i++) {
        printf("  argv[%d] = %s\n", i, argv[i]);
    }
    
    // 测试当前进程的 /proc/self
    test_self();
    
    // Fork 一个子进程来测试 /proc/[pid]
    printf("\n[Main Process] Forking child process...\n");

    pid_t pid = fork();
    if (pid < 0) {
        printf("Error: fork failed\n");
        return 1;
    } else if (pid == 0) {
        // 子进程：使用 execve 执行自己，传入新的参数和环境变量
        // 使用编译产物名称 environ_cmdline 与 progs 表保持一致
        char *new_argv[] = {
            "environ_cmdline",
            "--execved",  // 标记，表示是被 execve 执行的
            "arg1",
            "arg2",
            "arg3",
            NULL
        };
        
        char *new_envp[] = {
            "PATH=/usr/bin:/bin",
            "HOME=/home/test",
            "USER=testuser",
            "TEST_VAR=test_value",
            "EXECVED_ENV=execved_env_value",
            NULL
        };
        
        printf("[Child Process] Executing execve...\n");
        execve("environ_cmdline", new_argv, new_envp);
        
        // 如果 execve 失败
        printf("Error: execve failed\n");
        return 1;
    } else {
        // 父进程：等待子进程完成 execve，然后读取 /proc/[pid]
        printf("[Main Process] Child process PID: %d\n", pid);
        printf("[Main Process] Waiting for child process to complete execve...\n");

        // 轮询 /proc/[pid]/cmdline，直到有内容或达到最大次数
        char path[256];
        snprintf(path, sizeof(path), "/proc/%d/cmdline", pid);
        // 增大轮询次数，给子进程更多时间完成 exec
        const int max_attempts = 50;
        int attempt = 0;
        int found = 0;
        while (attempt < max_attempts && !found) {
            int fd = open(path, O_RDONLY);
            if (fd >= 0) {
                char buffer[256];
                ssize_t bytes_read = read(fd, buffer, sizeof(buffer) - 1);
                close(fd);
                if (bytes_read > 1) { // 有内容
                    found = 1;
                    printf("[Main Process] Detected child exec after %d attempt(s).\n", attempt + 1);
                    break;
                }
            }
            attempt++;
            // 让出 CPU 给子进程，避免睡眠不生效导致未调度
            sched_yield();
        }
        if (!found) {
            printf("[Main Process] Warning: child exec not detected (tried %d times), continue anyway.\n", max_attempts);
        }
        
        // 测试 /proc/[pid] - 此时子进程应该已经完成 execve
        printf("\n[Main Process] Reading /proc/[%d] after child execve...\n", pid);
        test_pid(pid);
        
        // 再次测试，确保读取到正确的数据
        printf("\n[Main Process] Reading /proc/[%d] again to verify...\n", pid);
        test_pid(pid);
        
        // 等待子进程结束
        int status;
        wait(&status);
        printf("\n[Main Process] Child process exited with status: %d\n", status);
    }
    
    printf("\n========== Test Finished ==========\n");
    return 0;
}
