use alloc::sync::Arc;
use alloc::string::String;
use alloc::vec::Vec;
use alloc::collections::BTreeMap;
use spin::Mutex;
use core::time::Duration;
use ostd::mm::{VmReader, VmWriter, FallibleVmWrite};
use log::debug;
use crate::error::{Errno, Error, Result};
use crate::fs::{Inode, InodeMeta, FileType, FileSystem};
use crate::alloc::string::ToString;
use ostd::boot::{boot_info, memory_region::MemoryRegionType};

pub mod meminfo;
pub mod environ;
pub mod cmdline;
pub mod status;
pub mod fd;
pub mod input;

/// ProcFS 是一种伪文件系统，用于提供内核信息的接口
pub struct ProcFS {
    root: Arc<ProcDirectory>,
}

const PROCFS_DEV_ID: u64 = 0x18;
const PROCFS_BLOCK_SIZE: u32 = 1024;
const PROC_DIR_MODE: u16 = 0o555;
const PROC_FILE_MODE: u16 = 0o444;
const PROC_DIR_ENTRY_SIZE: usize = 64;

impl ProcFS {
    pub fn new() -> Self {
        let proc_dir_init = ProcDirectory::new();
        // 初始化根目录下的文件-系统级信息
        {
            let mut ents = proc_dir_init.entries.lock();
            ents.insert(
                "version".to_string(),
                ProcInode::new(ProcNodeType::Version),
            );
            ents.insert(
                "meminfo".to_string(),
                ProcInode::new(ProcNodeType::MemInfo),
            );
        }
        // 插入文件后需要刷新目录的 metadata（更新 size）
        proc_dir_init.refresh_directory_metadata();
        Self {
            root: Arc::new(proc_dir_init),
        }
    }

    pub fn root_directory(&self) -> Arc<ProcDirectory> {
        self.root.clone()
    }
}

impl FileSystem for ProcFS {
    fn name(&self) -> &str {
        "procfs"
    }

    fn root_inode(&self) -> Arc<dyn Inode> {
        self.root.clone()
    }
}

pub struct ProcDirectory {
    entries: Mutex<BTreeMap<String, Arc<dyn Inode>>>,
    metadata: Mutex<InodeMeta>,
}

impl ProcDirectory {
    pub fn new() -> Self {
        let entries = Mutex::new(BTreeMap::<String, Arc<dyn Inode>>::new());
        let metadata = Mutex::new(InodeMeta::new(
            FileType::Directory,  
            PROC_DIR_MODE,        // 权限模式 -> 写死是0o555 -> 可读可执行不可写
            PROCFS_DEV_ID,        // 设备ID -> 写死是0x18   // 跟文档上的一致
            PROCFS_BLOCK_SIZE,    // 块大小 -> 写死是1024   //跟文档上的一致
        ));
        let directory = Self { entries, metadata };
        directory.refresh_directory_metadata();
        directory
    }

    // 将目录的 size 近似为"目录项个数 * 固定目录项大小"，与 RamFS 保持一致，
    // stat(2) 的 st_size 需要返回字节数，因此这里使用这个近似字节大小。
    pub(crate) fn refresh_directory_metadata(&self) {
        let count = self.entries.lock().len();
        let mut meta = self.metadata.lock();
        meta.set_size(count * PROC_DIR_ENTRY_SIZE);
        // 目录项变化时更新 mtime 和 ctime（与 RamFS 保持一致）
        meta.touch_modify();
    }
    /// 为某个 pid 创建 `/proc/[pid]/` 目录，并挂载进程相关的文件
    /// pid: None 表示 "self"，Some(pid) 表示具体的进程 ID
    pub fn new_process_dir(pid: Option<usize>) -> Self {
        let entries = Mutex::new(BTreeMap::<String, Arc<dyn Inode>>::new());
        {
            let mut ents = entries.lock();
            // /proc/[pid]/environ
            ents.insert(
                "environ".to_string(),
                ProcInode::new(ProcNodeType::Environ(pid)),
            );
            // /proc/[pid]/cmdline
            ents.insert(
                "cmdline".to_string(),
                ProcInode::new(ProcNodeType::Cmdline(pid)),
            );
            // /proc/[pid]/status
            ents.insert(
                "status".to_string(),
                ProcInode::new(ProcNodeType::Status(pid)),
            );
            // /proc/[pid]/fd
            ents.insert(
                "fd".to_string(),
                fd::ProcFdDirectory::new(pid) as Arc<dyn Inode>,
            );
        }
        let metadata = Mutex::new(InodeMeta::new(
            FileType::Directory,
            PROC_DIR_MODE,
            PROCFS_DEV_ID,
            PROCFS_BLOCK_SIZE,
        ));
        let directory = Self { entries, metadata };
        directory.refresh_directory_metadata();
        directory
    }
    pub fn insert_process_directory(&self, pid: String) {
        let mut entries = self.entries.lock();
        // 将字符串形式的 pid 转换成数字，用于创建进程目录中的动态文件
        let pid_num = pid.parse::<usize>().unwrap_or(0);
        let inode: Arc<dyn Inode> = Arc::new(ProcDirectory::new_process_dir(Some(pid_num)));
        debug!(
            "[ProcFS] insert_entry: name={} (total entries = {})",
            pid,
            entries.len()
        );
        // 确保 /proc/self 目录存在（使用 None 表示 "self"）
        if !entries.contains_key("self") {
            let self_inode = Arc::new(ProcDirectory::new_process_dir(None));
            entries.insert("self".to_string(), self_inode);
            debug!("[ProcFS] Created /proc/self directory");
        }
        entries.insert(pid, inode);
        // 插入后需要刷新目录的 metadata（更新 size）
        drop(entries);
        self.refresh_directory_metadata();
    }

