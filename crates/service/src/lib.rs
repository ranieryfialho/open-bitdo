//! Application layer: combines the HID adapter and the protocols into the
//! workflows the CLI and the GUI both use. Front-ends never touch HID directly.

use std::collections::BTreeMap;
use std::path::Path;

use o8_core::{BatteryStatus, Connection, DeviceInfo, Error, Model, Result};
use o8_hid::HidBackend;
pub use o8_protocol::ultimate2::config::{Verdict, WriteReport};
pub use o8_protocol::ultimate2::image::{self as u2_image, ConfigImage};
pub use o8_protocol::ultimate2::macros::{self, MacroStep};

/// A macro as the app edits it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Macro {
    pub name: String,
    /// Bit of the physical button that plays it.
    pub trigger: u32,
    /// Times to play; `u32::MAX` repeats until pressed again (the official
    /// app's loop mode).
    pub cycles: u32,
    pub interval_ms: u32,
    pub steps: Vec<MacroStep>,
}

/// The two sections that hold a left/right pair of ranges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeSection {
    /// 0..=128.
    Sticks,
    /// 0..=255.
    Triggers,
}

impl RangeSection {
    pub fn section(self) -> u2_image::Section {
        match self {
            RangeSection::Sticks => u2_image::Section::Sticks,
            RangeSection::Triggers => u2_image::Section::Triggers,
        }
    }

    pub fn get(self, img: &ConfigImage, slot: usize) -> u2_image::RangePair {
        match self {
            RangeSection::Sticks => img.sticks(slot),
            RangeSection::Triggers => img.triggers(slot),
        }
    }

    pub fn set(self, img: &mut ConfigImage, slot: usize, pair: u2_image::RangePair) {
        match self {
            RangeSection::Sticks => img.set_sticks(slot, pair),
            RangeSection::Triggers => img.set_triggers(slot, pair),
        }
    }
}

/// Light modes of the Ultimate 2, as the official app numbers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightMode {
    Dynamic = 2,
    Hotwheel = 3,
    /// 24 colours, 12 per stick ring.
    Custom = 4,
    Off = 5,
}

/// What to do to the ranges of a slot.
pub enum RangeChange {
    /// Set the given ranges (the other side stays as it is) and mark the section as customised.
    Set {
        left: Option<u2_image::Range8>,
        right: Option<u2_image::Range8>,
    },
    /// Copy the record from another image (undo with a backup file).
    FromImage(Box<ConfigImage>),
}

/// Where a battery reading came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatterySource {
    /// Vendor command sent to the controller.
    Controller,
    /// Kernel `power_supply` entry.
    Kernel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatteryReport {
    Known {
        status: BatteryStatus,
        source: BatterySource,
    },
    /// The device node cannot be opened: the udev rule is missing.
    NoPermission {
        path: String,
    },
    Unavailable {
        reason: String,
    },
}

/// Started with B held, or over Bluetooth, the Ultimate 2 (0x6012) is only a
/// gamepad: it has no configuration channel, and must not be sent one.
fn gamepad_only(d: &DeviceInfo) -> bool {
    d.product_id == 0x6012 && d.usage_page < 0xff00
}

/// One physical controller, grouping its HID interfaces.
#[derive(Debug, Clone)]
pub struct ControllerSnapshot {
    pub name: String,
    pub model: Model,
    pub model_confirmed: bool,
    pub connection: Connection,
    pub interfaces: Vec<DeviceInfo>,
    pub battery: BatteryReport,
}

pub struct Manager {
    hid: HidBackend,
}

impl Manager {
    pub fn new() -> Result<Self> {
        Ok(Self {
            hid: HidBackend::new()?,
        })
    }

    /// Raw interface list, one entry per HID interface.
    pub fn interfaces(&mut self) -> Result<Vec<DeviceInfo>> {
        self.hid.list()
    }

    /// Connected controllers with their current battery state.
    pub fn controllers(&mut self) -> Result<Vec<ControllerSnapshot>> {
        let mut groups: BTreeMap<String, Vec<DeviceInfo>> = BTreeMap::new();
        let mut devices = self.hid.list()?;
        // With the controller on the cable, its receiver stays listed as
        // 0x6013 (no controller on it): it is not a second controller.
        let wired = devices
            .iter()
            .any(|d| d.model == Model::Ultimate2 && d.product_id != 0x6013);
        devices.retain(|d| !(wired && d.product_id == 0x6013));
        for dev in devices {
            let key = format!("{:?}", dev.physical_key());
            groups.entry(key).or_default().push(dev);
        }
        Ok(groups
            .into_values()
            .map(|ifaces| self.snapshot(ifaces))
            .collect())
    }

