use core::ffi::CStr;

use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use alloc::string::String;
use log::{debug, info};
use ostd::arch::cpu::context::UserContext;
use ostd::mm::{FallibleVmRead, FallibleVmWrite, Vaddr, VmWriter};
use ostd::user::UserContextApi;

use crate::error::{Errno, Error, Result};
use crate::process::Process;
use crate::syscall::SyscallReturn;
use core::mem::size_of;
use crate::alloc::string::ToString;

pub fn sys_execve(
    path: Vaddr, /* &[u8] */
    argv: Vaddr, /* &[&str] */
    envp: Vaddr, /* &[&str] */
    current_process: &Arc<Process>,
    user_context: &mut UserContext,
) -> Result<SyscallReturn> {
    debug!(
        "[SYS_EXECVE] path vaddr: {:#x?}, argv vaddr: {:#x?}, envp vaddr: {:#x?}",
        path, argv, envp
    );

    // Limits to avoid unbounded user input
    const MAX_STR_LEN: usize = 256;
    const MAX_ARGS: usize = 128;
    const MAX_ENVS: usize = 128;

    let vm_space = current_process.memory_space().vm_space();

    // Load exec path
    let exec_name = read_cstr(&vm_space, path, MAX_STR_LEN)?;

    // Load argv/envp arrays
    let argv_vec = read_cstr_array(&vm_space, argv, MAX_ARGS, MAX_STR_LEN)?;
    let envp_vec = read_cstr_array(&vm_space, envp, MAX_ENVS, MAX_STR_LEN)?;

    info!("[SYS_EXECVE] Execute program path: {}", exec_name);
    debug!("[SYS_EXECVE] argv = {:?}", argv_vec);
    debug!("[SYS_EXECVE] envp = {:?}", envp_vec);

    // Persist argv/envp to process (used by /proc/*/{cmdline,environ})
    current_process.set_cmdline(argv_vec);
    // 如果 envp 为空（NULL 或空数组），保留父进程的环境变量
    if envp_vec.is_empty() {
        // 保留父进程的环境变量，不更新
        debug!("[SYS_EXECVE] envp is empty, keeping parent's environment");
    } else {
        current_process.set_environ(envp_vec);
    }

    let binary = crate::progs::lookup_progs(&exec_name)?;

    // Do exec:
    // 1. Cleanup all the memory space, including heap
    // 2. Change the user context to zero
    // 3. Parse ELF and load program
    // 4. 构造用户栈，写入 argc/argv/environ
    *user_context = current_process.exec(binary);
    setup_user_stack(
        current_process,
        user_context,
        &current_process.cmdline_snapshot(),
        &current_process.environ_snapshot(),
    )?;

    Ok(SyscallReturn(0 as _))
}

/// 将 argc/argv/environ 写入用户栈，保证新程序能读到参数。
fn setup_user_stack(
    process: &Process,
    user_ctx: &mut UserContext,
    argv: &[String],
    envp: &[String],
) -> Result<()> {
    use ostd::mm::VmReader;

    // 与 elf::parse_elf 保持一致：栈映射在 [stack_base, stack_guard_top)，保护区从 stack_guard_top 开始
    let stack_guard_top = 0x40_0000_0000 - 10 * ostd::mm::PAGE_SIZE;
    let stack_size = crate::process::USER_STACK_SIZE;
    let stack_base = stack_guard_top - stack_size;

    // 为了避免后续函数序言或大栈帧踩到保护页，这里预留 4 页安全余量再开始布置。
    let mut sp_cursor = stack_guard_top - 4 * ostd::mm::PAGE_SIZE;

    // 写入一段字节到栈，栈向下增长
    let mut push_bytes = |bytes: &[u8], sp: &mut usize| -> Result<usize> {
        if *sp < stack_base + bytes.len() {
            return Err(Error::new(Errno::EFAULT));
        }
        *sp -= bytes.len();
        let mut writer = process
            .memory_space()
            .vm_space()
            .writer(*sp, bytes.len())
            .map_err(|_| Error::new(Errno::EFAULT))?;
        writer
            .write_fallible(&mut VmReader::from(bytes))
            .map_err(|_| Error::new(Errno::EFAULT))?;
        Ok(*sp)
    };

    // 写入 usize
    let mut push_usize = |val: usize, sp: &mut usize| -> Result<()> {
        let bytes = val.to_ne_bytes();
        push_bytes(&bytes, sp).map(|_| ())
    };

    // 先写 argv / envp 的字符串（逆序压栈），记录指针
    let mut argv_ptrs = alloc::vec::Vec::with_capacity(argv.len());
    for arg in argv.iter().rev() {
        let mut bytes = arg.as_bytes().to_vec();
        bytes.push(0);
        let ptr = push_bytes(&bytes, &mut sp_cursor)?;
        argv_ptrs.push(ptr);
    }
    let mut envp_ptrs = alloc::vec::Vec::with_capacity(envp.len());
    for env in envp.iter().rev() {
        let mut bytes = env.as_bytes().to_vec();
        bytes.push(0);
        let ptr = push_bytes(&bytes, &mut sp_cursor)?;
        envp_ptrs.push(ptr);
    }

    // 16 字节对齐
    sp_cursor &= !0xf;

    // 按 ABI 顺序压入指针和 argc：argc, argv..., NULL, envp..., NULL
    push_usize(0, &mut sp_cursor)?; // envp NULL
    for ptr in envp_ptrs.iter().rev() {
        push_usize(*ptr, &mut sp_cursor)?;
    }
    push_usize(0, &mut sp_cursor)?; // argv NULL
    for ptr in argv_ptrs.iter() {
        push_usize(*ptr, &mut sp_cursor)?;
    }
    push_usize(argv.len(), &mut sp_cursor)?; // argc

    user_ctx.set_stack_pointer(sp_cursor);
    Ok(())
}

fn read_cstr_array(
    vm_space: &ostd::mm::VmSpace,
    base: Vaddr,
    max_items: usize,
    max_len: usize,
) -> Result<Vec<String>> {
    let mut result = Vec::new();
    if base == 0 {
        return Ok(result);
    }

    let total_bytes = max_items
        .checked_mul(size_of::<usize>())
        .ok_or(Error::new(Errno::EFAULT))?;
    let mut reader = vm_space
        .reader(base, total_bytes)
        .map_err(|_| Error::new(Errno::EFAULT))?;

    for _ in 0..max_items {
        let ptr = reader
            .read_val::<usize>()
            .map_err(|_| Error::new(Errno::EFAULT))?;
        if ptr == 0 {
            break;
        }
        result.push(read_cstr(vm_space, ptr, max_len)?);
    }
    Ok(result)
}

fn read_cstr(vm_space: &ostd::mm::VmSpace, ptr: Vaddr, max_len: usize) -> Result<String> {
    if ptr == 0 {
        return Err(Error::new(Errno::EFAULT));
    }
    let mut buffer = vec![0u8; max_len];
    vm_space
        .reader(ptr, max_len)
        .map_err(|_| Error::new(Errno::EFAULT))?
        .read_fallible(&mut VmWriter::from(&mut buffer as &mut [u8]))
        .map_err(|_| Error::new(Errno::EFAULT))?;

    let cstr = CStr::from_bytes_until_nul(&buffer).map_err(|_| Error::new(Errno::EFAULT))?;
    cstr.to_str()
        .map(|s| s.to_string())
        .map_err(|_| Error::new(Errno::EFAULT))
}
