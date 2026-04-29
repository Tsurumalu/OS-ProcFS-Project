# OS Project Report

廖子韬，苏思齐，乔诗涵

## 1. 项目概述

本项目实现了VFS扩展，包括ProcFS基础功能、两个系统调用（getdents64和newfstatat）、进程目录功能、进阶功能以及辅助功能。所有实现遵循了禁止在系统调用层直接进行路径匹配的设计原则，参考RamFS的实现方式，通过实现相关trait并注册到系统中。

**基础功能**：

1. **ProcFS基础功能**：实现了伪文件系统ProcFS，支持`/proc/version`和`/proc/meminfo`两个文件。ProcFS与RamFS类似，但返回固定值或根据请求动态生成系统信息，而不是使用内存作为数据存储介质。

2. **系统调用实现**：
    - `getdents64`系统调用：实现了目录条目的读取功能，支持动态反映已实现的ProcFS内容。
    - `newfstatat`系统调用：实现了文件元数据的获取功能，能够正确返回ProcFS文件的stat信息。
3. **进程目录功能**：实现了`/proc/self`和`/proc/[pid]`目录及其文件：
    - `/proc/self/environ`与`/proc/[pid]/environ`：输出进程环境变量，以null字符分隔
    - `/proc/self/cmdline`与`/proc/[pid]/cmdline`：输出进程命令行参数，以null字符分隔
    - `/proc/self/fd/`与`/proc/[pid]/fd/`：实现文件描述符目录的虚拟文件系统，支持显示标准文件描述符，每个文件描述符通过符号链接指向其打开的文件或设备
    - `/proc/self/status`与`/proc/[pid]/status`：输出进程状态信息的关键字段，包括进程名称、状态、PID、PPID、程序占用的内存

**进阶功能**：

4. **系统输入设备信息**：实现了`/proc/bus/input/devices`文件，显示系统输入设备信息。支持在QEMU启动时配置virtio-input等设备（2个及以上），在识别设备后，在该文件中有信息输出。

**辅助功能**：

5. **Shell命令支持**：为了能在shell中使用`ls`和`cat`命令测试ProcFS功能，实现了相应的用户程序（`cat.c`和`ls.c`），并修改了`shell.c`以支持命令执行。

6. **符号链接支持**：为了支持`/proc/self/fd/`和`/proc/[pid]/fd/`展示文件描述符指向的文件，实现了符号链接（symlink）功能，包括`FileType::Symlink`类型和`readlinkat`系统调用。

**ProcFs文件系统结构示意**

![image-20251225213738732](./../AppData/Roaming/Typora/typora-user-images/image-20251225213738732.png)

## 2. 功能实现

### 2.1 ProcFS基础功能实现

#### 2.1.1 设计思路

ProcFS是一种伪文件系统，用于提供内核信息的接口。与RamFS使用内存作为数据存储介质不同，ProcFS返回固定值或根据请求动态生成系统信息。本实现参考RamFS的设计，通过实现FileSystem和Inode trait，将ProcFS注册到系统中。

#### 2.1.2 核心数据结构

ProcFS的核心数据结构定义在`src/fs/procfs/mod.rs`中：

- **`ProcFS`**：实现`FileSystem` trait的文件系统结构体
- **`ProcDirectory`**：实现`Inode` trait的目录结构体，使用`BTreeMap`管理目录条目
- **`ProcInode`**：实现`Inode` trait的文件结构体，通过`ProcNodeType`枚举区分不同的文件类型


#### 2.1.3 文件系统初始化

在`src/fs/mod.rs`的`init()`函数中，ProcFS被创建并注册到RamFS根目录：

```rust
pub fn init() {
    let ramfs = ramfs::RamFS::new();
    let proc_fs = procfs::ProcFS::new();
    let proc_root = proc_fs.root_directory();

    // 在 RamFS 根目录注册 proc 目录项
    ramfs
        .root_directory()
        .insert_entry("proc".to_string(), proc_root.clone());

    ROOT.call_once(|| Box::new(ramfs) as Box<dyn FileSystem>);
    PROCFS_ROOT.call_once(|| proc_root);
}
```

通过这种方式，禁止了在系统调用层直接进行路径匹配，而是像RamFS一样通过trait机制将ProcFS注册到系统中。

#### 2.1.4 /proc/version文件实现

`/proc/version`文件返回固定的系统版本信息。在`ProcFS::new()`中初始化：

```rust
{
    let mut ents = proc_dir_init.entries.lock();
    ents.insert(
        "version".to_string(),
        ProcInode::new(ProcNodeType::Version),
    );
}
```

内容生成通过`ProcInode`的`generate_content()`方法实现，当`ProcInode`的`node_type`为`Version`时，输出当前的版本信息：

```rust
ProcNodeType::Version => {
    b"CS334-TrigGirl OS v0.1.0\n Updated at 2025.11.27".to_vec()
}
```

#### 2.1.5 /proc/meminfo文件实现

`/proc/meminfo`文件动态生成内存信息，根据要求目前支持输出`MemTotal`和`MemAvailable`两个关键字段。首先在`ProcFS::new()`中初始化对应的`ProcInode`：
```rust
ents.insert(
    "meminfo".to_string(),
    ProcInode::new(ProcNodeType::MemInfo),
);
```

同样在`generate_content()`对应当前的`node_type`，若为`MemInfo`，则将通过`display_meminfo()`生成内容：

```rust
ProcNodeType::MemInfo => {
    meminfo::display_meminfo()
}
```

`display_meminfo()`函数位于`src/fs/procfs/meminfo.rs`，通过`boot_info()`获取内存区域信息计算总内存，通过`osdk_frame_allocator::load_total_free_size()`获取可用内存：

```rust
pub fn display_meminfo() -> Vec<u8> {
    // 计算总内存
    let regions = &boot_info().memory_regions;
    let total = regions
        .iter()
        .filter(|region| region.typ() == MemoryRegionType::Usable)
        .map(|region| region.len())
        .sum::<usize>();
    let total_kb = total / 1024;

    // 计算可用内存
    let avail =  osdk_frame_allocator::load_total_free_size();
    let avail_kb = avail / 1024;

    // 格式化内容
    alloc::format!(
        "MemTotal:       {:8} kB\nMemAvailable:   {:8} kB\n",
        total_kb,
        avail_kb
    ).into_bytes()
}
```

#### 2.1.6 动态内容生成机制

ProcFS的文件内容在读取时动态生成，而不是预先存储。这通过`ProcInode::read_at()`方法实现：

```rust
impl Inode for ProcInode {
    fn read_at(&self, offset: usize, mut writer: VmWriter) -> Result<usize> {
        // ...
        // 调用generate_content()函数动态生成内容
        let content = self.generate_content();
        // 随动态生成的内容进行更新size
        let len = content.len();
        {
            let mut meta = self.metadata.lock();
            meta.set_size(len);

            // 读取文件需要更新文件的atime
            meta.touch_access();
        }
        // 使用 VmWriter 安全写入用户空间
        // ...
    }
```
由于内容动态生成，所以每次读取时都需要更新文件大小，确保`size()`方法返回正确的值。同时更新文件的最后访问时间（atime）。

