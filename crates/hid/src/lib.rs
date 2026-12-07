//! Adapter layer: enumerates 8BitDo HID interfaces and opens them as a
//! [`Transport`]. Also reads battery levels the kernel already exposes.

mod sysfs;

use std::ffi::CString;

use hidapi::{BusType, HidApi, HidDevice};
use o8_core::{Connection, DeviceInfo, Error, Model, Result, Transport, VENDOR_8BITDO};

pub use sysfs::kernel_battery;

pub struct HidBackend {
    api: HidApi,
}

impl HidBackend {
    pub fn new() -> Result<Self> {
        let api = HidApi::new().map_err(|e| Error::Hid(e.to_string()))?;
        Ok(Self { api })
    }

    /// Lists every HID interface with the 8BitDo vendor ID.
    pub fn list(&mut self) -> Result<Vec<DeviceInfo>> {
        self.api
            .refresh_devices()
            .map_err(|e| Error::Hid(e.to_string()))?;
        Ok(self
            .api
            .device_list()
            .filter(|d| d.vendor_id() == VENDOR_8BITDO)
            .map(|d| {
                let product_name = d.product_string().map(str::to_owned);
                let (model, model_confirmed) =
                    Model::identify(d.product_id(), product_name.as_deref());
                let connection = Model::KNOWN_PIDS
                    .iter()
                    .find(|(pid, ..)| *pid == d.product_id())
                    .map(|(_, _, c)| *c)
                    .unwrap_or(match d.bus_type() {
                        BusType::Usb => Connection::Usb,
                        BusType::Bluetooth => Connection::Bluetooth,
                        _ => Connection::Unknown,
                    });
                DeviceInfo {
                    path: d.path().to_string_lossy().into_owned(),
                    vendor_id: d.vendor_id(),
                    product_id: d.product_id(),
                    product_name,
                    serial: d
                        .serial_number()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                    interface_number: d.interface_number(),
                    usage_page: d.usage_page(),
                    usage: d.usage(),
                    model,
                    model_confirmed,
                    connection,
                }
            })
            .collect())
    }

    pub fn open(&self, device: &DeviceInfo) -> Result<HidTransport> {
        let path = CString::new(device.path.clone()).map_err(|e| Error::Hid(e.to_string()))?;
        match self.api.open_path(&path) {
            Ok(dev) => Ok(HidTransport { dev }),
            Err(_) if is_permission_error(&device.path) => Err(Error::Permission {
                path: device.path.clone(),
            }),
            Err(e) => Err(Error::Hid(e.to_string())),
        }
    }
}

/// hidapi flattens errors to strings, so ask the OS directly.
fn is_permission_error(path: &str) -> bool {
    matches!(
        std::fs::OpenOptions::new().read(true).write(true).open(path),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied
    )
}

pub struct HidTransport {
    dev: HidDevice,
}

fn hid_err(e: hidapi::HidError) -> Error {
    Error::Hid(e.to_string())
}

impl Transport for HidTransport {
    fn write(&mut self, report: &[u8]) -> Result<usize> {
        self.dev.write(report).map_err(hid_err)
    }
    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize> {
        self.dev.read_timeout(buf, timeout_ms).map_err(hid_err)
    }
    fn get_feature(&mut self, buf: &mut [u8]) -> Result<usize> {
        self.dev.get_feature_report(buf).map_err(hid_err)
    }
    fn send_feature(&mut self, report: &[u8]) -> Result<()> {
        self.dev.send_feature_report(report).map_err(hid_err)
    }
}