    fn snapshot(&self, mut interfaces: Vec<DeviceInfo>) -> ControllerSnapshot {
        // Vendor-defined usage pages (0xFF00..) are where configuration commands go.
        interfaces.sort_by_key(|d| (d.usage_page < 0xff00, d.interface_number));
        let primary = &interfaces[0];
        ControllerSnapshot {
            name: primary.display_name(),
            model: primary.model,
            model_confirmed: primary.model_confirmed,
            connection: primary.connection,
            battery: self.battery(&interfaces),
            interfaces,
        }
    }

    /// Diagnostic: sends the derived Ultimate 2 battery query on every
    /// interface of every 8BitDo device and returns the raw replies.
    /// Used to confirm the protocol on hardware; does not change settings.
    pub fn probe_battery_raw(
        &mut self,
    ) -> Result<Vec<(DeviceInfo, Result<[u8; o8_protocol::ultimate2::REPLY_LEN]>)>> {
        use o8_protocol::ultimate2::{Ultimate2, cmd};
        Ok(self
            .hid
            .list()?
            .into_iter()
            .filter(|dev| !gamepad_only(dev))
            .map(|dev| {
                let reply = self
                    .hid
                    .open(&dev)
                    .and_then(|mut t| Ultimate2::query(&mut t, cmd::BATTERY));
                (dev, reply)
            })
            .collect())
    }

    /// Diagnostic: tries the derived Ultimate 2 configuration read on every
    /// 8BitDo interface. Interfaces that do not answer the (short) current-slot
    /// query are skipped before the full read. Read-only.
    pub fn probe_config(&mut self) -> Result<Vec<(DeviceInfo, Result<ConfigImage>)>> {
        use o8_protocol::ultimate2::config::{Framing, Session};
        Ok(self
            .hid
            .list()?
            .into_iter()
            .filter(|dev| !gamepad_only(dev))
            .map(|dev| {
                let image = self.hid.open(&dev).and_then(|mut t| {
                    // Diagnostic override for unconfirmed PIDs (TODO 2.3).
                    let framing = match std::env::var("O8_FRAMING").as_deref() {
                        Ok("direct") => Framing::Direct,
                        Ok("legacy") => Framing::Legacy,
                        _ => Framing::for_pid(dev.product_id),
                    };
                    let mut session = Session::new(&mut t, framing);
                    session.current_slot()?;
                    session.read_image()
                });
                (dev, image)
            })
            .collect())
    }

