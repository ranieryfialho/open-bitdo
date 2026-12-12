//! Live input from the controller, for the visual feedback on the mapping page.
//!
//! The kernel already exposes the controller as a joystick (`/dev/input/event*`).
//! We only read it, never grab it, so games keep working.
//!
//! The kernel reports standard positions (Linux names: SOUTH is the bottom face
//! button), confirmed on hardware 2026-12-07 with an Ultimate 2 over USB. We
//! light the drawing by physical position and do NOT go through the profile's
//! key table: that table read from the controller (A<->B, Home<->R2...) does
//! not match what the controller really sends, so it is not trusted yet.

use std::fs::File;
use std::io::Read;
use std::mem::size_of;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::AppWindow;

const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const EV_SYN: u16 = 0;

/// evdev key code -> row index of the physical button (`tag_for`/pad drawing
/// order: 0 bottom, 1 right, 2 left, 3 top, 4 L1, 5 R1, 6 L2, 7 R2, 8 L3, 9 R3,
/// 10 Select, 11 Start, 13 Home, 14..17 Up, Down, Left, Right).
const ROWS: &[(u16, u32)] = &[
    (0x130, 0),
    (0x131, 1),
    // Linux: BTN_X is 0x133 (the left button), BTN_Y is 0x134 (the top one).
    (0x133, 2),
    (0x134, 3),
    (0x136, 4),
    (0x137, 5),
    (0x13d, 8),
    (0x13e, 9),
    (0x13a, 10),
    (0x13b, 11),
    (0x13c, 13),
];

const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;
const ABS_Z: u16 = 0x02;
const ABS_RX: u16 = 0x03;
const ABS_RY: u16 = 0x04;
const ABS_RZ: u16 = 0x05;
const ABS_HAT0X: u16 = 0x10;
const ABS_HAT0Y: u16 = 0x11;
/// Triggers go 0..=255; count them as pressed past about a sixth of the travel.
const TRIGGER_ON: i32 = 40;

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Snapshot {
    /// Bit `i` set: the physical button of row `i` is pressed.
    pub rows: u32,
    pub left: (f32, f32),
    pub right: (f32, f32),
    /// How far L2 and R2 are pressed, 0..=1.
    pub triggers: (f32, f32),
}

#[derive(Default)]
struct Raw {
    keys: Vec<u16>,
    axes: [i32; 6],
    hat: (i32, i32),
}

impl Raw {
    fn snapshot(&self) -> Snapshot {
        let mut rows = 0;
        for &(code, row) in ROWS {
            if self.keys.contains(&code) {
                rows |= 1 << row;
            }
        }
        for (on, row) in [
            (self.hat.1 < 0, 14),
            (self.hat.1 > 0, 15),
            (self.hat.0 < 0, 16),
            (self.hat.0 > 0, 17),
            (self.axes[2] > TRIGGER_ON, 6),
            (self.axes[5] > TRIGGER_ON, 7),
        ] {
            if on {
                rows |= 1 << row;
            }
        }
        let unit = |v: i32| (v as f32 / 32767.0).clamp(-1.0, 1.0);
        Snapshot {
            rows,
            left: (unit(self.axes[0]), unit(self.axes[1])),
            right: (unit(self.axes[3]), unit(self.axes[4])),
            triggers: (
                (self.axes[2] as f32 / 255.0).clamp(0.0, 1.0),
                (self.axes[5] as f32 / 255.0).clamp(0.0, 1.0),
            ),
        }
    }

    fn apply(&mut self, kind: u16, code: u16, value: i32) {
        match kind {
            EV_KEY => {
                self.keys.retain(|&c| c != code);
                if value != 0 {
                    self.keys.push(code);
                }
            }
            EV_ABS => match code {
                ABS_X | ABS_Y | ABS_Z | ABS_RX | ABS_RY | ABS_RZ => {
                    self.axes[code as usize] = value
                }
                ABS_HAT0X => self.hat.0 = value,
                ABS_HAT0Y => self.hat.1 = value,
                _ => {}
            },
            _ => {}
        }
    }
}

pub fn find_device() -> Option<PathBuf> {
    std::fs::read_dir("/dev/input/by-id")
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            name.contains("8BitDo") && name.ends_with("-event-joystick")
        })
}

/// Reads events until the device goes away.
fn pump(mut file: File, mut publish: impl FnMut(Snapshot)) {
    let word = size_of::<usize>();
    let mut buf = vec![0u8; 2 * word + 8];
    let mut raw = Raw::default();
    while file.read_exact(&mut buf).is_ok() {
        let kind = u16::from_ne_bytes([buf[2 * word], buf[2 * word + 1]]);
        let code = u16::from_ne_bytes([buf[2 * word + 2], buf[2 * word + 3]]);
        let value = i32::from_ne_bytes(buf[2 * word + 4..].try_into().unwrap());
        if kind == EV_SYN {
            publish(raw.snapshot());
        } else {
            raw.apply(kind, code, value);
        }
    }
}

/// Starts the reader thread. It reconnects when the controller is replugged.
pub fn start(weak: slint::Weak<AppWindow>, on_update: fn(&AppWindow, Snapshot)) {
    let latest = Arc::new(Mutex::new(Snapshot::default()));
    let pending = Arc::new(AtomicBool::new(false));
    std::thread::spawn(move || {
        loop {
            // In D-input mode the event codes differ: the reports are read
            // directly instead (motion.rs).
            if crate::motion::find_device().is_none()
                && let Some(file) = find_device().and_then(|p| File::open(p).ok())
            {
                pump(file, |snap| {
                    *latest.lock().unwrap() = snap;
                    // One queued UI update at a time: bursts of stick noise are
                    // coalesced, and the last state is never dropped.
                    if !pending.swap(true, Ordering::AcqRel) {
                        let (latest, pending) = (latest.clone(), pending.clone());
                        let _ = weak.upgrade_in_event_loop(move |ui| {
                            pending.store(false, Ordering::Release);
                            let snap = *latest.lock().unwrap();
                            on_update(&ui, snap);
                        });
                    }
                });
                // Disconnected: show everything released.
                let _ = weak.upgrade_in_event_loop(move |ui| on_update(&ui, Snapshot::default()));
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_hat_and_triggers_become_rows() {
        let mut r = Raw::default();
        r.apply(EV_KEY, 0x130, 1);
        r.apply(EV_ABS, ABS_HAT0Y, -1);
        r.apply(EV_ABS, ABS_RZ, 200);
        let s = r.snapshot();
        assert_eq!(s.rows, 1 | 1 << 14 | 1 << 7);
        assert_eq!(s.triggers, (0.0, 200.0 / 255.0));
        r.apply(EV_KEY, 0x130, 0);
        r.apply(EV_ABS, ABS_RZ, 10);
        assert_eq!(r.snapshot().rows, 1 << 14);
    }

    #[test]
    fn sticks_are_normalised() {
        let mut r = Raw::default();
        r.apply(EV_ABS, ABS_X, 32767);
        r.apply(EV_ABS, ABS_RY, -32768);
        let s = r.snapshot();
        assert_eq!(s.left, (1.0, 0.0));
        assert_eq!(s.right, (0.0, -1.0));
    }
}
