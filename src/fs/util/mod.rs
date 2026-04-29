use alloc::{sync::Arc, vec::Vec};

use crate::error::{Error, Result};
use crate::error::Errno;
use crate::fs::{FileLike, FileType, Inode};
use crate::alloc::string::ToString;

pub struct FileInode {
    inode: Arc<dyn Inode>,
}

impl FileInode {
    pub fn new(inode: Arc<dyn Inode>) -> Self {
        Self { inode }
    }
}

impl FileLike for FileInode {
    fn read(&self, writer: ostd::mm::VmWriter) -> crate::error::Result<usize> {
        self.inode.read_at(0, writer)
    }

    fn write(&self, reader: ostd::mm::VmReader) -> crate::error::Result<usize> {
        self.inode.write_at(0, reader)
    }
    fn inode(&self) -> Arc<dyn Inode>{
        self.inode.clone()
    }
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

/// 解析路径并逐级打开，符合VFS接口规范
/// 将完整路径（如 "/proc/version"）分解为多个部分，逐级调用 open() 方法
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
