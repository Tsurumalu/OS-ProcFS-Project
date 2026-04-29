use alloc::{string::String, vec, vec::Vec};
use core::sync::atomic::{fence, Ordering};

use ostd::{
    Pod, early_println,
    mm::{DmaCoherent, FrameAllocOptions, VmIo, VmIoOnce},
    sync::{LocalIrqDisabled, SpinLock},
};

use crate::drivers::{
    utils::DmaSliceAlloc,
    virtio::{
        mmio::VirtioMmioTransport,
        queue::{Virtqueue, VirtqueueCoherentRequest, VirtqueueRequest},
    },
};

/// virtio-input device (device id = 18).
///
/// Spec: see "5.8 Input Device" in `VirtIO-input.pdf`.
pub struct VirtioInputDevice {
    _transport: VirtioMmioTransport,
    event_queue: SpinLock<Virtqueue, LocalIrqDisabled>,
    event_alloc: SpinLock<DmaSliceAlloc<VirtioInputEvent, DmaCoherent>, LocalIrqDisabled>,
    info: VirtioInputDeviceInfo,
}

impl VirtioInputDevice {
    pub fn new(transport: VirtioMmioTransport) -> Self {
        // Queue 0: eventq
        let event_queue = SpinLock::new(Virtqueue::new(0, &transport).unwrap());

        // Allocate a page for a pool of input events.
        let event_dma = DmaCoherent::map(
            FrameAllocOptions::new().alloc_segment(1).unwrap().into(),
            false,
        )
        .unwrap();
        let mut event_alloc = DmaSliceAlloc::new(event_dma);

        // Read & print device information from config space.
        let info = VirtioInputDeviceInfo::read_from_config(&transport);
        info.print();

        // Populate eventq with a few device-writable buffers (spec recommends keeping it populated).
        // We keep it small to avoid exhausting descriptors, since this lab doesn't yet consume events.
        const PREPOST_BUFS: usize = 8;
        {
            let mut q = event_queue.lock();
            for _ in 0..PREPOST_BUFS {
                let Some(slice) = event_alloc.alloc() else { break };
                slice.write(&VirtioInputEvent::default());

                let req = VirtqueueCoherentRequest::from_dma_slice(&slice, true);
                let requests: Vec<&dyn VirtqueueRequest> = vec![&req];
                q.send_request(&requests).unwrap();
                if q.should_notify() {
                    q.notify_device();
                }
                // NOTE: We intentionally don't pop completions here (no interrupt/poll loop yet).
                // The allocated slice is also intentionally not deallocated to keep the buffer alive.
            }
        }

        // Finish init after queues are ready.
        transport.finish_init();

        Self {
            _transport: transport,
            event_queue,
            event_alloc: SpinLock::new(event_alloc),
            info,
        }
    }

    /// 获取设备信息
    pub fn info(&self) -> &VirtioInputDeviceInfo {
        &self.info
    }
}

/// virtio-input config "select" values (virtio spec).
#[repr(u8)]
#[derive(Copy, Clone, Debug)]
enum VirtioInputCfgSelect {
    Unset = 0x00,
    IdName = 0x01,
    IdSerial = 0x02,
    IdDevids = 0x03,
    PropBits = 0x10,
    EvBits = 0x11,
    AbsInfo = 0x12,
}

#[repr(C)]
#[derive(Copy, Clone, Pod)]
struct Bytes128([u8; 128]);

#[derive(Debug, Clone)]
pub struct VirtioInputDeviceInfo {
    name: Option<String>,
    serial: Option<String>,
    devids: Option<VirtioInputDevidsHost>,
    ev_types_mask: u32,
    key_bits: Option<Vec<u8>>,
    rel_bits: Option<Vec<u8>>,
    abs_bits: Option<Vec<u8>>,
}

