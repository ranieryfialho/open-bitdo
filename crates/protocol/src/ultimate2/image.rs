//! The Ultimate 2 configuration image: 1592 bytes holding three profile slots.
//!
//! Layout **derived** from the official software's marshalled struct
//! `Ultimate2_4Advance2/custom_config_record_t_u2` (field sizes from its
//! `FieldMarshal` rows; the computed size matches the native export
//! `_writeUltimate2@1592`). Not yet confirmed against a real controller.
//! See docs/protocol/ultimate2.md, "Configuration image".
//!
//! [`ConfigImage`] keeps the raw bytes and offers typed accessors, so a
//! read-modify-write round trip never touches bytes this code does not
//! understand (padding, unknown values).

use std::ops::Range;

/// Size of the whole image.
pub const IMAGE_LEN: usize = 0x638;
/// Profile slots in the image.
pub const SLOTS: usize = 3;
/// Entries in a button map.
pub const KEYS: usize = 22;
/// Bytes of a profile name.
pub const NAME_LEN: usize = 32;
/// UTF-16 units a profile name can use, leaving room for the final NUL.
pub const NAME_CHARS: usize = NAME_LEN / 2 - 1;

/// "This section is customised" marker, a date-like constant (2020-09-11).
pub const FLAG_ENABLED: u32 = 0x2020_0911;
/// "Use defaults" marker for the gyro section (2019-00-00).
pub const FLAG_DISABLED: u32 = 0x2019_0000;

/// Sections of the image. Each holds one record per slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Name,
    Rumble,
    Sticks,
    Triggers,
    Special,
    Buttons,
    Macros,
    XinputRumble,
    Gyro,
    LightDynamic,
    LightHotwheel,
    LightSingle,
}

impl Section {
    pub const ALL: [Section; 12] = [
        Section::Name,
        Section::Rumble,
        Section::Sticks,
        Section::Triggers,
        Section::Special,
        Section::Buttons,
        Section::Macros,
        Section::XinputRumble,
        Section::Gyro,
        Section::LightDynamic,
        Section::LightHotwheel,
        Section::LightSingle,
    ];

    /// (offset of slot 0, size of one record).
    const fn geometry(self) -> (usize, usize) {
        match self {
            Section::Name => (0x014, 32),
            Section::Rumble => (0x074, 12),
            Section::Sticks => (0x098, 8),
            Section::Triggers => (0x0b0, 8),
            Section::Special => (0x0c8, 8),
            Section::Buttons => (0x0e0, 92),
            Section::Macros => (0x1f4, 216),
            Section::XinputRumble => (0x47c, 8),
            Section::Gyro => (0x494, 12),
            Section::LightDynamic => (0x4b8, 12),
            Section::LightHotwheel => (0x4dc, 16),
            Section::LightSingle => (0x50c, 100),
        }
    }

    /// Byte range of this section's record for `slot`: what the official
    /// app sends for a single-section write (e.g. `_writeUltimate2Sticks`).
    pub fn range(self, slot: usize) -> Range<usize> {
        assert!(slot < SLOTS, "slot {slot} out of range");
        let (base, size) = self.geometry();
        let start = base + slot * size;
        start..start + size
    }
}

// Header fields.
const OFF_SLOT_FLAGS: usize = 0x00;
const OFF_CRC: usize = 0x0c;
const OFF_MODE: usize = 0x10;
const OFF_CUR_SLOT: usize = 0x12;

/// A `[start, end]` pair of bytes, used for dead zones and ranges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range8 {
    pub start: u8,
    pub end: u8,
}

/// Left and right pair of ranges with the section flag.
/// Sticks: 0..=128 by default. Triggers: 0..=255 (the app scales its
/// percent slider by 255/100). XInput rumble: 1..=100.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangePair {
    pub flag: u32,
    pub left: Range8,
    pub right: Range8,
}