`generate_content()`是在`ProcInode`中实现的函数，能够根据当前`ProcInode`的`node_type`来返回固定值或动态生成内容：
```rust
impl ProcInode {
    fn generate_content(&self) -> Vec<u8> {
        match self.node_type {
            ProcNodeType::Version => {
                // ...
            }
            ProcNodeType::MemInfo => {
                // ...
            }
            // ...
            _ => Vec::new(),
        }
    }
```
### 2.2 getdents64系统调用实现

#### 2.2.1 系统调用概述

`getdents64`系统调用用于获取指定目录下的所有条目。系统调用号通过`SYS_GETDENTS64`定义，实现在`src/syscall/getdents64.rs`中。

#### 2.2.2 目录条目结构

Linux的`dirent64`结构体布局如下：

```
// Linux dirent64 结构体布局：
// d_ino: u64 (8 bytes)
// d_off: i64 (8 bytes)  
// d_reclen: u16 (2 bytes)
// d_type: u8 (1 byte)
// d_name: [u8] (variable, null-terminated)
// 总共头部 19 字节，然后对齐到 8 字节边界
```

文件类型常量定义如下：

```rust
// DT_* 常量定义（来自 Linux）
const DT_UNKNOWN: u8 = 0;
const DT_FIFO: u8 = 1;
const DT_CHR: u8 = 2;
const DT_DIR: u8 = 4;
const DT_BLK: u8 = 6;
const DT_REG: u8 = 8;
const DT_LNK: u8 = 10;
const DT_SOCK: u8 = 12;
```

#### 2.2.3 核心实现逻辑

`sys_getdents_64()`函数首先获取文件描述符对应的inode，并检查是否为目录：

```rust
pub fn sys_getdents_64(
    fd: u32,
    buf_address: Vaddr,
    buf_size: i32,
    current_process: &Arc<Process>,
) -> Result<SyscallReturn> {
    debug!(
        "[SYS_GETDENTS64] fd: {}, buf_address: {:#x}, buf_size: {}",
        fd, buf_address, buf_size
    );

    // 只在局部作用域内持有文件表锁，避免对特殊目录（如 /proc/self/fd）递归获取锁时死锁
    let (file, saved_off) = {
        let file_table = current_process.file_table();
        let file_entry = file_table
            .get(fd as i32)
            .ok_or(Error::new(Errno::EBADF))?;
        (file_entry.file().clone(), file_entry.dir_offset() as i64)
    };

    // 获取 inode（FileInode 有 inode() 方法），此时已释放文件表锁
    let inode = file.inode();

    let metadata = inode.metadata();
    if !matches!(metadata.file_type(), FileType::Directory) {
        return Err(Error::new(Errno::ENOTDIR));
    }
```

然后收集目录条目，首先添加`"."`和`".."`条目，然后根据inode的具体类型（RamDirectory、ProcDirectory或ProcFdDirectory）获取其余条目：

```rust
    // 收集目录项，追加 "." 和 ".."（inode id 沿用当前目录的 inode_id 和父目录未知场景用同一个）
    let mut entries: Vec<(String, Arc<dyn Inode>)> = Vec::new();
    let meta = inode.metadata();
    entries.push((".".to_string(), inode.clone()));
    entries.push(("..".to_string(), inode.clone())); // 简化处理：无父指针，返回自身 inode

    if let Some(ram_dir) = inode.as_any().downcast_ref::<crate::fs::ramfs::RamDirectory>() {
        entries.extend(
            ram_dir
                .get_entries()
                .into_iter()
                .map(|(name, inode)| (name, inode)),
        );
    } else if let Some(proc_dir) = inode.as_any().downcast_ref::<crate::fs::procfs::ProcDirectory>() {
        entries.extend(
            proc_dir
                .get_entries()
                .into_iter()
                .map(|(name, inode)| (name, inode as Arc<dyn Inode>)),
        );
    } else if let Some(fd_dir) = inode.as_any().downcast_ref::<crate::fs::procfs::fd::ProcFdDirectory>() {
        entries.extend(
            fd_dir
                .get_entries()
                .into_iter()
                .map(|(name, inode)| (name, inode as Arc<dyn Inode>)),
        );
    } else {
        return Err(Error::new(Errno::ENOSYS));
    }
```

这里通过`downcast_ref`和`get_entries()`方法获取目录条目，避免了在系统调用层直接进行路径匹配。`ProcDirectory::get_entries()`方法定义如下：

```rust
/// 获取目录条目（用于 getdents64）
pub fn get_entries(&self) -> BTreeMap<String, Arc<dyn Inode>> {
    self.entries.lock().clone()
}
```

#### 2.2.4 目录条目序列化

遍历收集到的目录条目，将其序列化为`dirent64`格式写入用户缓冲区：

```rust
    let mut kbuf = Vec::new();
    let mut current_offset: i64 = 0;
    let buf_limit = buf_size as usize;

    // 遍历并按偏移跳过已读条目
    for (name, entry_inode) in entries {
        let name_bytes = name.as_bytes();
        let name_len = name_bytes.len();

        let reclen = ((19 + name_len + 1 + 7) / 8) * 8;
        let reclen_i64 = reclen as i64;

        let entry_metadata = entry_inode.metadata();
        let d_ino = entry_metadata.inode_id();
        let d_type = file_type_to_d_type(entry_metadata.file_type());

        let next_offset = current_offset + reclen_i64;

        // 跳过已消费的部分
        if next_offset <= saved_off {
            current_offset = next_offset;
            continue;
        }

        // 如果单个 dirent 超过缓冲区大小，返回 EINVAL
        if reclen > buf_limit {
            return Err(Error::new(Errno::EINVAL));
        }

        // 如果放不下，结束（不写入部分条目）
        if kbuf.len() + reclen > buf_limit {
            break;
        }

        // d_ino
        kbuf.extend_from_slice(&d_ino.to_le_bytes());
        // d_off（下一个目录项在流中的偏移）
        kbuf.extend_from_slice(&next_offset.to_le_bytes());
        // d_reclen
        kbuf.extend_from_slice(&(reclen as u16).to_le_bytes());
        // d_type
        kbuf.push(d_type);
        // d_name + '\0'
        kbuf.extend_from_slice(name_bytes);
        kbuf.push(0);
        // 对齐到 8 字节
        while kbuf.len() % 8 != 0 {
            kbuf.push(0);
        }

        current_offset = next_offset;
    }
```

实现支持基于偏移量的增量读取，通过`saved_off`跳过已读条目，实现了`ls`等命令的正确行为。

### 2.3 newfstatat系统调用实现

#### 2.3.1 系统调用概述

`newfstatat`系统调用用于获取文件的metadata，是`stat`命令的基础。系统调用号通过`SYS_NEWFSTATAT`定义，实现在`src/syscall/stat.rs`中。

#### 2.3.2 Stat结构体定义

`Stat`结构体遵循Linux 64位架构的标准格式：

