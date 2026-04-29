pub mod blk;
pub mod input;
pub mod mmio;
pub mod queue;

use core::{hint::spin_loop, mem::offset_of};

use alloc::{sync::Arc, vec::Vec};
use ostd::{
    Pod,
    arch::boot::DEVICE_TREE,
    early_println,
    io::IoMem,
    mm::{PodOnce, VmIoOnce},
};

use crate::drivers::virtio::{
    blk::VirtioBlkDevice,
    input::VirtioInputDevice,
    mmio::{VirtioMmioLayout, VirtioMmioTransport},
};

pub fn init() {
    // We use device tree to initialize virtio devices.
    let device_tree = DEVICE_TREE.get().unwrap();
    let mmio_virtio_nodes = device_tree.all_nodes().filter(|node| {
        node.compatible().is_some_and(|compatible| {
            compatible
                .all()
                .any(|compatible| compatible == "virtio,mmio")
        })
    });
    
    // 添加调试信息：打印找到的节点数量
    let node_list: Vec<_> = mmio_virtio_nodes.collect();
    early_println!("Found {} virtio MMIO nodes in device tree", node_list.len());

    let mut transports = Vec::new();
    let mut node_count = 0;
    for node in node_list {
        node_count += 1;
        let mmio_region = node.reg().unwrap().next().unwrap();
        let start = mmio_region.starting_address as usize;
        let size = mmio_region.size.unwrap();

        let Ok(layout_io_mem) = IoMem::acquire(start..(start + size)) else {
            early_println!("Failed to map Virtio MMIO device at {:#x}", start);
            continue;
        };

        // 读取设备寄存器
        let magic_value = layout_io_mem.read_once::<u32>(0).unwrap_or(0);
        let device_id = layout_io_mem.read_once::<u32>(8).unwrap_or(0);
        let version = layout_io_mem.read_once::<u32>(4).unwrap_or(0);
        
        // 检查 magic value 和 device_id
        // 在 QEMU RISC-V virt 机器上，有效的 virtio 设备必须有正确的 magic value
        if magic_value != 0x7472_6976 {
            // 静默跳过未初始化的设备槽位（设备树中可能存在未使用的槽位）
            continue;
        }
        
        // 如果 magic value 正确但 device_id 为 0，说明这是一个空的设备槽位
        if device_id == 0 {
            continue;
        }

        // version 已经在上面读取过了
        early_println!(
            "Virtio MMIO device found at {:#x} with size {:#x}, device id {}, version: {}",
            start,
            size,
            device_id,
            version
        );

        transports.push(VirtioMmioTransport::new(layout_io_mem));
    }
    
    early_println!("Found {} virtio MMIO nodes, {} valid devices", node_count, transports.len());

    // Next, Check if we support the device.
    for transport in transports {
        // Start initialization procedure
        // First, reset device
        transport.set_device_status(DeviceStatus::empty());
        while transport.device_status() != DeviceStatus::empty() {
            spin_loop();
        }

        // Next, set to acknowledge
        transport.set_device_status(DeviceStatus::ACKNOWLEDGE | DeviceStatus::DRIVER);

        // Then, negotiate features
        let device_id = transport.device_id();
        let mut features = transport.device_features();
        // Remove the indirect descriptor feature
        features &= !(1u64 << 28);
        features &= !(1u64 << 29);
        match device_id {
            2 => {
                // Remove the MQ features
                features &= !(1u64 << 12);
            }
            18 => {
                // virtio-input: no device specific feature bits (spec says none).
                // We still keep the common ring feature filtering above.
            }
            _ => unimplemented!(),
        }
        transport.set_driver_features(features);

        if !transport.is_legacy() {
            transport.set_device_status(
                DeviceStatus::ACKNOWLEDGE | DeviceStatus::DRIVER | DeviceStatus::FEATURES_OK,
            );
        }

        match device_id {
            2 => {
                let blk_device = VirtioBlkDevice::new(transport);

                super::BLOCK_DEVICES
                    .get()
                    .unwrap()
                    .lock()
                    .push(Arc::new(blk_device));
            }
            18 => {
                let input_device = VirtioInputDevice::new(transport);
                super::INPUT_DEVICES
                    .get()
                    .unwrap()
                    .lock()
                    .push(Arc::new(input_device));
                // 延迟创建 /proc/bus/input/devices，在 fs::init() 之后创建
                // 因为此时 PROCFS_ROOT 可能还没有初始化
            }
            _ => unimplemented!(),
        }
    }
}

bitflags::bitflags! {
    #[derive(Pod)]
    #[repr(C)]
    pub struct DeviceStatus: u8 {
        const ACKNOWLEDGE           = 1 << 0;
        const DRIVER                = 1 << 1;
        const DRIVER_OK             = 1 << 2;
        const FEATURES_OK           = 1 << 3;
        const DEVICE_NEEDS_RESET    = 1 << 6;
        const FAILED                = 1 << 7;
    }
}

impl PodOnce for DeviceStatus {}
