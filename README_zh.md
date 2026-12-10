# OS Project — ProcFS

[English](./README.md) | **中文版**

> 操作系统开发课程项目：在 RISC-V 64 内核中扩展 VFS，实现一个 Linux 风格的 `/proc` 伪文件系统。
>
> 内核版本标识：`CS334-TrigGirl OS v0.1.0`　|　小组成员：廖子韬、苏思齐、乔诗涵

![ProcFS 项目结构示意](./report/ProcFS项目展示.png)

*结构示意：RamFS 根节点 `ROOT [RamNode]` 下挂载 `/proc [ProcDirectory]`；其下包括由 `ProcInode` 实现的 `/proc/version`、`/proc/meminfo`，进程级目录 `/proc/self` 与 `/proc/[pid]`（各含 `environ`、`cmdline`、`fd`、`status`），以及 `/proc/bus` → `/proc/bus/input` → `/proc/bus/input/devices` 输入设备链。左侧目录树对应 `src/fs/procfs/` 中的源码文件。完整讲解见 [项目展示幻灯片（46 页）](./report/ProcFS项目展示.pdf)。*

## 1. 项目背景

Linux 的 `/proc` 并不是真正存放在磁盘上的文件系统，而是内核向用户态暴露进程与系统信息的接口。本项目要求在教学操作系统上实现类似的 ProcFS，使用户程序能够用普通的文件操作（`open` / `read` / `stat` / `getdents64`）读取内核状态。

实现中遵循一条核心设计约束：**禁止在系统调用层直接做路径字符串匹配**。ProcFS 必须像 RamFS 一样，通过实现 `FileSystem` / `Inode` trait 注册进统一 VFS，由路径解析逐级 `open()` 定位节点。所有文件内容在读取时动态生成，而不是预先存放在内存里。

技术栈：Rust nightly-2025-02-01（`no_std`）、`ostd`/`osdk` 0.16.1、RISC-V 64（S-mode）、QEMU `virt` 机器。

## 2. 已实现功能

| 类别 | 功能 | 说明 |
| --- | --- | --- |
| 基础 | `/proc/version` | 返回固定的内核版本字符串 |
| 基础 | `/proc/meminfo` | 动态计算并输出 `MemTotal` / `MemAvailable` |
| 系统调用 | `getdents64` | 读取目录项，支持基于偏移的增量读取，兼容 `ls` |
| 系统调用 | `newfstatat` | 返回符合 Linux x86-64 布局的 `struct stat` |
| 系统调用 | `readlinkat` | 读取符号链接目标（配合 fd 目录使用） |
| 进程目录 | `/proc/self`、`/proc/[pid]` | 进程创建时自动建立目录，含 `environ`、`cmdline`、`status`、`fd/` |
| 进阶 | `/proc/bus/input/devices` | 显示 QEMU 中识别到的 virtio-input 设备信息 |
| 辅助 | 符号链接 | `FileType::Symlink` + `Inode::readlink()`，fd 条目以符号链接表示 |
| 辅助 | 用户程序 | 实现 `cat`、`ls`、`stat`、`fd`、`procfs` 等测试程序，扩展 `shell` |

## 3. 技术方案

### 3.1 整体架构

```text
用户态 shell / cat / ls / stat
        │ 系统调用
        ▼
syscall 层：open / read / getdents64 / newfstatat / readlinkat
        │ resolve_path() 逐级 open()，不做特殊路径匹配
        ▼
VFS trait：FileSystem + Inode（统一元数据 InodeMeta）
        ├── ramfs::RamFS          （根文件系统，dev_id = 0x11）
        └── procfs::ProcFS        （注册为根下的 "proc" 目录项，dev_id = 0x18）
                ├── ProcDirectory （BTreeMap<String, Arc<dyn Inode>>）
                ├── ProcInode     （ProcNodeType 决定内容生成方式）
                ├── ProcFdDirectory / ProcFdEntry（符号链接）
                └── /proc/bus/input/devices
```

`fs::init()` 中创建 ProcFS 实例，把根目录项挂到 RamFS 根的 `"proc"` 上，并保存到全局 `PROCFS_ROOT`；进程创建/退出时通过该全局入口插入或更新进程目录。

### 3.2 ProcFS 核心数据结构

