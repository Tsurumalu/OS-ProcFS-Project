use alloc::sync::Arc;
use core::ffi::CStr;

use ostd::mm::{FallibleVmRead, Vaddr, VmWriter};

use super::SyscallReturn;
use crate::error::{Errno, Error, Result};
use crate::fs::{FileType, Inode};
use crate::fs::util::resolve_path;
use crate::process::Process;

/// 简化版 readlinkat：只支持 dfd = AT_FDCWD 的场景
pub fn sys_readlinkat(
    dfd: i32,
    path_ptr: Vaddr,
    buf_ptr: Vaddr,
    buf_len: usize,
    current_process: &Arc<Process>,
) -> Result<SyscallReturn> {
    const AT_FDCWD: i32 = -100;

    // 目前仅支持 AT_FDCWD
    if dfd != AT_FDCWD {
        return Err(Error::new(Errno::ENOSYS));
    }

    // 从用户空间读取路径字符串，最多 PATH_MAX=4096 字节
    let mut buffer = [0u8; 4096];
    {
        let mut reader = current_process
            .memory_space()
            .vm_space()
            .reader(path_ptr, buffer.len())
            .map_err(|_| Error::new(Errno::EFAULT))?;
        reader
            .read_fallible(&mut VmWriter::from(&mut buffer[..]))
            .map_err(|_| Error::new(Errno::EFAULT))?;
    }

    // 查找终止符
    let nul_pos = buffer
        .iter()
        .position(|&b| b == 0)
        .ok_or(Error::new(Errno::ENAMETOOLONG))?;
    let cstr = CStr::from_bytes_with_nul(&buffer[..=nul_pos])
        .map_err(|_| Error::new(Errno::EFAULT))?;
    let path = cstr
        .to_str()
        .map_err(|_| Error::new(Errno::EFAULT))?;

    // 解析起始目录：绝对路径从根开始，其他从当前工作目录开始
    let start_dir: Arc<dyn Inode> = if path.starts_with('/') {
        crate::fs::ROOT.get().unwrap().root_inode()
    } else {
        current_process.cwd()
    };

    // 解析路径，获得最终 inode（当前实现不会自动跟随 symlink，/proc/[pid]/fd[n] 本身就是 symlink inode）
    let target_inode = resolve_path(start_dir, path)?;

    // 仅允许对符号链接调用 readlink
    if !matches!(target_inode.metadata().file_type(), FileType::Symlink) {
        return Err(Error::new(Errno::EINVAL));
    }

    // 准备用户缓冲区 writer
    let writer = current_process
        .memory_space()
        .vm_space()
        .writer(buf_ptr, buf_len)
        .map_err(|_| Error::new(Errno::EFAULT))?;

    // 调用 inode 的 readlink，将目标路径写入用户缓冲区
    let n = target_inode.readlink(writer)?;
    Ok(SyscallReturn(n as isize))
}


