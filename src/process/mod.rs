mod elf;
mod heap;
mod status;

use core::sync::atomic::{AtomicUsize, Ordering};

use alloc::boxed::Box;
use alloc::collections::btree_map::BTreeMap;
use alloc::sync::{Arc, Weak};
use log::{debug, info};
use ostd::arch::cpu::context::UserContext;
use ostd::arch::qemu::{QemuExitCode, exit_qemu};
use ostd::early_println;
use ostd::sync::{Mutex, MutexGuard, WaitQueue};
use ostd::task::{Task, TaskOptions};
use ostd::user::{ReturnReason, UserContextApi, UserMode};
use riscv::register::scause::Exception;
use spin::Once;

use crate::error::{Errno, Error, Result};
use crate::fs::file_table::FileTable;
use crate::fs::Inode;
use crate::mm::MemorySpace;
use crate::process::heap::UserHeap;
use crate::process::status::ProcessStatus;
pub const USER_STACK_SIZE: usize = 8192 * 1024; // 8MB
use crate::alloc::string::ToString;
use alloc::vec;
use alloc::vec::Vec;
static PROCESS_TABLE: Mutex<BTreeMap<Pid, Arc<Process>>> = Mutex::new(BTreeMap::new());
use crate::alloc::string::String;
// Vec already imported above

#[inline]
pub fn current_process() -> Arc<Process> {
    let current = Task::current().unwrap();
    current
        .data()
        .downcast_ref::<Arc<Process>>()
        .unwrap()
        .clone()
}

/// 获取当前进程的可选引用，避免在无 Task 上下文时直接 panic
#[inline]
pub fn current_process_opt() -> Option<Arc<Process>> {
    let current = Task::current()?;
    current
        .data()
        .downcast_ref::<Arc<Process>>()
        .map(|p| p.clone())
}

/// 根据 pid 获取进程引用
pub fn get_process(pid: Pid) -> Option<Arc<Process>> {
    PROCESS_TABLE.lock().get(&pid).cloned()
}

pub struct Process {
    // ======================== Basic info of process ===========================
    /// The id of this process.
    pid: Pid,
    /// Process state
    status: ProcessStatus,
    /// The thread of this process
    task: Once<Arc<Task>>,
    /// File table
    file_table: Mutex<FileTable>,

    // ======================== Memory management ===============================
    memory_space: MemorySpace,
    // Heap
    heap: UserHeap,

    // ======================== Process info (argv/environ) ======================
    /// Command line arguments (arg0..), stored as owned UTF-8 strings.
    cmdline: Mutex<Vec<String>>,
    /// Environment variables in `KEY=VALUE` form.
    environ: Mutex<Vec<String>>,
    /// Current working directory inode
    cwd: Mutex<alloc::sync::Arc<dyn Inode>>,

    // ======================== Process-tree fields =================================
    /// Parent process.
    parent_process: Mutex<Weak<Process>>,
    /// Children process.
    children: Mutex<BTreeMap<Pid, Arc<Process>>>,
    /// The WaitQueue for a child process to become a zombie.
    wait_children_queue: WaitQueue,
}

impl Process {
    pub fn new(user_prog_bin: &[u8]) -> Arc<Self> {
        let (memory_space, user_context) = elf::create_user_space(user_prog_bin);

        let process = Arc::new(Process {
            pid: alloc_pid(),
            status: ProcessStatus::new(),
            task: Once::new(),
            memory_space,
            heap: UserHeap::new(),
            parent_process: Mutex::new(Weak::new()),
            children: Mutex::new(BTreeMap::new()),
            wait_children_queue: WaitQueue::new(),
            file_table: Mutex::new(FileTable::new_with_standard_io()),
            cmdline: Mutex::new(vec!["init".to_string()]),
            environ: Mutex::new(default_environ()),
            cwd: Mutex::new(
                crate::fs::ROOT
                    .get()
                    .unwrap()
                    .root_inode(),
            ),
        });

        let task = create_user_task(&process, Box::new(user_context));
        process.task.call_once(|| task);
        process.status.set_runnable();
        PROCESS_TABLE.lock().insert(process.pid(), process.clone());
        if let Some(proc_root) = crate::fs::PROCFS_ROOT.get() {
            debug!("insert_process_directory: pid = {}", process.pid());
            proc_root.insert_process_directory(process.pid().to_string());
        }
        process
    }

