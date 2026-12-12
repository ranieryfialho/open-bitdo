use std::fmt;

/// USB vendor ID used by 8BitDo controllers and dongles.
pub const VENDOR_8BITDO: u16 = 0x2dc8;

/// Controller models the app knows about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Model {
    Ultimate2,
    /// An 8BitDo device whose product ID is not in [`Model::KNOWN_PIDS`] yet.
    Unknown {
        product_id: u16,
    },
}

impl Model {
    /// Product IDs confirmed on real hardware (`lsusb` / hidraw descriptors).
    /// See docs/protocol/ultimate2.md. 0x310b is the Ultimate 2 Wireless seen over
    /// USB on 2026-12-07; wired vs. 2.4G dongle is not told apart yet.
    pub const KNOWN_PIDS: &'static [(u16, Model, Connection)] =
        &[(0x310b, Model::Ultimate2, Connection::Usb)];

    /// The Ultimate 2 as a plain gamepad: Bluetooth, or D-input on USB/2.4G
    /// (seen on 2026-12-12). The connection comes from the bus.
    pub const GAMEPAD_PID: u16 = 0x6012;

    /// Product IDs from the official software's `VIDPID` table that do not
    /// identify a controller we have seen: `confirmed = false`. 0x6013 is the
    /// 2.4G receiver with no controller on it.
    pub const REFERENCE_PIDS: &'static [(u16, Model)] = &[(0x6013, Model::Ultimate2)];

    /// Identify a model from its IDs, falling back to the product string.
    /// The name fallback is a heuristic and is reported as such by `confirmed = false`.
    pub fn identify(product_id: u16, product_name: Option<&str>) -> (Model, bool) {
        if let Some((_, model, _)) = Self::KNOWN_PIDS.iter().find(|(pid, ..)| *pid == product_id) {
            return (*model, true);
        }
        if product_id == Self::GAMEPAD_PID {
            return (Model::Ultimate2, true);
        }
        if let Some((_, model)) = Self::REFERENCE_PIDS
            .iter()
            .find(|(pid, _)| *pid == product_id)
        {
            return (*model, false);
        }
        let name = product_name.unwrap_or_default().to_ascii_lowercase();
        // "Ultimate 2C" is a different, cheaper model.
        if name.contains("ultimate 2") && !name.contains("ultimate 2c") {
            return (Model::Ultimate2, false);
        }
        (Model::Unknown { product_id }, false)
    }

    pub fn display_name(&self) -> String {
        match self {
            Model::Ultimate2 => "8BitDo Ultimate 2".into(),
            Model::Unknown { product_id } => format!("8BitDo device {product_id:04x}"),
        }
    }
}

/// How the controller reaches the computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Connection {
    Wired,
    Dongle,
    Bluetooth,
    /// USB, but wired vs. 2.4G dongle cannot be told apart without a known PID.
    Usb,
    Unknown,
}

impl fmt::Display for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Connection::Wired => "Wired",
            Connection::Dongle => "2.4G dongle",
            Connection::Bluetooth => "Bluetooth",
            Connection::Usb => "USB",
            Connection::Unknown => "Unknown",
        })
    }
}

/// One HID interface of an 8BitDo device, as enumerated by the system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Platform path, e.g. `/dev/hidraw3` on Linux.
    pub path: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub product_name: Option<String>,
    pub serial: Option<String>,
    pub interface_number: i32,
    pub usage_page: u16,
    pub usage: u16,
    pub model: Model,
    /// `false` when the model was guessed from the product name.
    pub model_confirmed: bool,
    pub connection: Connection,
}

impl DeviceInfo {
    pub fn display_name(&self) -> String {
        match (&self.model, &self.product_name) {
            (Model::Unknown { .. }, Some(name)) if !name.is_empty() => name.clone(),
            (model, _) => model.display_name(),
        }
    }

    /// Key that groups the several HID interfaces of one physical device.
    pub fn physical_key(&self) -> (u16, u16, Option<&str>, Connection) {
        (
            self.vendor_id,
            self.product_id,
            self.serial.as_deref(),
            self.connection,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_fallback_distinguishes_ultimate_2c() {
        assert_eq!(
            Model::identify(0x1, Some("8BitDo Ultimate 2 Wireless")),
            (Model::Ultimate2, false)
        );
        assert_eq!(
            Model::identify(0x2, Some("8BitDo Ultimate 2C Wired Controller")),
            (Model::Unknown { product_id: 0x2 }, false)
        );
        assert_eq!(Model::identify(0x6012, None), (Model::Ultimate2, true));
        assert_eq!(Model::identify(0x6013, None), (Model::Ultimate2, false));
        assert_eq!(
            Model::identify(0x3, None),
            (Model::Unknown { product_id: 0x3 }, false)
        );
    }
}