/// Motor strength multipliers; 1.0 means unchanged.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rumble {
    pub flag: u32,
    pub left: f32,
    pub right: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Special {
    pub flag: u32,
    /// Bit field built by the app's `HandleSpecial_feature`; bits not decoded yet.
    pub feature: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ButtonMap {
    pub flag: u32,
    /// One [`button`] code (or a combination) per physical input.
    pub keys: [u32; KEYS],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gyro {
    pub flag: u32,
    pub keys_map: u32,
    pub trigger_mode: u8,
    pub sensitivity: u8,
    pub dead_compensate: u8,
    pub mapping_type: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MacroRecord {
    pub name: [u8; NAME_LEN],
    pub gamepad_mode: u8,
    pub special_flag: u8,
    /// 0 means the record is empty.
    pub max_steps: u16,
    pub offset: u16,
    pub key_map: u32,
    pub cycles: u32,
    pub interval_ms: u32,
}

impl Macros {
    /// Puts `record` at `index` and brings the flag and count up to date. A
    /// section never written (erased flash) is cleared first.
    pub fn put(&mut self, index: usize, record: MacroRecord) {
        if self.flag != FLAG_ENABLED {
            self.records = [MacroRecord::empty(record.gamepad_mode); 4];
        }
        self.records[index] = record;
        self.flag = FLAG_ENABLED;
        self.total = self.records.iter().filter(|r| r.in_use()).count() as u8;
    }
}

impl MacroRecord {
    /// A record without a macro.
    pub fn empty(gamepad_mode: u8) -> Self {
        MacroRecord {
            name: [0; NAME_LEN],
            gamepad_mode,
            special_flag: 0,
            max_steps: 0,
            offset: 0,
            key_map: 0,
            cycles: 0,
            interval_ms: 0,
        }
    }

    pub fn in_use(&self) -> bool {
        (1..=super::macros::MAX_STEPS).contains(&usize::from(self.max_steps))
    }

    pub fn title(&self) -> String {
        let units = self
            .name
            .chunks(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .take_while(|&u| u != 0 && u != 0xffff);
        char::decode_utf16(units)
            .map(|c| c.unwrap_or('\u{fffd}'))
            .collect()
    }

    /// UTF-16 big-endian like the profile name, cut to [`NAME_CHARS`].
    pub fn set_title(&mut self, title: &str) {
        self.name = [0; NAME_LEN];
        let mut at = 0;
        for c in title.chars() {
            let mut units = [0u16; 2];
            let units = c.encode_utf16(&mut units);
            if at + units.len() > NAME_CHARS {
                break;
            }
            for u in units {
                self.name[at * 2..at * 2 + 2].copy_from_slice(&u.to_be_bytes());
                at += 1;
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Macros {
    pub flag: u32,
    /// Number of records with `max_steps > 0`.
    pub total: u8,
    pub records: [MacroRecord; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LightDynamic {
    pub flag: u32,
    pub color: u32,
    pub bg_color: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LightHotwheel {
    pub flag: u32,
    pub color: u32,
    pub bg_color: u32,
    pub speed: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LightSingle {
    pub flag: u32,
    pub colors: [u32; 24],
}

/// Button codes stored in [`ButtonMap::keys`], from the app's
/// `BasicAdvanceUIData` constants. Values are bit masks; a key slot holding
/// two bits presses both.
pub mod button {
    pub const NONE: u32 = 0;
    pub const START: u32 = 0x0000_0001;
    pub const L3: u32 = 0x0000_0002;
    pub const R3: u32 = 0x0000_0004;
    pub const SELECT: u32 = 0x0000_0008;
    pub const X: u32 = 0x0000_0010;
    pub const Y: u32 = 0x0000_0020;
    pub const RIGHT: u32 = 0x0000_0040;
    pub const LEFT: u32 = 0x0000_0080;
    pub const DOWN: u32 = 0x0000_0100;
    pub const UP: u32 = 0x0000_0200;
    pub const L1: u32 = 0x0000_0400;
    pub const R1: u32 = 0x0000_0800;
    pub const B: u32 = 0x0000_1000;
    pub const A: u32 = 0x0000_2000;
    pub const L2: u32 = 0x0000_4000;
    // The official app swaps these two bits for every PID except an old SN30 Pro
    // HID (`AutoR2AndHome` -> `changeKey`: KEY_R2_MAP = 0x8000, KEY_HOME_MAP =
    // 0x20000). Confirmed on a stored Ultimate 2 table, 2026-12-07.
    pub const HOME: u32 = 0x0002_0000;
    pub const MENU: u32 = 0x0001_0000;
    pub const R2: u32 = 0x0000_8000;
    pub const SCREENSHOT: u32 = 0x0040_0000;
    pub const TURBO_SINGLE: u32 = 0x0080_0000;
    pub const TURBO_AUTO: u32 = 0x0100_0000;
    pub const P1: u32 = 0x0200_0000;
    pub const P2: u32 = 0x0400_0000;
    pub const P3: u32 = 0x0020_0000;
    pub const P4: u32 = 0x4000_0000;
    pub const P5: u32 = 0x0010_0000;
    pub const LS_LEFT: u32 = 0x0008_0000;
    pub const LS_RIGHT: u32 = 0x1000_0000;
    pub const LS_DOWN: u32 = 0x2000_0000;
    /// Same bit as [`P5`] in the app's tables.
    pub const LS_UP: u32 = 0x0010_0000;
    /// Prefix bit for the right-stick directions below.
    pub const EXTENDED: u32 = 0x0800_0000;
    pub const RS_UP: u32 = EXTENDED | 0x01;
    pub const RS_DOWN: u32 = EXTENDED | 0x02;
    pub const RS_LEFT: u32 = EXTENDED | 0x04;
    pub const RS_RIGHT: u32 = EXTENDED | 0x08;
    /// "Invalid key" marker used by the app.
    pub const INVALID: u32 = u32::MAX;

    const NAMES: &[(u32, &str)] = &[
        (START, "Start"),
        (L3, "L3"),
        (R3, "R3"),
        (SELECT, "Select"),
        (X, "X"),
        (Y, "Y"),
        (RIGHT, "Right"),
        (LEFT, "Left"),
        (DOWN, "Down"),
        (UP, "Up"),
        (L1, "L1"),
        (R1, "R1"),
        (B, "B"),
        (A, "A"),
        (L2, "L2"),
        (HOME, "Home"),
        (MENU, "Menu"),
        (R2, "R2"),
        (SCREENSHOT, "Screenshot"),
        (TURBO_SINGLE, "Turbo"),
        (TURBO_AUTO, "Auto-turbo"),
        (P1, "P1"),
        (P2, "P2"),
        (P3, "P3"),
        (P4, "P4"),
        (P5, "P5/LS-Up"),
        (LS_LEFT, "LS-Left"),
        (LS_RIGHT, "LS-Right"),
        (LS_DOWN, "LS-Down"),
    ];

    /// Human-readable name of a code, e.g. `"A+B"`; `None` for empty.
    pub fn describe(code: u32) -> Option<String> {
        match code {
            NONE => return None,
            INVALID => return Some("invalid".into()),
            RS_UP => return Some("RS-Up".into()),
            RS_DOWN => return Some("RS-Down".into()),
            RS_LEFT => return Some("RS-Left".into()),
            RS_RIGHT => return Some("RS-Right".into()),
            _ => {}
        }
        let mut rest = code;
        let mut parts = Vec::new();
        for &(bit, name) in NAMES {
            if rest & bit == bit {
                parts.push(name.to_owned());
                rest &= !bit;
            }
        }
        if rest != 0 {
            parts.push(format!("{rest:#x}"));
        }
        Some(parts.join("+"))
    }
}

/// Default content of [`ButtonMap::keys`] for each `gamepad_mode`, as the
/// official app compares against it to decide whether the map is customised.
/// Entries 18..22 are the four extra inputs (back paddles / extra
/// shoulders); which is which is not confirmed yet.
pub fn default_keys(gamepad_mode: u16) -> [u32; KEYS] {
    use button::*;
    let (face, menu) = match gamepad_mode {
        0 => ([A, B, X, Y], SCREENSHOT),
        // Mode 3 is what the Ultimate 2 over USB reports; its stored table is
        // the identity layout (confirmed 2026-12-07 and by `KEY_A_MAP`=0x2000 in
        // the official app's constructor).
        1 | 3 => ([A, B, X, Y], MENU),
        _ => ([B, A, Y, X], MENU),
    };
    [
        face[0], face[1], face[2], face[3], L1, R1, L2, R2, L3, R3, SELECT, START, menu, HOME, UP,
        DOWN, LEFT, RIGHT, NONE, NONE, NONE, NONE,
    ]
}

/// CRC-16/MODBUS (reflected polynomial 0xA001, initial value 0xFFFF, no
/// final XOR). Both CRC routines in the official DLL use it.
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xffff;
    for &byte in data {
        let mut b = byte;
        for _ in 0..8 {
            let mix = (crc ^ u16::from(b)) & 1;
            crc >>= 1;
            if mix != 0 {
                crc ^= 0xa001;
            }
            b >>= 1;
        }
    }
    crc
}

/// The whole configuration image.
#[derive(Clone, PartialEq, Eq)]
pub struct ConfigImage(Box<[u8; IMAGE_LEN]>);

impl std::fmt::Debug for ConfigImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigImage")
            .field("gamepad_mode", &self.gamepad_mode())
            .field("current_slot", &self.current_slot())
            .field("crc", &format_args!("{:#06x}", self.crc_value()))
            .finish_non_exhaustive()
    }
}

impl Default for ConfigImage {
    fn default() -> Self {
        Self(Box::new([0; IMAGE_LEN]))
    }
}

impl ConfigImage {
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let array: [u8; IMAGE_LEN] = bytes.try_into().ok()?;
        Some(Self(Box::new(array)))
    }

    pub fn as_bytes(&self) -> &[u8; IMAGE_LEN] {
        &self.0
    }

    pub fn as_bytes_mut(&mut self) -> &mut [u8; IMAGE_LEN] {
        &mut self.0
    }

    fn u8_at(&self, off: usize) -> u8 {
        self.0[off]
    }
    fn u16_at(&self, off: usize) -> u16 {
        u16::from_le_bytes([self.0[off], self.0[off + 1]])
    }
    fn u32_at(&self, off: usize) -> u32 {
        u32::from_le_bytes(self.0[off..off + 4].try_into().unwrap())
    }
    fn f32_at(&self, off: usize) -> f32 {
        f32::from_bits(self.u32_at(off))
    }
    fn put_u8(&mut self, off: usize, v: u8) {
        self.0[off] = v;
    }
    fn put_u16(&mut self, off: usize, v: u16) {
        self.0[off..off + 2].copy_from_slice(&v.to_le_bytes());
    }
    fn put_u32(&mut self, off: usize, v: u32) {
        self.0[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn put_f32(&mut self, off: usize, v: f32) {
        self.put_u32(off, v.to_bits());
    }
    fn range8_at(&self, off: usize) -> Range8 {
        Range8 {
            start: self.u8_at(off),
            end: self.u8_at(off + 1),
        }
    }
    fn put_range8(&mut self, off: usize, r: Range8) {
        self.put_u8(off, r.start);
        self.put_u8(off + 1, r.end);
    }

    // --- header ---

    /// Per-slot marker; the app clears it to 0 when a slot is reset.
    pub fn slot_flag(&self, slot: usize) -> u32 {
        assert!(slot < SLOTS);
        self.u32_at(OFF_SLOT_FLAGS + slot * 4)
    }
    pub fn set_slot_flag(&mut self, slot: usize, flag: u32) {
        assert!(slot < SLOTS);
        self.put_u32(OFF_SLOT_FLAGS + slot * 4, flag);
    }

    /// Fills `slot` with a new profile: the records of `copy_from`, or the
    /// defaults. Macros start empty (their steps live outside the image). The
    /// slot marker is set, so the profile exists.
    pub fn create_profile(&mut self, slot: usize, name: &str, copy_from: Option<usize>) {
        let mode = self.gamepad_mode();
        let flag = FLAG_ENABLED;
        match copy_from {
            Some(source) => {
                for section in Section::ALL {
                    let (from, to) = (section.range(source), section.range(slot));
                    self.0.copy_within(from, to.start);
                }
            }
            None => {
                let pair = |start, end| {
                    let range = Range8 { start, end };
                    RangePair {
                        flag,
                        left: range,
                        right: range,
                    }
                };
                self.set_rumble(
                    slot,
                    Rumble {
                        flag,
                        left: 1.0,
                        right: 1.0,
                    },
                );
                self.set_sticks(slot, pair(0, 128));
                self.set_triggers(slot, pair(0, 255));
                self.set_xinput_rumble(slot, pair(1, 100));
                self.set_special(slot, Special { flag, feature: 0 });
                let mut keys = default_keys(mode);
                // As the controller leaves the factory: PR is R3, PL is L3.
                (keys[18], keys[19]) = (button::R3, button::L3);
                self.set_buttons(slot, ButtonMap { flag, keys });
                self.set_gyro(
                    slot,
                    Gyro {
                        flag: FLAG_DISABLED,
                        keys_map: 0,
                        trigger_mode: 0,
                        sensitivity: 5,
                        dead_compensate: 40,
                        mapping_type: 0,
                    },
                );
                self.set_light_dynamic(
                    slot,
                    LightDynamic {
                        flag,
                        color: 0x00ff_ffff,
                        bg_color: 0,
                    },
                );
                self.set_light_hotwheel(
                    slot,
                    LightHotwheel {
                        flag,
                        color: 0x00ff_0000,
                        bg_color: 0x00ff_a500,
                        speed: 8,
                    },
                );
                self.set_light_single(
                    slot,
                    LightSingle {
                        flag,
                        colors: [0x007e_3200; 24],
                    },
                );
            }
        }
        self.set_macros(
            slot,
            Macros {
                flag,
                total: 0,
                records: [MacroRecord::empty(mode as u8); 4],
            },
        );
        self.set_name(slot, name);
        self.set_slot_flag(slot, flag);
    }

    /// Marks the slot as cleared, as the official app's "delete" does. The
    /// records stay, unused.
    pub fn delete_profile(&mut self, slot: usize) {
        self.set_name(slot, "");
        self.set_slot_flag(slot, FLAG_DISABLED);
    }

    /// Byte range of the slot's marker.
    pub fn slot_flag_range(slot: usize) -> Range<usize> {
        assert!(slot < SLOTS);
        OFF_SLOT_FLAGS + slot * 4..OFF_SLOT_FLAGS + slot * 4 + 4
    }

    /// Whether the slot holds a profile: its marker at 0x000 is the enable
    /// flag. Cleared slots read 0 and erased ones 0xffffffff.
    pub fn slot_in_use(&self, slot: usize) -> bool {
        assert!(slot < SLOTS, "slot {slot} out of range");
        self.u32_at(slot * 4) == FLAG_ENABLED
    }

    pub fn crc_value(&self) -> u32 {
        self.u32_at(OFF_CRC)
    }

    /// Recomputes `crc_value` the way the official app does: CRC-16/MODBUS
    /// over all 1592 bytes **including the current crc field**, stored
    /// zero-extended. Whether the firmware checks it is unknown.
    pub fn update_crc(&mut self) {
        let crc = crc16(&self.0[..]);
        self.put_u32(OFF_CRC, u32::from(crc));
    }

    /// Output mode the controller was in when the image was read. The app
    /// uses 0 for its Switch layout (has a Screenshot key) and 1 for an
    /// A/B/X/Y layout with Menu; other values use a B/A/Y/X layout.
    pub fn gamepad_mode(&self) -> u16 {
        self.u16_at(OFF_MODE)
    }

    /// Active profile slot. The app reads it live before a write.
    pub fn current_slot(&self) -> u16 {
        self.u16_at(OFF_CUR_SLOT)
    }
    pub fn set_current_slot(&mut self, slot: u16) {
        self.put_u16(OFF_CUR_SLOT, slot);
    }

    // --- per slot ---

    fn base(section: Section, slot: usize) -> usize {
        section.range(slot).start
    }

    /// Profile name: UTF-16 big-endian (seen on a real controller: "Rafi" is
    /// `00 52 00 61 00 66 00 69`), ending at the first NUL. An erased slot is
    /// all 0xff and has no name.
    pub fn name(&self, slot: usize) -> String {
        let units: Vec<u16> = self.0[Section::Name.range(slot)]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| u16::from_be_bytes(b))
            .take_while(|&u| u != 0 && u != 0xffff)
            .collect();
        String::from_utf16_lossy(&units)
    }

    /// Stores `name`, cut to [`NAME_CHARS`] UTF-16 units on a character
    /// boundary, NUL padded.
    pub fn set_name(&mut self, slot: usize, name: &str) {
        let r = Section::Name.range(slot);
        self.0[r.clone()].fill(0);
        let mut offset = r.start;
        let mut used = 0;
        for c in name.chars() {
            used += c.len_utf16();
            if used > NAME_CHARS {
                break;
            }
            for unit in c.encode_utf16(&mut [0; 2]) {
                self.0[offset..offset + 2].copy_from_slice(&unit.to_be_bytes());
                offset += 2;
            }
        }
    }

    pub fn rumble(&self, slot: usize) -> Rumble {
        let o = Self::base(Section::Rumble, slot);
        Rumble {
            flag: self.u32_at(o),
            left: self.f32_at(o + 4),
            right: self.f32_at(o + 8),
        }
    }
    pub fn set_rumble(&mut self, slot: usize, v: Rumble) {
        let o = Self::base(Section::Rumble, slot);
        self.put_u32(o, v.flag);
        self.put_f32(o + 4, v.left);
        self.put_f32(o + 8, v.right);
    }

    fn pair(&self, section: Section, slot: usize) -> RangePair {
        let o = Self::base(section, slot);
        RangePair {
            flag: self.u32_at(o),
            left: self.range8_at(o + 4),
            right: self.range8_at(o + 6),
        }
    }
    fn set_pair(&mut self, section: Section, slot: usize, v: RangePair) {
        let o = Self::base(section, slot);
        self.put_u32(o, v.flag);
        self.put_range8(o + 4, v.left);
        self.put_range8(o + 6, v.right);
    }

    pub fn sticks(&self, slot: usize) -> RangePair {
        self.pair(Section::Sticks, slot)
    }
    pub fn set_sticks(&mut self, slot: usize, v: RangePair) {
        self.set_pair(Section::Sticks, slot, v);
    }
    pub fn triggers(&self, slot: usize) -> RangePair {
        self.pair(Section::Triggers, slot)
    }
    pub fn set_triggers(&mut self, slot: usize, v: RangePair) {
        self.set_pair(Section::Triggers, slot, v);
    }
    pub fn xinput_rumble(&self, slot: usize) -> RangePair {
        self.pair(Section::XinputRumble, slot)
    }
    pub fn set_xinput_rumble(&mut self, slot: usize, v: RangePair) {
        self.set_pair(Section::XinputRumble, slot, v);
    }

    pub fn special(&self, slot: usize) -> Special {
        let o = Self::base(Section::Special, slot);
        Special {
            flag: self.u32_at(o),
            feature: self.u32_at(o + 4),
        }
    }
    pub fn set_special(&mut self, slot: usize, v: Special) {
        let o = Self::base(Section::Special, slot);
        self.put_u32(o, v.flag);
        self.put_u32(o + 4, v.feature);
    }

    pub fn buttons(&self, slot: usize) -> ButtonMap {
        let o = Self::base(Section::Buttons, slot);
        ButtonMap {
            flag: self.u32_at(o),
            keys: std::array::from_fn(|i| self.u32_at(o + 4 + i * 4)),
        }
    }
    pub fn set_buttons(&mut self, slot: usize, v: ButtonMap) {
        let o = Self::base(Section::Buttons, slot);
        self.put_u32(o, v.flag);
        for (i, k) in v.keys.iter().enumerate() {
            self.put_u32(o + 4 + i * 4, *k);
        }
    }

    pub fn macros(&self, slot: usize) -> Macros {
        let o = Self::base(Section::Macros, slot);
        Macros {
            flag: self.u32_at(o),
            total: self.u8_at(o + 4),
            records: std::array::from_fn(|i| {
                let r = o + 8 + i * 52;
                MacroRecord {
                    name: self.0[r..r + NAME_LEN].try_into().unwrap(),
                    gamepad_mode: self.u8_at(r + 32),
                    special_flag: self.u8_at(r + 33),
                    max_steps: self.u16_at(r + 34),
                    offset: self.u16_at(r + 36),
                    key_map: self.u32_at(r + 40),
                    cycles: self.u32_at(r + 44),
                    interval_ms: self.u32_at(r + 48),
                }
            }),
        }
    }
    pub fn set_macros(&mut self, slot: usize, v: Macros) {
        let o = Self::base(Section::Macros, slot);
        self.put_u32(o, v.flag);
        self.put_u8(o + 4, v.total);
        for (i, m) in v.records.iter().enumerate() {
            let r = o + 8 + i * 52;
            self.0[r..r + NAME_LEN].copy_from_slice(&m.name);
            self.put_u8(r + 32, m.gamepad_mode);
            self.put_u8(r + 33, m.special_flag);
            self.put_u16(r + 34, m.max_steps);
            self.put_u16(r + 36, m.offset);
            self.put_u32(r + 40, m.key_map);
            self.put_u32(r + 44, m.cycles);
            self.put_u32(r + 48, m.interval_ms);
        }
    }

    pub fn gyro(&self, slot: usize) -> Gyro {
        let o = Self::base(Section::Gyro, slot);
        Gyro {
            flag: self.u32_at(o),
            keys_map: self.u32_at(o + 4),
            trigger_mode: self.u8_at(o + 8),
            sensitivity: self.u8_at(o + 9),
            dead_compensate: self.u8_at(o + 10),
            mapping_type: self.u8_at(o + 11),
        }
    }
    pub fn set_gyro(&mut self, slot: usize, v: Gyro) {
        let o = Self::base(Section::Gyro, slot);
        self.put_u32(o, v.flag);
        self.put_u32(o + 4, v.keys_map);
        self.put_u8(o + 8, v.trigger_mode);
        self.put_u8(o + 9, v.sensitivity);
        self.put_u8(o + 10, v.dead_compensate);
        self.put_u8(o + 11, v.mapping_type);
    }

    pub fn light_dynamic(&self, slot: usize) -> LightDynamic {
        let o = Self::base(Section::LightDynamic, slot);
        LightDynamic {
            flag: self.u32_at(o),
            color: self.u32_at(o + 4),
            bg_color: self.u32_at(o + 8),
        }
    }
    pub fn set_light_dynamic(&mut self, slot: usize, v: LightDynamic) {
        let o = Self::base(Section::LightDynamic, slot);
        self.put_u32(o, v.flag);
        self.put_u32(o + 4, v.color);
        self.put_u32(o + 8, v.bg_color);
    }

    pub fn light_hotwheel(&self, slot: usize) -> LightHotwheel {
        let o = Self::base(Section::LightHotwheel, slot);
        LightHotwheel {
            flag: self.u32_at(o),
            color: self.u32_at(o + 4),
            bg_color: self.u32_at(o + 8),
            speed: self.u8_at(o + 12),
        }
    }
    pub fn set_light_hotwheel(&mut self, slot: usize, v: LightHotwheel) {
        let o = Self::base(Section::LightHotwheel, slot);
        self.put_u32(o, v.flag);
        self.put_u32(o + 4, v.color);
        self.put_u32(o + 8, v.bg_color);
        self.put_u8(o + 12, v.speed);
    }

    pub fn light_single(&self, slot: usize) -> LightSingle {
        let o = Self::base(Section::LightSingle, slot);
        LightSingle {
            flag: self.u32_at(o),
            colors: std::array::from_fn(|i| self.u32_at(o + 4 + i * 4)),
        }
    }
    pub fn set_light_single(&mut self, slot: usize, v: LightSingle) {
        let o = Self::base(Section::LightSingle, slot);
        self.put_u32(o, v.flag);
        for (i, c) in v.colors.iter().enumerate() {
            self.put_u32(o + 4 + i * 4, *c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_tile_the_image_exactly() {
        // Header (0x14 bytes) then every section's three records, back to back.
        let mut next = 0x14;
        for s in Section::ALL {
            let r = s.range(0);
            assert_eq!(r.start, next, "{s:?} starts at {:#x}", r.start);
            next = s.range(SLOTS - 1).end;
        }
        assert_eq!(next, IMAGE_LEN);
    }

    #[test]
    fn crc16_is_modbus() {
        // Standard check value for CRC-16/MODBUS.
        assert_eq!(crc16(b"123456789"), 0x4b37);
        assert_eq!(crc16(&[]), 0xffff);
    }

    #[test]
    fn typed_setters_round_trip_and_touch_only_their_bytes() {
        let mut img = ConfigImage::from_bytes(&[0xa5; IMAGE_LEN]).unwrap();
        let before = img.clone();

        let sticks = RangePair {
            flag: FLAG_ENABLED,
            left: Range8 { start: 5, end: 120 },
            right: Range8 { start: 0, end: 128 },
        };
        img.set_sticks(1, sticks);
        assert_eq!(img.sticks(1), sticks);

        let r = Section::Sticks.range(1);
        for (i, (a, b)) in before.as_bytes().iter().zip(img.as_bytes()).enumerate() {
            if !r.contains(&i) {
                assert_eq!(a, b, "byte {i:#x} changed");
            }
        }
        assert_eq!(
            &img.as_bytes()[r.start..r.start + 4],
            &[0x11, 0x09, 0x20, 0x20]
        );
    }

    #[test]
    fn profiles_are_created_copied_and_deleted_in_their_slot_only() {
        let mut img = ConfigImage::from_bytes(&[0xff; IMAGE_LEN]).unwrap();
        img.0[OFF_MODE..OFF_MODE + 4].copy_from_slice(&[3, 0, 0, 0]);
        let erased = img.clone();
        img.create_profile(1, "Corrida", None);
        assert!(img.slot_in_use(1) && !img.slot_in_use(0));
        assert_eq!(img.name(1), "Corrida");
        assert_eq!(img.buttons(1).keys[0], button::A);
        assert_eq!(img.sticks(1).left, Range8 { start: 0, end: 128 });
        assert_eq!(img.macros(1).total, 0);
        // The other slots are untouched.
        for section in Section::ALL {
            for other in [0, 2] {
                let r = section.range(other);
                assert_eq!(img.0[r.clone()], erased.0[r], "{section:?} {other}");
            }
        }
        let mut sticks = img.sticks(1);
        sticks.left.start = 20;
        img.set_sticks(1, sticks);
        img.create_profile(2, "Cópia", Some(1));
        assert_eq!(img.sticks(2), sticks);
        assert_eq!(img.name(2), "Cópia");
        img.delete_profile(2);
        assert!(!img.slot_in_use(2) && img.slot_in_use(1));
    }

    #[test]
    fn macro_records_are_built_and_counted() {
        let mut r = MacroRecord::empty(3);
        r.set_title("Combo ção 12345678");
        assert_eq!(r.title(), "Combo ção 12345");
        assert_eq!(&r.name[..4], &[0, b'C', 0, b'o']);
        r.max_steps = 2;
        let mut all = Macros {
            flag: u32::MAX,
            total: 255,
            records: [MacroRecord {
                max_steps: u16::MAX,
                ..MacroRecord::empty(255)
            }; 4],
        };
        all.put(2, r);
        assert_eq!((all.flag, all.total), (FLAG_ENABLED, 1));
        assert_eq!(all.records[0], MacroRecord::empty(3));
        all.put(2, MacroRecord::empty(3));
        assert_eq!(all.total, 0);
    }

    #[test]
    fn buttons_and_macros_round_trip() {
        let mut img = ConfigImage::default();
        let mut keys = default_keys(1);
        keys[0] = button::B;
        keys[18] = button::A | button::B;
        let map = ButtonMap {
            flag: FLAG_ENABLED,
            keys,
        };
        img.set_buttons(2, map);
        assert_eq!(img.buttons(2), map);
        assert_eq!(img.buttons(0).keys, [0; KEYS]);

        let mut m = img.macros(0);
        m.flag = FLAG_ENABLED;
        m.total = 1;
        m.records[3].max_steps = 7;
        m.records[3].interval_ms = 16;
        m.records[3].name[..3].copy_from_slice(b"abc");
        img.set_macros(0, m);
        assert_eq!(img.macros(0), m);
    }

    #[test]
    fn name_is_cut_on_a_char_boundary() {
        let mut img = ConfigImage::default();
        img.set_name(0, "Perfil");
        assert_eq!(img.name(0), "Perfil");
        let long = "ç".repeat(20); // 40 bytes
        img.set_name(1, &long);
        assert_eq!(img.name(1), "ç".repeat(15));
        // The bytes a real controller holds.
        img.set_name(0, "Rafi");
        let r = Section::Name.range(0);
        assert_eq!(&img.as_bytes()[r.start..r.start + 10], b"\0R\0a\0f\0i\0\0");
        assert_eq!(img.name(0), "Rafi");
        // A character outside the BMP is never cut in half.
        img.set_name(0, &("a".repeat(14) + "🎮"));
        assert_eq!(img.name(0), "a".repeat(14));
        assert_eq!(img.name(2), "");
    }

    #[test]
    fn header_fields() {
        let mut bytes = [0u8; IMAGE_LEN];
        bytes[0x10] = 1;
        bytes[0x12] = 2;
        let mut img = ConfigImage::from_bytes(&bytes).unwrap();
        assert_eq!(img.gamepad_mode(), 1);
        assert_eq!(img.current_slot(), 2);
        img.update_crc();
        let expected = crc16(&bytes);
        assert_eq!(img.crc_value(), u32::from(expected));
        assert!(ConfigImage::from_bytes(&bytes[1..]).is_none());
    }

    #[test]
    fn describes_button_codes() {
        assert_eq!(button::describe(button::A).as_deref(), Some("A"));
        assert_eq!(
            button::describe(button::A | button::B).as_deref(),
            Some("B+A")
        );
        assert_eq!(button::describe(button::RS_UP).as_deref(), Some("RS-Up"));
        assert_eq!(button::describe(0), None);
    }

    #[test]
    fn slot_marker_tells_if_a_profile_is_there() {
        let mut bytes = [0xffu8; IMAGE_LEN];
        bytes[0..4].copy_from_slice(&FLAG_ENABLED.to_le_bytes());
        bytes[8..12].copy_from_slice(&0u32.to_le_bytes());
        let img = ConfigImage::from_bytes(&bytes).unwrap();
        assert!(img.slot_in_use(0));
        assert!(!img.slot_in_use(1), "erased");
        assert!(!img.slot_in_use(2), "cleared");
    }
}