```rust
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Stat {
    st_dev: u64,        // 设备ID
    st_ino: u64,        // Inode号
    st_mode: u32,       // 文件模式和权限
    st_nlink: u64,      // 硬链接数
    st_uid: u32,        // 用户ID
    st_gid: u32,        // 组ID
    st_rdev: u64,       // 设备文件ID（特殊文件）
    __pad1: u64,        // 填充字段
    st_size: i64,       // 文件大小
    st_blksize: i64,    // 块大小
    __pad2: i32,        // 填充字段
    st_blocks: i64,     // 块数
    st_atim: Timespec,  // 访问时间
    st_mtim: Timespec,  // 修改时间
    st_ctim: Timespec,  // 状态修改时间
    __glibc_reserved: [i64; 3], // glibc 保留字段
}
```

#### 2.3.3 stat命令的完整流程

当用户在shell进程中执行`stat /proc/version时，整个系统调用流程如下：

**步骤1：系统调用入口**

`stat.c`通过`syscall(SYS_newfstatat, AT_FDCWD, pathname, &stat_buf, 0)`发起系统调用。在`src/syscall/mod.rs`中，系统调用被路由到`sys_newfstatat`函数：

```rust
// src/syscall/mod.rs
SYS_NEWFSTATAT=> sys_newfstatat(
    args[0] as _,
    args[1] as _,
    args[2] as _,
    args[3] as _,
    current_process,
),
```

参数说明：

- `dfd = AT_FDCWD (-100)`：表示使用当前工作目录（对于绝对路径会被忽略）
- `pathname`：用户空间中存储路径字符串指针的地址
- `statbuf`：用户空间中用于接收`struct stat`结果的缓冲区地址（同样是虚拟地址，`Vaddr`类型）
- `flags = 0`：无特殊标志

**步骤2：从用户空间读取路径字符串**

系统调用通过`pathname`对应地址从用户空间读取路径字符串。由于内核和用户空间使用不同的地址空间，内核不能直接访问用户空间的指针，需要通过虚拟内存管理机制进行读取：

```rust
// src/syscall/stat.rs

    // 读取路径名
    let mut buffer = vec![0u8; PATH_MAX];
    current_process
        .memory_space()
        .vm_space()
        .reader(pathname, PATH_MAX)
        .map_err(|_| Error::new(Errno::EFAULT))?
        .read_fallible(&mut VmWriter::from(&mut buffer as &mut [u8]))
        .map_err(|_| Error::new(Errno::EFAULT))?;
    // 检查是否有终止符，防止静默截断
    // 如果在缓冲区内没有找到终止符，说明路径长度超过 PATH_MAX
    let _ = buffer
        .iter()
        .position(|&b| b == 0)
        .ok_or(Error::new(Errno::ENAMETOOLONG))?;
    let path = CStr::from_bytes_until_nul(&buffer)
        .map_err(|_| Error::new(Errno::EFAULT))?
        .to_str()
        .map_err(|_| Error::new(Errno::EFAULT))?;
```

这里使用`VmReader`从用户虚拟地址空间读取最多`PATH_MAX`（4096）字节，然后解析为C字符串。如果路径长度超过限制或包含无效字符，返回相应错误。


**步骤3：路径解析**

使用`resolve_path`函数逐级解析路径：

```rust
// src/syscall/stat.rs
    // 解析路径
    let target_inode = resolve_path(start_dir, path)?;
```

```rust
// src/fs/utils/mod.rs

// 将完整路径分解为多个部分，逐级调用 open() 方法
pub fn resolve_path(root: Arc<dyn Inode>, path: &str) -> Result<Arc<dyn Inode>> {
    // 处理空路径
    if path.is_empty() {
        return Ok(root);
    }

    // 判断路径是否显式以 '/' 结尾（目录）
    let is_directory_path = path.ends_with('/');

    // 处理绝对路径：移除开头的 "/"
    let path = path.strip_prefix('/').unwrap_or(path);
    if path.is_empty() {
        return Ok(root);
    }

    // 分解路径为多个部分，过滤掉空字符串和 "."（当前目录）
    let parts: Vec<&str> = path
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();

    if parts.is_empty() {
        return Ok(root);
    }

    // 逐级打开路径
    let mut current = root;
    for (index, part) in parts.iter().enumerate() {
        let current_metadata = current.metadata();
        let is_current_dir = matches!(current_metadata.file_type(), FileType::Directory);
        
        // 如果当前不是目录，无法继续解析路径
        if !is_current_dir {
            return Err(Error::new(Errno::ENOTDIR));
        }
        
        // 对于最后一步，如果是 RamFS 目录，先检查文件是否存在（不创建）
        let is_last_step = index == parts.len() - 1;
        let next = if is_last_step && !is_directory_path {
            // 检查是否是 RamFS 目录
            if let Some(ram_dir) = current.as_any().downcast_ref::<crate::fs::ramfs::RamDirectory>() {
                let entries = ram_dir.get_entries();
                // 如果文件不存在于目录中，返回错误
                if !entries.contains_key(*part) {
                    return Err(Error::new(Errno::ENOENT));
                }
            }
            current.open(part.to_string())
        } else {
            current.open(part.to_string())
        };

        // 检查打开的结果
        let next_metadata = next.metadata();
        let is_directory = matches!(next_metadata.file_type(), FileType::Directory);

        // 如果当前步骤打开的是目录，但这是最后一步且路径看起来像是文件路径
        if is_directory && is_last_step && !is_directory_path {
            // 如果打开的结果和当前目录是同一个 inode，说明文件不存在
            if next_metadata.inode_id() == current_metadata.inode_id() {
                return Err(Error::new(Errno::ENOENT));
            }
        }

        // 如果当前步骤打开的不是目录，但还有更多路径部分，这是错误的
        if !is_directory && index < parts.len() - 1 {
            return Err(Error::new(Errno::ENOTDIR));
        }

        current = next;
    }

    Ok(current)
}

```

对于`/proc/version`这样的绝对路径，`start_dir`被设置为根文件系统的根inode（`ROOT.get().unwrap().root_inode()`）。

`resolve_path`函数（位于`src/fs/util/mod.rs`）的工作流程：

1. 移除绝对路径开头的`/`，得到`proc/version`
2. 按`/`分割路径，得到`["proc", "version"]`
3. 从根目录开始，逐级调用`open()`方法：
   - 在根目录中查找`proc`，获得`/proc`目录的inode
   - 在`/proc`目录中查找`version`，获得`/proc/version`文件的inode
4. 返回最终目标文件的inode

**步骤4：生成Stat结构体**

通过`Stat::from_inode()`方法从inode的metadata生成`Stat`结构体：

```rust
// src/syscall/stat.rs

