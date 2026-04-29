use alloc::sync::Arc;
use alloc::vec::Vec;
use alloc::string::String;
use crate::alloc::string::ToString;
use log::debug;
use ostd::mm::Vaddr;
use ostd::mm::FallibleVmWrite;
use crate::error::{Errno, Error, Result};
use crate::process::Process;
use crate::syscall::SyscallReturn;
use crate::fs::{Inode, FileType};
// Linux dirent64 结构体布局：
// d_ino: u64 (8 bytes)
// d_off: i64 (8 bytes)  
// d_reclen: u16 (2 bytes)
// d_type: u8 (1 byte)
// d_name: [u8] (variable, null-terminated)
// 总共头部 19 字节，然后对齐到 8 字节边界

// DT_* 常量定义（来自 Linux）
const DT_UNKNOWN: u8 = 0;
const DT_FIFO: u8 = 1;
const DT_CHR: u8 = 2;
const DT_DIR: u8 = 4;
const DT_BLK: u8 = 6;
const DT_REG: u8 = 8;
const DT_LNK: u8 = 10;
const DT_SOCK: u8 = 12;

/// 将 FileType 转换为 d_type 字节
fn file_type_to_d_type(file_type: FileType) -> u8 {
    match file_type {
        FileType::Directory => DT_DIR,
        FileType::RegularFile => DT_REG,
        FileType::Symlink => DT_LNK,
    }
}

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

    // 没有写任何条目，表示到达目录末尾
    if kbuf.is_empty() {
        // 重新获取文件表锁更新偏移，避免长时间持锁
        if let Some(file_entry) = current_process.file_table().get(fd as i32) {
            file_entry.set_dir_offset(current_offset as usize);
        }
        return Ok(SyscallReturn(0));
    }

    let write_len = kbuf.len();
    let mut writer = current_process
        .memory_space()
        .vm_space()
        .writer(buf_address, write_len)
        .map_err(|_| Error::new(Errno::EFAULT))?;

    writer
        .write_fallible(&mut ostd::mm::VmReader::from(&kbuf[..write_len]))
        .map_err(|_| Error::new(Errno::EFAULT))?;

    // 更新目录流偏移（短暂加锁）
    if let Some(file_entry) = current_process.file_table().get(fd as i32) {
        file_entry.set_dir_offset(current_offset as usize);
    }

    Ok(SyscallReturn(write_len as _))
}
