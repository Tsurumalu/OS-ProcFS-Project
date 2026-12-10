# OS Project — ProcFS

**English** | [中文版](./README_zh.md)

> An operating-system course project: a Linux-style `/proc` pseudo-filesystem built by extending the VFS of a RISC-V 64 kernel.
>
> Kernel version string: `CS334-TrigGirl OS v0.1.0`　|　Team: Liao Zitao, Su Siqi, Qiao Shihan

![ProcFS structure overview](./report/ProcFS项目展示.png)

*Structure: the RamFS root `ROOT [RamNode]` mounts `/proc [ProcDirectory]`, which contains `/proc/version` and `/proc/meminfo` (`ProcInode`), the per-process directories `/proc/self` and `/proc/[pid]` (each with `environ`, `cmdline`, `fd`, and `status`), and the `/proc/bus` → `/proc/bus/input` → `/proc/bus/input/devices` chain. The directory tree on the left corresponds to the source files in `src/fs/procfs/`. See the [presentation slides (46 pages)](./report/ProcFS项目展示.pdf) for a full walkthrough.*

## 1. Background

Linux's `/proc` is not a filesystem stored on disk; it is an interface through which the kernel exposes process and system information to user space. This project implements a similar ProcFS in a teaching OS so that user programs can read kernel state with ordinary file operations (`open` / `read` / `stat` / `getdents64`).

A central design constraint was followed throughout: **no path-string matching in the syscall layer**. ProcFS is registered in the unified VFS through the `FileSystem` / `Inode` traits, exactly like RamFS, and path resolution reaches each node by successive `open()` calls. File contents are generated on demand at read time rather than being pre-stored in memory.

Tech stack: Rust nightly-2025-02-01 (`no_std`), `ostd`/`osdk` 0.16.1, RISC-V 64 (S-mode), QEMU `virt` machine.

## 2. Implemented Features

| Category | Feature | Description |
| --- | --- | --- |
| Core | `/proc/version` | Returns a fixed kernel version string |
| Core | `/proc/meminfo` | Dynamically computes and prints `MemTotal` / `MemAvailable` |
| Syscall | `getdents64` | Reads directory entries with offset-based incremental reads; compatible with `ls` |
| Syscall | `newfstatat` | Returns a `struct stat` laid out like Linux x86-64 |
| Syscall | `readlinkat` | Reads symlink targets (used with the fd directory) |
| Process dirs | `/proc/self`, `/proc/[pid]` | Created automatically for each process, with `environ`, `cmdline`, `status`, `fd/` |
| Advanced | `/proc/bus/input/devices` | Reports virtio-input devices detected in QEMU |
| Support | Symbolic links | `FileType::Symlink` + `Inode::readlink()`; fd entries are symlinks |
| Support | User programs | `cat`, `ls`, `stat`, `fd`, `procfs` test programs and an extended `shell` |

## 3. Technical Design

### 3.1 Overall Architecture

```text
User space: shell / cat / ls / stat
        │ syscalls
        ▼
Syscall layer: open / read / getdents64 / newfstatat / readlinkat
        │ resolve_path() opens components one by one; no special-case path matching
        ▼
VFS traits: FileSystem + Inode (shared InodeMeta)
        ├── ramfs::RamFS          (root filesystem, dev_id = 0x11)
        └── procfs::ProcFS        (registered as "proc" in the root, dev_id = 0x18)
                ├── ProcDirectory (BTreeMap<String, Arc<dyn Inode>>)
                ├── ProcInode     (ProcNodeType selects content generation)
                ├── ProcFdDirectory / ProcFdEntry (symlinks)
                └── /proc/bus/input/devices
```

`fs::init()` creates the ProcFS instance, mounts its root as `"proc"` under the RamFS root, and stores it in the global `PROCFS_ROOT`; process directories are inserted or removed through that global handle as processes are created and reaped.

### 3.2 Core Data Structures