impl Stat {
    fn from_inode(inode: &dyn Inode) -> Self {
        let size = inode.size() as i64;
        let metadata = inode.metadata();
        let blocks = if size == 0 { 0 } else { (size + 511) / 512 };
        let mode =
            metadata.file_type().mode_bits() | metadata.mode() as u32;

        Self {
            st_dev: metadata.dev_id(),
            st_ino: metadata.inode_id(),
            st_mode: mode,
            st_nlink: 1,
            st_uid: 0,
            st_gid: 0,
            st_size: size,
            st_blksize: metadata.block_size() as i64,
            st_blocks: blocks,
            st_atim: Timespec::from_duration(metadata.atime()),
            st_mtim: Timespec::from_duration(metadata.mtime()),
            st_ctim: Timespec::from_duration(metadata.ctime()),
            ..Default::default()
        }
    }
}
```

**步骤5：将Stat结构体写回用户空间**

使用`write_stat_to_user`函数将生成的`Stat`结构体逐字段写回用户空间的缓冲区：

```rust
// src/syscall/stat.rs

// 将 stat 结构写入用户空间
fn write_stat_to_user(
    stat: Stat,
    statbuf: Vaddr,
    current_process: &Arc<Process>,
) -> Result<SyscallReturn> {
    // 把准备好的 struct stat 拷贝回用户空间
    let mut writer = current_process
        .memory_space()
        .vm_space()
        .writer(statbuf, core::mem::size_of::<Stat>())
        .map_err(|_| Error::new(Errno::EFAULT))?;
    
    // 逐项写回用户态的缓冲区
    writer.write_val(&stat.st_dev).map_err(|_| Error::new(Errno::EFAULT))?;
    writer.write_val(&stat.st_ino).map_err(|_| Error::new(Errno::EFAULT))?;
    writer.write_val(&stat.st_mode).map_err(|_| Error::new(Errno::EFAULT))?;
    writer.write_val(&stat.st_nlink).map_err(|_| Error::new(Errno::EFAULT))?;
    writer.write_val(&stat.st_uid).map_err(|_| Error::new(Errno::EFAULT))?;
    writer.write_val(&stat.st_gid).map_err(|_| Error::new(Errno::EFAULT))?;
    writer.write_val(&stat.__pad0).map_err(|_| Error::new(Errno::EFAULT))?;
    writer.write_val(&stat.st_rdev).map_err(|_| Error::new(Errno::EFAULT))?;
    writer.write_val(&stat.st_size).map_err(|_| Error::new(Errno::EFAULT))?;
    writer.write_val(&stat.st_blksize).map_err(|_| Error::new(Errno::EFAULT))?;
    writer.write_val(&stat.st_blocks).map_err(|_| Error::new(Errno::EFAULT))?;
    writer.write_val(&stat.st_atim.tv_sec).map_err(|_| Error::new(Errno::EFAULT))?;
    writer.write_val(&stat.st_atim.tv_nsec).map_err(|_| Error::new(Errno::EFAULT))?;
    writer.write_val(&stat.st_mtim.tv_sec).map_err(|_| Error::new(Errno::EFAULT))?;
    writer.write_val(&stat.st_mtim.tv_nsec).map_err(|_| Error::new(Errno::EFAULT))?;
    writer.write_val(&stat.st_ctim.tv_sec).map_err(|_| Error::new(Errno::EFAULT))?;
    writer.write_val(&stat.st_ctim.tv_nsec).map_err(|_| Error::new(Errno::EFAULT))?;
    for value in &stat.__glibc_reserved {
        writer.write_val(value).map_err(|_| Error::new(Errno::EFAULT))?;
    }

    Ok(SyscallReturn(0))
}
```

#### 2.3.4 Stat结构体各字段的详细计算方式

`Stat`结构体中每个字段的计算方式如下：

**1. st_dev (设备ID) - u64**

- **计算方式**：`metadata.dev_id()`
- **定义来源**：在创建inode时通过`InodeMeta::new()`指定，存储在`InodeMeta`结构体中
- **具体值**：
  - RamFS文件系统：`RAMFS_DEV_ID = 0x11`（定义在`src/fs/ramfs.rs`）
  - ProcFS文件系统：`PROCFS_DEV_ID = 0x18`（定义在`src/fs/procfs/mod.rs`）

**2. st_ino (Inode号) - u64**

- **计算方式**：`metadata.inode_id()`
- **分配机制**：通过全局原子计数器`NEXT_INODE_ID`自动递增分配，从1开始：

```rust
// src/fs/mod.rs

static NEXT_INODE_ID: AtomicU64 = AtomicU64::new(1);
// inode_id是从1递增的
impl InodeMeta {
    pub fn new(file_type: FileType, mode: u16, dev_id: u64, block_size: u32) -> Self {
        ...
            inode_id: NEXT_INODE_ID.fetch_add(1, Ordering::Relaxed),
        ...
        }
    }
```

**3. st_mode (文件模式和权限) - u32**

- **计算方式**：`metadata.file_type().mode_bits() | metadata.mode() as u32`
- **组成**：
  - **文件类型位**：由`FileType::mode_bits()`提供：
    - 目录（Directory）：`0o040_000`
    - 普通文件（RegularFile）：`0o100_000`
    - 符号链接（Symlink）：`0o120_000`
  - **权限位**：由`metadata.mode()`提供，表示POSIX权限（如`0o644`、`0o755`、`0o444`、`0o555`）

```rust
// src/fs/mod.rs

// 在输出信息的时候需要这个方法标志是文件还是目录
impl FileType {
    pub fn mode_bits(self) -> u32 {
        match self {
            FileType::Directory => 0o040_000,
            FileType::RegularFile => 0o100_000,
            FileType::Symlink => 0o120_000,
        }
    }
}
```

- **默认值**：
  - RamFS文件：`DEFAULT_FILE_MODE = 0o644`（可读写不可执行）
  - RamFS目录：`DEFAULT_DIR_MODE = 0o755`（可读可写可执行）
  - ProcFS文件：`PROC_FILE_MODE = 0o444`（只读）
  - ProcFS目录：`PROC_DIR_MODE = 0o555`（可读可执行不可写）
- **修改方式**：可通过`InodeMeta::set_mode(mode)`修改，修改时会自动更新`ctime`

**4. st_nlink (硬链接数) - u64**

- **计算方式**：固定值`1`


**5. st_uid (用户ID) - u32**

- **计算方式**：固定值`0`（root用户）

**6. st_gid (组ID) - u32**

- **计算方式**：固定值`0`（root组）

**7. st_rdev (设备文件ID) - u64**

- **计算方式**：固定值为`0`

**8. st_size (文件大小) - i64**

- **计算方式**：`inode.size() as i64`
- **ProcFS文件**：由于内容动态生成，每次调用`size()`时都会重新计算：

```rust
// src/fs/procfs/mod.rs
    fn size(&self) -> usize {
        let content_len = self.generate_content().len();
        // 动态设置metadata中的size，使之和现在动态生成的内容长度一致
        self.metadata.lock().set_size(content_len);
        content_len
    }