    /// 删除指定 pid 的进程目录（在进程退出时调用）
    pub fn remove_process_directory(&self, pid: &str) {
        let mut entries = self.entries.lock();
        entries.remove(pid);
        drop(entries);
        self.refresh_directory_metadata();
    }
    /// 获取目录条目（用于 getdents64）
    pub fn get_entries(&self) -> BTreeMap<String, Arc<dyn Inode>> {
        self.entries.lock().clone()
    }
    pub fn insert_bus_input_devices(&self) {
        // 检查是否已经创建了 /proc/bus 目录结构
        let mut entries = self.entries.lock();
        if entries.contains_key("bus") {
            // 已经存在，不需要重复创建
            drop(entries);
            return;
        }
        drop(entries);
        
        // 1. 创建 /proc/bus/input/devices 层级结构
        //    devices 是 ProcInode
        let devices_inode: Arc<dyn Inode> = ProcInode::new(ProcNodeType::InputDevices);
        
        // 2. 创建 /proc/bus/input 目录，并插入 devices
        let input_dir = Arc::new(ProcDirectory::new());
        {
            let mut input_entries = input_dir.entries.lock();
            input_entries.insert("devices".to_string(), devices_inode);
        }
        input_dir.refresh_directory_metadata();
        
        // 3. 创建 /proc/bus 目录，并插入 input
        let bus_dir = Arc::new(ProcDirectory::new());
        {
            let mut bus_entries = bus_dir.entries.lock();
            bus_entries.insert("input".to_string(), input_dir as Arc<dyn Inode>);
        }
        bus_dir.refresh_directory_metadata();
        
        // 4. 在根目录插入 bus
        let mut entries = self.entries.lock();
        entries.insert("bus".to_string(), bus_dir as Arc<dyn Inode>);
        drop(entries);
        self.refresh_directory_metadata();
    }
}

impl Inode for ProcDirectory {
    fn read_at(&self, offset: usize, writer: ostd::mm::VmWriter) -> Result<usize> {
        Err(Error::new(Errno::EISDIR))
    }
    
    fn write_at(&self, offset: usize, reader: ostd::mm::VmReader) -> Result<usize> {
        Err(Error::new(Errno::EISDIR))
    }
    fn size(&self) -> usize {
        // 目录 size 应为字节数，返回 metadata 中维护的目录占用字节数
        self.metadata.lock().size()
    }

