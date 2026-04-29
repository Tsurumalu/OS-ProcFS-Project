use ostd::boot::{boot_info, memory_region::MemoryRegionType};
use alloc::vec::Vec;

/// 显示内存信息: MemTotal 和 MemAvailable

pub fn display_meminfo() -> Vec<u8> {
    // 计算总内存
    let regions = &boot_info().memory_regions;
    let total = regions
        .iter()
        .filter(|region| region.typ() == MemoryRegionType::Usable)
        .map(|region| region.len())
        .sum::<usize>();
    let total_kb = total / 1024;

    // 计算可用内存
    let avail =  osdk_frame_allocator::load_total_free_size();
    let avail_kb = avail / 1024;

    // 计算可用内存（目前没有 frame allocator，先用总内存代替，保证编译通过）
    // let avail_kb = total_kb;

    alloc::format!(
        "MemTotal:       {:8} kB\nMemAvailable:   {:8} kB\n",
        total_kb,
        avail_kb
    ).into_bytes()
}