```

**9. st_blksize (块大小) - i64**

- **计算方式**：`metadata.block_size() as i64`
- **默认值**：
  - RamFS：`DEFAULT_BLOCK_SIZE = 1024`
  - ProcFS：`PROCFS_BLOCK_SIZE = 1024`


**10. st_blocks (块数) - i64**

- **计算方式**：`if size == 0 { 0 } else { (size + 511) / 512 }` (文件占用的512字节块的数量)

**11. st_atim (访问时间) - Timespec**

- **计算方式**：`Timespec::from_duration(metadata.atime())`
- **Timespec结构**：包含`tv_sec`（秒）和`tv_nsec`（纳秒）两个字段

```rust
// src/syscall/stat.rs
impl Timespec {
    fn from_duration(duration: core::time::Duration) -> Self {
        Self {
            tv_sec: duration.as_secs() as i64,
            tv_nsec: duration.subsec_nanos() as i64,
        }
    }
}
```

- **更新时间**：当文件被读取时，通过`InodeMeta::touch_access()`更新
- **初始值**：创建inode时设置为当前时间

**12. st_mtim (修改时间) - Timespec**

- **计算方式**：`Timespec::from_duration(metadata.mtime())`
- **更新时间**：当文件内容被修改时，通过`InodeMeta::touch_modify()`更新, 修改`mtime`时会同时更新`ctime`

**13. st_ctim (状态修改时间) - Timespec**

- **计算方式**：`Timespec::from_duration(metadata.ctime())`
- **更新时间**：当文件的元数据（如权限、所有者、链接数）被修改时更新
- **触发操作**：
  - 文件内容修改（`touch_modify()`）
  - 权限修改（`set_mode()`）
  - 其他元数据变更

**14. __pad0, __pad1, __pad2, __glibc_reserved (填充字段)**

- **计算方式**：使用`Default::default()`，值为`0`

#### 2.3.5 ProcFS文件大小动态计算的特殊处理

对于ProcFS文件，由于内容动态生成，文件大小在每次调用`size()`时都需要重新计算。`ProcInode::size()`实现如下：

```rust
// src/fs/procfs/mod.rs

    fn size(&self) -> usize {
        let content_len = self.generate_content().len();
        // 动态设置metadata中的size，使之和现在动态生成的内容长度一致
        self.metadata.lock().set_size(content_len);
        content_len
    }
```

这确保了`stat`命令能够正确显示`/proc/version`和`/proc/meminfo`的文件大小，即使这些文件的内容可能在不同时刻有所不同（例如`/proc/meminfo`的可用内存值会变化）。当`Stat::from_inode()`调用`inode.size()`时，对于ProcFS文件会触发内容重新生成和大小更新。

### 2.4 进程目录实现

#### 2.4.1 /proc/self/environ与/proc/[pid]/environ

`/proc/[pid]/environ`文件输出指定进程的环境变量，各变量以null字符（\0）分隔。实现位于`src/fs/procfs/environ.rs`：

**步骤1：处理`/proc/self/environ`**

对于`/proc/self/environ`，通过在`ProcNodeType::Environ`中使用`None`表示"self"，运行时动态解析为当前进程的PID：

```rust
ProcNodeType::Environ(pid_opt) => {
    let pid = pid_opt.unwrap_or_else(|| {
        crate::process::current_process_opt()
            .map(|p| p.pid())
            .unwrap_or(0)
    });
    environ::display_environ(pid)
}
```

```rust
pub fn display_environ(pid: usize) -> Vec<u8> {
    let vars: Vec<String> = process::get_process(pid)
        .map(|p| p.environ_snapshot())
        .unwrap_or_default();

    let mut buf = Vec::new();
    for v in vars.iter() {
        buf.extend_from_slice(v.as_bytes());
        buf.push(0); // NUL 分隔符
    }
    buf
}
```

**步骤2：获取环境变量**

`display_environ`函数调用`environ_snapshot()`方法获取环境变量：

```rust
// src/process/mod.rs

impl Process {
    pub fn environ_snapshot(&self) -> Vec<String> {
        self.environ.lock().clone()  // 获取锁，克隆数据，立即释放锁
    }
}
```

关键点：

1. **快速获取锁**：调用`lock()`获取`Mutex`的锁
2. **克隆数据**：调用`clone()`创建`Vec<String>`的副本
3. **立即释放锁**：`guard`离开作用域时自动释放锁，锁的持有时间极短
4. **返回副本**：返回克隆的数据，后续操作不再需要持有锁


**步骤3：环境变量数据的来源**

环境变量数据在`sys_execve`系统调用时从用户空间读取并保存到进程结构体中，当用户程序调用`execve(path, argv, envp)`时，`envp`是一个指向环境变量字符串数组的指针（在用户空间的虚拟地址）。系统调用通过`read_cstr_array`函数从用户空间读取这些数据：

```rust
// src/syscall/exec.rs

pub fn sys_execve(
    path: Vaddr,
    argv: Vaddr,  // 用户空间中argv数组的虚拟地址
    envp: Vaddr,  // 用户空间中envp数组的虚拟地址
    current_process: &Arc<Process>,
    user_context: &mut UserContext,
) -> Result<SyscallReturn> {
    let vm_space = current_process.memory_space().vm_space();
    
    // 从用户空间读取envp数组
    let envp_vec = read_cstr_array(&vm_space, envp, MAX_ENVS, MAX_STR_LEN)?;
    
    // 保存到进程结构体
    current_process.set_environ(envp_vec);
    // ...
}
```

`read_cstr_array`函数的工作流程：

```rust
// src/syscall/exec.rs

fn read_cstr_array(
    vm_space: &ostd::mm::VmSpace,
    base: Vaddr,           // 用户空间中数组的起始地址
    max_items: usize,      // 最大读取项数（MAX_ENVS = 128）
    max_len: usize,        // 每个字符串的最大长度（MAX_STR_LEN = 256）
) -> Result<Vec<String>> {
    let mut result = Vec::new();
    if base == 0 {
        return Ok(result);  // 空指针，返回空数组
    }

    // 计算需要读取的字节数（指针数组的大小）
    let total_bytes = max_items
        .checked_mul(size_of::<usize>())
        .ok_or(Error::new(Errno::EFAULT))?;
    
    // 创建VmReader从用户空间读取指针数组
    let mut reader = vm_space
        .reader(base, total_bytes)
        .map_err(|_| Error::new(Errno::EFAULT))?;

    // 遍历指针数组，直到遇到NULL指针（0）
    for _ in 0..max_items {
        // 读取一个指针值（usize类型）
        let ptr = reader
            .read_val::<usize>()
            .map_err(|_| Error::new(Errno::EFAULT))?;
        if ptr == 0 {
            break;  // NULL指针，数组结束
        }
        // 根据指针读取实际的字符串内容
        result.push(read_cstr(vm_space, ptr, max_len)?);
    }
    Ok(result)
}
```

这个过程将用户空间中的环境变量数组（如`["PATH=/usr/bin", "HOME=/home/user", NULL]`）转换为内核空间的`Vec<String>`。读取到的环境变量被保存到进程结构体的`environ`字段中，该字段使用`Mutex`保护以实现线程安全：

```rust
// src/process/mod.rs

pub struct Process {
    ...
    /// Environment variables in `KEY=VALUE` form.
    environ: Mutex<Vec<String>>,
    ...
}

