#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define BUF_SIZE 1024

static int cat_one(const char *path)
{
    printf("Testing read: %s\n", path);

    int fd = open(path, O_RDONLY);
    if (fd < 0)
    {
        printf("Error: Failed to open %s\n", path);
        return -1;
    }

    char buffer[BUF_SIZE];
    ssize_t bytes_read = 0;
    ssize_t total_read = 0;

    printf("--- Content ---\n");
    while ((bytes_read = read(fd, buffer, BUF_SIZE)) > 0)
    {
        total_read += bytes_read;
        for (ssize_t i = 0; i < bytes_read; i++)
        {
            if (buffer[i] == '\0')
                putchar('\n'); // 展示 NUL 分隔内容
            else
                putchar(buffer[i]);
        }
        // 如果未读满缓冲，视为已到达文件末尾，避免某些 /proc 文件重复输出
        if (bytes_read < BUF_SIZE)
            break;
    }

    if (bytes_read < 0)
    {
        printf("Error: Failed to read %s\n", path);
        close(fd);
        return -1;
    }

    if (total_read == 0)
    {
        printf("Warning: File %s is empty\n", path);
    }

    close(fd);
    printf("\n");
    return 0;
}

int main(int argc, char *argv[])
{
    if (argc < 2)
    {
        fprintf(stderr, "Usage: %s <file> [file...]\n", argv[0] ? argv[0] : "cat");
        return 1;
    }

    int ret = 0;
    for (int i = 1; i < argc; i++)
    {
        if (cat_one(argv[i]) < 0)
        {
            ret = 1;
        }
    }
    return ret;
}

