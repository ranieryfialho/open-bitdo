//! Configuration transport for the Ultimate 2: reading and writing the
//! 1592-byte [`ConfigImage`] over HID.
//!
//! Everything here is **derived** from static analysis of `8BitDoAdvance.dll`
//! v1.38 (`_readUltimate2@4`, `_writeUltimate2@1592`,
//! `_getUltimate2CurrentSlot@0`, `_getUltimate2Connect@0`, `_Reportstate@8`
//! and their helpers) and is **not yet confirmed on hardware**. Addresses and
//! reasoning are in docs/protocol/ultimate2.md, "Configuration transport".
//!
//! # Framing
//!
//! Every command is a 64-byte output report:
//!
//! ```text
//! [0x81] [0x04] header(16) payload(0..=45) zero padding
//! ```
//!
//! For product IDs outside [`Framing::for_pid`]'s list the app inserts a
//! length byte after the report ID and leaves out the payload CRC (see
//! [`Framing::Legacy`]). The 16-byte header is little-endian:
//!
//! | offset | type | meaning                                        |
//! |--------|------|------------------------------------------------|
//! | 0      | u16  | command ([`cmd`])                              |
//! | 2      | u16  | argument                                       |
//! | 4      | u16  | payload length (at most 45)                    |
//! | 6      | u16  | CRC-16/MODBUS of the payload ([`Framing::Direct`] only) |
//! | 8      | u32  | total size of the transfer                     |
//! | 12     | u32  | offset of this chunk                           |
//!
//! Replies are 64-byte input reports `[0x02] [0x04] header(16) data(..)`
//! whose header carries command [`cmd::REPLY`] and, as argument, the
//! command being answered; its length field says how many data bytes follow.

use std::ops::Range;
use std::thread::sleep;
use std::time::{Duration, Instant};

use o8_core::{Error, Result, Transport};

use super::image::{ConfigImage, IMAGE_LEN, Section, crc16};
use super::macros::{AREA_LEN, PER_PROFILE};

/// Output report ID of configuration commands.
pub const OUT_REPORT_ID: u8 = 0x81;
/// Input report ID the official code accepts for replies.
pub const IN_REPORT_ID: u8 = 0x02;
/// Byte that follows the report ID (or the length byte) in both directions.
pub const MARKER: u8 = 0x04;
/// Size of every report, report ID included.
pub const REPORT_LEN: usize = 64;
pub const HEADER_LEN: usize = 16;
/// Largest payload per report.
pub const MAX_CHUNK: usize = 45;
/// Largest payload of the macro memory commands.
pub const MACRO_CHUNK: usize = 32;

/// Header command values.
pub mod cmd {
    /// Write `payload` at `offset` of the image. Acknowledged.
    pub const WRITE: u16 = 1;
    /// Read `length` bytes at `offset`. The reply carries the data.
    pub const READ: u16 = 2;
    /// Command of every reply; its argument names the request answered.
    pub const REPLY: u16 = 4;
    /// Commit the image to flash; argument [`super::SAVE_ARG`]. Acknowledged.
    pub const SAVE: u16 = 6;
    /// Input reports off (argument 0) or back on (argument 1). Not acknowledged.
    pub const REPORTS: u16 = 7;
    /// Firmware version query; six bytes back, of which the first is the
    /// battery (the official app ignores it).
    pub const VERSION: u16 = 0x121;
    /// Set the light mode ("theme"); the argument is the mode.
    pub const THEME_WRITE: u16 = 0x40;
    /// Read the light mode; the reply's first data byte is the mode.
    pub const THEME_READ: u16 = 0x41;
    /// Macro memory. The argument is `gamepad_mode << 8 | slot` and the
    /// offset is an address in that profile's area.
    pub const MACRO_READ: u16 = 0x102;
    /// The header's total is the end address of the write.
    pub const MACRO_WRITE: u16 = 0x103;
    /// A bare header whose length field says how many bytes to erase.
    pub const MACRO_ERASE: u16 = 0x104;
    /// "Is a controller there?" Reply data byte 0 is 1 when it is.
    pub const CONNECTED: u16 = 0x120;
}

/// Argument the app always sends with [`cmd::SAVE`].
pub const SAVE_ARG: u16 = 0x123;

/// How a product ID frames its reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Framing {
    /// `[0x81, 0x04, header, payload]`, CRC of the payload in the header.
    Direct,
    /// `[0x81, n, 0x04, header, payload]` with `n` = bytes after it, no CRC.
    Legacy,
}

impl Framing {
    /// The app picks the framing from the product ID. It uses the direct
    /// form for 0x6012 (`PID_Ultimate2`) but not for 0x6013
    /// (`PID_Ultimate2RR`), so the receiver may need the legacy form.
    pub fn for_pid(product_id: u16) -> Self {
        // Product IDs that skip the length byte (send helper at 0x1040d290).
        // The CRC list (0x10408bd0) is a superset of this one; using the
        // intersection keeps "no length byte" and "CRC" together.
        // 0x310b: Ultimate 2 Wireless (USB), Direct confirmed on hardware 2026-12-07.
        const DIRECT: &[u16] = &[0x6009, 0x2028, 0x6012, 0x600f, 0x600b, 0x2062, 0x310b];
        if DIRECT.contains(&product_id) {
            Framing::Direct
        } else {
            Framing::Legacy
        }
    }
}

/// Decoded 16-byte header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub command: u16,
    pub argument: u16,
    pub length: u16,
    pub crc: u16,
    pub total: u32,
    pub offset: u32,
}

