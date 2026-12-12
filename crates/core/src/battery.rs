/// Charging state reported by the controller or the kernel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChargeState {
    Discharging,
    Charging,
    Full,
    #[default]
    Unknown,
}

/// Battery reading. `percent` is `None` when the source gives no level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BatteryStatus {
    pub percent: Option<u8>,
    pub state: ChargeState,
}

impl BatteryStatus {
    /// Builds a status, clamping the level to 0..=100.
    pub fn new(percent: Option<u8>, state: ChargeState) -> Self {
        Self {
            percent: percent.map(|p| p.min(100)),
            state,
        }
    }

    /// The Ultimate 2's battery byte: percent in bits 0..6, charging in bit 7.
    pub fn from_byte(byte: u8) -> Self {
        let percent = (byte & 0x7f).min(100);
        let state = if percent == 100 {
            ChargeState::Full
        } else if byte & 0x80 != 0 {
            ChargeState::Charging
        } else {
            ChargeState::Discharging
        };
        Self::new(Some(percent), state)
    }

    pub fn is_low(&self) -> bool {
        matches!(self.percent, Some(p) if p <= 15) && self.state == ChargeState::Discharging
    }
}
