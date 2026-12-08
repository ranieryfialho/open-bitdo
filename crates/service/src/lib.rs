//! Application layer: combines the HID adapter and the protocols into the
//! workflows the CLI and the GUI both use. Front-ends never touch HID directly.

use std::collections::BTreeMap;

use o8_core::{BatteryStatus, Connection, DeviceInfo, Error, Model, Result};
use o8_hid::HidBackend;
pub use o8_protocol::ultimate2::image::{self as u2_image, ConfigImage};

/// Where a battery reading came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatterySource {
    /// Vendor command sent to the controller.
    Controller,
    /// Kernel `power_supply` entry.
    Kernel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatteryReport {
    Known {
        status: BatteryStatus,
        source: BatterySource,
    },
    /// The device node cannot be opened: the udev rule is missing.
    NoPermission {
        path: String,
    },
    Unavailable {
        reason: String,
    },
}

/// One physical controller, grouping its HID interfaces.
#[derive(Debug, Clone)]
pub struct ControllerSnapshot {
    pub name: String,
    pub model: Model,
    pub model_confirmed: bool,
    pub connection: Connection,
    pub interfaces: Vec<DeviceInfo>,
    pub battery: BatteryReport,
}

pub struct Manager {
    hid: HidBackend,
}

impl Manager {
    pub fn new() -> Result<Self> {
        Ok(Self {
            hid: HidBackend::new()?,
        })
    }

    /// Raw interface list, one entry per HID interface.
    pub fn interfaces(&mut self) -> Result<Vec<DeviceInfo>> {
        self.hid.list()
    }

    /// Connected controllers with their current battery state.
    pub fn controllers(&mut self) -> Result<Vec<ControllerSnapshot>> {
        let mut groups: BTreeMap<String, Vec<DeviceInfo>> = BTreeMap::new();
        for dev in self.hid.list()? {
            let key = format!("{:?}", dev.physical_key());
            groups.entry(key).or_default().push(dev);
        }
        Ok(groups
            .into_values()
            .map(|ifaces| self.snapshot(ifaces))
            .collect())
    }

    fn snapshot(&self, mut interfaces: Vec<DeviceInfo>) -> ControllerSnapshot {
        // Vendor-defined usage pages (0xFF00..) are where configuration commands go.
        interfaces.sort_by_key(|d| (d.usage_page < 0xff00, d.interface_number));
        let primary = &interfaces[0];
        ControllerSnapshot {
            name: primary.display_name(),
            model: primary.model,
            model_confirmed: primary.model_confirmed,
            connection: primary.connection,
            battery: self.battery(&interfaces),
            interfaces,
        }
    }

    /// Diagnostic: sends the derived Ultimate 2 battery query on every
    /// interface of every 8BitDo device and returns the raw replies.
    /// Used to confirm the protocol on hardware; does not change settings.
    pub fn probe_battery_raw(
        &mut self,
    ) -> Result<Vec<(DeviceInfo, Result<[u8; o8_protocol::ultimate2::REPLY_LEN]>)>> {
        use o8_protocol::ultimate2::{Ultimate2, cmd};
        Ok(self
            .hid
            .list()?
            .into_iter()
            .map(|dev| {
                let reply = self
                    .hid
                    .open(&dev)
                    .and_then(|mut t| Ultimate2::query(&mut t, cmd::BATTERY));
                (dev, reply)
            })
            .collect())
    }

    /// Diagnostic: tries the derived Ultimate 2 configuration read on every
    /// 8BitDo interface. Interfaces that do not answer the (short) current-slot
    /// query are skipped before the full read. Read-only.
    pub fn probe_config(&mut self) -> Result<Vec<(DeviceInfo, Result<ConfigImage>)>> {
        use o8_protocol::ultimate2::config::{Framing, Session};
        Ok(self
            .hid
            .list()?
            .into_iter()
            .map(|dev| {
                let image = self.hid.open(&dev).and_then(|mut t| {
                    // Diagnostic override for unconfirmed PIDs (TODO 2.3).
                    let framing = match std::env::var("O8_FRAMING").as_deref() {
                        Ok("direct") => Framing::Direct,
                        Ok("legacy") => Framing::Legacy,
                        _ => Framing::for_pid(dev.product_id),
                    };
                    let mut session = Session::new(&mut t, framing);
                    session.current_slot()?;
                    session.read_image()
                });
                (dev, image)
            })
            .collect())
    }

    /// Reads the profiles from the first interface that answers. The vendor
    /// channel (usage page 0xff00+) goes first, so the common case does not
    /// wait for the timeouts of the standard HID interfaces. Read-only.
    pub fn read_config(&mut self) -> Result<ConfigImage> {
        use o8_protocol::ultimate2::config::{Framing, Session};
        let mut devices = self.hid.list()?;
        // Stable sort: vendor-defined pages first, then the rest as listed.
        devices.sort_by_key(|d| d.usage_page < 0xff00);
        let mut tried = std::collections::BTreeSet::new();
        let mut last = Error::Disconnected;
        for dev in devices {
            if !tried.insert(dev.path.clone()) {
                continue;
            }
            let framing = match std::env::var("O8_FRAMING").as_deref() {
                Ok("direct") => Framing::Direct,
                Ok("legacy") => Framing::Legacy,
                _ => Framing::for_pid(dev.product_id),
            };
            let result = self.hid.open(&dev).and_then(|mut t| {
                let mut session = Session::new(&mut t, framing);
                session.current_slot()?;
                session.read_image()
            });
            match result {
                Ok(image) => return Ok(image),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Vendor protocol first (most precise), then the kernel's view.
    fn battery(&self, interfaces: &[DeviceInfo]) -> BatteryReport {
        let primary = &interfaces[0];
        let mut reason = match o8_protocol::for_model(primary.model) {
            Some(proto) => match self
                .hid
                .open(primary)
                .and_then(|mut t| proto.battery(&mut t))
            {
                Ok(status) => {
                    return BatteryReport::Known {
                        status,
                        source: BatterySource::Controller,
                    };
                }
                Err(Error::Permission { path }) => return BatteryReport::NoPermission { path },
                Err(e) => e.to_string(),
            },
            None => "model not supported yet".to_owned(),
        };
        if let Some(status) = interfaces
            .iter()
            .find_map(|d| o8_hid::kernel_battery(&d.path))
        {
            return BatteryReport::Known {
                status,
                source: BatterySource::Kernel,
            };
        }
        reason.push_str("; the kernel exposes no battery for this connection");
        BatteryReport::Unavailable { reason }
    }
}
