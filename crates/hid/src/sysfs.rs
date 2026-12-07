use std::fs;
use std::path::Path;

use o8_core::{BatteryStatus, ChargeState};

/// Battery level the kernel exposes for a hidraw node, if any.
///
/// HID drivers that parse a battery usage register a `power_supply` under the
/// HID device: `/sys/class/hidraw/hidrawN/device/power_supply/<name>/`.
/// Works without any vendor protocol, so it is the fallback for every model.
pub fn kernel_battery(hidraw_path: &str) -> Option<BatteryStatus> {
    let node = Path::new(hidraw_path).file_name()?.to_str()?;
    let supplies = Path::new("/sys/class/hidraw")
        .join(node)
        .join("device/power_supply");
    let entry = fs::read_dir(supplies).ok()?.flatten().next()?;
    let read = |name: &str| {
        fs::read_to_string(entry.path().join(name))
            .ok()
            .map(|s| s.trim().to_owned())
    };

    let percent = read("capacity").and_then(|c| c.parse::<u8>().ok());
    let state = match read("status").as_deref() {
        Some("Charging") => ChargeState::Charging,
        Some("Full") => ChargeState::Full,
        Some("Discharging") | Some("Not charging") => ChargeState::Discharging,
        _ => ChargeState::Unknown,
    };
    if percent.is_none() && state == ChargeState::Unknown {
        return None;
    }
    Some(BatteryStatus::new(percent, state))
}
