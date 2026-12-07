//! Per-model HID protocol. Every byte layout here must be backed by a real
//! capture documented in `docs/protocol/`; until then a feature returns
//! [`Error::NotImplemented`] instead of guessing.

pub mod ultimate2;

use o8_core::{BatteryStatus, Model, Result, Transport};

pub use ultimate2::Ultimate2;

/// Operations a controller protocol can offer. New features become new methods
/// with a `NotImplemented` default, so models can be filled in one by one.
pub trait ControllerProtocol: Send + Sync {
    fn model(&self) -> Model;

    fn battery(&self, transport: &mut dyn Transport) -> Result<BatteryStatus> {
        let _ = transport;
        Err(o8_core::Error::NotImplemented {
            feature: "battery",
            model: self.model(),
        })
    }

    fn firmware_version(&self, transport: &mut dyn Transport) -> Result<String> {
        let _ = transport;
        Err(o8_core::Error::NotImplemented {
            feature: "firmware version",
            model: self.model(),
        })
    }
}

/// Picks the protocol implementation for a model, if there is one.
pub fn for_model(model: Model) -> Option<&'static dyn ControllerProtocol> {
    match model {
        Model::Ultimate2 => Some(&Ultimate2),
        Model::Unknown { .. } => None,
    }
}
