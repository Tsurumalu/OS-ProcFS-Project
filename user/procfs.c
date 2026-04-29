#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define BUFFER_SIZE 1024

void test_read_file(const char *path) {
    printf("Testing read: %s\n", path);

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
        printf("--- Content Start ---\n");
        printf("%s", buffer);
        printf("--- Content End ---\n");
    }

    close(fd);
    printf("\n");
}

int main() {
    printf("=== ProcFS Test Program ===\n\n");

    // 测试 /proc/version
    test_read_file("/proc/version");

    // 测试 /proc/meminfo
    test_read_file("/proc/meminfo");

    // 测试不存在的文件 (可选)
    test_read_file("/proc/non_existent_file");

    printf("=== Test Finished ===\n");
    return 0;
}