impl Header {
    fn encode(&self) -> [u8; HEADER_LEN] {
        let mut h = [0u8; HEADER_LEN];
        h[0..2].copy_from_slice(&self.command.to_le_bytes());
        h[2..4].copy_from_slice(&self.argument.to_le_bytes());
        h[4..6].copy_from_slice(&self.length.to_le_bytes());
        h[6..8].copy_from_slice(&self.crc.to_le_bytes());
        h[8..12].copy_from_slice(&self.total.to_le_bytes());
        h[12..16].copy_from_slice(&self.offset.to_le_bytes());
        h
    }

    fn decode(h: &[u8]) -> Self {
        let u16_at = |o: usize| u16::from_le_bytes([h[o], h[o + 1]]);
        let u32_at = |o: usize| u32::from_le_bytes(h[o..o + 4].try_into().unwrap());
        Header {
            command: u16_at(0),
            argument: u16_at(2),
            length: u16_at(4),
            crc: u16_at(6),
            total: u32_at(8),
            offset: u32_at(12),
        }
    }
}

/// Builds the output report for a command with a payload. The payload CRC
/// is filled in for [`Framing::Direct`].
pub fn encode(
    framing: Framing,
    command: u16,
    argument: u16,
    payload: &[u8],
    offset: u32,
    total: u32,
) -> [u8; REPORT_LEN] {
    assert!(payload.len() <= MAX_CHUNK, "payload over {MAX_CHUNK} bytes");
    let header = Header {
        command,
        argument,
        length: payload.len() as u16,
        crc: match framing {
            Framing::Direct => crc16(payload),
            Framing::Legacy => 0,
        },
        total,
        offset,
    };
    frame(framing, &header, payload)
}

/// Builds a header-only report with no CRC, as the app does for
/// [`cmd::SAVE`] and [`cmd::REPORTS`].
pub fn encode_bare(framing: Framing, command: u16, argument: u16) -> [u8; REPORT_LEN] {
    let header = Header {
        command,
        argument,
        length: 0,
        crc: 0,
        total: 0,
        offset: 0,
    };
    frame(framing, &header, &[])
}

fn frame(framing: Framing, header: &Header, payload: &[u8]) -> [u8; REPORT_LEN] {
    let mut r = [0u8; REPORT_LEN];
    r[0] = OUT_REPORT_ID;
    let mut at = 1;
    if framing == Framing::Legacy {
        // Marker + header + payload.
        r[1] = (1 + HEADER_LEN + payload.len()) as u8;
        at = 2;
    }
    r[at] = MARKER;
    r[at + 1..at + 1 + HEADER_LEN].copy_from_slice(&header.encode());
    let p = at + 1 + HEADER_LEN;
    r[p..p + payload.len()].copy_from_slice(payload);
    r
}

/// A reply report, borrowed from the read buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reply<'a> {
    pub header: Header,
    /// Data bytes after the header, cut to the header's length.
    pub data: &'a [u8],
}

/// Parses an input report as a reply to `answering`. Returns `None` for
/// anything else (other input reports keep arriving while configuring).
pub fn decode_reply(report: &[u8], answering: u16) -> Option<Reply<'_>> {
    const DATA: usize = 2 + HEADER_LEN;
    if report.len() < DATA || report[0] != IN_REPORT_ID || report[1] != MARKER {
        return None;
    }
    let header = Header::decode(&report[2..DATA]);
    if header.command != cmd::REPLY || header.argument != answering {
        return None;
    }
    let n = usize::from(header.length).min(report.len() - DATA);
    Some(Reply {
        header,
        data: &report[DATA..DATA + n],
    })
}

/// Waits and retry counts, copied from the official code. Tests shorten them.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// Per-read wait (the DLL waits 50 ms on each overlapped read).
    pub read_timeout_ms: i32,
    /// Reads per request while looking for its reply (10).
    pub reads_per_request: usize,
    /// Requests per chunk before giving up (30).
    pub attempts: usize,
    /// Pause after each written chunk (10 ms).
    pub after_write_chunk: Duration,
    /// Pause before the save command (100 ms).
    pub before_save: Duration,
    /// How long to wait for the save acknowledgement (about 3 s).
    pub save_timeout: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            read_timeout_ms: 50,
            reads_per_request: 10,
            attempts: 30,
            after_write_chunk: Duration::from_millis(10),
            before_save: Duration::from_millis(100),
            save_timeout: Duration::from_secs(3),
        }
    }
}

/// What [`Session::write_section`] found after writing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// The written range reads back as sent. `outside_changes` lists bytes
    /// elsewhere that differ from before (the firmware may update some).
    Verified { outside_changes: Vec<usize> },
    /// The range read back different; `restored` tells if the old bytes were put back.
    Mismatch {
        bad_offsets: Vec<usize>,
        restored: bool,
    },
    /// The write itself failed; `restored` as above.
    Failed { error: String, restored: bool },
}

/// Result of a verified section write.
#[derive(Debug)]
pub struct WriteReport {
    pub verdict: Verdict,
    /// The image read back after the write (None if the write failed).
    pub after: Option<ConfigImage>,
}

/// Light mode values that turn the stick rings off.
pub const THEME_OFF: u8 = 5;
pub const THEME_OFF_SPECIAL: u8 = 6;

/// A configuration session on one HID interface.
pub struct Session<'t> {
    transport: &'t mut dyn Transport,
    framing: Framing,
    timing: Timing,
}

impl<'t> Session<'t> {
    pub fn new(transport: &'t mut dyn Transport, framing: Framing) -> Self {
        Self::with_timing(transport, framing, Timing::default())
    }

    pub fn with_timing(transport: &'t mut dyn Transport, framing: Framing, timing: Timing) -> Self {
        Session {
            transport,
            framing,
            timing,
        }
    }

