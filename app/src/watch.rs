//! Notices when the controller can be configured, so that the app reads it
//! without being asked: switched on after the app was opened, replugged, or
//! still waking up when the first read was tried.

use std::path::PathBuf;

/// Turns of the timer between two attempts after a failed read.
const WAIT: u8 = 3;
/// A controller that stays silent is not asked for ever.
const TRIES: u8 = 5;

/// Whether a controller with a configuration channel is there: the Ultimate 2
/// started with Home, on the cable or on its receiver. Only reads sysfs.
pub fn present() -> bool {
    let root = PathBuf::from("/sys/class/hidraw");
    // Development: a made-up tree, to try the controller coming and going.
    #[cfg(debug_assertions)]
    let root = std::env::var_os("O8_SYSFS").map_or(root, PathBuf::from);
    std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| {
            std::fs::read_to_string(e.path().join("device/uevent"))
                .is_ok_and(|u| u.contains(":00002DC8:0000310B"))
        })
}

#[derive(Debug, Default)]
pub struct Watcher {
    seen: bool,
    waited: u8,
    tries: u8,
}

impl Watcher {
    /// `seen`: already there when the app started, which reads it by itself.
    pub fn new(seen: bool) -> Self {
        Watcher {
            seen,
            ..Self::default()
        }
    }

    /// One turn of the timer; true when the controller should be read now.
    /// `failed` tells whether the last read did.
    pub fn tick(&mut self, present: bool, failed: bool) -> bool {
        if !present {
            *self = Self::default();
            return false;
        }
        if !self.seen {
            self.seen = true;
            return true;
        }
        if !failed || self.tries >= TRIES {
            return false;
        }
        self.waited += 1;
        if self.waited < WAIT {
            return false;
        }
        self.waited = 0;
        self.tries += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_controller_switched_on_later_is_read_once() {
        let mut w = Watcher::new(false);
        assert!(!w.tick(false, true));
        assert!(w.tick(true, true));
        assert!((0..20).all(|_| !w.tick(true, false)));
        // Off and on again.
        assert!(!w.tick(false, false));
        assert!(w.tick(true, false));
    }

    #[test]
    fn a_failed_read_is_tried_a_few_times() {
        let mut w = Watcher::new(true);
        let reads = (0..100).filter(|_| w.tick(true, true)).count();
        assert_eq!(reads, usize::from(TRIES));
    }
}