impl Process {
    /// 覆盖设置 environ
    pub fn set_environ(&self, env: Vec<String>) {
        let mut guard = self.environ.lock();  // 获取锁
        *guard = env;  // 替换整个环境变量数组
        // guard 离开作用域时自动释放锁
    }
}
```


#### 2.4.2 /proc/self/cmdline与/proc/[pid]/cmdline

`/proc/[pid]/cmdline`文件输出启动进程的完整命令行参数，参数间以null字符分隔。实现位于`src/fs/procfs/cmdline.rs`：

```rust
pub fn display_cmdline(pid: usize) -> Vec<u8> {
    let mut args: Vec<String> = process::get_process(pid)
        .map(|p| p.cmdline_snapshot())
        .unwrap_or_default();

    // 没有 args 时仍输出一个空字符串（与 Linux 行为一致）
    if args.is_empty() {
        args.push(String::new());
    }

    let mut buf = Vec::new();
    for arg in args.iter() {
        buf.extend_from_slice(arg.as_bytes());
        buf.push(0); // NUL 分隔
    }
    buf
}
```

与`environ`类似，`/proc/self/cmdline`通过`ProcNodeType::Cmdline(None)`实现，运行时解析为当前进程PID。命令行参数同样在`sys_execve`时从用户空间的`argv`参数读取并保存。

#### 2.4.3 /proc/self/fd/与/proc/[pid]/fd/

`/proc/[pid]/fd/`目录实现了文件描述符的虚拟文件系统，显示该进程所有打开的文件描述符。每个文件描述符条目（如`/proc/[pid]/fd/0`）是一个符号链接，指向其打开的文件或设备。

**目录结构实现**

`ProcFdDirectory`结构体负责管理文件描述符目录，动态生成目录条目：

```rust
pub struct ProcFdDirectory {
    pid: Option<usize>,
    metadata: Mutex<InodeMeta>,
}

