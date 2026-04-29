#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <stdio.h>

#define NUM 1024
#define MAX_ARGS 64

// 解析命令行，按空白分割 argv，自动跳过连续空白；返回 argc。
static int parse_args(char *command, char *argv[], int max_args)
{
    int argc = 0;
    char *saveptr = NULL;
    char *token = strtok_r(command, " \t", &saveptr);
    while (token && argc < max_args - 1)
    {
        argv[argc++] = token;
        token = strtok_r(NULL, " \t", &saveptr);
    }
    argv[argc] = NULL;
    return argc;
}

int execute(char *command)
{
    // 去掉结尾的换行符和回车符（CRLF 场景）
    size_t len = strlen(command);
    while (len > 0 && (command[len - 1] == '\n' || command[len - 1] == '\r'))
    {
        command[--len] = '\0';
    }

    // 解析参数
    char *argv[MAX_ARGS];
    int argc = parse_args(command, argv, MAX_ARGS);
    if (argc == 0)
    {
        // 空命令，直接返回
        return 0;
    }

    // 内建命令：exit
    if (strcmp(argv[0], "exit") == 0)
    {
        exit(0);
    }

    pid_t pid = fork();
    if (pid < 0)
    {
        perror("Fork failed");
        return -1;
    }
    else if (pid == 0)
    {
        // 使用 execv，把 argv 完整传入，这样支持 cat /proc/version 等形式
        execv(argv[0], argv);
        // 如果返回说明 exec 失败
        perror("execv failed");
        exit(EXIT_FAILURE);
    }
    else
    {
        int status;
        waitpid(pid, &status, 0);
    }
    return 0;
}

int main()
{
    // Disable buffer in STDOUT
    setvbuf(stdout, NULL, _IONBF, 0);
    printf("Running Shell...\n");
    while (1)
    {
        char command[NUM];
        printf("~ # ");
        char *cmd = fgets(command, NUM, stdin);
        if (cmd == NULL)
        {
            // EOF 或读错误，直接退出 shell
            printf("\n");
            break;
        }
        printf("\n Running command: %s", command);
        execute(command);
    }
}