- `ProcFS`：实现 `FileSystem`，持有 `/proc` 根目录。
- `ProcDirectory`：实现 `Inode`，用 `BTreeMap` 管理子项；`open()` 递归返回子 inode，`get_entries()` 供 `getdents64` 使用。
- `ProcInode`：实现 `Inode`，由 `ProcNodeType` 枚举区分 `Version`、`MemInfo`、`Environ(Option<usize>)`、`Cmdline(Option<usize>)`、`Status(Option<usize>)`、`InputDevices` 等类型。
- `InodeMeta`：统一承载 `inode_id`（全局原子计数器分配）、`dev_id`、`mode`、`block_size` 以及 atime/mtime/ctime。ProcFS 文件权限为 `0o444`，目录为 `0o555`，块大小 1024。

### 3.3 动态内容生成

`ProcInode::read_at()` 不读预存数据，而是调用 `generate_content()` 按节点类型现场生成字节流：

- `Version` → 固定版本字符串；
- `MemInfo` → 汇总启动信息中 `Usable` 内存区域得到 `MemTotal`，通过 `osdk_frame_allocator::load_total_free_size()` 得到 `MemAvailable`；
- 进程相关节点 → 查询进程管理器实时生成。

生成后同步更新 metadata 的 `size` 并 `touch_access()`，因此 `stat` 看到的文件大小始终和当前内容一致。

### 3.4 系统调用实现

**getdents64**：从文件表取得 fd 对应的 inode（只在局部作用域持锁，避免对 `/proc/self/fd` 递归取锁死锁），对 `RamDirectory` / `ProcDirectory` / `ProcFdDirectory` 分别 `downcast_ref` 取条目；补上 `.` 和 `..`，按 Linux `dirent64` 布局序列化（`d_ino` 8B、`d_off` 8B、`d_reclen` 2B、`d_type` 1B、`d_name` NUL 结尾，整体 8 字节对齐），用 `saved_off` 跳过已读条目实现增量读取，并映射 `DT_DIR` / `DT_REG` / `DT_LNK` 等类型。

**newfstatat**：`VmReader` 从用户空间读取路径（上限 `PATH_MAX=4096`），`resolve_path()` 逐级解析 inode，`Stat::from_inode()` 按 Linux 64 位布局填充 `st_dev`、`st_ino`、`st_mode`（文件类型位 `0o040000/0o100000/0o120000` 与权限位组合）、`st_size`、`st_blksize`、`st_blocks` 及三个 `Timespec` 时间，最后通过 `VmWriter` 逐字段写回用户缓冲区。`st_nlink=1`、`st_uid=st_gid=st_rdev=0`。

**readlinkat**：扩展 `FileType::Symlink` 与 `Inode::readlink()`（默认返回 `EINVAL`），仅对符号链接 inode 生效。

### 3.5 进程目录

- `environ` / `cmdline`：在 `sys_execve` 时由 `read_cstr_array()` 从用户态读取 `envp` / `argv`（最多 128 项、每项 256 字节），存入进程的 `Mutex<Vec<String>>`；读取时以 NUL 分隔输出。`Option<usize>` 中的 `None` 表示 `self`，运行时解析为当前进程 PID。
- `fd`：`ProcFdDirectory` 从进程文件表枚举 fd，每个 fd 是一个 `ProcFdEntry` 符号链接：标准输入输出指向 `/dev/stdin`、`/dev/stdout`、`/dev/stderr`，管道显示为 `pipe:[ino]`，普通文件显示为 `file:[dev=…,ino=…]`。
- `status`：输出 `Name`、`State`（`R` / `Z`）、`Pid`、`PPid`、`VmSize` 五个关键字段。其中 `VmSize` 由 `mem_usage_bytes()` → `resident_bytes()` 遍历进程的所有内存映射（代码段、数据段、堆、栈等），累加各映射已分配的物理页（`frame_count() × PAGE_SIZE`）后换算为 KiB，即 RSS。
- 进程目录随进程生命周期动态维护：`Process::new()` / fork 时通过 `insert_process_directory()` 创建（并保证 `/proc/self` 存在）；进程 `exit()` 后目录保留以供查询僵尸状态，父进程 `wait()` 回收时通过 `remove_process_directory()` 删除。

### 3.6 进阶功能：输入设备信息

virtio 设备探测（device id 18）时创建 `VirtioInputDevice` 并登记到全局 `INPUT_DEVICES`；文件系统初始化时据此建立 `/proc/bus/input/devices` 层级（`bus/`、`input/` 为 `ProcDirectory`，`devices` 为 `ProcInode`）。`display_input_devices()` 读取设备配置空间中的名称、序列号、设备 ID 与事件位图，按 Linux 的 `I:` / `N:` / `P:` / `S:` / `H:` / `B:` 格式输出；无设备时输出 `No input devices found.`

