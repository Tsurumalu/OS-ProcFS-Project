use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use crate::process;

/// 生成 `/proc/[pid]/cmdline` 的内容
///
/// 从进程真实的 cmdline 字段获取，使用 NUL 分隔格式：`arg0\0arg1\0...`
pub fn display_cmdline(pid: usize) -> Vec<u8> {
    let mut args: Vec<String> = process::get_process(pid)
        .map(|p| p.cmdline_snapshot())
        .unwrap_or_default();

    // 没有 args 时仍输出一个空字符串（与 Linux 行为一致，避免空文件）
    if args.is_empty() {
        args.push(String::new());
    }

    let mut buf = Vec::new();
    for arg in args.iter() {
        buf.extend_from_slice(arg.as_bytes());
        buf.push(0); // NUL 分隔
    }
    buf
}

