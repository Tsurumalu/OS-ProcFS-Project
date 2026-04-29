use alloc::sync::Arc;
use alloc::string::String;
use alloc::vec::Vec;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::ToString;
use spin::Mutex;
use ostd::mm::{VmReader, VmWriter, FallibleVmWrite};

use crate::error::{Errno, Error, Result};
use crate::fs::{Inode, InodeMeta, FileType};
use crate::fs::file_table::FileDescriptor;
use crate::fs::{Stdin, Stdout, Stderr};
use crate::fs::pipe::{PipeReader, PipeWriter};

const PROCFS_DEV_ID: u64 = 0x18;
const PROCFS_BLOCK_SIZE: u32 = 1024;
const PROC_DIR_MODE: u16 = 0o555;
const PROC_FILE_MODE: u16 = 0o444;
const PROC_DIR_ENTRY_SIZE: usize = 64;

/// `/proc/[pid]/fd/` 目录
/// 动态生成文件描述符条目
pub struct ProcFdDirectory {
    pid: Option<usize>,
    metadata: Mutex<InodeMeta>,
}

impl ProcFdDirectory {
    pub fn new(pid: Option<usize>) -> Arc<Self> {
        Arc::new(Self {
            pid,
            metadata: Mutex::new(InodeMeta::new(
                FileType::Directory,
                PROC_DIR_MODE,
                PROCFS_DEV_ID,
                PROCFS_BLOCK_SIZE,
            )),
        })
    }

    /// 获取所有打开的文件描述符条目
    /// 返回 (fd_number_string, inode) 的映射
    fn get_fd_entries(&self) -> BTreeMap<String, Arc<dyn Inode>> {
        let pid = match self.pid {
            Some(p) => p,
            None => {
                // 如果 pid 是 None（表示 self），尝试获取当前进程的 pid
                match crate::process::current_process_opt() {
                    Some(p) => p.pid(),
                    None => return BTreeMap::new(), // 如果无法获取当前进程，返回空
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

    pub(crate) fn refresh_directory_metadata(&self) {
        // 更新目录元数据大小
        let count = self.get_fd_entries().len();
        let mut meta = self.metadata.lock();
        meta.set_size(count * PROC_DIR_ENTRY_SIZE);
        // 目录项变化时更新 mtime 和 ctime（与 RamFS 保持一致）
        meta.touch_modify();
    }

    /// 获取目录条目（用于 getdents64）
    pub fn get_entries(&self) -> BTreeMap<String, Arc<dyn Inode>> {
        self.get_fd_entries()
    }
}

impl Inode for ProcFdDirectory {
    fn read_at(&self, _offset: usize, _writer: VmWriter) -> Result<usize> {
        Err(Error::new(Errno::EISDIR))
    }

    fn write_at(&self, _offset: usize, _reader: VmReader) -> Result<usize> {
        Err(Error::new(Errno::EISDIR))
    }

    fn size(&self) -> usize {
        // 动态计算大小，因为文件描述符可能随时变化
        let count = self.get_fd_entries().len();
        let mut meta = self.metadata.lock();
        let size = count * PROC_DIR_ENTRY_SIZE;
        meta.set_size(size);
        size
    }

    fn metadata(&self) -> InodeMeta {
        self.metadata.lock().clone()
    }

    fn open(self: Arc<Self>, name: String) -> Arc<dyn Inode> {
        self.metadata.lock().touch_access();

        if name == "." {
            return self;
        }

        // 尝试将 name 解析为文件描述符编号
        if let Ok(fd) = name.parse::<i32>() {
            let pid = match self.pid {
                Some(p) => p,
                None => {
                    match crate::process::current_process_opt() {
                        Some(p) => p.pid(),
                        None => return self, // 无法获取当前进程，返回目录
                    }
                }
            };

            // 验证该文件描述符是否存在
            if let Some(process) = crate::process::get_process(pid) {
                let exists = {
                    let file_table = process.file_table();
                    file_table.get(fd).is_some()
                };
                if exists {
                    return Arc::new(ProcFdEntry::new(self.pid, fd));
                }
            }
        }

        // 如果找不到，返回当前目录（实际上应该返回错误，但为了兼容性返回目录）
        self
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

/// `/proc/[pid]/fd/[fd]` 文件描述符条目
/// 读取时返回该文件描述符指向的目标路径
pub struct ProcFdEntry {
    pid: Option<usize>,
    fd: FileDescriptor,
    metadata: Mutex<InodeMeta>,
}

impl ProcFdEntry {
    pub fn new(pid: Option<usize>, fd: FileDescriptor) -> Self {
        Self {
            pid,
            fd,
            metadata: Mutex::new(InodeMeta::new(
                FileType::Symlink,
                PROC_FILE_MODE,
                PROCFS_DEV_ID,
                PROCFS_BLOCK_SIZE,
            )),
        }
    }

    /// 生成文件描述符的目标路径
    fn generate_target_path(&self) -> Vec<u8> {
        let pid = match self.pid {
            Some(p) => p,
            None => {
                match crate::process::current_process_opt() {
                    Some(p) => p.pid(),
                    None => return b"".to_vec(), // 无法获取当前进程
                }
            }
        };

        let process = match crate::process::get_process(pid) {
            Some(p) => p,
            None => return b"".to_vec(),
        };

        // 读取文件条目，构造更符合“指向打开文件/设备”的描述
        let file = {
            let file_table = process.file_table();
            file_table.get(self.fd).map(|entry| entry.file().clone())
        };

        let Some(file) = file else {
            return b"".to_vec();
        };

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
}

impl Inode for ProcFdEntry {
    fn read_at(&self, offset: usize, mut writer: VmWriter) -> Result<usize> {
        let content = self.generate_target_path();

        let len = content.len();
        {
            let mut meta = self.metadata.lock();
            meta.set_size(len);
            meta.touch_access();
        }

        if offset >= content.len() {
            return Ok(0);
        }

        let read_len = core::cmp::min(content.len() - offset, writer.avail());
        writer.write_fallible(&mut VmReader::from(&content[offset..offset + read_len]))
            .map_err(|_| Error::new(Errno::EFAULT))?;

        Ok(read_len)
    }

    fn write_at(&self, _offset: usize, _reader: VmReader) -> Result<usize> {
        Err(Error::new(Errno::EACCES))
    }

    fn metadata(&self) -> InodeMeta {
        self.metadata.lock().clone()
    }

    fn size(&self) -> usize {
        let content_len = self.generate_target_path().len();
        self.metadata.lock().set_size(content_len);
        content_len
    }

    fn open(self: Arc<Self>, _name: String) -> Arc<dyn Inode> {
        self.metadata.lock().touch_access();
        self
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }

    /// 对 `/proc/[pid]/fd/[n]`，readlink 返回其目标描述字符串
    fn readlink(&self, mut writer: VmWriter) -> Result<usize> {
        let content = self.generate_target_path();

        let len = core::cmp::min(content.len(), writer.avail());
        writer
            .write_fallible(&mut VmReader::from(&content[..len]))
            .map_err(|_| Error::new(Errno::EFAULT))?;

        Ok(len)
    }
}

