#![no_std]
#![deny(unsafe_code)]
#![feature(fn_traits)]
#![feature(ascii_char)]

pub mod console;
mod error;
mod fs;
mod logger;
mod mm;
mod drivers;
pub mod process;
pub mod progs;
mod sched;
pub mod syscall;

extern crate alloc;

#[ostd::main]
pub fn main() {
    logger::init();
    progs::init();
    sched::init();
    // 先初始化驱动（包括 RTC），这样文件系统创建时就能使用真实时间
    drivers::init();
    fs::init();
    let process = process::Process::new(progs::lookup_progs("init_proc").unwrap());
    process.run();
}
