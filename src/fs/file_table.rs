use alloc::{sync::Arc, vec::Vec};

use crate::fs::{FileLike, Stderr, Stdin, Stdout};
use core::cell::Cell;

pub type FileDescriptor = i32;

/// Represents an open file entry
pub struct FileEntry {
    file: Arc<dyn FileLike>,
    /// Directory stream offset in bytes (for getdents64). 0 for newly opened fds.
    dir_offset: Cell<usize>,
}

impl FileEntry {
    pub fn new(file: Arc<dyn FileLike>) -> Self {
        FileEntry {
            file,
            dir_offset: Cell::new(0),
        }
    }

    pub fn file(&self) -> &Arc<dyn FileLike> {
        &self.file
    }

    pub fn dir_offset(&self) -> usize {
        self.dir_offset.get()
    }

    pub fn set_dir_offset(&self, off: usize) {
        self.dir_offset.set(off);
    }
}

/// File table structure
pub struct FileTable {
    table: Vec<Option<FileEntry>>,
    fds_in_use: usize,
}

impl FileTable {
    /// Creates a new file table
    pub fn new() -> Self {
        FileTable {
            table: Vec::new(),
            fds_in_use: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.fds_in_use
    }

    pub fn duplicate(&self) -> Self {
        let mut new_table = Vec::new();
        for entry in &self.table {
            if let Some(e) = entry {
                new_table.push(Some(FileEntry {
                    file: e.file.clone(),
                    dir_offset: Cell::new(e.dir_offset.get()),
                }));
            } else {
                new_table.push(None);
            }
        }
        FileTable {
            table: new_table,
            fds_in_use: self.fds_in_use,
        }
    }

    pub fn new_with_standard_io() -> Self {
        let mut table = Vec::new();
        table.push(Some(FileEntry {
            file: Arc::new(Stdin),
            dir_offset: Cell::new(0),
        }));
        table.push(Some(FileEntry {
            file: Arc::new(Stdout),
            dir_offset: Cell::new(0),
        }));
        table.push(Some(FileEntry {
            file: Arc::new(Stderr),
            dir_offset: Cell::new(0),
        }));
        FileTable {
            table,
            fds_in_use: 3,
        }
    }

    pub fn insert(&mut self, entry: FileEntry) -> FileDescriptor {
        let fd = if self.fds_in_use == self.table.len() {
            self.table.push(Some(entry));
            self.fds_in_use as FileDescriptor
        } else {
            let index = self.table.iter().position(|e| e.is_none()).unwrap();
            self.table[index] = Some(entry);
            index as FileDescriptor
        };
        self.fds_in_use += 1;
        fd
    }

    pub fn get(&self, fd: FileDescriptor) -> Option<&FileEntry> {
        self.table.get(fd as usize)?.as_ref()
    }

    /// Closes a file descriptor
    pub fn close(&mut self, fd: FileDescriptor) -> Option<FileEntry> {
        let entry = self.table.get_mut(fd as usize)?.take()?;
        self.fds_in_use -= 1;
        Some(entry)
    }

    /// 获取所有打开的文件描述符编号及其对应的条目
    /// 返回 Vec<(fd, &FileEntry)>，其中 fd 是文件描述符编号
    pub fn iter_fds(&self) -> Vec<(FileDescriptor, &FileEntry)> {
        self.table
            .iter()
            .enumerate()
            .filter_map(|(idx, entry)| {
                entry.as_ref().map(|e| (idx as FileDescriptor, e))
            })
            .collect()
    }
}