impl VirtioInputDeviceInfo {
    fn read_from_config(transport: &VirtioMmioTransport) -> Self {
        let cfg = transport.config_space();

        let name = read_cfg_string(&cfg, VirtioInputCfgSelect::IdName as u8, 0);
        let serial = read_cfg_string(&cfg, VirtioInputCfgSelect::IdSerial as u8, 0);
        let devids = read_cfg_devids(&cfg);

        // Discover supported event types by probing EV_BITS for a small range of EV_* values.
        // In Linux evdev, EV_* values are small (typically <= 0x1f).
        let mut ev_types_mask: u32 = 0;
        for ev_type in 0u8..=0x1f {
            let (size, _data) = read_cfg_union(&cfg, VirtioInputCfgSelect::EvBits as u8, ev_type);
            if size != 0 {
                ev_types_mask |= 1u32 << (ev_type as u32);
            }
        }

        // Fetch a few common bitmaps if present.
        let key_bits = read_cfg_bitmap(&cfg, VirtioInputCfgSelect::EvBits as u8, EV_KEY);
        let rel_bits = read_cfg_bitmap(&cfg, VirtioInputCfgSelect::EvBits as u8, EV_REL);
        let abs_bits = read_cfg_bitmap(&cfg, VirtioInputCfgSelect::EvBits as u8, EV_ABS);

        Self {
            name,
            serial,
            devids,
            ev_types_mask,
            key_bits,
            rel_bits,
            abs_bits,
        }
    }

    fn print(&self) {
        early_println!("Virtio Input Device found:");

        if let Some(ids) = &self.devids {
            early_println!(
                "  I: Bus={:04x} Vendor={:04x} Product={:04x} Version={:04x}",
                ids.bustype,
                ids.vendor,
                ids.product,
                ids.version
            );
        } else {
            early_println!("  I: (no devids)");
        }

        if let Some(name) = &self.name {
            early_println!("  N: Name=\"{}\"", name);
        }
        if let Some(serial) = &self.serial {
            early_println!("  S: Serial=\"{}\"", serial);
        }

        early_println!("  B: EV={:08x}", self.ev_types_mask);

        if let Some(bits) = &self.key_bits {
            early_println!("  B: KEY={}", format_bitmap_prefix(bits, 16));
        }
        if let Some(bits) = &self.rel_bits {
            early_println!("  B: REL={}", format_bitmap_prefix(bits, 8));
        }
        if let Some(bits) = &self.abs_bits {
            early_println!("  B: ABS={}", format_bitmap_prefix(bits, 8));
        }
    }

    /// 将设备信息格式化为字符串（用于 /proc/bus/input/devices）
    pub fn format_for_procfs(&self, index: usize) -> String {
        use alloc::format;
        use core::fmt::Write;
        
        let mut output = String::new();
        
        // I: Bus=... Vendor=... Product=... Version=...
        if let Some(ids) = &self.devids {
            let _ = writeln!(
                &mut output,
                "I: Bus={:04x} Vendor={:04x} Product={:04x} Version={:04x}",
                ids.bustype,
                ids.vendor,
                ids.product,
                ids.version
            );
        } else {
            let _ = writeln!(&mut output, "I: Bus=0000 Vendor=0000 Product=0000 Version=0000");
        }

        // N: Name="..."
        if let Some(name) = &self.name {
            let _ = writeln!(&mut output, "N: Name=\"{}\"", name);
        } else {
            let _ = writeln!(&mut output, "N: Name=\"VirtIO Input Device {}\"", index);
        }

        // P: Phys=...
        let _ = writeln!(&mut output, "P: Phys=virtio/input{}", index);

        // S: Sysfs=...
        let _ = writeln!(&mut output, "S: Sysfs=/devices/virtual/input/input{}", index);

        // H: Handlers=...
        let _ = writeln!(&mut output, "H: Handlers=event{}", index);

        // B: PROP=0 (property bits, currently not implemented)
        let _ = writeln!(&mut output, "B: PROP=0");

        // B: EV=... (event types mask)
        let _ = writeln!(&mut output, "B: EV={:08x}", self.ev_types_mask);

        // B: KEY=... (key bitmap)
        if let Some(bits) = &self.key_bits {
            let _ = writeln!(&mut output, "B: KEY={}", format_bitmap_prefix(bits, 16));
        }

        // B: REL=... (relative axis bitmap)
        if let Some(bits) = &self.rel_bits {
            let _ = writeln!(&mut output, "B: REL={}", format_bitmap_prefix(bits, 8));
        }

        // B: ABS=... (absolute axis bitmap)
        if let Some(bits) = &self.abs_bits {
            let _ = writeln!(&mut output, "B: ABS={}", format_bitmap_prefix(bits, 8));
        }

        // 空行分隔不同设备
        output.push('\n');
        
        output
    }
}