    fn send(&mut self, report: &[u8; REPORT_LEN]) -> Result<()> {
        self.transport.write(report)?;
        Ok(())
    }

    /// One read; the reply's header and data if it answers `answering`.
    fn read_one(&mut self, answering: u16) -> Result<Option<(Header, Vec<u8>)>> {
        let mut buf = [0u8; REPORT_LEN];
        let n = self
            .transport
            .read_timeout(&mut buf, self.timing.read_timeout_ms)?;
        Ok(decode_reply(&buf[..n], answering).map(|r| (r.header, r.data.to_vec())))
    }

    /// Up to `reads_per_request` reads looking for a reply to `answering`.
    fn await_reply(&mut self, answering: u16) -> Result<Option<(Header, Vec<u8>)>> {
        for _ in 0..self.timing.reads_per_request {
            if let Some(r) = self.read_one(answering)? {
                return Ok(Some(r));
            }
        }
        Ok(None)
    }

    /// A read request. The official code sends `length` bytes of its
    /// uninitialised stack buffer as payload, which MSVC debug builds fill
    /// with 0xCC; the same bytes are sent here so the CRC matches.
    fn read_request(&self, offset: u32, length: usize, total: u32) -> [u8; REPORT_LEN] {
        encode(
            self.framing,
            cmd::READ,
            0,
            &[0xcc; MAX_CHUNK][..length],
            offset,
            total,
        )
    }

    /// Asks whether a controller answers on this interface
    /// (`_getUltimate2Connect`). The app forces the direct framing here.
    pub fn is_connected(&mut self) -> Result<bool> {
        let request = encode(Framing::Direct, cmd::CONNECTED, 0, &[], 0, 0);
        for _ in 0..self.timing.attempts {
            self.send(&request)?;
            if let Some((_, data)) = self.await_reply(cmd::CONNECTED)? {
                return Ok(data.first() == Some(&1));
            }
        }
        Err(Error::Timeout)
    }

    /// Reads the active slot from the first 20 bytes of the image
    /// (`_getUltimate2CurrentSlot`).
    pub fn current_slot(&mut self) -> Result<u16> {
        const HEAD: usize = 0x14;
        let request = self.read_request(0, HEAD, HEAD as u32);
        for _ in 0..5 {
            self.send(&request)?;
            if let Some((_, data)) = self.await_reply(cmd::READ)?
                && data.len() >= HEAD
            {
                return Ok(u16::from_le_bytes([data[0x12], data[0x13]]));
            }
        }
        Err(Error::Timeout)
    }

    /// Reads the whole image (`_readUltimate2`).
    pub fn read_image(&mut self) -> Result<ConfigImage> {
        let mut image = ConfigImage::default();
        let mut offset = 0usize;
        let mut failures = 0;
        while offset < IMAGE_LEN {
            let length = (IMAGE_LEN - offset).min(MAX_CHUNK);
            let request = self.read_request(offset as u32, length, IMAGE_LEN as u32);
            self.send(&request)?;
            match self.await_reply(cmd::READ)? {
                Some((_, data)) if !data.is_empty() => {
                    // The app trusts its own offset, not the reply's.
                    let n = data.len().min(IMAGE_LEN - offset);
                    image.as_bytes_mut()[offset..offset + n].copy_from_slice(&data[..n]);
                    offset += n;
                    failures = 0;
                }
                _ => {
                    failures += 1;
                    if failures >= self.timing.attempts {
                        return Err(Error::Timeout);
                    }
                }
            }
        }
        Ok(image)
    }

    /// The battery byte, from the answer to the firmware version query.
    /// Read-only; see [`o8_core::BatteryStatus::from_byte`].
    pub fn battery_byte(&mut self) -> Result<u8> {
        const LENGTH: u16 = 6;
        let header = Header {
            command: cmd::VERSION,
            argument: 0,
            length: LENGTH,
            crc: 0,
            total: 0,
            offset: 0,
        };
        let request = frame(self.framing, &header, &[]);
        for _ in 0..5 {
            self.send(&request)?;
            if let Some((_, data)) = self.await_reply(cmd::VERSION)?
                && data.len() >= usize::from(LENGTH)
            {
                return Ok(data[0]);
            }
        }
        Err(Error::Timeout)
    }

    /// Writes `range` of `image` and commits it. The full range is what
    /// `_writeUltimate2` sends; a [`super::image::Section::range`] is what the
    /// single-section writers send.
    pub fn write_range(&mut self, image: &ConfigImage, range: Range<usize>) -> Result<()> {
        assert!(range.end <= IMAGE_LEN && range.start <= range.end);
        let bytes = image.as_bytes();
        let mut offset = range.start;
        let mut failures = 0;
        while offset < range.end {
            let length = (range.end - offset).min(MAX_CHUNK);
            let report = encode(
                self.framing,
                cmd::WRITE,
                0,
                &bytes[offset..offset + length],
                offset as u32,
                IMAGE_LEN as u32,
            );
            self.send(&report)?;
            sleep(self.timing.after_write_chunk);
            match self.read_one(cmd::WRITE)? {
                Some((ack, _)) if ack.length > 0 => {
                    offset += usize::from(ack.length).min(length);
                    failures = 0;
                }
                _ => {
                    failures += 1;
                    if failures >= self.timing.attempts {
                        return Err(Error::Timeout);
                    }
                }
            }
        }
        self.save()
    }

    /// Address range of macro `index` of a profile, `len` bytes long.
    fn macro_range(index: usize, len: usize) -> Range<usize> {
        assert!(index < PER_PROFILE && len <= AREA_LEN);
        index * AREA_LEN..index * AREA_LEN + len
    }