fn get_fd_entries(&self) -> BTreeMap<String, Arc<dyn Inode>> {
    let pid = match self.pid {
        Some(p) => p,
        None => {
            match crate::process::current_process_opt() {
                Some(p) => p.pid(),
                None => return BTreeMap::new(),
            }
        }
    };

    let process = match crate::process::get_process(pid) {
        Some(p) => p,
        None => return BTreeMap::new(),
    };

    // 收集文件描述符编号（不持有锁）
    let fd_numbers: Vec<i32> = {
        let file_table = process.file_table();
        file_table.iter_fds().into_iter().map(|(fd, _)| fd).collect()
    };

    // 在锁外创建 inode
    let mut entries = BTreeMap::new();
    for fd in fd_numbers {
        let fd_str = format!("{}", fd);
        let inode: Arc<dyn Inode> = Arc::new(ProcFdEntry::new(self.pid, fd));
        entries.insert(fd_str, inode);
    }

    entries
}
```

**符号链接实现**

`ProcFdEntry`结构体表示文件描述符条目，其文件类型为`FileType::Symlink`。`generate_target_path()`方法根据文件描述符的类型生成目标路径描述：

```rust
fn generate_target_path(&self) -> Vec<u8> {
    // ... 获取进程和文件描述符 ...
    
    if file.as_any().downcast_ref::<Stdin>().is_some() {
        return b"/dev/stdin".to_vec();
    }
    if file.as_any().downcast_ref::<Stdout>().is_some() {
        return b"/dev/stdout".to_vec();
    }
    if file.as_any().downcast_ref::<Stderr>().is_some() {
        return b"/dev/stderr".to_vec();
    }
    if file.as_any().downcast_ref::<PipeReader>().is_some()
        || file.as_any().downcast_ref::<PipeWriter>().is_some()
    {
        let meta = file.inode().metadata();
        return format!("pipe:[{}]", meta.inode_id()).into_bytes();
    }

    let meta = file.inode().metadata();
    let kind = match meta.file_type() {
        FileType::Directory => "dir",
        FileType::RegularFile => "file",
        FileType::Symlink => "symlink",
    };
    format!("{}:[dev={},ino={}]", kind, meta.dev_id(), meta.inode_id()).into_bytes()
}
```

**符号链接读取**

`ProcFdEntry`实现了`Inode` trait的`readlink()`方法，用于读取符号链接的目标：

```rust
fn readlink(&self, mut writer: VmWriter) -> Result<usize> {
    let content = self.generate_target_path();
    let len = core::cmp::min(content.len(), writer.avail());
    writer
        .write_fallible(&mut VmReader::from(&content[..len]))
        .map_err(|_| Error::new(Errno::EFAULT))?;
    Ok(len)
}
```

对应的系统调用`sys_readlinkat`实现在`src/syscall/readlink.rs`中，支持读取符号链接的目标路径。

#### 2.4.4 /proc/self/status与/proc/[pid]/status

`/proc/[pid]/status`文件输出进程状态信息的关键字段。实现位于`src/fs/procfs/status.rs`：

```rust
pub fn display_status(pid: usize) -> Vec<u8> {
    let proc = match process::get_process(pid) {
        Some(p) => p,
        None => return b"".to_vec(),
    };

    // Name：优先使用 cmdline 的第一个参数
    let name = proc
        .cmdline_snapshot()
        .get(0)
        .cloned()
        .unwrap_or_else(|| String::from("unknown"));

    let state = if proc.is_zombie() {
        "Z (zombie)"
    } else {
        "R (running)"
    };

    let ppid = proc.ppid().unwrap_or(0);
    let mem_kb = proc.mem_usage_bytes() / 1024;

    let content = format!(
        "Name:\t{}\nState:\t{}\nPid:\t{}\nPPid:\t{}\nVmSize:\t{} kB\n",
        name, state, pid, ppid, mem_kb
    );
    content.into_bytes()
}
```

输出格式符合Linux标准，使用制表符分隔的键值对格式，包含进程名称（Name）、状态（State）、进程ID（Pid）、父进程ID（PPid）和程序占用的内存（VmSize）等关键字段。

#### 2.4.5 进程目录的动态创建

进程目录结构在进程创建时自动建立。当新进程创建时，系统会在`/proc`根目录下创建对应的进程目录：

```rust
pub fn insert_process_directory(&self, pid: String) {
    let mut entries = self.entries.lock();
    let pid_num = pid.parse::<usize>().unwrap_or(0);
    let inode: Arc<dyn Inode> = Arc::new(ProcDirectory::new_process_dir(Some(pid_num)));
    
    // 确保 /proc/self 目录存在（使用 None 表示 "self"）
    if !entries.contains_key("self") {
        let self_inode = Arc::new(ProcDirectory::new_process_dir(None));
        entries.insert("self".to_string(), self_inode);
    }
    entries.insert(pid, inode);
    drop(entries);
    self.refresh_directory_metadata();
}
```

`new_process_dir()`方法创建进程目录并初始化其中的文件（environ、cmdline、status、fd）：

```rust
pub fn new_process_dir(pid: Option<usize>) -> Self {
    let entries = Mutex::new(BTreeMap::<String, Arc<dyn Inode>>::new());
    {
        let mut ents = entries.lock();
        ents.insert("environ".to_string(), ProcInode::new(ProcNodeType::Environ(pid)));
        ents.insert("cmdline".to_string(), ProcInode::new(ProcNodeType::Cmdline(pid)));
        ents.insert("status".to_string(), ProcInode::new(ProcNodeType::Status(pid)));
        ents.insert("fd".to_string(), fd::ProcFdDirectory::new(pid) as Arc<dyn Inode>);
    }
    // ... 创建metadata和目录 ...
}
```

### 2.5 进阶功能实现

#### 2.5.1 /proc/bus/input/devices

`/proc/bus/input/devices`文件显示系统输入设备信息。本实现支持virtio-input设备，能够在QEMU启动时识别并显示配置的输入设备。

**设备识别与初始化**

virtio-input设备的识别在`src/drivers/virtio/mod.rs`中进行，在识别到当前设备拥有virtio-input设备对应的`device_id`后，我们将其加入到设备列表`INPUT_DEViCES`中:

```rust
match device_id {
    18 => {
        let input_device = VirtioInputDevice::new(transport);
        super::INPUT_DEVICES
            .get()
            .unwrap()
            .lock()
            .push(Arc::new(input_device));
    }
    _ => unimplemented!(),
}
```
其中，`INPUT_DEVICES`是在`src/drivers/mod.rs`中注册的：
```rust
pub static INPUT_DEVICES: Once<Mutex<Vec<Arc<VirtioInputDevice>>>> = Once::new();
```

设备信息通过读取virtio配置空间获取，包括设备名称、序列号、设备ID、事件类型掩码等：

```rust
pub struct VirtioInputDeviceInfo {
    name: Option<String>,
    serial: Option<String>,
    devids: Option<VirtioInputDevidsHost>,
    ev_types_mask: u32,
    key_bits: Option<Vec<u8>>,
    rel_bits: Option<Vec<u8>>,
    abs_bits: Option<Vec<u8>>,
}
```

**文件系统集成**

在文件系统初始化时，如果检测到输入设备，会自动创建`/proc/bus/input/devices`路径对应的文件，其中`/proc/bus`和`/proc/bus/input`类型为`ProcDirectory`，`/proc/bus/input/devices`类型为`ProcInode`：

```rust
// 在ProcDirectory中
pub fn insert_bus_input_devices(&self) {
    // ...
    // 创建 /proc/bus/input/devices 层级结构
    let devices_inode: Arc<dyn Inode> = ProcInode::new(ProcNodeType::InputDevices);
    
    // 创建 /proc/bus/input 目录，并插入 devices
    let input_dir = Arc::new(ProcDirectory::new());
    {
        let mut input_entries = input_dir.entries.lock();
        input_entries.insert("devices".to_string(), devices_inode);
    }
    input_dir.refresh_directory_metadata();
    
    // 创建 /proc/bus 目录，并插入 input
    let bus_dir = Arc::new(ProcDirectory::new());
    {
        let mut bus_entries = bus_dir.entries.lock();
        bus_entries.insert("input".to_string(), input_dir as Arc<dyn Inode>);
    }
    bus_dir.refresh_directory_metadata();
    
    // 在根目录插入 bus
    let mut entries = self.entries.lock();
    entries.insert("bus".to_string(), bus_dir as Arc<dyn Inode>);
    drop(entries);
    self.refresh_directory_metadata();
}
```

**内容生成**

`display_input_devices()`函数遍历所有输入设备并生成格式化的输出：

```rust
pub fn display_input_devices() -> Vec<u8> {
    let mut output = String::new();
    // 获取设备
    if let Some(input_devices) = INPUT_DEVICES.get() {
        let devices = input_devices.lock();
        
        if devices.is_empty() {
            output.push_str("No input devices found.\n");
        } else { 
            for (index, device) in devices.iter().enumerate() {
                let device_info = device.info();
                // 格式化设备信息
                output.push_str(&device_info.format_for_procfs(index));
            }
        }
    }
    output.into_bytes()
}
```

设备信息的格式化遵循Linux标准格式，包括设备ID（I:）、名称（N:）、物理路径（P:）、系统路径（S:）、处理器（H:）和各种位图（B:）等信息。

### 2.6 辅助功能实现

#### 2.6.1 Shell命令支持

为了能够在shell中使用`ls`和`cat`命令测试ProcFS功能，我们实现了相应的用户程序。

**Shell实现**

`user/shell.c`实现了基本的shell功能，支持解析命令和参数，并通过`execv`执行外部程序：

```c
int execute(char *command)
{
    // 解析参数
    char *argv[MAX_ARGS];
    int argc = parse_args(command, argv, MAX_ARGS);
    if (argc == 0) {
        return 0;
    }

    // 内建命令：exit
    if (strcmp(argv[0], "exit") == 0) {
        exit(0);
    }

    pid_t pid = fork();
    if (pid == 0) {
        // 使用 execv，把 argv 完整传入，这样支持 cat /proc/version 等形式
        execv(argv[0], argv);
        perror("execv failed");
        exit(EXIT_FAILURE);
    } else {
        int status;
        waitpid(pid, &status, 0);
    }
    return 0;
}
```

**cat命令实现**

`user/cat.c`实现了`cat`命令，支持读取并显示文件内容，特别处理了null字符分隔的内容（如environ和cmdline）：

```c
static int cat_one(const char *path)
{
    int fd = open(path, O_RDONLY);
    if (fd < 0) {
        printf("Error: Failed to open %s\n", path);
        return -1;
    }

    char buffer[BUF_SIZE];
    ssize_t bytes_read = 0;
    ssize_t total_read = 0;

    printf("--- Content ---\n");
    while ((bytes_read = read(fd, buffer, BUF_SIZE)) > 0) {
        total_read += bytes_read;
        for (ssize_t i = 0; i < bytes_read; i++) {
            if (buffer[i] == '\0')
                putchar('\n'); // 展示 NUL 分隔内容
            else
                putchar(buffer[i]);
        }
        if (bytes_read < BUF_SIZE)
            break;
    }
    close(fd);
    return 0;
}
```

**ls命令实现**

`user/ls.c`实现了`ls`命令，使用`getdents64`系统调用列出目录内容，并支持显示符号链接的目标：

```c
static void list_dir(const char *path)
{
    int fd = open(path, O_RDONLY | O_DIRECTORY);
    if (fd < 0) {
        perror("open");
        return;
    }

    char buf[BUF_SIZE];
    for (;;) {
        long nread = syscall(SYS_getdents64, fd, buf, BUF_SIZE);
        if (nread <= 0) break;

        long bpos = 0;
        while (bpos < nread) {
            struct linux_dirent64 *d = (struct linux_dirent64 *)(buf + bpos);
            printf("ino=%lu off=%ld reclen=%u type=%-4s name=%s",
                   (unsigned long)d->d_ino, (long)d->d_off,
                   d->d_reclen, dtype_name(d->d_type), d->d_name);

            // 如果是符号链接，尝试通过 readlinkat 打印其目标
            if (d->d_type == DT_LNK) {
                char fullpath[256];
                snprintf(fullpath, sizeof(fullpath), "%s/%s", path, d->d_name);
                char target[256] = {0};
                ssize_t r = syscall(SYS_readlinkat, AT_FDCWD, fullpath, target, sizeof(target) - 1);
                if (r >= 0) {
                    target[r] = '\0';
                    printf(" -> %s", target);
                }
            }
            printf("\n");
            bpos += d->d_reclen;
        }
    }
    close(fd);
}
```

#### 2.6.2 符号链接支持

为了支持`/proc/[pid]/fd/[n]`显示文件描述符指向的目标，我们实现了符号链接（symlink）功能。

**文件类型扩展**

在`src/fs/mod.rs`中扩展了`FileType`枚举，添加了`Symlink`类型：

```rust
#[derive(Clone, Copy)]
pub enum FileType {
    Directory,
    RegularFile,
    Symlink,
}