    pub fn fork(self: &Arc<Self>, user_context: &UserContext) -> Arc<Process> {
        let memory_space = self.memory_space.duplicate();

        let user_context = {
            let mut ctx = user_context.clone();
            ctx.set_a0(0);
            ctx
        };

        let child_process = Arc::new(Process {
            pid: alloc_pid(),
            status: ProcessStatus::new(),
            task: Once::new(),
            memory_space,
            heap: UserHeap::new(),
            parent_process: Mutex::new(Arc::downgrade(self)),
            children: Mutex::new(BTreeMap::new()),
            wait_children_queue: WaitQueue::new(),
            file_table: Mutex::new(self.file_table().duplicate()),
            cmdline: Mutex::new(self.cmdline_snapshot()),
            environ: Mutex::new(self.environ_snapshot()),
            cwd: Mutex::new(self.cwd().clone()),
        });

        let task = create_user_task(&child_process, Box::new(user_context));
        child_process.task.call_once(|| task);
        child_process.status.set_runnable();

        self.children
            .lock()
            .insert(child_process.pid(), child_process.clone());
        PROCESS_TABLE
            .lock()
            .insert(child_process.pid(), child_process.clone());
        if let Some(proc_root) = crate::fs::PROCFS_ROOT.get() {
            debug!("insert_process_directory: pid = {}", child_process.pid());
            proc_root.insert_process_directory(child_process.pid().to_string());
        }
        child_process
    }

    pub fn exec(&self, binary: &[u8]) -> UserContext {
        self.memory_space.clear();
        elf::load_user_space(binary, &self.memory_space)
    }

    pub fn wait(&self, wait_pid: i32) -> Result<(Pid, u32)> {
        let wait_pid = if wait_pid == -1 {
            None
        } else {
            Some(wait_pid.abs() as Pid)
        };

        let res = self.try_wait(wait_pid);

        match res {
            Ok((pid, exit_code)) => return Ok((pid as Pid, exit_code)),
            Err(err) if err.code == Errno::EAGAIN => {}
            Err(err) => return Err(err),
        }

        // No child exit, waiting...
        let wait_queue = &self.wait_children_queue;
        Ok(wait_queue.wait_until(|| self.try_wait(wait_pid).ok()))
    }

    pub fn reparent_children_to_init(&self) {
        const INIT_PROCESS_ID: Pid = 1;
        if self.pid == INIT_PROCESS_ID || self.children.lock().is_empty() {
            return;
        }

        // Do re-parenting
        let init_process = {
            let process_table = PROCESS_TABLE.lock();
            process_table.get(&INIT_PROCESS_ID).unwrap().clone()
        };

        let mut init_children = init_process.children.lock();
        let mut self_children = self.children.lock();
        while let Some((pid, child)) = self_children.pop_first() {
            *child.parent_process.lock() = Arc::downgrade(&init_process);
            init_children.insert(pid, child);
        }
    }

    pub fn parent_process(&self) -> Option<Arc<Process>> {
        self.parent_process.lock().upgrade()
    }

    pub fn exit(&self, exit_code: u32) {
        self.status.exit(exit_code);
        self.reparent_children_to_init();
        // Wakeup the parent process if it is waiting.
        if let Some(parent) = self.parent_process() {
            parent.wait_children_queue.wake_all();
        }
    }

    pub fn file_table(&self) -> MutexGuard<FileTable> {
        self.file_table.lock()
    }

    pub fn is_zombie(&self) -> bool {
        self.status.is_zombie()
    }

    pub fn ppid(&self) -> Option<Pid> {
        self.parent_process().map(|p| p.pid())
    }

    /// 进程已分配物理页对应的总字节数（RSS 近似）
    pub fn mem_usage_bytes(&self) -> usize {
        self.memory_space().resident_bytes()
    }

    pub fn exit_code(&self) -> Option<u32> {
        self.status.exit_code()
    }

    pub fn pid(&self) -> Pid {
        self.pid
    }

    pub fn run(&self) {
        self.task.get().unwrap().run();
    }

    pub fn memory_space(&self) -> &MemorySpace {
        &self.memory_space
    }

    pub fn heap(&self) -> &UserHeap {
        &self.heap
    }

    /// 返回 cmdline 的快照
    pub fn cmdline_snapshot(&self) -> Vec<String> {
        self.cmdline.lock().clone()
    }

