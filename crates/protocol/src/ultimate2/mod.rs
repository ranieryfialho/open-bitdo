//! 8BitDo Ultimate 2.
//!
//! - [`image`]: the 1592-byte configuration image (three profile slots).
//! - [`config`]: reading and writing that image over HID.
//!
//! Both are derived from the official software and not yet confirmed on
//! hardware; see docs/protocol/ultimate2.md.
//!
//! The battery request framing below is **derived** from static analysis of the official
//! software (`8BitDoAdvance.dll`, functions `_GetBattery@4` and its HID
//! write/read helpers) and is **not yet confirmed on hardware**. See
//! docs/protocol/ultimate2.md.
//!
//! Note: the official app never sends the battery command to an Ultimate 2.
//! It only does so for PIDs 0x5200/0x5209, and that code path is unused in
//! v1.38. The command is kept as a hardware probe (`o8 probe battery`); the
//! real battery source for this model is still open, so
//! [`ControllerProtocol::battery`] keeps returning `NotImplemented`.

use std::thread::sleep;
use std::time::Duration;

use o8_core::{Error, Model, Result, Transport};

use crate::ControllerProtocol;

pub mod config;
pub mod image;
pub mod macros;

/// Output report ID the official software prepends to every command.
pub const REPORT_ID: u8 = 0x52;
/// Report ID + 32 payload bytes, as written by the official software.
pub const REPORT_LEN: usize = 33;
/// Bytes of the reply (after the report ID) handed back to the caller.
pub const REPLY_LEN: usize = 16;

/// Command bytes (first payload byte).
pub mod cmd {
    /// Battery query, from `_GetBattery@4`. The reply echoes this byte.
    pub const BATTERY: u8 = 0x06;
}

// Retry policy copied from `_GetBattery@4`: 5 ms pause, up to 30 reads,
// each read waiting 100 ms; the request is re-sent after a read timeout.
const MAX_ATTEMPTS: usize = 30;
const PAUSE: Duration = Duration::from_millis(5);
const READ_TIMEOUT_MS: i32 = 100;

pub struct Ultimate2;

impl Ultimate2 {
    /// Builds the output report for `command`: `[0x52, command, 0, …]`.
    pub fn request(command: u8) -> [u8; REPORT_LEN] {
        let mut report = [0u8; REPORT_LEN];
        report[0] = REPORT_ID;
        report[1] = command;
        report
    }

    /// Sends `command` and returns the first [`REPLY_LEN`] payload bytes of the
    /// reply whose first payload byte echoes the command.
    pub fn query(transport: &mut dyn Transport, command: u8) -> Result<[u8; REPLY_LEN]> {
        let request = Self::request(command);
        transport.write(&request)?;
        let mut buf = [0u8; 64];
        for _ in 0..MAX_ATTEMPTS {
            sleep(PAUSE);
            let n = transport.read_timeout(&mut buf, READ_TIMEOUT_MS)?;
            if n == 0 {
                transport.write(&request)?;
                continue;
            }
            // buf[0] is the input report ID (not checked by the official code).
            if n > REPLY_LEN && buf[1] == command {
                let mut reply = [0u8; REPLY_LEN];
                reply.copy_from_slice(&buf[1..=REPLY_LEN]);
                return Ok(reply);
            }
        }
        Err(Error::Timeout)
    }
}

impl ControllerProtocol for Ultimate2 {
    fn model(&self) -> Model {
        Model::Ultimate2
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    /// Replays scripted input reports; an empty `Vec` is a read timeout.
    #[derive(Default)]
    struct Fake {
        writes: Vec<Vec<u8>>,
        reads: VecDeque<Vec<u8>>,
    }

    impl Transport for Fake {
        fn write(&mut self, report: &[u8]) -> Result<usize> {
            self.writes.push(report.to_vec());
            Ok(report.len())
        }
        fn read_timeout(&mut self, buf: &mut [u8], _: i32) -> Result<usize> {
            let r = self.reads.pop_front().unwrap_or_default();
            buf[..r.len()].copy_from_slice(&r);
            Ok(r.len())
        }
        fn get_feature(&mut self, _: &mut [u8]) -> Result<usize> {
            unreachable!()
        }
        fn send_feature(&mut self, _: &[u8]) -> Result<()> {
            unreachable!()
        }
    }

    fn reply(first: u8) -> Vec<u8> {
        let mut r = vec![0u8; REPORT_LEN];
        r[0] = 0x54; // arbitrary input report ID
        r[1] = first;
        for (i, b) in r.iter_mut().enumerate().skip(2) {
            *b = i as u8;
        }
        r
    }

    #[test]
    fn request_matches_official_framing() {
        let r = Ultimate2::request(cmd::BATTERY);
        assert_eq!(r.len(), 33);
        assert_eq!(&r[..3], &[0x52, 0x06, 0x00]);
        assert!(r[2..].iter().all(|&b| b == 0));
    }

    #[test]
    fn skips_unrelated_reports_and_returns_payload() {
        let mut t = Fake {
            reads: [reply(0x01), reply(cmd::BATTERY)].into(),
            ..Default::default()
        };
        let got = Ultimate2::query(&mut t, cmd::BATTERY).unwrap();
        assert_eq!(got[0], cmd::BATTERY);
        assert_eq!(got[1], 2);
        assert_eq!(t.writes.len(), 1);
    }

    #[test]
    fn resends_after_timeout() {
        let mut t = Fake {
            reads: [vec![], reply(cmd::BATTERY)].into(),
            ..Default::default()
        };
        Ultimate2::query(&mut t, cmd::BATTERY).unwrap();
        assert_eq!(t.writes.len(), 2);
    }

    #[test]
    fn gives_up_after_thirty_attempts() {
        let mut t = Fake {
            reads: vec![reply(0x01); 40].into(),
            ..Default::default()
        };
        assert!(matches!(
            Ultimate2::query(&mut t, cmd::BATTERY),
            Err(Error::Timeout)
        ));
    }
}
