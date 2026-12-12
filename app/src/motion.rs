//! The controller in D-input mode: its input reports, and the raw motion
//! sensor for trying the gyro in the app.
//!
//! Started with B held, the Ultimate 2 is a D-input gamepad (2dc8:6012) whose
//! input reports carry accelerometer and gyroscope, as games read them. The
//! layout follows SDL's 8BitDo driver. Reports are only read; nothing is sent.

use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::ComponentHandle;

use crate::AppWindow;
use crate::live::Snapshot;

/// Full scale of the gyroscope, degrees per second.
const GYRO_RANGE: f32 = 2000.0;
/// Turning this far takes the target from the centre to the edge.
const EDGE_DEGREES: f32 = 30.0;
/// Below this the controller counts as resting, and the reading as bias.
const REST_DPS: f32 = 2.5;

type Vector = [f32; 3];

fn dot(a: Vector, b: Vector) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vector, b: Vector) -> Vector {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: Vector) -> Option<Vector> {
    let length = dot(a, a).sqrt();
    (length > 1e-3).then(|| a.map(|v| v / length))
}

/// Gyroscope (degrees per second) and accelerometer (g) of one report, on the
/// sensor's own axes: x forward, y to the left, z out of the sticks.
fn sensors(report: &[u8]) -> Option<(Vector, Vector)> {
    if report.len() < 27 || report[0] != 1 {
        return None;
    }
    let word = |at: usize| f32::from(i16::from_le_bytes([report[at], report[at + 1]]));
    let scale = GYRO_RANGE / f32::from(i16::MAX);
    Some((
        [word(21), word(23), word(25)].map(|v| v * scale),
        [word(15), word(17), word(19)].map(|v| v / 4096.0),
    ))
}

/// Buttons, sticks and triggers of one report, with the rows the drawing uses.
fn snapshot(report: &[u8]) -> Option<Snapshot> {
    if report.len() < 11 || report[0] != 1 {
        return None;
    }
    const BUTTONS: &[(usize, u8, u32)] = &[
        (8, 0x01, 0),
        (8, 0x02, 1),
        (8, 0x08, 2),
        (8, 0x10, 3),
        (8, 0x40, 4),
        (8, 0x80, 5),
        (8, 0x04, 18),
        (8, 0x20, 19),
        (9, 0x04, 10),
        (9, 0x08, 11),
        (9, 0x10, 13),
        (9, 0x20, 8),
        (9, 0x40, 9),
        (10, 0x01, 20),
        (10, 0x02, 21),
    ];
    let mut rows = 0;
    for &(byte, mask, row) in BUTTONS {
        if report[byte] & mask != 0 {
            rows |= 1 << row;
        }
    }
    // The hat counts clockwise from up; 8 and above is released.
    let hat = report[1];
    for (on, row) in [
        (matches!(hat, 0 | 1 | 7), 14),
        (matches!(hat, 3..=5), 15),
        (matches!(hat, 5..=7), 16),
        (matches!(hat, 1..=3), 17),
        (report[7] > 40, 6),
        (report[6] > 40, 7),
    ] {
        if on {
            rows |= 1 << row;
        }
    }
    let axis = |v: u8| ((f32::from(v) - 127.0) / 127.0).clamp(-1.0, 1.0);
    Some(Snapshot {
        rows,
        left: (axis(report[2]), axis(report[3])),
        right: (axis(report[4]), axis(report[5])),
        triggers: (f32::from(report[7]) / 255.0, f32::from(report[6]) / 255.0),
    })
}

/// Integrates turns into a position. Sideways is measured around the vertical
/// (from gravity), so it counts the same however the controller is tilted, and
/// the position is remembered past the edge, so turning back returns to it.
#[derive(Default)]
struct Pointer {
    x: f32,
    y: f32,
    bias: Vector,
    /// Seconds of rest seen, so that the first estimate comes quickly.
    rested: f32,
    /// Which way is up, on the sensor's axes.
    up: Option<Vector>,
}

