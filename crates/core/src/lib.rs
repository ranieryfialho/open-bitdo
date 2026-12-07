//! Domain layer: controller identity, battery state, errors and the transport port.
//! Nothing here performs I/O; adapters (`o8-hid`) implement [`Transport`].

mod battery;
mod device;
mod error;
mod transport;

pub use battery::{BatteryStatus, ChargeState};
pub use device::{Connection, DeviceInfo, Model, VENDOR_8BITDO};
pub use error::{Error, Result};
pub use transport::Transport;