impl FileType {
    pub fn mode_bits(self) -> u32 {
        match self {
            FileType::Directory => 0o040_000,
            FileType::RegularFile => 0o100_000,
            FileType::Symlink => 0o120_000,
        }
    }
}
```

**Inode trait扩展**

在`Inode` trait中添加了`readlink()`方法，用于读取符号链接的目标：

```rust
pub trait Inode: Send + Sync {
    // ... 其他方法 ...
    
    /// 读取符号链接本身的目标内容（类似于 Linux 的 readlink）
    ///
    /// 默认实现返回 EINVAL，只有符号链接 inode 需要覆盖该方法。
    fn readlink(&self, _writer: VmWriter) -> Result<usize> {
        Err(crate::error::Error::new(crate::error::Errno::EINVAL))
    }
}
```

**readlinkat系统调用**

实现了`sys_readlinkat`系统调用（位于`src/syscall/readlink.rs`），支持读取符号链接的目标路径：

```rust
pub fn sys_readlinkat(
    dfd: i32,
    path_ptr: Vaddr,
    buf_ptr: Vaddr,
    buf_len: usize,
    current_process: &Arc<Process>,
) -> Result<SyscallReturn> {
    // 解析路径
    let target_inode = resolve_path(start_dir, path)?;

    // 仅允许对符号链接调用 readlink
    if !matches!(target_inode.metadata().file_type(), FileType::Symlink) {
        return Err(Error::new(Errno::EINVAL));
    }

    // 调用 inode 的 readlink，将目标路径写入用户缓冲区
    let writer = current_process.memory_space().vm_space()
        .writer(buf_ptr, buf_len)?;
    let n = target_inode.readlink(writer)?;
    Ok(SyscallReturn(n as isize))
}
```

这样，`/proc/[pid]/fd/[n]`文件可以通过`readlinkat`系统调用读取其指向的目标，`ls`命令也能够正确显示符号链接及其目标。

## 3. 测试验证

### 3.1 基础功能测试

**ProcFS基础文件测试**

使用`cat`命令可以成功读取`/proc/version`和`/proc/meminfo`：



  <p align="center">
  <img src="./../AppData/Roaming/Typora/typora-user-images/image-20251225213949394.png" alt="使用cat.c">
      <br>
 使用cat.c
      <br>
  <img src="./../AppData/Roaming/Typora/typora-user-images/image-20251225214626433.png" alt="使用cat.c">
 <br>
使用cat.c
</p>
**目录列表测试**
使用`ls`命令可以列出`/proc`目录的内容：
  <p align="center">
  <img src="./../AppData/Roaming/Typora/typora-user-images/image-20251225215515755.png" alt="使用cat.c">
      <br>
 使用ls.c
 </p>


### 3.2 进程目录测试

**环境变量和命令行参数测试**

  <p align="center">
  <img src="./../AppData/Roaming/Typora/typora-user-images/image-20251225213949394.png" alt="使用cat.c">
      <br>
 使用cat.c
 </p>
   <p align="center">
  <img src="./../AppData/Roaming/Typora/typora-user-images/image-20251225220741838.png" alt="使用cat.c">
      <br>
 使用cat.c
 </p>

   <p align="center">
  <img src="./../AppData/Roaming/Typora/typora-user-images/image-20251225221057712.png" alt="使用cat.c">
      <br>
 使用cat.c
 </p>

   <p align="center">
  <img src="./../AppData/Roaming/Typora/typora-user-images/image-20251225220908666.png" alt="使用cat.c">
      <br>
 使用cat.c
 </p>

**进程状态测试**

  <p align="center">
  <img src="./../AppData/Roaming/Typora/typora-user-images/image-20251225221253552.png" alt="使用cat.c">
      <br>
 使用cat.c
 </p>

  <p align="center">
  <img src="./../AppData/Roaming/Typora/typora-user-images/image-20251225221338444.png" alt="使用cat.c">
      <br>
 使用cat.c
 </p>

**文件描述符目录测试**

  <p align="center">
  <img src="./../AppData/Roaming/Typora/typora-user-images/image-20251225221552132.png" alt="使用cat.c">
      <br>
 使用ls.c
 </p>



  <p align="center">
  <img src="./../AppData/Roaming/Typora/typora-user-images/image-20251225221943673.png" alt="使用cat.c">
      <br>
 使用ls.c
 </p>

### 3.3 进阶功能测试

**输入设备信息测试**

  <p align="center">
  <img src="./../AppData/Roaming/Typora/typora-user-images/image-20251225222133483.png" alt="使用cat.c">
      <br>
 使用cat.c
 </p>

### 3.4 符号链接测试

通过`ls`命令可以正确显示符号链接及其目标：

  <p align="center">
  <img src="./../AppData/Roaming/Typora/typora-user-images/image-20251225222308876.png" alt="使用cat.c">
      <br>
 使用ls.c
 </p>

使用`readlinkat`系统调用（通过`fd.c`测试程序）可以正确读取符号链接的目标路径。

## 4. 总结

本项目成功实现了VFS扩展的完整功能，包括：

1. **ProcFS基础功能**：支持`/proc/version`和`/proc/meminfo`文件，实现了动态内容生成机制。

2. **系统调用实现**：
   - `getdents64`：实现了目录条目的读取，支持增量读取
   - `newfstatat`：实现了文件元数据的获取，支持绝对路径和相对路径

3. **进程目录功能**：
   - `/proc/[pid]/environ`：环境变量输出
   - `/proc/[pid]/cmdline`：命令行参数输出
   - `/proc/[pid]/fd/`：文件描述符目录，支持符号链接
   - `/proc/[pid]/status`：进程状态信息输出

4. **进阶功能**：
   - `/proc/bus/input/devices`：输入设备信息显示

5. **辅助功能**：
   - Shell命令支持（cat、ls）
   - 符号链接（symlink）实现

所有实现都遵循了良好的软件设计原则：
- 通过trait机制实现代码的模块化和可扩展性
- 禁止在系统调用层直接进行路径匹配
- 支持动态目录和文件生成
- 符合Linux标准的输出格式

这些实现为后续功能扩展奠定了良好基础，确保了系统的可维护性和可扩展性。

