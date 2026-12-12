use crate::Model;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The feature has not been reverse-engineered for this model yet.
    #[error("{feature}: ainda não disponível para {}", model.display_name())]
    NotImplemented { feature: &'static str, model: Model },

    /// Bluetooth and D-input: the controller is only a gamepad there.
    #[error(
        "Por Bluetooth ou no modo D-input o controle não aceita configuração: use o cabo ou o receptor 2.4G e ligue apenas com o botão Home."
    )]
    GamepadOnly,
    /// The device node exists but the user cannot open it (missing udev rule).
    #[error("sem permissão para abrir {path}; instale a regra udev do Open BitDo")]
    Permission { path: String },

    #[error("o controle foi desconectado")]
    Disconnected,

    #[error("o controle não respondeu a tempo")]
    Timeout,

    /// The controller answered with something the decoder does not accept.
    #[error("resposta inesperada do controle: {0}")]
    Protocol(String),

    /// The request does not fit what the controller holds; nothing was written.
    #[error("{0}")]
    Refused(String),

    #[error("erro de comunicação (HID): {0}")]
    Hid(String),

    #[error(transparent)]
    Io(#[from] std::io::Error),
}