#[derive(Debug, Copy, Clone)]
struct VirtioInputDevidsHost {
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
}

#[repr(C)]
#[derive(Debug, Copy, Clone, Pod)]
struct VirtioInputEvent {
    type_: u16,
    code: u16,
    value: u32,
}

impl Default for VirtioInputEvent {
    fn default() -> Self {
        Self {
            type_: 0,
            code: 0,
            value: 0,
        }
    }
}

// A small subset of Linux evdev constants (used as subsel values for EV_BITS).
const EV_KEY: u8 = 1;
const EV_REL: u8 = 2;
const EV_ABS: u8 = 3;

fn read_cfg_union(cfg: &ostd::io::IoMem, select: u8, subsel: u8) -> (u8, [u8; 128]) {
    // The driver MUST set both select and subsel; MUST NOT write other fields.
    cfg.write_once::<u8>(0, &select).unwrap();
    cfg.write_once::<u8>(1, &subsel).unwrap();
    fence(Ordering::SeqCst);

    let size = cfg.read_once::<u8>(2).unwrap();
    // Union starts at offset 8.
    let Bytes128(bytes) = cfg.read_val(8).unwrap();
    (size, bytes)
}

fn read_cfg_string(cfg: &ostd::io::IoMem, select: u8, subsel: u8) -> Option<String> {
    let (size, data) = read_cfg_union(cfg, select, subsel);
    if size == 0 {
        return None;
    }
    let n = core::cmp::min(size as usize, data.len());
    let s = core::str::from_utf8(&data[..n]).ok()?;
    Some(String::from(s.trim_end_matches('\0')))
}

fn read_cfg_devids(cfg: &ostd::io::IoMem) -> Option<VirtioInputDevidsHost> {
    let (size, data) = read_cfg_union(cfg, VirtioInputCfgSelect::IdDevids as u8, 0);
    if (size as usize) < 8 {
        return None;
    }
    let bustype = u16::from_le_bytes([data[0], data[1]]);
    let vendor = u16::from_le_bytes([data[2], data[3]]);
    let product = u16::from_le_bytes([data[4], data[5]]);
    let version = u16::from_le_bytes([data[6], data[7]]);
    Some(VirtioInputDevidsHost {
        bustype,
        vendor,
        product,
        version,
    })
}

fn read_cfg_bitmap(cfg: &ostd::io::IoMem, select: u8, subsel: u8) -> Option<Vec<u8>> {
    let (size, data) = read_cfg_union(cfg, select, subsel);
    if size == 0 {
        return None;
    }
    let n = core::cmp::min(size as usize, data.len());
    Some(data[..n].to_vec())
}

fn format_bitmap_prefix(bytes: &[u8], max_bytes: usize) -> String {
    let n = core::cmp::min(bytes.len(), max_bytes);
    let mut out = String::new();
    for (i, b) in bytes[..n].iter().enumerate() {
        if i != 0 {
            out.push(' ');
        }
        // 2-digit hex per byte is enough for lab debug output.
        use core::fmt::Write;
        let _ = write!(&mut out, "{:02x}", b);
    }
    if bytes.len() > n {
        out.push_str(" ...");
    }
    out
}