    /// Runs `op` with input reports off, as the official app does around the
    /// macro memory.
    fn without_reports<T>(&mut self, op: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.set_input_reports(false)?;
        let done = op(self);
        let back = self.set_input_reports(true);
        let value = done?;
        back?;
        Ok(value)
    }

    /// Reads `len` bytes of a macro's steps (`_ReadMacro`). Read-only.
    pub fn read_macro(&mut self, mode: u8, slot: u8, index: usize, len: usize) -> Result<Vec<u8>> {
        let range = Self::macro_range(index, len);
        let arg = u16::from(mode) << 8 | u16::from(slot);
        self.without_reports(|s| {
            let mut out = Vec::with_capacity(len);
            let mut failures = 0;
            while out.len() < len {
                let n = (len - out.len()).min(MACRO_CHUNK);
                let request = encode(
                    s.framing,
                    cmd::MACRO_READ,
                    arg,
                    &[0xcc; MACRO_CHUNK][..n],
                    (range.start + out.len()) as u32,
                    len as u32,
                );
                s.send(&request)?;
                match s.await_reply(cmd::MACRO_READ)? {
                    Some((_, data)) if !data.is_empty() => {
                        out.extend_from_slice(&data[..data.len().min(n)]);
                        failures = 0;
                    }
                    _ => {
                        failures += 1;
                        if failures >= s.timing.attempts {
                            return Err(Error::Timeout);
                        }
                    }
                }
            }
            Ok(out)
        })
    }

    /// Erases a macro's whole area (`_EraseMacro`).
    pub fn erase_macro(&mut self, mode: u8, slot: u8, index: usize) -> Result<()> {
        let range = Self::macro_range(index, AREA_LEN);
        let header = Header {
            command: cmd::MACRO_ERASE,
            argument: u16::from(mode) << 8 | u16::from(slot),
            length: AREA_LEN as u16,
            crc: 0,
            total: 0,
            offset: range.start as u32,
        };
        let report = frame(self.framing, &header, &[]);
        self.without_reports(|s| {
            s.send(&report)?;
            let deadline = Instant::now() + s.timing.save_timeout;
            loop {
                if s.read_one(cmd::MACRO_ERASE)?.is_some() {
                    return Ok(());
                }
                if Instant::now() >= deadline {
                    return Err(Error::Timeout);
                }
            }
        })
    }

    /// Writes a macro's steps into an erased area (`_WriteMacro`). The data
    /// is padded to whole chunks with the erased value, 0xff.
    pub fn write_macro(&mut self, mode: u8, slot: u8, index: usize, data: &[u8]) -> Result<()> {
        let mut data = data.to_vec();
        data.resize(data.len().next_multiple_of(MACRO_CHUNK), 0xff);
        let range = Self::macro_range(index, data.len());
        let arg = u16::from(mode) << 8 | u16::from(slot);
        self.without_reports(|s| {
            let mut done = 0;
            let mut failures = 0;
            while done < data.len() {
                let n = (data.len() - done).min(MACRO_CHUNK);
                let report = encode(
                    s.framing,
                    cmd::MACRO_WRITE,
                    arg,
                    &data[done..done + n],
                    (range.start + done) as u32,
                    range.end as u32,
                );
                s.send(&report)?;
                sleep(s.timing.after_write_chunk);
                match s.await_reply(cmd::MACRO_WRITE)? {
                    Some((ack, _)) if ack.length > 0 => {
                        done += usize::from(ack.length).min(n);
                        failures = 0;
                    }
                    _ => {
                        failures += 1;
                        if failures >= s.timing.attempts {
                            return Err(Error::Timeout);
                        }
                    }
                }
            }
            Ok(())
        })
    }

    /// Which light mode is active (`_readUltimate2theme`). It is not part of
    /// the configuration image.
    pub fn read_theme(&mut self) -> Result<u8> {
        let request = encode(self.framing, cmd::THEME_READ, 0, &[], 0, 0);
        for _ in 0..5 {
            self.send(&request)?;
            if let Some((_, data)) = self.await_reply(cmd::THEME_READ)?
                && let Some(&mode) = data.first()
            {
                return Ok(mode);
            }
        }
        Err(Error::Timeout)
    }

    /// Selects the light mode (`_writeUltimate2theme`), with input reports off
    /// around it as the official app does.
    pub fn write_theme(&mut self, mode: u8) -> Result<()> {
        self.set_input_reports(false)?;
        let request = encode(self.framing, cmd::THEME_WRITE, u16::from(mode), &[], 0, 0);
        let sent = self
            .send(&request)
            .and_then(|()| self.await_reply(cmd::THEME_WRITE));
        let back = self.set_input_reports(true);
        let reply = sent?;
        back?;
        reply.map(|_| ()).ok_or(Error::Timeout)
    }

    /// Selects the light mode and reads it back. Off is [`THEME_OFF`], except
    /// on the special editions that only take [`THEME_OFF_SPECIAL`]: the
    /// official app picks by the controller's colour, here the one that
    /// sticks wins.
    pub fn set_theme(&mut self, mode: u8) -> Result<()> {
        self.write_theme(mode)?;
        let mut now = self.read_theme()?;
        if mode == THEME_OFF && now != THEME_OFF && now != THEME_OFF_SPECIAL {
            self.write_theme(THEME_OFF_SPECIAL)?;
            now = self.read_theme()?;
        }
        if now == mode || (mode == THEME_OFF && now == THEME_OFF_SPECIAL) {
            Ok(())
        } else {
            Err(Error::Protocol(format!(
                "o modo de luz ficou {now} depois de gravar {mode}"
            )))
        }
    }