### 3.7 目录结构

```text
src/
├── fs/
│   ├── procfs/        # ProcFS 实现：mod / meminfo / environ / cmdline / status / fd / input
│   ├── ramfs.rs       # 根文件系统
│   ├── file.rs / file_table.rs / pipe.rs
│   └── util/mod.rs    # resolve_path()
├── syscall/           # getdents64 / stat / readlink / open / exec / clone / ...
├── process/           # 进程结构、ELF 加载、堆
├── drivers/           # virtio-blk / input、RTC
└── sched/             # FIFO / RR 调度
user/                  # cat.c / ls.c / stat.c / fd.c / shell.c 等测试程序
report/                # report.md、report_3.pdf（完整报告）、developer_log.pdf（开发日志）、ProcFS项目展示.pdf（答辩幻灯片）、ProcFS项目展示.png（结构示意图）
```

## 4. 构建与运行

依赖：Rust nightly-2025-02-01、`cargo-osdk`、`riscv64-linux-gnu-gcc`、QEMU（配置见 `OSDK.toml`，`-m 1G`，并挂接 virtio-keyboard / mouse / tablet）。

```bash
make build          # 交叉编译用户程序 + 构建内核
make run            # 在 QEMU 中启动（LOG_LEVEL 可覆盖，默认 error）
make test           # 运行 OSDK 测试
make clean
```

用户程序由 `Makefile` 自动编译到 `target/user_prog/` 并生成 `src/progs/progs.rs` 嵌入内核；启动后由 `init_proc` 拉起 shell。

## 5. 实验与验证结果

在 QEMU（`make run`）内通过 shell 与用户程序逐项验证，截图与逐步骤说明见 [完整报告](./report/report_3.pdf)、[report.md](./report/report.md) 和 [项目展示幻灯片](./report/ProcFS项目展示.pdf)（第 8、33、34、43 页为各项测试截图）。

| 验证项 | 命令示例 | 观察到的结果 |
| --- | --- | --- |
| 基础文件 | `cat /proc/version`、`cat /proc/meminfo` | 正确输出版本字符串及 `MemTotal` / `MemAvailable`，可用内存随分配变化 |
| 目录枚举 | `ls /proc`、`ls /proc/self/fd` | 打印 `ino/off/reclen/type/name`，动态反映已注册目录与 fd |
| 文件元数据 | `stat /proc/version` | 返回动态计算的大小、`0o444` 权限、ProcFS 设备号等字段 |
| 环境变量 / 命令行 | `cat /proc/self/environ`、`cat /proc/[pid]/cmdline` | NUL 分隔的键值与参数；`environ_cmdline.c` 先设置环境变量再验证 |
| 进程状态 | `cat /proc/self/status`、`cat /proc/[pid]/status` | 正确显示 Name / State / Pid / PPid / VmSize；僵尸进程显示 `Z` |
| fd 符号链接 | `ls /proc/self/fd`、`fd.c`（`readlinkat`） | fd 0/1/2 显示 `/dev/stdin` 等目标，管道显示 `pipe:[ino]` |
| 输入设备 | `cat /proc/bus/input/devices` | 识别到 3 个 virtio 设备（keyboard、mouse、tablet）并按 Linux 格式输出 |
| 调度/进程辅助测试 | `rr_test.c`、`fork.c`、`reparent.c`、`wait.c` | 进程创建、回收、调度相关系统调用工作正常 |

开发过程中还修复了两个实际问题：初始化阶段时间戳停留在 1970 年（已在 `main()` 中先初始化 RTC 再初始化文件系统），以及 `getdents64` 对 `/proc/self/fd` 取文件表锁造成的重入死锁（缩短锁持有范围）。详细过程见 [developer_log.pdf](./report/developer_log.pdf)。

## 6. 已知限制

- `..` 目录项当前简化为返回自身 inode（未维护父目录指针）。
- `/proc/version` 为固定字符串；`environ`/`cmdline` 只在 `execve` 时采集，运行期修改不会反映。
- `/proc/meminfo` 目前只提供 `MemTotal` 和 `MemAvailable` 两个字段。

## 7. 参考资料

- [OSDev Wiki](https://wiki.osdev.org/Main_Page)
- [proc(5) — Linux 手册](https://man7.org/linux/man-pages/man5/proc.5.html)
- [Linux ProcFS 文档](https://docs.kernel.org/filesystems/proc.html)
