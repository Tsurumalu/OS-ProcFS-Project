use core::ffi::CStr;
use alloc::{sync::Arc, vec};
use log::debug;
use ostd::mm::{FallibleVmRead, FallibleVmWrite, Vaddr, VmWriter};

use crate::error::{Errno, Error, Result};
use crate::fs::util::resolve_path;
use crate::fs::{Inode, FileType};
use crate::process::Process;
use crate::syscall::SyscallReturn;

// 路径最大长度，匹配常见 PATH_MAX（防止静默截断）
const PATH_MAX: usize = 4096;

// fstatat flags (from Linux fcntl.h)
const AT_FDCWD: isize = -100;
const AT_SYMLINK_NOFOLLOW: i32 = 0x100;
const AT_EMPTY_PATH: i32 = 0x1000;
const AT_NO_AUTOMOUNT: i32 = 0x800;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Timespec {
    tv_sec: i64,
    tv_nsec: i64,
}

// 这个是 Linux 64 位架构（例如 RISC-V 64 或 x86-64）上标准 struct stat 的表示形式
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Stat {
    st_dev: u64,        // 文件所在设备的 ID（Major/Minor 设备号） -> 文档中的"Device: 18h/24d" -> 目前在ramf.rs中是0x18写死的
    st_ino: u64,        // 文件的 Inode 号，是文件系统内唯一标识一个文件/目录的编号 -> 文档中的"Inode: 4026532044" -> 目前在ramf.rs中是分配唯一编号从1递增的
    st_mode: u32,       // 文件模式和权限，包含文件类型（如普通文件/目录）和 POSIX 权限位（如 rwx） -> 文档中的"Access: (0444/-r--r--r--)"
    st_nlink: u64,      // 文件的硬链接数 -> 文档中的"Links: 1" -> 目前是1写死的
    st_uid: u32,        // 文件的用户 ID（User ID）-> 文档中的"Uid: ( 0/ root)" -> 目前是0写死的
    st_gid: u32,        // 文件的组 ID（Group ID） -> 文档中的"Gid: ( 0/ root)" -> 目前是0写死的
    __pad0: i32,        // 对齐填充
    st_rdev: u64,       // 如果文件是设备文件（字符设备或块设备），这是其设备 ID
    st_size: i64,       // 文件大小（以字节为单位） -> 文档里的"Size: 0"
    st_blksize: i64,    // I/O 操作的最佳块大小（文件系统块大小） -> 文档里的"IO Block: 1024" -> 目前是1024写死的
    st_blocks: i64,     // 文件占用的 512 字节块的数量 -> 文档里的"Blocks: 0"
    st_atim: Timespec,  // 访问时间（Access Time），文件最后一次被访问的时间 -> 文档中的"Access: 2025..."
    st_mtim: Timespec,  // 修改时间（Modification Time），文件内容最后一次被修改的时间 -> 文档中的"Modify: 2025..."
    st_ctim: Timespec,  // 状态修改时间（Change Time），文件的元数据（如权限、所有者、链接数）最后一次被修改的时间 -> 文档中的"Change: 2025..."
    __glibc_reserved: [i64; 3], // glibc 保留字段
}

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

impl Timespec {
    fn from_duration(duration: core::time::Duration) -> Self {
        Self {
            tv_sec: duration.as_secs() as i64,
            tv_nsec: duration.subsec_nanos() as i64,
        }
    }
}

pub fn sys_newfstatat(
    dfd: isize,
    pathname: Vaddr,
    statbuf: Vaddr,
    flags: i32,
    current_process: &Arc<Process>,
) -> Result<SyscallReturn> {
    debug!(
        "[SYS_NEWFSTATAT] dfd: {}, pathname: {:#x}, statbuf: {:#x}, flags: {:#x}",
        dfd, pathname, statbuf, flags
    );

    // 检查 flags 是否有效（只允许已知的标志位）
    const VALID_FLAGS: i32 = AT_SYMLINK_NOFOLLOW | AT_EMPTY_PATH | AT_NO_AUTOMOUNT;
    if (flags & !VALID_FLAGS) != 0 {
        return Err(Error::new(Errno::EINVAL));
    }

    // 处理 AT_EMPTY_PATH：如果 path 为空，操作 dirfd 指向的文件
    // 先尝试读取路径，检查是否为空
    let path_is_empty = if pathname == 0 {
        true
    } else {
        // 分配缓冲区
        let mut buffer = vec![0u8; PATH_MAX];
        // 从用户空间读取路径字符串
        match current_process
            .memory_space()
            .vm_space()
            .reader(pathname, PATH_MAX)
        {
            Ok(mut reader) => {
                // 将数据从用户空间复制到内核缓冲区
                match reader.read_fallible(&mut VmWriter::from(&mut buffer as &mut [u8])) {
                    Ok(_) => {
                        // 解析为 C 字符串（以 \0 结尾）
                        match CStr::from_bytes_until_nul(&buffer) {
                            // 转换为 Rust 字符串并检查是否为空
                            Ok(cstr) => cstr.to_str().map(|s| s.is_empty()).unwrap_or(false),
                            Err(_) => false,
                        }
                    }
                    Err(_) => false,
                }
            }
            Err(_) => false,
        }
    };

    if path_is_empty {
        if (flags & AT_EMPTY_PATH) != 0 {
            // AT_EMPTY_PATH: 操作 dirfd 指向的文件
            let target_inode = if dfd == AT_FDCWD {
                // AT_FDCWD 且空路径：返回当前工作目录
                current_process.cwd()
            } else {
                // 从文件描述符获取 inode
                let file_table = current_process.file_table();
                let file_entry = file_table
                    .get(dfd as i32)
                    .ok_or(Error::new(Errno::EBADF))?;
                file_entry.file().inode()
            };
            let stat = Stat::from_inode(target_inode.as_ref());
            return write_stat_to_user(stat, statbuf, current_process);
        } else {
            return Err(Error::new(Errno::ENOENT));
        }
    }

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

    // 确定起始目录：处理 dfd 参数
    let start_dir = if path.starts_with('/') {
        // 绝对路径：忽略 dfd，从根目录开始
        crate::fs::ROOT.get().unwrap().root_inode()
    } else {
        // 相对路径：从 dfd 指向的目录开始
        if dfd == AT_FDCWD {
            // AT_FDCWD：从当前工作目录开始
            current_process.cwd()
        } else {
            // 从文件描述符获取目录 inode
            let file_table = current_process.file_table();
            let file_entry = file_table
                .get(dfd as i32)
                .ok_or(Error::new(Errno::EBADF))?;
            let dir_inode = file_entry.file().inode();
            
            // 检查是否是目录
            let metadata = dir_inode.metadata();
            if !matches!(metadata.file_type(), FileType::Directory) {
                return Err(Error::new(Errno::ENOTDIR));
            }
            
            dir_inode
        }
    };

    // 解析路径
    let target_inode = resolve_path(start_dir, path)?;

    // 注意：AT_SYMLINK_NOFOLLOW 标志在当前实现中不需要特殊处理，
    // 因为当前文件系统不支持符号链接

    let stat = Stat::from_inode(target_inode.as_ref());
    write_stat_to_user(stat, statbuf, current_process)
}

/// 将 stat 结构写入用户空间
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