    /// Commits the image (`cmd::SAVE` with [`SAVE_ARG`]) and waits for the
    /// acknowledgement.
    pub fn save(&mut self) -> Result<()> {
        sleep(self.timing.before_save);
        self.send(&encode_bare(self.framing, cmd::SAVE, SAVE_ARG))?;
        let deadline = Instant::now() + self.timing.save_timeout;
        while Instant::now() < deadline {
            if self.read_one(cmd::SAVE)?.is_some() {
                return Ok(());
            }
        }
        Err(Error::Timeout)
    }

    /// Writes one section record of `slot` and checks the result: reads the
    /// whole image back and compares it with `edited` in the written range and
    /// with `before` everywhere else. If the range does not match (or the write
    /// fails), puts `before` back for that range and says whether that worked.
    ///
    /// Only the bytes of `section.range(slot)` are sent; the image CRC field is
    /// left alone. Input reports are switched off during the write and back on
    /// afterwards, as the official app does.
    pub fn write_section(
        &mut self,
        before: &ConfigImage,
        edited: &ConfigImage,
        section: Section,
        slot: usize,
    ) -> Result<WriteReport> {
        let range = section.range(slot);
        self.set_input_reports(false)?;
        let written = self.write_range(edited, range.clone());
        let reports_back = self.set_input_reports(true);
        if let Err(e) = written {
            let restored = self.restore(before, &range);
            return Ok(WriteReport {
                verdict: Verdict::Failed {
                    error: e.to_string(),
                    restored,
                },
                after: None,
            });
        }
        reports_back?;
        let after = self.read_image()?;
        let (a, b, e) = (after.as_bytes(), before.as_bytes(), edited.as_bytes());
        let bad: Vec<usize> = range.clone().filter(|&i| a[i] != e[i]).collect();
        let verdict = if bad.is_empty() {
            Verdict::Verified {
                outside_changes: (0..IMAGE_LEN)
                    .filter(|i| !range.contains(i) && a[*i] != b[*i])
                    .collect(),
            }
        } else {
            let restored = self.restore(before, &range);
            Verdict::Mismatch {
                bad_offsets: bad,
                restored,
            }
        };
        Ok(WriteReport {
            verdict,
            after: Some(after),
        })
    }

    /// Writes `ranges` of `edited` in the given order and reads the image
    /// back. If anything differs the old bytes of every range are put back.
    pub fn write_verified(
        &mut self,
        before: &ConfigImage,
        edited: &ConfigImage,
        ranges: &[Range<usize>],
    ) -> Result<()> {
        self.set_input_reports(false)?;
        let written = ranges
            .iter()
            .try_for_each(|r| self.write_range(edited, r.clone()));
        let reports_back = self.set_input_reports(true);
        let matches = |a: &ConfigImage, b: &ConfigImage| {
            ranges
                .iter()
                .all(|r| a.as_bytes()[r.clone()] == b.as_bytes()[r.clone()])
        };
        let failure = match written {
            Err(e) => e.to_string(),
            Ok(()) => {
                reports_back?;
                if matches(&self.read_image()?, edited) {
                    return Ok(());
                }
                "a releitura veio diferente".to_owned()
            }
        };
        // Last written first, so that a slot marker goes back before its data.
        let restored = ranges.iter().rev().all(|r| self.restore(before, r));
        Err(Error::Protocol(format!(
            "{failure}; {}",
            if restored {
                "os valores antigos foram restaurados"
            } else {
                "não deu para confirmar a restauração"
            }
        )))
    }

    /// Writes `before` back over `range` and reads it again to check.
    fn restore(&mut self, before: &ConfigImage, range: &Range<usize>) -> bool {
        let _ = self.set_input_reports(false);
        let sent = self.write_range(before, range.clone()).is_ok();
        let _ = self.set_input_reports(true);
        sent && self
            .read_image()
            .map(|img| img.as_bytes()[range.clone()] == before.as_bytes()[range.clone()])
            .unwrap_or(false)
    }

