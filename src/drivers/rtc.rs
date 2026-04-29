use ostd::{early_println, io::IoMem, mm::VmIoOnce, timer::Jiffies};
use core::time::Duration;
use spin::Once;

/// RISC-V virt 机器上的 RTC 设备地址
/// 根据 QEMU RISC-V virt 机器规范，RTC 位于 0x101000
const RTC_BASE: usize = 0x101000;
const RTC_SIZE: usize = 0x1000;

/// RTC 寄存器偏移
const RTC_TIME_LOW: usize = 0x0;
const RTC_TIME_HIGH: usize = 0x4;

/// 系统启动时的 RTC 基准时间（从 1970-01-01 开始的真实时间）
static RTC_BASE_TIME: Once<Duration> = Once::new();
/// 系统启动时的单调时间（从系统启动开始）
static MONOTONIC_BASE_TIME: Once<Duration> = Once::new();

/// 读取 RTC 时间（Unix timestamp，秒）
/// 
/// 注意：QEMU RISC-V virt 机器的 RTC 返回的是纳秒精度的时间戳
pub fn read_rtc_time() -> Option<Duration> {
    let io_mem = IoMem::acquire(RTC_BASE..(RTC_BASE + RTC_SIZE)).ok()?;
    
    // 读取低 32 位
    let time_low = io_mem.read_once::<u32>(RTC_TIME_LOW).ok()?;
    // 读取高 32 位
    let time_high = io_mem.read_once::<u32>(RTC_TIME_HIGH).ok()?;
    
    // 组合成 64 位时间戳（纳秒）
    let timestamp_nanos = ((time_high as u64) << 32) | (time_low as u64);
    
    // 转换为秒和纳秒
    let secs = timestamp_nanos / 1_000_000_000;
    let nanos = (timestamp_nanos % 1_000_000_000) as u32;
    
    Some(Duration::new(secs, nanos))
}

/// 初始化并输出 RTC 时间
/// 
/// 返回 RTC 时间，如果读取成功则可用于初始化系统时间
pub fn init_and_print_rtc() -> Option<Duration> {
    if let Some(rtc_time) = read_rtc_time() {
        let secs = rtc_time.as_secs();
        let nanos = rtc_time.subsec_nanos();
        early_println!("[RTC] Base time from QEMU RTC: {} seconds, {} nanoseconds since epoch", secs, nanos);
        early_println!("[RTC] Unix timestamp: {} seconds", secs);
        
        // 保存启动时的 RTC 时间和单调时间
        let monotonic_base = Jiffies::elapsed().as_duration();
        RTC_BASE_TIME.call_once(|| rtc_time);
        MONOTONIC_BASE_TIME.call_once(|| monotonic_base);
        
        // 计算日期时间（简单计算，不考虑时区）
        // Unix epoch: 1970-01-01 00:00:00 UTC
        let days = secs / 86400;
        let seconds_in_day = secs % 86400;
        let hours = seconds_in_day / 3600;
        let minutes = (seconds_in_day % 3600) / 60;
        let secs_in_min = seconds_in_day % 60;
        
        // 从 1970-01-01 开始计算（简化版，不考虑闰年等）
        // 更准确的计算：考虑闰年
        let mut year = 1970;
        let mut remaining_days = days;
        
        // 简单计算年份（每4年一个闰年，但100年不闰，400年又闰）
        while remaining_days >= 365 {
            let days_in_year = if is_leap_year(year) { 366 } else { 365 };
            if remaining_days >= days_in_year {
                remaining_days -= days_in_year;
                year += 1;
            } else {
                break;
            }
        }
        
        early_println!(
            "[RTC] Approximate date: Year {}, Day of year {}, {:02}:{:02}:{:02}",
            year, remaining_days + 1, hours, minutes, secs_in_min
        );
        
        Some(rtc_time)
    } else {
        early_println!("[RTC] Failed to read RTC time");
        None
    }
}

/// 获取当前真实时间（从 1970-01-01 开始的 Unix 时间戳）
/// 
/// 如果 RTC 已初始化，返回：RTC基准时间 + (当前单调时间 - 启动时单调时间)
/// 如果 RTC 未初始化，返回当前单调时间（从系统启动开始）
pub fn get_current_time() -> Duration {
    if let (Some(rtc_base), Some(monotonic_base)) = (RTC_BASE_TIME.get(), MONOTONIC_BASE_TIME.get()) {
        let current_monotonic = Jiffies::elapsed().as_duration();
        let elapsed = current_monotonic.saturating_sub(*monotonic_base);
        // 计算真实时间：RTC基准时间 + 经过的单调时间
        *rtc_base + elapsed
    } else {
        // RTC 未初始化，返回单调时间作为后备
        Jiffies::elapsed().as_duration()
    }
}

/// 判断是否为闰年
fn is_leap_year(year: u64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