    /// 返回 environ 的快照
    pub fn environ_snapshot(&self) -> Vec<String> {
        self.environ.lock().clone()
    }

    /// 覆盖设置 cmdline
    pub fn set_cmdline(&self, args: Vec<String>) {
        let mut guard = self.cmdline.lock();
        *guard = args;
    }

    /// 覆盖设置 environ
    pub fn set_environ(&self, env: Vec<String>) {
        let mut guard = self.environ.lock();
        *guard = env;
    }

    /// 获取当前工作目录的 inode
    pub fn cwd(&self) -> alloc::sync::Arc<dyn Inode> {
        self.cwd.lock().clone()
    }

    /// 设置当前工作目录
    pub fn set_cwd(&self, new_cwd: alloc::sync::Arc<dyn Inode>) {
        let mut guard = self.cwd.lock();
        *guard = new_cwd;
    }

    fn try_wait(&self, pid: Option<Pid>) -> Result<(Pid, u32)> {
        let mut children = self.children.lock();
        if children.is_empty() {
            return Err(Error::new(Errno::ECHILD));
        }

        let mut wait_pid = None;
        if let Some(pid) = pid {
            if let Some(child) = children.get(&pid) {
                if child.status.is_zombie() {
                    wait_pid = Some(pid);
                }
            } else {
                return Err(Error::new(Errno::ECHILD));
            }
        } else {
            for (child_pid, child) in children.iter() {
                debug!(
                    "try_wait: check child pid = {}, is zombie = {:?}",
                    child_pid,
                    child.status.is_zombie()
                );
                if child.status.is_zombie() {
                    wait_pid = Some(*child_pid);
                    break;
                }
            }
        }

        debug!("try_wait: wait_pid = {:?}", wait_pid);

        if let Some(pid) = wait_pid {
            let child = children.remove(&pid).unwrap();
            PROCESS_TABLE.lock().remove(&pid);
            if let Some(proc_root) = crate::fs::PROCFS_ROOT.get() {
                proc_root.remove_process_directory(&pid.to_string());
            }
            return Ok((pid, child.status.exit_code().unwrap()));
        }

        Err(Error::new(crate::error::Errno::EAGAIN))
    }
}

fn create_user_task(process: &Arc<Process>, user_context: Box<UserContext>) -> Arc<Task> {
    let entry = move |user_ctx| {
        let process = current_process();

        let mut user_mode = UserMode::new(user_ctx);
        let vm_space = process.memory_space().vm_space();

        loop {
            vm_space.activate();
            let return_reason = user_mode.execute(|| true);
            let user_context = user_mode.context_mut();
            match return_reason {
                ReturnReason::UserException => {
                    let exception = user_context.take_exception().unwrap();
                    if exception.cpu_exception() == Exception::IllegalInstruction {
                        // The illegal instructions can include the floating point instructions
                        // if the FPU is not enabled. Here we just skip it.
                        user_context
                            .set_instruction_pointer(user_context.instruction_pointer() + 2);
                    } else {
                        early_println!(
                            "Process {} killed by exception: {:#x?}   at instruction {:#x}",
                            process.pid,
                            exception,
                            user_context.instruction_pointer()
                        );
                        exit_qemu(QemuExitCode::Success);
                    }
                }
                ReturnReason::UserSyscall => {
                    crate::syscall::handle_syscall(user_context, &process);
                }
                ReturnReason::KernelEvent => {
                    ostd::task::halt_cpu();
                }
            }
            if let Some(exit_code) = process.exit_code() {
                info!("Process {} exited with code {}", process.pid(), exit_code);
                break;
            }
        }
    };

    let user_task_func = move || entry(*user_context);

    Arc::new(
        TaskOptions::new(user_task_func)
            .data(process.clone())
            .build()
            .unwrap(),
    )
}

type Pid = usize;

fn alloc_pid() -> Pid {
    static NEXT_PID: AtomicUsize = AtomicUsize::new(1);
    NEXT_PID.fetch_add(1, Ordering::Relaxed)
}

fn default_environ() -> Vec<String> {
    vec![
        "USER=root".to_string(),
        "HOME=/".to_string(),
        "SHELL=/bin/sh".to_string(),
        "PATH=/bin:/usr/bin".to_string(),
    ]
}
