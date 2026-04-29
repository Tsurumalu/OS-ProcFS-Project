mod file;
pub mod file_table;
pub mod pipe;
pub mod ramfs;
pub mod util;
pub(crate) mod procfs;

use crate::error::Result;
use core::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use alloc::{boxed::Box, string::String, sync::Arc};
pub use file::{FileLike, Stderr, Stdin, Stdout};
use ostd::{mm::{VmReader, VmWriter}, timer::Jiffies};
use spin::Once;
use crate::alloc::string::ToString;
use crate::fs::procfs::ProcDirectory;
use alloc::vec::Vec;
use crate::drivers::rtc;

/// 全局根文件(RamFS)系统实例
pub static ROOT: Once<Box<dyn FileSystem>> = Once::new();
/// 全局 ProcFS 根文件系统实例
pub static PROCFS_ROOT: Once<Arc<ProcDirectory>> = Once::new();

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
    
    // 如果已经有输入设备，创建 /proc/bus/input/devices 结构
    // 这需要在 PROCFS_ROOT 初始化之后进行
    if let Some(input_devices) = crate::drivers::INPUT_DEVICES.get() {
        if !input_devices.lock().is_empty() {
            if let Some(proc_root) = PROCFS_ROOT.get() {
                proc_root.insert_bus_input_devices();
            }
        }
    }
}

pub trait FileSystem: Send + Sync {
    fn name(&self) -> &str;

    fn root_inode(&self) -> Arc<dyn Inode>;
}

pub trait Inode: Send + Sync {
    fn open(self: Arc<Self>, name: String) -> Arc<dyn Inode>;
    fn read_at(&self, offset: usize, writer: VmWriter) -> Result<usize>;
    fn write_at(&self, offset: usize, reader: VmReader) -> Result<usize>;
    fn metadata(&self) -> InodeMeta;
    fn size(&self) -> usize;
    
    /// 返回 Any trait object，用于类型转换
    fn as_any(&self) -> &dyn core::any::Any;

    /// 读取符号链接本身的目标内容（类似于 Linux 的 readlink）
    ///
    /// 默认实现返回 EINVAL，只有符号链接 inode 需要覆盖该方法。
    fn readlink(&self, _writer: VmWriter) -> Result<usize> {
        Err(crate::error::Error::new(crate::error::Errno::EINVAL))
    }
}

#[derive(Clone, Copy)]
pub enum FileType {
    Directory,
    RegularFile,
    Symlink,
}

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

#[derive(Clone)]
pub struct InodeMeta {
    /// File size
    size: usize,
    /// Last access time
    atime: Duration,
    /// Last modification time
    mtime: Duration,
    /// Last status change time
    ctime: Duration,
    file_type: FileType,
    mode: u16,
    dev_id: u64,
    inode_id: u64,
    block_size: u32,
}

static NEXT_INODE_ID: AtomicU64 = AtomicU64::new(1);

/// 获取当前真实时间（从 1970-01-01 开始的 Unix 时间戳）
/// 
/// 使用 RTC 驱动获取真实时间，如果 RTC 未初始化则回退到单调时间
fn current_time() -> Duration {
    rtc::get_current_time()
}

// 定义中的inode_id是从1递增的
impl InodeMeta {
    pub fn new(file_type: FileType, mode: u16, dev_id: u64, block_size: u32) -> Self {
        let now = current_time();
        Self {
            size: 0,
            atime: now,
            mtime: now,
            ctime: now,
            file_type,
            mode,
            dev_id,
            inode_id: NEXT_INODE_ID.fetch_add(1, Ordering::Relaxed),
            block_size,
        }
    }

    pub fn file_type(&self) -> FileType {
        self.file_type
    }

    pub fn mode(&self) -> u16 {
        self.mode
    }

    pub fn dev_id(&self) -> u64 {
        self.dev_id
    }

    pub fn inode_id(&self) -> u64 {
        self.inode_id
    }

    pub fn size(&self) -> usize {
        self.size
    }

    pub fn atime(&self) -> Duration {
        self.atime
    }

    pub fn mtime(&self) -> Duration {
        self.mtime
    }

    pub fn ctime(&self) -> Duration {
        self.ctime
    }

    pub fn block_size(&self) -> u32 {
        self.block_size
    }

    pub fn set_size(&mut self, size: usize) {
        self.size = size;
    }

    pub fn touch_access(&mut self) {
        self.atime = current_time();
    }

    pub fn touch_access_with(&mut self, now: Duration) {
        self.atime = now;
    }

    pub fn touch_modify(&mut self) {
        let now = current_time();
        self.touch_modify_with(now);
    }

    pub fn touch_modify_with(&mut self, now: Duration) {
        self.mtime = now;
        self.ctime = now;
    }

    pub fn touch_change(&mut self) {
        self.ctime = current_time();
    }

    pub fn set_mode(&mut self, mode: u16) {
        self.mode = mode;
        self.touch_change();
    }
}