impl Pointer {
    /// Returns the turn rates, `right` and `down` as the target moves.
    fn step(&mut self, gyro: Vector, accel: Vector, dt: f32) -> (f32, f32) {
        let turn = [0, 1, 2].map(|i| gyro[i] - self.bias[i]);
        if dot(turn, turn).sqrt() < REST_DPS {
            // Takes the first reading at once, then follows slowly.
            self.rested += dt;
            let k = (dt / self.rested.min(3.0)).min(1.0);
            for (bias, rate) in self.bias.iter_mut().zip(turn) {
                *bias += rate * k;
            }
        }
        // Gravity, carried along by the gyroscope and corrected slowly by the
        // accelerometer when the controller is not being shaken.
        let measured = unit(accel);
        let up = self.up.or(measured).unwrap_or([0.0, 0.0, 1.0]);
        let drift = cross(up, turn.map(f32::to_radians));
        let mut up = [0, 1, 2].map(|i| up[i] + drift[i] * dt);
        if let Some(measured) = measured
            && (0.85..1.15).contains(&dot(accel, accel).sqrt())
        {
            up = [0, 1, 2].map(|i| up[i] + (measured[i] - up[i]) * dt.min(1.0));
        }
        let up = unit(up).unwrap_or([0.0, 0.0, 1.0]);
        self.up = Some(up);

        let (right, down) = (-dot(turn, up), turn[1]);
        self.x = (self.x + right * dt / EDGE_DEGREES).clamp(-12.0, 12.0);
        self.y = (self.y + down * dt / EDGE_DEGREES).clamp(-6.0, 6.0);
        (right, down)
    }
}

/// The hidraw node of the controller in D-input mode.
pub fn find_device() -> Option<PathBuf> {
    std::fs::read_dir("/sys/class/hidraw")
        .ok()?
        .flatten()
        .find(|e| {
            std::fs::read_to_string(e.path().join("device/uevent"))
                .is_ok_and(|u| u.contains(":00002DC8:00006012"))
        })
        .map(|e| PathBuf::from("/dev").join(e.file_name()))
}

#[derive(Clone, Copy)]
struct Frame {
    input: Snapshot,
    x: f32,
    y: f32,
    rates: (f32, f32),
}

fn pump(mut file: File, center: &AtomicBool, mut publish: impl FnMut(Frame)) {
    let mut report = [0u8; 64];
    let mut pointer = Pointer::default();
    let (mut last, mut shown) = (Instant::now(), Instant::now());
    let mut held = None;
    loop {
        let Ok(n) = file.read(&mut report) else {
            return;
        };
        if n == 0 {
            return;
        }
        let (Some((gyro, accel)), Some(input)) = (sensors(&report[..n]), snapshot(&report[..n]))
        else {
            continue;
        };
        let now = Instant::now();
        // A gap (the computer slept) must not turn into a jump.
        let dt = now.duration_since(last).as_secs_f32().min(0.1);
        last = now;
        if center.swap(false, Ordering::AcqRel) {
            (pointer.x, pointer.y) = (0.0, 0.0);
        }
        let rates = pointer.step(gyro, accel, dt);
        // Buttons are shown at once, so that a short press is never missed.
        let pressed = held != Some(input.rows);
        held = Some(input.rows);
        if pressed || now.duration_since(shown) >= Duration::from_millis(16) {
            shown = now;
            publish(Frame {
                input,
                x: pointer.x.clamp(-1.0, 1.0),
                y: pointer.y.clamp(-1.0, 1.0),
                rates,
            });
        }
    }
}

/// Hands the newest frame to the UI, one queued update at a time.
fn move_to(
    weak: &slint::Weak<AppWindow>,
    latest: &Arc<Mutex<Option<Frame>>>,
    pending: &Arc<AtomicBool>,
    on_input: fn(&AppWindow, Snapshot),
) -> impl FnMut(Frame) {
    let (weak, latest, pending) = (weak.clone(), latest.clone(), pending.clone());
    move |frame| {
        *latest.lock().unwrap() = Some(frame);
        if pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let (latest, pending) = (latest.clone(), pending.clone());
        let _ = weak.upgrade_in_event_loop(move |ui| {
            pending.store(false, Ordering::Release);
            let Some(f) = *latest.lock().unwrap() else {
                return;
            };
            ui.set_motion_x(f.x);
            ui.set_motion_y(f.y);
            ui.set_motion_right(f.rates.0.round() as i32);
            ui.set_motion_down(f.rates.1.round() as i32);
            on_input(&ui, f.input);
        });
    }
}