- `ProcFS`: implements `FileSystem` and owns the `/proc` root directory.
- `ProcDirectory`: implements `Inode`, manages children in a `BTreeMap`; `open()` recursively returns child inodes, `get_entries()` feeds `getdents64`.
- `ProcInode`: implements `Inode`; `ProcNodeType` distinguishes `Version`, `MemInfo`, `Environ(Option<usize>)`, `Cmdline(Option<usize>)`, `Status(Option<usize>)`, `InputDevices`, etc.
- `InodeMeta`: holds `inode_id` (from a global atomic counter), `dev_id`, `mode`, `block_size`, and atime/mtime/ctime. ProcFS files are `0o444`, directories `0o555`, block size 1024.

### 3.3 Dynamic Content Generation

`ProcInode::read_at()` does not read stored data. It calls `generate_content()` to build the byte stream for the current node type:

- `Version` → a fixed version string;
- `MemInfo` → `MemTotal` from the sum of `Usable` memory regions in boot info, `MemAvailable` from `osdk_frame_allocator::load_total_free_size()`;
- process-related nodes → generated on the fly from the process manager.

The metadata `size` is updated after generation and `touch_access()` is called, so `stat` always reports the size of the current content.

### 3.4 System Calls

**getdents64**: obtains the inode for an fd from the file table (the lock is held only in a small scope to avoid recursive locking on `/proc/self/fd`), downcasts to `RamDirectory` / `ProcDirectory` / `ProcFdDirectory`, prepends `.` and `..`, and serializes entries in the Linux `dirent64` layout (`d_ino` 8B, `d_off` 8B, `d_reclen` 2B, `d_type` 1B, NUL-terminated `d_name`, 8-byte alignment). `saved_off` skips already-consumed entries for incremental reads; file types are mapped to `DT_DIR` / `DT_REG` / `DT_LNK`.

**newfstatat**: reads the path from user space with `VmReader` (up to `PATH_MAX=4096`), resolves it component by component with `resolve_path()`, fills a Linux 64-bit `Stat` via `Stat::from_inode()` (`st_dev`, `st_ino`, `st_mode` from type bits `0o040000/0o100000/0o120000` plus permission bits, `st_size`, `st_blksize`, `st_blocks`, three `Timespec` fields), then writes it field by field to the user buffer with `VmWriter`. `st_nlink=1`, `st_uid=st_gid=st_rdev=0`.

**readlinkat**: adds `FileType::Symlink` and `Inode::readlink()` (default `EINVAL`); works only on symlink inodes.

### 3.5 Process Directories

- `environ` / `cmdline`: `sys_execve` reads `envp` / `argv` from user space with `read_cstr_array()` (up to 128 strings of 256 bytes each) into a `Mutex<Vec<String>>` on the process; reads emit NUL-separated values. `None` in `Option<usize>` means `self` and resolves to the current PID at runtime.
- `fd`: `ProcFdDirectory` enumerates fds from the process file table; each fd is a `ProcFdEntry` symlink — standard streams point to `/dev/stdin`, `/dev/stdout`, `/dev/stderr`, pipes appear as `pipe:[ino]`, regular files as `file:[dev=…,ino=…]`.
- `status`: prints `Name`, `State` (`R` / `Z`), `Pid`, `PPid`, `VmSize`. `VmSize` is computed by `mem_usage_bytes()` → `resident_bytes()`, walking all mappings (text, data, heap, stack, etc.) and summing allocated physical pages (`frame_count() × PAGE_SIZE`), converted to KiB — i.e. RSS.
- Process directories follow the process lifecycle: created by `insert_process_directory()` in `Process::new()` / fork (also ensuring `/proc/self` exists); after `exit()` the directory remains so the zombie state can be queried, and is removed by `remove_process_directory()` when the parent calls `wait()`.

### 3.6 Advanced Feature: Input Device Information

When a virtio device with device id 18 is detected, a `VirtioInputDevice` is created and added to the global `INPUT_DEVICES`; filesystem initialization then builds `/proc/bus/input/devices` (`bus/` and `input/` are `ProcDirectory`, `devices` is a `ProcInode`). `display_input_devices()` reads name, serial, device ID, and event bitmaps from the device configuration space and prints them in Linux's `I:` / `N:` / `P:` / `S:` / `H:` / `B:` format; with no devices it prints `No input devices found.`

