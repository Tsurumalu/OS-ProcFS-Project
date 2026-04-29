use alloc::string::String;
use alloc::vec::Vec;
use crate::process;

/// 生成 `/proc/[pid]/environ` 的内容
///
/// 输出 `/proc/[pid]/environ` 的内容
///
/// 从进程真实的 environ 字段获取，使用 NUL 分隔：`KEY=VALUE\0KEY2=VALUE2\0...`
pub fn display_environ(pid: usize) -> Vec<u8> {
    // 与 Linux 行为一致：直接返回真实的环境变量，使用 NUL 分隔。
    let vars: Vec<String> = process::get_process(pid)
        .map(|p| p.environ_snapshot())
        .unwrap_or_default();

    let mut buf = Vec::new();
    for v in vars.iter() {
        buf.extend_from_slice(v.as_bytes());
        // 使用 '\0' 作为分隔符，和真实的 /proc/*/environ 行为一致
        buf.push(0);
    }
    buf
}