    /// Runs `f` on the first interface that answers the configuration query.
    /// The vendor channel (usage page 0xff00+) goes first, so the common case
    /// does not wait for the timeouts of the standard HID interfaces. `f` runs
    /// once, on that interface only.
    fn with_session<T>(
        &mut self,
        f: impl FnOnce(&mut o8_protocol::ultimate2::config::Session<'_>) -> Result<T>,
    ) -> Result<T> {
        use o8_protocol::ultimate2::config::{Framing, Session};
        let mut devices = self.hid.list()?;
        if devices.iter().any(gamepad_only) {
            // A receiver left without a controller (0x6013) is no help here.
            devices.retain(|d| !gamepad_only(d) && d.product_id != 0x6013);
            if devices.is_empty() {
                return Err(Error::GamepadOnly);
            }
        }
        // Stable sort: vendor-defined pages first, then the rest as listed.
        devices.sort_by_key(|d| d.usage_page < 0xff00);
        let mut tried = std::collections::BTreeSet::new();
        let mut last = Error::Disconnected;
        let mut f = Some(f);
        for dev in devices {
            if !tried.insert(dev.path.clone()) {
                continue;
            }
            let framing = match std::env::var("O8_FRAMING").as_deref() {
                Ok("direct") => Framing::Direct,
                Ok("legacy") => Framing::Legacy,
                _ => Framing::for_pid(dev.product_id),
            };
            let mut transport = match self.hid.open(&dev) {
                Ok(t) => t,
                Err(e) => {
                    last = e;
                    continue;
                }
            };
            let mut session = Session::new(&mut transport, framing);
            match session.current_slot() {
                Ok(_) => return (f.take().expect("runs once"))(&mut session),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// Reads the profiles from the controller. Read-only.
    pub fn read_config(&mut self) -> Result<ConfigImage> {
        self.with_session(|s| s.read_image())
    }

    /// Changes the stick or trigger ranges of one slot, and nothing else.
    ///
    /// Order: read the image, work out the edit, call `confirm(before, edited)`
    /// (return false to stop), save the whole image read before to `backup`
    /// (refuses to overwrite a file), write only that record, read
    /// everything back and compare. A write that does not read back as sent is
    /// undone. `Ok(None)`: nothing to change, or `confirm` said no.
    pub fn write_ranges(
        &mut self,
        slot: usize,
        kind: RangeSection,
        change: RangeChange,
        backup: &Path,
        confirm: impl FnOnce(&ConfigImage, &ConfigImage) -> bool,
    ) -> Result<Option<WriteReport>> {
        use u2_image::{FLAG_ENABLED, RangePair};
        // An empty slot is all 0xff: changing one side would leave the other
        // out of range. Undo (`FromImage`) is still allowed.
        let needs_profile = matches!(change, RangeChange::Set { .. });
        self.write_record(
            slot,
            kind.section(),
            needs_profile,
            backup,
            |before, edited| {
                let now = kind.get(before, slot);
                let wanted = match change {
                    RangeChange::Set { left, right } => RangePair {
                        flag: FLAG_ENABLED,
                        left: left.unwrap_or(now.left),
                        right: right.unwrap_or(now.right),
                    },
                    RangeChange::FromImage(other) => kind.get(&other, slot),
                };
                kind.set(edited, slot, wanted);
            },
            confirm,
        )
    }

    /// Writes the button table of one slot (its 92-byte record only), with the
    /// same backup, read-back and undo as [`Manager::write_ranges`].
    pub fn write_buttons(
        &mut self,
        slot: usize,
        map: u2_image::ButtonMap,
        backup: &Path,
        confirm: impl FnOnce(&ConfigImage, &ConfigImage) -> bool,
    ) -> Result<Option<WriteReport>> {
        self.write_record(
            slot,
            u2_image::Section::Buttons,
            true,
            backup,
            |_, edited| edited.set_buttons(slot, map),
            confirm,
        )
    }

    /// Writes the motor strength of one slot (its 12-byte record only), with the
    /// same backup, read-back and undo as [`Manager::write_ranges`].
    pub fn write_rumble(
        &mut self,
        slot: usize,
        rumble: u2_image::Rumble,
        backup: &Path,
        confirm: impl FnOnce(&ConfigImage, &ConfigImage) -> bool,
    ) -> Result<Option<WriteReport>> {
        self.write_record(
            slot,
            u2_image::Section::Rumble,
            true,
            backup,
            |_, edited| edited.set_rumble(slot, rumble),
            confirm,
        )
    }

    /// Writes the profile name of one slot (its 32-byte record only), with the
    /// same backup, read-back and undo as [`Manager::write_ranges`].
    pub fn write_name(
        &mut self,
        slot: usize,
        name: &str,
        backup: &Path,
        confirm: impl FnOnce(&ConfigImage, &ConfigImage) -> bool,
    ) -> Result<Option<WriteReport>> {
        self.write_record(
            slot,
            u2_image::Section::Name,
            true,
            backup,
            |_, edited| edited.set_name(slot, name),
            confirm,
        )
    }

    /// The first `len` bytes of a macro's step memory. Read-only.
    pub fn read_macro(&mut self, mode: u8, slot: u8, index: usize, len: usize) -> Result<Vec<u8>> {
        self.with_session(|s| s.read_macro(mode, slot, index, len))
    }

    /// Replaces a macro's steps with `data` (empty: just erases it). The old
    /// area is saved to `backup` first, the whole area is read back after,
    /// and the old bytes are put back if it does not match.
    pub fn write_macro(
        &mut self,
        mode: u8,
        slot: u8,
        index: usize,
        data: &[u8],
        backup: &Path,
    ) -> Result<()> {
        if usize::from(slot) >= u2_image::SLOTS || index >= macros::PER_PROFILE {
            return Err(Error::Protocol(format!(
                "there is no macro {index} in slot {slot}"
            )));
        }
        if data.len() > macros::MAX_STEPS * macros::STEP_LEN {
            return Err(Error::Protocol(format!(
                "a macro holds at most {} steps",
                macros::MAX_STEPS
            )));
        }
        self.with_session(|s| {
            let before = s.read_macro(mode, slot, index, macros::AREA_LEN)?;
            if let Some(dir) = backup.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(backup)?;
            std::io::Write::write_all(&mut file, &before)?;
            file.sync_all()?;

            let mut put = |bytes: &[u8]| -> Result<bool> {
                s.erase_macro(mode, slot, index)?;
                if !bytes.is_empty() {
                    s.write_macro(mode, slot, index, bytes)?;
                }
                let mut wanted = bytes.to_vec();
                wanted.resize(macros::AREA_LEN, 0xff);
                Ok(s.read_macro(mode, slot, index, macros::AREA_LEN)? == wanted)
            };
            let failure = match put(data) {
                Ok(true) => return Ok(()),
                Ok(false) => "the macro reads back different".to_owned(),
                Err(e) => e.to_string(),
            };
            let used = before.iter().rposition(|&b| b != 0xff).map_or(0, |i| i + 1);
            let restored = matches!(put(&before[..used]), Ok(true));
            Err(Error::Protocol(format!(
                "{failure}; {}",
                if restored {
                    "the old content was put back".to_owned()
                } else {
                    format!("restore it from {}", backup.display())
                }
            )))
        })
    }

    /// The four macros of a profile, read from the controller.
    pub fn read_macros(&mut self, slot: usize) -> Result<[Option<Macro>; macros::PER_PROFILE]> {
        if slot >= u2_image::SLOTS {
            return Err(Error::Protocol(format!("slot {slot} does not exist")));
        }
        self.with_session(|s| {
            let img = s.read_image()?;
            let mut out: [Option<Macro>; macros::PER_PROFILE] = Default::default();
            let all = img.macros(slot);
            if !img.slot_in_use(slot) || all.flag != u2_image::FLAG_ENABLED {
                return Ok(out);
            }
            for (i, record) in all.records.iter().enumerate() {
                if !record.in_use() {
                    continue;
                }
                let len = usize::from(record.max_steps) * macros::STEP_LEN;
                let bytes = s.read_macro(img.gamepad_mode() as u8, slot as u8, i, len)?;
                out[i] = Some(Macro {
                    name: record.title(),
                    trigger: record.key_map,
                    cycles: record.cycles,
                    interval_ms: record.interval_ms,
                    steps: macros::decode_steps(&bytes),
                });
            }
            Ok(out)
        })
    }

    /// Stores a macro, or removes it (`None`). Steps go to the macro memory
    /// and then the record into the configuration; when removing, the record
    /// goes first. Backups of both are written to `backup_dir`.
    pub fn save_macro(
        &mut self,
        slot: usize,
        index: usize,
        new: Option<&Macro>,
        backup_dir: &Path,
    ) -> Result<()> {
        if let Some(m) = new
            && (m.trigger == 0 || m.steps.is_empty() || m.steps.len() > macros::MAX_STEPS)
        {
            return Err(Error::Protocol(
                "a macro needs a trigger button and 1 to 200 steps".into(),
            ));
        }
        let img = self.read_config()?;
        if slot >= u2_image::SLOTS || !img.slot_in_use(slot) {
            return Err(Error::Protocol(format!(
                "slot {slot} is empty; there is no profile to change"
            )));
        }
        let mode = img.gamepad_mode() as u8;
        let mut record = u2_image::MacroRecord::empty(mode);
        if let Some(m) = new {
            record.set_title(&m.name);
            record.max_steps = m.steps.len() as u16;
            record.key_map = m.trigger;
            record.cycles = m.cycles;
            record.interval_ms = m.interval_ms;
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let steps_backup = backup_dir.join(format!("antes-macro-{slot}-{index}-{stamp}.bin"));
        let record_backup = backup_dir.join(format!("antes-macros-{slot}-{stamp}.bin"));
        let data = new.map_or_else(Vec::new, |m| macros::encode_steps(&m.steps));
        if new.is_some() {
            self.write_macro(mode, slot as u8, index, &data, &steps_backup)?;
        }
        let report = self.write_record(
            slot,
            u2_image::Section::Macros,
            true,
            &record_backup,
            |_, edited| {
                let mut all = edited.macros(slot);
                all.put(index, record);
                edited.set_macros(slot, all);
            },
            |_, _| true,
        )?;
        if let Some(report) = report
            && !matches!(report.verdict, Verdict::Verified { .. })
        {
            return Err(Error::Protocol(format!(
                "the macro record did not verify; image saved in {}",
                record_backup.display()
            )));
        }
        if new.is_none() {
            self.write_macro(mode, slot as u8, index, &data, &steps_backup)?;
        }
        Ok(())
    }

    /// Creates a profile in an empty slot, with the settings and macros of
    /// `copy_from` or the defaults. Returns the image read back.
    pub fn create_profile(
        &mut self,
        slot: usize,
        name: &str,
        copy_from: Option<usize>,
        backup_dir: &Path,
    ) -> Result<ConfigImage> {
        let source_macros = match copy_from {
            Some(source) => self.read_macros(source)?,
            None => Default::default(),
        };
        self.change_slot(slot, backup_dir, |before, edited| {
            if before.slot_in_use(slot) {
                return Err(format!("slot {slot} already has a profile"));
            }
            if let Some(source) = copy_from
                && !before.slot_in_use(source)
            {
                return Err(format!("slot {source} is empty; nothing to copy"));
            }
            edited.create_profile(slot, name, copy_from);
            // The marker last: a failure on the way leaves the slot empty.
            let mut ranges: Vec<_> = u2_image::Section::ALL
                .into_iter()
                .map(|s| s.range(slot))
                .collect();
            ranges.push(ConfigImage::slot_flag_range(slot));
            Ok(ranges)
        })?;
        for (index, m) in source_macros.iter().enumerate() {
            if let Some(m) = m {
                self.save_macro(slot, index, Some(m), backup_dir)?;
            }
        }
        self.read_config()
    }

    /// Deletes a profile. The one in use cannot be deleted.
    pub fn delete_profile(&mut self, slot: usize, backup_dir: &Path) -> Result<ConfigImage> {
        self.change_slot(slot, backup_dir, |before, edited| {
            if !before.slot_in_use(slot) {
                return Err(format!("slot {slot} is already empty"));
            }
            if usize::from(before.current_slot()) == slot {
                return Err(format!("slot {slot} is the one in use"));
            }
            edited.delete_profile(slot);
            // The marker first: from then on the slot is empty.
            Ok(vec![
                ConfigImage::slot_flag_range(slot),
                u2_image::Section::Name.range(slot),
            ])
        })?;
        self.read_config()
    }

    /// Reads, lets `edit` change a copy and name the ranges to write, saves
    /// a backup, then writes and checks them.
    fn change_slot(
        &mut self,
        slot: usize,
        backup_dir: &Path,
        edit: impl FnOnce(
            &ConfigImage,
            &mut ConfigImage,
        ) -> std::result::Result<Vec<std::ops::Range<usize>>, String>,
    ) -> Result<()> {
        if slot >= u2_image::SLOTS {
            return Err(Error::Protocol(format!("slot {slot} does not exist")));
        }
        self.with_session(|session| {
            let before = session.read_image()?;
            let mut edited = before.clone();
            let ranges = edit(&before, &mut edited).map_err(Error::Protocol)?;
            std::fs::create_dir_all(backup_dir)?;
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            let path = backup_dir.join(format!("antes-perfil-{slot}-{stamp}.bin"));
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)?;
            std::io::Write::write_all(&mut file, before.as_bytes())?;
            file.sync_all()?;
            session.write_verified(&before, &edited, &ranges)
        })
    }

    /// Which light mode the controller is in (see [`LightMode`]). Read-only.
    pub fn read_theme(&mut self) -> Result<u8> {
        self.with_session(|s| s.read_theme())
    }

    /// Changes the light mode, reading it back to check.
    pub fn write_theme(&mut self, mode: LightMode) -> Result<()> {
        self.with_session(|s| {
            s.write_theme(mode as u8)?;
            let now = s.read_theme()?;
            if now == mode as u8 {
                Ok(())
            } else {
                Err(Error::Protocol(format!(
                    "light mode is {now} after writing {}",
                    mode as u8
                )))
            }
        })
    }

    /// Copies one section record of `slot` from `source` to the controller
    /// (only that record), with backup, read-back and undo.
    pub fn write_record_from(
        &mut self,
        slot: usize,
        section: u2_image::Section,
        source: &ConfigImage,
        backup: &Path,
        confirm: impl FnOnce(&ConfigImage, &ConfigImage) -> bool,
    ) -> Result<Option<WriteReport>> {
        self.write_record(
            slot,
            section,
            true,
            backup,
            |_, edited| {
                let range = section.range(slot);
                edited.as_bytes_mut()[range.clone()].copy_from_slice(&source.as_bytes()[range]);
            },
            confirm,
        )
    }

    /// The one write path: read, apply `edit` to a copy, confirm, back up,
    /// send only `section`'s record, verify. `Ok(None)`: nothing to change or
    /// not confirmed.
    fn write_record(
        &mut self,
        slot: usize,
        section: u2_image::Section,
        needs_profile: bool,
        backup: &Path,
        edit: impl FnOnce(&ConfigImage, &mut ConfigImage),
        confirm: impl FnOnce(&ConfigImage, &ConfigImage) -> bool,
    ) -> Result<Option<WriteReport>> {
        if slot >= u2_image::SLOTS {
            return Err(Error::Protocol(format!("slot {slot} does not exist")));
        }
        self.with_session(|session| {
            let before = session.read_image()?;
            if needs_profile && !before.slot_in_use(slot) {
                return Err(Error::Protocol(format!(
                    "slot {slot} is empty; there is no profile to change"
                )));
            }
            let mut edited = before.clone();
            edit(&before, &mut edited);
            let range = section.range(slot);
            if edited.as_bytes()[range.clone()] == before.as_bytes()[range] {
                return Ok(None);
            }
            if !confirm(&before, &edited) {
                return Ok(None);
            }
            if let Some(dir) = backup.parent() {
                std::fs::create_dir_all(dir)?;
            }
            // create_new: an existing backup is never overwritten.
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(backup)?;
            std::io::Write::write_all(&mut file, before.as_bytes())?;
            file.sync_all()?;
            session
                .write_section(&before, &edited, section, slot)
                .map(Some)
        })
    }

    /// The Ultimate 2 tells its battery in the version reply on the
    /// configuration channel, or, in D-input mode, in every input report.
    fn ultimate2_battery(&self, dev: &DeviceInfo) -> Option<BatteryStatus> {
        use o8_core::Transport;
        use o8_protocol::ultimate2::config::{Framing, Session};
        let mut transport = self.hid.open(dev).ok()?;
        let byte = if dev.usage_page >= 0xff00 {
            Session::new(&mut transport, Framing::for_pid(dev.product_id))
                .battery_byte()
                .ok()?
        } else if dev.product_id == 0x6012 {
            let mut report = [0u8; 64];
            let n = transport.read_timeout(&mut report, 200).ok()?;
            (n > 14 && report[0] == 1).then(|| report[14])?
        } else {
            return None;
        };
        // A zero would mean an empty battery on a controller that answers.
        (byte != 0).then(|| BatteryStatus::from_byte(byte))
    }

    /// Vendor protocol first (most precise), then the kernel's view.
    fn battery(&self, interfaces: &[DeviceInfo]) -> BatteryReport {
        let primary = &interfaces[0];
        if primary.model == Model::Ultimate2
            && let Some(status) = interfaces.iter().find_map(|d| self.ultimate2_battery(d))
        {
            return BatteryReport::Known {
                status,
                source: BatterySource::Controller,
            };
        }
        let mut reason = match o8_protocol::for_model(primary.model) {
            Some(proto) => match self
                .hid
                .open(primary)
                .and_then(|mut t| proto.battery(&mut t))
            {
                Ok(status) => {
                    return BatteryReport::Known {
                        status,
                        source: BatterySource::Controller,
                    };
                }
                Err(Error::Permission { path }) => return BatteryReport::NoPermission { path },
                Err(e) => e.to_string(),
            },
            None => "model not supported yet".to_owned(),
        };
        if let Some(status) = interfaces
            .iter()
            .find_map(|d| o8_hid::kernel_battery(&d.path))
        {
            return BatteryReport::Known {
                status,
                source: BatterySource::Kernel,
            };
        }
        reason.push_str("; the kernel exposes no battery for this connection");
        BatteryReport::Unavailable { reason }
    }
}