### 3.7 Repository Layout

```text
src/
├── fs/
│   ├── procfs/        # ProcFS: mod / meminfo / environ / cmdline / status / fd / input
│   ├── ramfs.rs       # root filesystem
│   ├── file.rs / file_table.rs / pipe.rs
│   └── util/mod.rs    # resolve_path()
├── syscall/           # getdents64 / stat / readlink / open / exec / clone / ...
├── process/           # process structure, ELF loading, heap
├── drivers/           # virtio-blk / input, RTC
└── sched/             # FIFO / RR scheduling
user/                  # cat.c / ls.c / stat.c / fd.c / shell.c and other test programs
report/                # report.md, report_3.pdf (full report), developer_log.pdf,
                       # ProcFS项目展示.pdf (slides), ProcFS项目展示.png (structure diagram)
README.md              # English (this file)
README_zh.md           # 中文版
```

## 4. Build and Run

Requirements: Rust nightly-2025-02-01, `cargo-osdk`, `riscv64-linux-gnu-gcc`, QEMU configured as in `OSDK.toml` (`-m 1G`, virtio-keyboard / mouse / tablet attached).

```bash
make build          # cross-compile user programs and build the kernel
make run            # boot in QEMU (LOG_LEVEL overridable, default: error)
make test           # run OSDK tests
make clean
```

The `Makefile` compiles user programs into `target/user_prog/` and generates `src/progs/progs.rs` to embed them in the kernel; `init_proc` starts the shell after boot.

## 5. Experiments and Results

Each feature was verified inside QEMU (`make run`) via the shell and user programs. Screenshots and step-by-step explanations are in the [full report](./report/report_3.pdf), [report.md](./report/report.md), and the [presentation slides](./report/ProcFS项目展示.pdf) (test screenshots on pages 8, 33, 34, 43).

| Check | Example command | Observed result |
| --- | --- | --- |
| Base files | `cat /proc/version`, `cat /proc/meminfo` | Correct version string and `MemTotal` / `MemAvailable`; available memory changes with allocation |
| Directory listing | `ls /proc`, `ls /proc/self/fd` | Prints `ino/off/reclen/type/name`, reflecting registered directories and fds dynamically |
| File metadata | `stat /proc/version` | Dynamically computed size, `0o444` mode, ProcFS device ID, etc. |
| Environ / cmdline | `cat /proc/self/environ`, `cat /proc/[pid]/cmdline` | NUL-separated variables and arguments; `environ_cmdline.c` sets variables before testing |
| Process status | `cat /proc/self/status`, `cat /proc/[pid]/status` | Correct Name / State / Pid / PPid / VmSize; zombies show `Z` |
| fd symlinks | `ls /proc/self/fd`, `fd.c` (`readlinkat`) | fd 0/1/2 show `/dev/stdin` etc.; pipes show `pipe:[ino]` |
| Input devices | `cat /proc/bus/input/devices` | Three virtio devices recognized (keyboard, mouse, tablet) and printed in Linux format |
| Scheduling / process tests | `rr_test.c`, `fork.c`, `reparent.c`, `wait.c` | Process creation, reaping, and scheduling syscalls work correctly |

Two practical issues were fixed during development: timestamps stuck at 1970 during early boot (RTC is now initialized before the filesystem in `main()`), and a re-entrant file-table-lock deadlock in `getdents64` on `/proc/self/fd` (lock scope shortened). See [developer_log.pdf](./report/developer_log.pdf) for details.

## 6. Known Limitations

- `..` currently returns the inode itself (no parent pointer is maintained).
- `/proc/version` is a fixed string; `environ`/`cmdline` are captured only at `execve` and do not reflect later changes.
- `/proc/meminfo` currently provides only `MemTotal` and `MemAvailable`.

## 7. References

- [OSDev Wiki](https://wiki.osdev.org/Main_Page)
- [proc(5) — Linux manual](https://man7.org/linux/man-pages/man5/proc.5.html)
- [Linux ProcFS documentation](https://docs.kernel.org/filesystems/proc.html)