    fn metadata(&self) -> InodeMeta {
        self.metadata.lock().clone()
    }
    fn open(self: Arc<Self>, name: String) -> Arc<dyn Inode> {
        // 打开目录需要更新目录的atime
        self.metadata.lock().touch_access();
        
        // 处理 "." 情况，返回当前目录
        if name == "." {
            return self;
        }
        
        debug!("[ProcFS]Opening inode: {}", name);
        let entries = self.entries.lock();
        // 查找现有文件
        if let Some(inode) = entries.get(&name) {
            debug!("[ProcFS]Found existing inode: {}", name);
            return inode.clone().open(name);
        }
        // 释放锁后再创建新文件
        debug!("[ProcFS]Not found: {}", name);
        drop(entries);
        self
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

#[derive(Clone, Copy)]
enum ProcNodeType {
    Root,
    Version,
    MemInfo,
    InputDevices,
    /// Environ(None) 表示 /proc/self/environ，需要在运行时解析为当前进程 pid
    /// Environ(Some(pid)) 表示 /proc/[pid]/environ
    Environ(Option<usize>),
    /// Cmdline(None) 表示 /proc/self/cmdline，需要在运行时解析为当前进程 pid
    /// Cmdline(Some(pid)) 表示 /proc/[pid]/cmdline
    Cmdline(Option<usize>),
    /// Status(None) 表示 /proc/self/status，需要在运行时解析为当前进程 pid
    /// Status(Some(pid)) 表示 /proc/[pid]/status
    Status(Option<usize>),
}

pub struct ProcInode {
    node_type: ProcNodeType,
    metadata: Mutex<InodeMeta>, // 加了锁
}


impl ProcInode {
    fn new(node_type: ProcNodeType) -> Arc<Self> {
        let file_type = match node_type {
            ProcNodeType::Root => FileType::Directory,
            _ => FileType::RegularFile,
        };

        // 这里的改动是与InodeMeta的new定义对齐
        let inode = Arc::new(Self {
            node_type,
            metadata: Mutex::new(InodeMeta::new(
                file_type,
                // 这里如果是Root就是目录，否则就是文件
                if matches!(node_type, ProcNodeType::Root) {
                    PROC_DIR_MODE // 写死0o555 -> 可读可执行不可写
                } else {
                    PROC_FILE_MODE // 写死0o444 -> 只读不可写不可执行
                },
                PROCFS_DEV_ID,  // 写死0x18
                PROCFS_BLOCK_SIZE,  // 写死1024
            )),
        });
        // 如果节点类型不是Root，就把size设置成内容的长度
        if !matches!(node_type, ProcNodeType::Root) {
            let size = inode.generate_content().len();
            inode.metadata.lock().set_size(size);
        }
        inode
    }

    /// 根据节点类型动态生成内容
    fn generate_content(&self) -> Vec<u8> {
        debug!("Generating content");
        match self.node_type {
            ProcNodeType::Version => {
                b"CS334-TrigGirl OS v0.1.0\n Updated at 2025.11.27".to_vec()
            }
            ProcNodeType::MemInfo => {
                meminfo::display_meminfo()
            }
            ProcNodeType::Environ(pid_opt) => {
                // 如果是 None（表示 "self"），运行时解析为当前进程 pid
                let pid = pid_opt.unwrap_or_else(|| {
                    crate::process::current_process_opt()
                        .map(|p| p.pid())
                        .unwrap_or(0) // 如果无法获取当前进程，返回 0
                });
                environ::display_environ(pid)
            }
            ProcNodeType::Cmdline(pid_opt) => {
                // 如果是 None（表示 "self"），运行时解析为当前进程 pid
                let pid = pid_opt.unwrap_or_else(|| {
                    crate::process::current_process_opt()
                        .map(|p| p.pid())
                        .unwrap_or(0) // 如果无法获取当前进程，返回 0
                });
                cmdline::display_cmdline(pid)
            }
            ProcNodeType::Status(pid_opt) => {
                let pid = pid_opt.unwrap_or_else(|| {
                    crate::process::current_process_opt()
                        .map(|p| p.pid())
                        .unwrap_or(0)
                });
                status::display_status(pid)
            }
            ProcNodeType::InputDevices => {
                input::display_input_devices()
            }
            _ => Vec::new(),
        }
    }
}

impl Inode for ProcInode {
    fn read_at(&self, offset: usize, mut writer: VmWriter) -> Result<usize> {
        if matches!(self.node_type, ProcNodeType::Root) {
            return Err(Error::new(Errno::EISDIR));
        }

        let content = self.generate_content();

        // 因为这个函数每次读取文件时都会动态生成内容(meminfo应该会实时更新)，所以size会动态变化，所以这里需要每次读取时都更新size
        let len = content.len();
        {
            let mut meta = self.metadata.lock();
            meta.set_size(len);

            // 读取文件需要更新文件的atime
            meta.touch_access();
        }
        if offset >= content.len() {
            debug!("Read offset {} beyond content size {}", offset, content.len());
            return Ok(0);
        }

        let read_len = core::cmp::min(content.len() - offset, writer.avail());
        // 使用 VmWriter 安全写入用户空间
        writer.write_fallible(&mut VmReader::from(&content[offset..offset + read_len]))
            .map_err(|_| Error::new(Errno::EFAULT))?;
        debug!("Read {} bytes from ProcInode", read_len);
        Ok(read_len)
    }

    fn write_at(&self, _offset: usize, _reader: VmReader) -> Result<usize> {
        // ProcFS 是只读的
        Err(Error::new(Errno::EACCES))
    }

    fn metadata(&self) -> InodeMeta {
        self.metadata.lock().clone()
    }

    fn size(&self) -> usize {
        let content_len = self.generate_content().len();
        // 动态设置metadata中的size，使之和现在动态生成的内容长度一致
        self.metadata.lock().set_size(content_len);
        content_len
    }

    fn open(self: Arc<Self>, name: String) -> Arc<dyn Inode> {
        // 打开文件需要更新文件的atime
        self.metadata.lock().touch_access();
        self
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}
