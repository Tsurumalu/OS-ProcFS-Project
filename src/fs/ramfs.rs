use alloc::{collections::BTreeMap, string::String, sync::Arc, vec::Vec};
use ostd::{
    mm::{FallibleVmRead, FallibleVmWrite, VmReader, VmWriter},
    sync::Mutex,
};

use crate::error::{Errno, Error, Result};
use crate::fs::{Inode, InodeMeta, FileType};
use log::debug;
pub struct RamInode {
    data: Mutex<Vec<u8>>,
    metadata: Mutex<InodeMeta>,
}
use crate::alloc::string::ToString;

// 这里是普通文件的字段默认值
const RAMFS_DEV_ID: u64 = 0x11;
const DEFAULT_BLOCK_SIZE: u32 = 1024;
const DEFAULT_FILE_MODE: u16 = 0o644; // 可读写不可执行
const DEFAULT_DIR_MODE: u16 = 0o755;  // 可读可写可执行
const DIR_ENTRY_SIZE: usize = 64;

impl Inode for RamInode {
    fn read_at(&self, offset: usize, mut writer: ostd::mm::VmWriter) -> Result<usize> {
        let data = self.data.lock();
        if offset >= data.len() {
            return Ok(0);
        }

        let read_len = core::cmp::min(data.len() - offset, writer.avail());
        writer
            .write_fallible(&mut VmReader::from(
                &(*data.as_slice())[offset..offset + read_len],
            ))
            .unwrap();
        // 改变对应InodeMeta的atime
        self.metadata.lock().touch_access();
        Ok(read_len)
    }

    fn write_at(&self, offset: usize, mut reader: ostd::mm::VmReader) -> Result<usize> {
        let mut data = self.data.lock();
        if offset > data.len() {
            // Fill the gap with zeros
            data.resize(offset, 0);
        }

        // Expand the data vector if necessary
        if offset + reader.remain() > data.len() {
            data.resize(offset + reader.remain(), 0);
        }

        let write_len = core::cmp::min(data.len() - offset, reader.remain());
        reader
            .read_fallible(&mut VmWriter::from(
                &mut (*data.as_mut_slice())[offset..offset + write_len],
            ))
            .unwrap();
        // 改变InodeMeta的size，改变ctime和mtime // 写访问不影响atime
        let mut meta = self.metadata.lock();
        meta.set_size(data.len());
        meta.touch_modify();
        Ok(write_len)
    }

    fn size(&self) -> usize {
        self.metadata.lock().size()
    }

    fn metadata(&self) -> InodeMeta {
        self.metadata.lock().clone()
    }

    fn open(self: Arc<Self>, name: String) -> Arc<dyn Inode> {
        // 改变InodeMeta的atime
        self.metadata.lock().touch_access();
        self
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

pub struct RamDirectory {
    entries: Mutex<BTreeMap<String, Arc<dyn Inode>>>,
    metadata: Mutex<InodeMeta>, // 加了锁
}

impl RamDirectory {
    pub fn new() -> Self {
        Self {
            entries: Mutex::new(BTreeMap::new()),
            metadata: Mutex::new(InodeMeta::new(
                FileType::Directory,
                DEFAULT_DIR_MODE,
                RAMFS_DEV_ID,
                DEFAULT_BLOCK_SIZE,
            )),
        }
    }
    
    fn create_file(&self, name: String) -> Arc<dyn Inode> {
        let file = Arc::new(RamInode {
            data: Mutex::new(Vec::new()),
            metadata: Mutex::new(InodeMeta::new(
                FileType::RegularFile,
                DEFAULT_FILE_MODE,
                RAMFS_DEV_ID,
                DEFAULT_BLOCK_SIZE,
            )),
        });
        
        {
            let mut entries = self.entries.lock();
            debug!("[RamFS] create_file: name={} (total entries = {})", name, entries.len());
            entries.insert(name, file.clone());
        }
        self.refresh_directory_metadata();
        file
    }

    fn refresh_directory_metadata(&self) {
        let count = self.entries.lock().len();
        let mut meta = self.metadata.lock();
        meta.set_size(count * DIR_ENTRY_SIZE);
        meta.touch_modify();
    }

    /// 插入一个目录项（用于注册proc等外部文件系统）
    pub fn insert_entry(&self, name: String, inode: Arc<dyn Inode>) {
        let mut entries = self.entries.lock();
        entries.insert(name, inode);
        drop(entries);
        self.refresh_directory_metadata();
    }

    /// 获取目录条目（用于 getdents64）
    pub fn get_entries(&self) -> BTreeMap<String, Arc<dyn Inode>> {
        self.entries.lock().clone()
    }
}

impl Inode for RamDirectory {
    fn read_at(&self, offset: usize, writer: ostd::mm::VmWriter) -> Result<usize> {
        Err(Error::new(Errno::EISDIR))
    }
    
    fn write_at(&self, offset: usize, reader: ostd::mm::VmReader) -> Result<usize> {
        Err(Error::new(Errno::EISDIR))
    }

    // 目录的 size 用元数据中维护的“目录占用字节数”来返回，参照 ext2/ramfs
    // 这里的占用字节数是按照“目录项个数 * 固定目录项大小”近似计算的，
    // refresh_directory_metadata 在插入/创建时会同步更新。
    fn size(&self) -> usize {
        self.metadata.lock().size()
    }
    
    fn metadata(&self) -> InodeMeta {
        self.metadata.lock().clone()
    }
    
    fn open(self: Arc<Self>, name: String) -> Arc<dyn Inode> {
        // 更新目录的atime
        self.metadata.lock().touch_access();
        if name == "." {
            // 返回当前目录 inode 本身
            return self;
        }
        debug!("[RamFS]Opening inode: {}", name);
        
        // 只查找单个文件名，不处理路径
        let entries = self.entries.lock();
        // 查找现有文件
        if let Some(inode) = entries.get(&name) {
            return inode.clone();
        }
        
        // 释放锁后再创建新文件
        drop(entries);
        self.create_file(name)
    }

    fn as_any(&self) -> &dyn core::any::Any {
        self
    }
}

pub struct RamFS {
    root: Arc<RamDirectory>,
}


impl RamFS {
    pub fn new() -> Self {
        RamFS {
            root: Arc::new(RamDirectory::new()),
        }
    }

    /// 获取根目录的引用（用于注册外部文件系统）
    pub fn root_directory(&self) -> Arc<RamDirectory> {
        self.root.clone()
    }
}

impl crate::fs::FileSystem for RamFS {
    fn name(&self) -> &str {
        "ramfs"
    }

    fn root_inode(&self) -> Arc<dyn Inode> {
        self.root.clone()
    }
}
