use alloc::string::String;
use alloc::vec::Vec;
use crate::drivers::INPUT_DEVICES;

/// 生成 /proc/bus/input/devices 的内容
/// 
/// 显示系统中所有输入设备的信息，格式类似 Linux 的 /proc/bus/input/devices
pub fn display_input_devices() -> Vec<u8> {
    let mut output = String::new();
    
    // 获取输入设备列表
    if let Some(input_devices) = INPUT_DEVICES.get() {
        let devices = input_devices.lock();
        
        if devices.is_empty() {
            output.push_str("No input devices found.\n");
        } else {
            // 为每个设备生成格式化的输出
            for (index, device) in devices.iter().enumerate() {
                let device_info = device.info();
                output.push_str(&device_info.format_for_procfs(index));
            }
        }
    } else {
        output.push_str("Input devices not initialized.\n");
    }
    
    output.into_bytes()
}
