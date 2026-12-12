//! Macro steps of the Ultimate 2.
//!
//! A macro's name, trigger button, repeat count and number of steps live in
//! the configuration image ([`super::image::MacroRecord`]). The steps live in
//! a separate memory: one 4096-byte area per macro, four per profile, ten
//! bytes per step. Derived from `8BitDoAdvance.dll` (`_ReadMacro@20`,
//! `_EraseMacro@16`, `_WriteMacro@20`) and the official app's `MacroStep`.

/// Size of one macro's area.
pub const AREA_LEN: usize = 4096;
/// Macros per profile.
pub const PER_PROFILE: usize = 4;
/// Steps the official app allows in one macro.
pub const MAX_STEPS: usize = 200;
pub const STEP_LEN: usize = 10;
/// Stick position at rest: x 127 in the low byte, y 127 in the high byte.
pub const CENTER: u16 = 0x7f7f;

/// One step: what is held, and for how long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MacroStep {
    pub ms: u16,
    /// Button bits, the low 16 of [`super::image::button`].
    pub keys: u16,
    /// L2 in the high byte, R2 in the low byte; 255 is fully pressed.
    pub triggers: u16,
    /// `y << 8 | x`, 0..=255 each, y growing downwards.
    pub left: u16,
    pub right: u16,
}

impl Default for MacroStep {
    fn default() -> Self {
        MacroStep {
            ms: 0,
            keys: 0,
            triggers: 0,
            left: CENTER,
            right: CENTER,
        }
    }
}

impl MacroStep {
    pub fn to_bytes(self) -> [u8; STEP_LEN] {
        let mut b = [0u8; STEP_LEN];
        for (at, v) in [self.ms, self.keys, self.triggers, self.left, self.right]
            .into_iter()
            .enumerate()
        {
            b[at * 2..at * 2 + 2].copy_from_slice(&v.to_le_bytes());
        }
        b
    }

    pub fn from_bytes(b: &[u8; STEP_LEN]) -> Self {
        let at = |i: usize| u16::from_le_bytes([b[i * 2], b[i * 2 + 1]]);
        MacroStep {
            ms: at(0),
            keys: at(1),
            triggers: at(2),
            left: at(3),
            right: at(4),
        }
    }
}

/// The bytes of `steps` as stored.
pub fn encode_steps(steps: &[MacroStep]) -> Vec<u8> {
    steps.iter().flat_map(|s| s.to_bytes()).collect()
}

/// Whole steps in `bytes`.
pub fn decode_steps(bytes: &[u8]) -> Vec<MacroStep> {
    let (steps, _) = bytes.as_chunks::<STEP_LEN>();
    steps.iter().map(MacroStep::from_bytes).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_layout_is_five_little_endian_words() {
        let step = MacroStep {
            ms: 100,
            keys: 0x2000,
            triggers: 0x00ff,
            left: 0x007f,
            right: CENTER,
        };
        assert_eq!(
            step.to_bytes(),
            [100, 0, 0, 0x20, 0xff, 0, 0x7f, 0, 0x7f, 0x7f]
        );
        assert_eq!(decode_steps(&encode_steps(&[step, step])), [step, step]);
        assert!(decode_steps(&[0; 9]).is_empty());
    }
}