/// Starts the reader thread. It waits for the controller to appear.
pub fn start(ui: &AppWindow, on_input: fn(&AppWindow, Snapshot)) {
    let center = Arc::new(AtomicBool::new(false));
    let asked = center.clone();
    ui.on_motion_center(move || asked.store(true, Ordering::Release));

    let weak = ui.as_weak();
    let latest = Arc::new(Mutex::new(None::<Frame>));
    let pending = Arc::new(AtomicBool::new(false));
    std::thread::spawn(move || {
        loop {
            if let Some(file) = find_device().and_then(|p| File::open(p).ok()) {
                let _ = weak.upgrade_in_event_loop(|ui| ui.set_motion_native(true));
                pump(file, &center, move_to(&weak, &latest, &pending, on_input));
                let _ = weak.upgrade_in_event_loop(move |ui| {
                    ui.set_motion_native(false);
                    on_input(&ui, Snapshot::default());
                });
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Read from the controller lying on a table.
    const RESTING: [u8; 34] = [
        1, 0x0f, 0x7f, 0x7f, 0x7f, 0x7f, 0, 0, 0, 0, 0, 0, 0, 0, 0x53, 0xf1, 0xfd, 0x36, 0, 0x14,
        0x10, 0xff, 0xff, 0x13, 0, 0x01, 0, 0, 0, 0, 0, 0, 0, 0,
    ];

    #[test]
    fn a_resting_report_reads_as_gravity_and_nothing_held() {
        let (gyro, accel) = sensors(&RESTING).unwrap();
        assert!(dot(gyro, gyro).sqrt() < 1.5 && (accel[2] - 1.0).abs() < 0.05);
        assert!(snapshot(&RESTING).unwrap() == Snapshot::default());
        assert!(sensors(&RESTING[..20]).is_none());
    }

    #[test]
    fn buttons_hat_sticks_and_triggers_are_read() {
        let mut report = RESTING;
        report[1] = 1;
        report[2] = 0xff;
        report[6] = 0xff;
        report[8] = 0x01 | 0x20;
        report[10] = 0x01;
        let s = snapshot(&report).unwrap();
        // A, up, right, R2, PL and L4.
        assert_eq!(s.rows, 1 | 1 << 14 | 1 << 17 | 1 << 7 | 1 << 19 | 1 << 20);
        assert_eq!((s.left.0, s.triggers), (1.0, (0.0, 1.0)));
    }

    fn turn(p: &mut Pointer, gyro: Vector, accel: Vector, ms: usize) {
        for _ in 0..ms {
            p.step(gyro, accel, 0.001);
        }
    }

    const FLAT: Vector = [0.0, 0.0, 1.0];

    #[test]
    fn turning_past_the_edge_and_back_returns_to_the_centre() {
        let mut p = Pointer::default();
        turn(&mut p, [0.0, 0.0, -90.0], FLAT, 1000);
        assert!((p.x - 3.0).abs() < 0.05);
        turn(&mut p, [0.0, 0.0, 90.0], FLAT, 1000);
        assert!(p.x.abs() < 0.05);
    }

    #[test]
    fn sideways_counts_the_same_with_the_controller_tilted() {
        // Tilted 45 degrees, turning about the vertical.
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let up = [half, 0.0, half];
        let mut p = Pointer::default();
        turn(&mut p, up.map(|v| v * -60.0), up, 500);
        assert!((p.x - 1.0).abs() < 0.05 && p.y.abs() < 0.05);
    }

    #[test]
    fn the_resting_offset_is_taken_out() {
        let mut p = Pointer::default();
        turn(&mut p, [0.0, 0.0, -1.0], FLAT, 10_000);
        assert!((p.bias[2] + 1.0).abs() < 0.1 && p.x.abs() < 0.05);
    }
}
