use crate::Model;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The feature has not been reverse-engineered for this model yet.
    #[error("{feature} is not implemented yet for {model:?}")]
    NotImplemented { feature: &'static str, model: Model },

    /// The device node exists but the user cannot open it (missing udev rule).
    /// Bluetooth and D-input: the controller is only a gamepad there.
    #[error(
        "Por Bluetooth ou no modo D-input o controle não aceita configuração: use o cabo ou o receptor 2.4G e ligue apenas com o botão Home."
    )]
    GamepadOnly,
    #[error("no permission to open {path}; install the open-bitdo udev rule")]
    Permission { path: String },

    #[error("device disconnected")]
    Disconnected,

    #[error("timed out waiting for the controller")]
    Timeout,

    /// The controller answered with something the decoder does not accept.
    #[error("unexpected reply from controller: {0}")]
    Protocol(String),

    #[error("HID error: {0}")]
    Hid(String),

    #[error(transparent)]
    Io(#[from] std::io::Error),
}
