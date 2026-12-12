//! Vibration test: plays force feedback on the controller through evdev, the
//! same way a game would, so the stored motor strength can be felt. The
//! official app does it while L2/R2 are held.
//!
//! In D-input mode the kernel offers no force feedback for the controller, so
//! its rumble report is written to hidraw, as SDL does.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::mem::size_of;
use std::os::fd::AsRawFd;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

const EV_FF: u16 = 0x15;
const FF_RUMBLE: u16 = 0x50;

/// `struct ff_effect` for a rumble effect (48 bytes on 64-bit Linux).
#[repr(C)]
struct Effect {
    kind: u16,
    id: i16,
    direction: u16,
    trigger: [u16; 2],
    /// Length and delay in milliseconds.
    replay: [u16; 2],
    /// The C union is pointer-aligned: strong and weak magnitude come first.
    rumble: Union,
}

#[repr(C)]
union Union {
    magnitude: [u16; 2],
    _size: [usize; 4],
}

/// `_IOW('E', 0x80, struct ff_effect)`.
const EVIOCSFF: libc::c_ulong =
    (1 << 30) | ((size_of::<Effect>() as libc::c_ulong) << 16) | (0x45 << 8) | 0x80;

/// Strength of the left (strong) and right (weak) motors, 0..=1.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Levels {
    pub left: f32,
    pub right: f32,
}

#[derive(Clone)]
pub struct Rumble(Sender<Command>);

enum Command {
    Hold(Levels),
    Pulse(Levels, Duration),
}

impl Rumble {
    /// Vibrates while the levels are above zero; zero stops.
    pub fn hold(&self, levels: Levels) {
        let _ = self.0.send(Command::Hold(levels));
    }

    pub fn pulse(&self, levels: Levels, time: Duration) {
        let _ = self.0.send(Command::Pulse(levels, time));
    }
}

/// The D-input rumble report: id 5, left, right, and two unused trigger motors.
fn report(levels: Levels) -> [u8; 5] {
    let strength = |v: f32| (v.clamp(0.0, 1.0) * f32::from(u8::MAX)) as u8;
    [5, strength(levels.left), strength(levels.right), 0, 0]
}

/// An open device. With evdev, closing the file removes the effect, so the
/// motors stop if the app dies.
struct Motor {
    file: File,
    /// The uploaded evdev effect; -1 before the first.
    id: i16,
    /// A hidraw node in D-input mode, not an evdev one.
    raw: bool,
}

impl Motor {
    fn open() -> Option<Self> {
        let dinput = crate::motion::find_device();
        let raw = dinput.is_some();
        let path = dinput.or_else(crate::live::find_device)?;
        let file = OpenOptions::new().read(true).write(true).open(path).ok()?;
        Some(Motor { file, id: -1, raw })
    }

    fn set(&mut self, levels: Levels) -> std::io::Result<()> {
        if self.raw {
            return self.file.write_all(&report(levels));
        }
        let magnitude = |v: f32| (v.clamp(0.0, 1.0) * f32::from(u16::MAX)) as u16;
        let (left, right) = (magnitude(levels.left), magnitude(levels.right));
        if left == 0 && right == 0 {
            return if self.id < 0 {
                Ok(())
            } else {
                self.play(false)
            };
        }
        let mut effect = Effect {
            kind: FF_RUMBLE,
            id: self.id,
            direction: 0,
            trigger: [0; 2],
            // Long enough for a test, short enough never to get stuck.
            replay: [10_000, 0],
            rumble: Union { _size: [0; 4] },
        };
        effect.rumble.magnitude = [left, right];
        // SAFETY: `effect` is a `struct ff_effect` that lives across the call,
        // and the kernel only writes its `id` field back.
        let result = unsafe { libc::ioctl(self.file.as_raw_fd(), EVIOCSFF as _, &mut effect) };
        if result < 0 {
            return Err(std::io::Error::last_os_error());
        }
        self.id = effect.id;
        self.play(true)
    }

    fn play(&mut self, on: bool) -> std::io::Result<()> {
        let word = size_of::<usize>();
        let mut event = vec![0u8; 2 * word + 8];
        event[2 * word..2 * word + 2].copy_from_slice(&EV_FF.to_ne_bytes());
        event[2 * word + 2..2 * word + 4].copy_from_slice(&(self.id as u16).to_ne_bytes());
        event[2 * word + 4..].copy_from_slice(&i32::from(on).to_ne_bytes());
        self.file.write_all(&event)
    }
}

fn run(commands: Receiver<Command>) {
    let mut motor: Option<Motor> = None;
    let mut apply = |levels: Levels| {
        if motor.is_none() {
            if levels == Levels::default() {
                return;
            }
            motor = Motor::open();
        }
        // A failure (controller unplugged) reopens on the next request.
        if motor.as_mut().is_some_and(|m| m.set(levels).is_err()) {
            motor = None;
        }
    };
    let mut held = Levels::default();
    for command in commands {
        match command {
            Command::Hold(levels) if levels != held => {
                held = levels;
                apply(levels);
            }
            Command::Hold(_) => {}
            Command::Pulse(levels, time) => {
                apply(levels);
                std::thread::sleep(time);
                apply(held);
            }
        }
    }
}

pub fn start() -> Rumble {
    let (tx, rx) = channel();
    std::thread::spawn(move || run(rx));
    Rumble(tx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dinput_report_carries_both_motors() {
        let levels = Levels {
            left: 1.0,
            right: 0.5,
        };
        assert_eq!(report(levels), [5, 255, 127, 0, 0]);
        assert_eq!(report(Levels::default()), [5, 0, 0, 0, 0]);
    }

    #[test]
    fn effect_matches_the_kernel_struct() {
        assert_eq!(size_of::<Effect>(), 48);
        assert_eq!(EVIOCSFF, 0x4030_4580);
    }
}