    /// Turns the controller's input reports off or back on. The app turns
    /// them off before writing and on again afterwards.
    pub fn set_input_reports(&mut self, on: bool) -> Result<()> {
        self.send(&encode_bare(self.framing, cmd::REPORTS, u16::from(on)))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;
    use crate::ultimate2::image::{FLAG_ENABLED, Range8, RangePair, Section};

    /// A fake controller holding an image: answers reads and writes the way
    /// the derived protocol says. `noise` input reports precede each reply.
    struct FakePad {
        image: [u8; IMAGE_LEN],
        writes: Vec<Vec<u8>>,
        pending: VecDeque<Vec<u8>>,
        noise: usize,
        saved: bool,
        reports_on: Option<bool>,
        /// Number of upcoming WRITE commands whose first byte is stored flipped.
        corrupt: usize,
        theme: u8,
        /// A mode this pad ignores, keeping the one it had.
        refused_theme: Option<u8>,
        /// The macro memory of one profile, and the argument it was used with.
        macros: Vec<u8>,
        macro_arg: Option<u16>,
    }

    impl FakePad {
        fn new() -> Self {
            let mut image = [0u8; IMAGE_LEN];
            for (i, b) in image.iter_mut().enumerate() {
                *b = (i * 7) as u8;
            }
            FakePad {
                image,
                writes: vec![],
                pending: VecDeque::new(),
                noise: 0,
                saved: false,
                reports_on: None,
                corrupt: 0,
                theme: 2,
                refused_theme: None,
                macros: vec![0x5a; AREA_LEN * PER_PROFILE],
                macro_arg: None,
            }
        }

        fn reply(&mut self, argument: u16, data: &[u8], length: u16) {
            for _ in 0..self.noise {
                // A gamepad input report.
                self.pending.push_back(vec![0x01, 0x00, 0x7f, 0x7f]);
            }
            let mut r = vec![0u8; REPORT_LEN];
            r[0] = IN_REPORT_ID;
            r[1] = MARKER;
            r[2..4].copy_from_slice(&cmd::REPLY.to_le_bytes());
            r[4..6].copy_from_slice(&argument.to_le_bytes());
            r[6..8].copy_from_slice(&length.to_le_bytes());
            r[18..18 + data.len()].copy_from_slice(data);
            self.pending.push_back(r);
        }
    }

    impl Transport for FakePad {
        fn write(&mut self, report: &[u8]) -> Result<usize> {
            assert_eq!(report.len(), REPORT_LEN);
            assert_eq!(report[0], OUT_REPORT_ID);
            assert_eq!(report[1], MARKER, "tests use the direct framing");
            self.writes.push(report.to_vec());
            let h = Header::decode(&report[2..18]);
            // The erase length is a count of bytes to erase, not a payload.
            let carried = if matches!(h.command, cmd::MACRO_ERASE | cmd::VERSION) {
                0
            } else {
                usize::from(h.length)
            };
            let payload = &report[18..18 + carried];
            if matches!(
                h.command,
                cmd::READ | cmd::WRITE | cmd::MACRO_READ | cmd::MACRO_WRITE
            ) {
                assert_eq!(h.crc, crc16(payload), "payload CRC");
            }
            let off = h.offset as usize;
            match h.command {
                cmd::READ => {
                    let n = usize::from(h.length);
                    let data = self.image[off..off + n].to_vec();
                    self.reply(cmd::READ, &data, n as u16);
                }
                cmd::WRITE => {
                    let mut p = payload.to_vec();
                    if self.corrupt > 0 {
                        self.corrupt -= 1;
                        p[0] ^= 0xff;
                    }
                    self.image[off..off + p.len()].copy_from_slice(&p);
                    self.reply(cmd::WRITE, &[], p.len() as u16);
                }
                cmd::SAVE => {
                    assert_eq!(h.argument, SAVE_ARG);
                    self.saved = true;
                    self.reply(cmd::SAVE, &[], 0);
                }
                cmd::REPORTS => self.reports_on = Some(h.argument == 1),
                cmd::CONNECTED => self.reply(cmd::CONNECTED, &[1], 1),
                cmd::THEME_READ => {
                    let theme = self.theme;
                    self.reply(cmd::THEME_READ, &[theme], 1);
                }
                cmd::THEME_WRITE => {
                    if self.refused_theme != Some(h.argument as u8) {
                        self.theme = h.argument as u8;
                    }
                    self.reply(cmd::THEME_WRITE, &[], 0);
                }
                cmd::VERSION => self.reply(cmd::VERSION, &[0xd0, 0x6e, 0, 0, 0, 1], 6),
                cmd::MACRO_READ => {
                    self.macro_arg = Some(h.argument);
                    let n = usize::from(h.length);
                    let data = self.macros[off..off + n].to_vec();
                    self.reply(cmd::MACRO_READ, &data, n as u16);
                }
                cmd::MACRO_ERASE => {
                    self.macro_arg = Some(h.argument);
                    self.macros[off..off + usize::from(h.length)].fill(0xff);
                    self.reply(cmd::MACRO_ERASE, &[], 0);
                }
                cmd::MACRO_WRITE => {
                    assert!(off + payload.len() <= h.total as usize);
                    for (at, &b) in (off..).zip(payload) {
                        // Flash: writing only clears bits.
                        self.macros[at] &= b;
                    }
                    self.reply(cmd::MACRO_WRITE, &[], payload.len() as u16);
                }
                other => panic!("unexpected command {other:#x}"),
            }
            Ok(report.len())
        }

        fn read_timeout(&mut self, buf: &mut [u8], _: i32) -> Result<usize> {
            let r = self.pending.pop_front().unwrap_or_default();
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

    fn fast() -> Timing {
        Timing {
            read_timeout_ms: 0,
            reads_per_request: 10,
            attempts: 30,
            after_write_chunk: Duration::ZERO,
            before_save: Duration::ZERO,
            save_timeout: Duration::from_millis(200),
        }
    }

    #[test]
    fn direct_framing_layout() {
        let r = encode(Framing::Direct, cmd::READ, 0, &[0xcc; 45], 0x2d, 0x638);
        assert_eq!(&r[..2], &[0x81, 0x04]);
        // command 2, argument 0, length 45, CRC, total 0x638, offset 0x2d
        assert_eq!(&r[2..6], &[0x02, 0x00, 0x00, 0x00]);
        assert_eq!(&r[6..8], &[45, 0]);
        assert_eq!(u16::from_le_bytes([r[8], r[9]]), crc16(&[0xcc; 45]));
        assert_eq!(&r[10..14], &[0x38, 0x06, 0, 0]);
        assert_eq!(&r[14..18], &[0x2d, 0, 0, 0]);
        assert!(r[18..63].iter().all(|&b| b == 0xcc));
        assert_eq!(r[63], 0);
    }

    #[test]
    fn legacy_framing_has_length_byte_and_no_crc() {
        let r = encode(Framing::Legacy, cmd::WRITE, 0, &[1, 2, 3], 0, 0x638);
        assert_eq!(&r[..3], &[0x81, 1 + 16 + 3, 0x04]);
        assert_eq!(&r[3..5], &[0x01, 0x00]);
        assert_eq!(&r[7..9], &[3, 0], "length");
        assert_eq!(&r[9..11], &[0, 0], "no CRC");
        assert_eq!(&r[19..22], &[1, 2, 3]);
    }

    #[test]
    fn save_and_reports_are_bare_headers() {
        let s = encode_bare(Framing::Direct, cmd::SAVE, SAVE_ARG);
        assert_eq!(&s[..6], &[0x81, 0x04, 0x06, 0x00, 0x23, 0x01]);
        assert!(s[6..].iter().all(|&b| b == 0));
        let off = encode_bare(Framing::Direct, cmd::REPORTS, 0);
        assert_eq!(&off[..6], &[0x81, 0x04, 0x07, 0x00, 0x00, 0x00]);
    }

    #[test]
    fn framing_by_pid() {
        assert_eq!(Framing::for_pid(0x6012), Framing::Direct);
        assert_eq!(Framing::for_pid(0x6013), Framing::Legacy);
        assert_eq!(Framing::for_pid(0x310b), Framing::Direct);
    }

    #[test]
    fn decode_reply_filters_other_reports() {
        let mut r = vec![0u8; REPORT_LEN];
        r[0] = IN_REPORT_ID;
        r[1] = MARKER;
        r[2] = cmd::REPLY as u8;
        r[4] = cmd::READ as u8;
        r[6] = 3;
        r[18..21].copy_from_slice(&[9, 8, 7]);
        let reply = decode_reply(&r, cmd::READ).unwrap();
        assert_eq!(reply.data, &[9, 8, 7]);
        assert!(decode_reply(&r, cmd::WRITE).is_none());
        r[0] = 0x01;
        assert!(decode_reply(&r, cmd::READ).is_none());
        assert!(decode_reply(&[0x02, 0x04], cmd::READ).is_none());
    }

    #[test]
    fn reads_the_whole_image_through_input_noise() {
        let mut pad = FakePad::new();
        pad.noise = 3;
        let expected = pad.image;
        let image = Session::with_timing(&mut pad, Framing::Direct, fast())
            .read_image()
            .unwrap();
        assert_eq!(image.as_bytes(), &expected);
        // ceil(1592 / 45) = 36 requests.
        assert_eq!(pad.writes.len(), 36);
    }

    #[test]
    fn read_gives_up_when_nothing_answers() {
        struct Silent;
        impl Transport for Silent {
            fn write(&mut self, r: &[u8]) -> Result<usize> {
                Ok(r.len())
            }
            fn read_timeout(&mut self, _: &mut [u8], _: i32) -> Result<usize> {
                Ok(0)
            }
            fn get_feature(&mut self, _: &mut [u8]) -> Result<usize> {
                unreachable!()
            }
            fn send_feature(&mut self, _: &[u8]) -> Result<()> {
                unreachable!()
            }
        }
        let mut t = Silent;
        let err = Session::with_timing(&mut t, Framing::Direct, fast()).read_image();
        assert!(matches!(err, Err(Error::Timeout)));
    }

    #[test]
    fn writes_a_section_and_saves() {
        let mut pad = FakePad::new();
        let mut image = ConfigImage::from_bytes(&pad.image).unwrap();
        image.set_sticks(
            2,
            RangePair {
                flag: FLAG_ENABLED,
                left: Range8 {
                    start: 10,
                    end: 100,
                },
                right: Range8 { start: 0, end: 128 },
            },
        );
        let range = Section::Sticks.range(2);
        Session::with_timing(&mut pad, Framing::Direct, fast())
            .write_range(&image, range.clone())
            .unwrap();
        assert_eq!(&pad.image[..], &image.as_bytes()[..]);
        assert!(pad.saved);
        // One write chunk (8 bytes at 0xa8) and the save.
        assert_eq!(pad.writes.len(), 2);
        let h = Header::decode(&pad.writes[0][2..18]);
        assert_eq!((h.offset, h.length, h.total), (0xa8, 8, 0x638));
    }

    #[test]
    fn writes_the_whole_image_in_45_byte_chunks() {
        let mut pad = FakePad::new();
        let mut image = ConfigImage::default();
        image.set_name(0, "Linux");
        image.update_crc();
        Session::with_timing(&mut pad, Framing::Direct, fast())
            .write_range(&image, 0..IMAGE_LEN)
            .unwrap();
        assert_eq!(&pad.image[..], &image.as_bytes()[..]);
        assert_eq!(pad.writes.len(), 36 + 1);
    }

    #[test]
    fn slot_connection_and_reports() {
        let mut pad = FakePad::new();
        pad.image[0x12] = 1;
        pad.image[0x13] = 0;
        let mut s = Session::with_timing(&mut pad, Framing::Direct, fast());
        assert_eq!(s.current_slot().unwrap(), 1);
        assert!(s.is_connected().unwrap());
        s.set_input_reports(false).unwrap();
        assert_eq!(pad.reports_on, Some(false));
        let h = Header::decode(&pad.writes[0][2..18]);
        assert_eq!((h.offset, h.length, h.total), (0, 0x14, 0x14));
    }

    fn sticks_edit(pad: &FakePad) -> (ConfigImage, ConfigImage) {
        let before = ConfigImage::from_bytes(&pad.image).unwrap();
        let mut edited = before.clone();
        edited.set_sticks(
            1,
            RangePair {
                flag: FLAG_ENABLED,
                left: Range8 { start: 5, end: 120 },
                right: Range8 { start: 0, end: 100 },
            },
        );
        (before, edited)
    }

    #[test]
    fn write_section_verifies_and_touches_only_its_range() {
        let mut pad = FakePad::new();
        let (before, edited) = sticks_edit(&pad);
        let report = Session::with_timing(&mut pad, Framing::Direct, fast())
            .write_section(&before, &edited, Section::Sticks, 1)
            .unwrap();
        assert_eq!(
            report.verdict,
            Verdict::Verified {
                outside_changes: vec![]
            }
        );
        assert_eq!(&pad.image[..], edited.as_bytes());
        assert!(pad.saved);
        assert_eq!(pad.reports_on, Some(true), "input reports are back on");
        // Every WRITE command stays inside the section's 8 bytes.
        let range = Section::Sticks.range(1);
        for w in pad.writes.iter().filter(|w| w[2] == cmd::WRITE as u8) {
            let h = Header::decode(&w[2..18]);
            assert!(range.contains(&(h.offset as usize)));
            assert!(h.offset as usize + usize::from(h.length) <= range.end);
        }
    }

    #[test]
    fn write_section_restores_when_the_readback_differs() {
        let mut pad = FakePad::new();
        pad.corrupt = 1;
        let (before, edited) = sticks_edit(&pad);
        let report = Session::with_timing(&mut pad, Framing::Direct, fast())
            .write_section(&before, &edited, Section::Sticks, 1)
            .unwrap();
        match report.verdict {
            Verdict::Mismatch {
                bad_offsets,
                restored,
            } => {
                assert_eq!(bad_offsets.len(), 1);
                assert!(restored);
            }
            other => panic!("expected a mismatch, got {other:?}"),
        }
        assert_eq!(&pad.image[..], before.as_bytes(), "old bytes are back");
        assert_eq!(pad.reports_on, Some(true));
    }

    #[test]
    fn write_section_reports_outside_changes() {
        let mut pad = FakePad::new();
        let (before, edited) = sticks_edit(&pad);
        // The firmware touches a byte outside the range after saving.
        pad.image[0x0c] ^= 1;
        let report = Session::with_timing(&mut pad, Framing::Direct, fast())
            .write_section(&before, &edited, Section::Sticks, 1)
            .unwrap();
        assert_eq!(
            report.verdict,
            Verdict::Verified {
                outside_changes: vec![0x0c]
            }
        );
    }

    #[test]
    fn theme_is_read_and_written_outside_the_image() {
        let mut pad = FakePad::new();
        let before = pad.image;
        let mut session = Session::with_timing(&mut pad, Framing::Direct, fast());
        assert_eq!(session.read_theme().unwrap(), 2);
        session.write_theme(4).unwrap();
        assert_eq!(session.read_theme().unwrap(), 4);
        assert_eq!(pad.image, before);
        assert_eq!(pad.reports_on, Some(true));
    }

    #[test]
    fn off_falls_back_to_the_value_of_the_special_editions() {
        let mut pad = FakePad::new();
        pad.refused_theme = Some(THEME_OFF);
        let mut session = Session::with_timing(&mut pad, Framing::Direct, fast());
        session.set_theme(THEME_OFF).unwrap();
        assert_eq!(session.read_theme().unwrap(), THEME_OFF_SPECIAL);
        session.set_theme(4).unwrap();
        assert_eq!(session.read_theme().unwrap(), 4);
    }

    #[test]
    fn macro_memory_erases_writes_and_reads_one_area() {
        let mut pad = FakePad::new();
        let data: Vec<u8> = (0..70).collect();
        let mut s = Session::with_timing(&mut pad, Framing::Direct, fast());
        s.erase_macro(3, 0, 1).unwrap();
        s.write_macro(3, 0, 1, &data).unwrap();
        assert_eq!(s.read_macro(3, 0, 1, 70).unwrap(), data);
        assert_eq!(pad.macro_arg, Some(0x0300));
        assert_eq!(pad.reports_on, Some(true));
        // Only the second area changed, padded with the erased value.
        assert!(pad.macros[..AREA_LEN].iter().all(|&b| b == 0x5a));
        assert!(
            pad.macros[AREA_LEN + 70..AREA_LEN * 2]
                .iter()
                .all(|&b| b == 0xff)
        );
        assert!(pad.macros[AREA_LEN * 2..].iter().all(|&b| b == 0x5a));
    }

    #[test]
    fn several_ranges_are_written_checked_and_undone() {
        let mut pad = FakePad::new();
        let before = ConfigImage::from_bytes(&pad.image).unwrap();
        let mut edited = before.clone();
        for i in [0x200, 0x300] {
            edited.as_bytes_mut()[i] ^= 0x55;
        }
        let ranges = [0x200..0x204, 0x300..0x304];
        let mut s = Session::with_timing(&mut pad, Framing::Direct, fast());
        s.write_verified(&before, &edited, &ranges).unwrap();
        assert_eq!(pad.image, *edited.as_bytes());

        let mut pad = FakePad::new();
        pad.corrupt = 1;
        let mut s = Session::with_timing(&mut pad, Framing::Direct, fast());
        assert!(s.write_verified(&before, &edited, &ranges).is_err());
        assert_eq!(pad.image, *before.as_bytes());
    }

    #[test]
    fn battery_comes_from_the_version_reply() {
        let mut pad = FakePad::new();
        let mut s = Session::with_timing(&mut pad, Framing::Direct, fast());
        let status = o8_core::BatteryStatus::from_byte(s.battery_byte().unwrap());
        assert_eq!(status.percent, Some(80));
        assert_eq!(status.state, o8_core::ChargeState::Charging);
        assert_eq!(&pad.writes[0][1..10], &[4, 0x21, 1, 0, 0, 6, 0, 0, 0]);
    }
}
