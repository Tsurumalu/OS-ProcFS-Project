use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use crate::process;

/// 生成 `/proc/[pid]/status` 的内容
///
/// 简化版：输出 Name/State/Pid/PPid/VmSize（kB）
pub fn display_status(pid: usize) -> Vec<u8> {
    let proc = match process::get_process(pid) {
        Some(p) => p,
        None => return b"".to_vec(),
    };

    // Name：优先使用 cmdline 的第一个参数
    let name = proc
        .cmdline_snapshot()
        .get(0)
        .cloned()
        .unwrap_or_else(|| String::from("unknown"));

    let state = if proc.is_zombie() {
        "Z (zombie)"
    } else {
        "R (running)"
    };

    let ppid = proc.ppid().unwrap_or(0);
    let mem_kb = proc.mem_usage_bytes() / 1024;

    let content = format!(
        "Name:\t{}\nState:\t{}\nPid:\t{}\nPPid:\t{}\nVmSize:\t{} kB\n",
        name, state, pid, ppid, mem_kb
    );
    content.into_bytes()
}

