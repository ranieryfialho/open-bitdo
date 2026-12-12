//! Profile editor: loads a saved configuration image, edits one slot at a
//! time and writes the file back. The controller is read (`sync`) and, for the
//! button table and stick/trigger ranges, written as soon as they change, as the
//! official app does (`init_writing`).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use o8_service::u2_image::{self, ButtonMap, FLAG_ENABLED, Range8, RangePair, Rumble, button};
use o8_service::{ConfigImage, LightMode, RangeChange, RangeSection, Verdict, u2_image::SLOTS};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};

use crate::live::Snapshot;
use crate::watch::{self, Watcher};
use crate::{AppWindow, ButtonRow, SlotCard, SlotForm};

/// Applies a live input snapshot: lights the physical buttons and moves the sticks.
pub fn apply_live(ui: &AppWindow, snap: Snapshot) {
    let lit: Vec<bool> = (0..u2_image::KEYS)
        .map(|i| snap.rows >> i & 1 == 1)
        .collect();
    ui.set_live(ModelRc::new(VecModel::from(lit)));
    ui.set_live_sticks(ModelRc::new(VecModel::from(vec![
        snap.left.0,
        snap.left.1,
        snap.right.0,
        snap.right.1,
    ])));
    ui.set_live_triggers(ModelRc::new(VecModel::from(vec![
        snap.triggers.0,
        snap.triggers.1,
    ])));
    let (left, right) = if ui.get_page() == 6 {
        snap.triggers
    } else {
        (0.0, 0.0)
    };
    ui.invoke_vibration_hold(left, right);
}

/// What a button slot can be set to. Index 0 of the list shown in the UI.
const CHOICES: &[(u32, &str)] = &[
    (button::NONE, "Nenhum"),
    (button::A, "A"),
    (button::B, "B"),
    (button::X, "X"),
    (button::Y, "Y"),
    (button::L1, "L1"),
    (button::R1, "R1"),
    (button::L2, "L2"),
    (button::R2, "R2"),
    (button::L3, "L3"),
    (button::R3, "R3"),
    (button::SELECT, "Select"),
    (button::START, "Start"),
    (button::UP, "Cima"),
    (button::DOWN, "Baixo"),
    (button::LEFT, "Esquerda"),
    (button::RIGHT, "Direita"),
    (button::HOME, "Home"),
    (button::MENU, "Menu"),
    (button::SCREENSHOT, "Captura"),
    (button::TURBO_SINGLE, "Turbo"),
    (button::TURBO_AUTO, "Turbo auto"),
];

const DEFAULT_STICK: Range8 = Range8 { start: 0, end: 128 };
const DEFAULT_TRIGGER: Range8 = Range8 { start: 0, end: 255 };

#[derive(Default)]
struct State {
    image: Option<ConfigImage>,
    path: Option<PathBuf>,
    slot: usize,
    /// Last image known to be in the controller (from a read or a checked write).
    controller: Option<ConfigImage>,
    /// What the controller held when the app first read it.
    baseline: Option<ConfigImage>,
    /// Writes waiting for the current one (or a synchronisation) to end.
    queue: VecDeque<Job>,
    /// LEDs picked on the custom light page.
    leds: [bool; 24],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Job {
    slot: usize,
    kind: Kind,
    /// Put the baseline back instead of writing what is on screen.
    revert: bool,
}

/// The records the app writes to the controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Sticks,
    Triggers,
    Buttons,
    Vibration,
    Name,
    LightDynamic,
    LightHotwheel,
    LightSingle,
    Motion,
}

impl Kind {
    fn from_name(name: &str) -> Self {
        match name {
            "triggers" => Kind::Triggers,
            "buttons" => Kind::Buttons,
            "vibration" => Kind::Vibration,
            "name" => Kind::Name,
            "light-dynamic" => Kind::LightDynamic,
            "light-hotwheel" => Kind::LightHotwheel,
            "light-single" => Kind::LightSingle,
            "motion" => Kind::Motion,
            _ => Kind::Sticks,
        }
    }

    fn section(self) -> u2_image::Section {
        match self {
            Kind::Sticks => u2_image::Section::Sticks,
            Kind::Triggers => u2_image::Section::Triggers,
            Kind::Buttons => u2_image::Section::Buttons,
            Kind::Vibration => u2_image::Section::Rumble,
            Kind::Name => u2_image::Section::Name,
            Kind::LightDynamic => u2_image::Section::LightDynamic,
            Kind::LightHotwheel => u2_image::Section::LightHotwheel,
            Kind::LightSingle => u2_image::Section::LightSingle,
            Kind::Motion => u2_image::Section::Gyro,
        }
    }

    fn file_name(self) -> &'static str {
        match self {
            Kind::Sticks => "sticks",
            Kind::Triggers => "gatilhos",
            Kind::Buttons => "botoes",
            Kind::Vibration => "vibracao",
            Kind::Name => "nome",
            Kind::LightDynamic => "luz-dinamica",
            Kind::LightHotwheel => "luz-hotwheel",
            Kind::LightSingle => "luz-personalizada",
            Kind::Motion => "movimento",
        }
    }

    /// Copies this record of `slot` from one image into another.
    fn copy(self, from: &ConfigImage, to: &mut ConfigImage, slot: usize) {
        let range = self.section().range(slot);
        to.as_bytes_mut()[range.clone()].copy_from_slice(&from.as_bytes()[range]);
    }
}

const LIGHT_KINDS: [Kind; 3] = [Kind::LightDynamic, Kind::LightHotwheel, Kind::LightSingle];

/// Every record the app writes by itself.
const KINDS: [Kind; 9] = [
    Kind::Sticks,
    Kind::Triggers,
    Kind::Buttons,
    Kind::Vibration,
    Kind::Name,
    Kind::LightDynamic,
    Kind::LightHotwheel,
    Kind::LightSingle,
    Kind::Motion,
];

/// Light colours are stored as 0x00RRGGBB.
fn to_color(v: u32) -> slint::Color {
    let [_, r, g, b] = v.to_be_bytes();
    slint::Color::from_rgb_u8(r, g, b)
}

fn from_color(c: slint::Color) -> u32 {
    u32::from_be_bytes([0, c.red(), c.green(), c.blue()])
}

fn parse_hex(text: &str) -> Option<u32> {
    let digits = text.trim().trim_start_matches('#');
    (digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| u32::from_str_radix(digits, 16).ok())
        .flatten()
}

/// The controller has no brightness field: as in the official app, intensity
/// is how bright the stored colour is. 100 % has a full channel, 0 % is black.
fn light_level(color: u32) -> u32 {
    let [_, r, g, b] = color.to_be_bytes();
    (u32::from(r.max(g).max(b)) * 100 + 127) / 255
}

/// The same hue at another intensity. Black has no hue and stays black.
fn with_level(color: u32, percent: u32) -> u32 {
    let [_, r, g, b] = color.to_be_bytes();
    let max = u32::from(r.max(g).max(b));
    if max == 0 {
        return color;
    }
    let to = percent.min(100) * 255;
    let [r, g, b] = [r, g, b].map(|c| ((u32::from(c) * to + max * 50) / (max * 100)) as u8);
    u32::from_be_bytes([0, r, g, b])
}

/// The colour the intensity slider speaks for: the chosen one of the two, or
/// the first picked LED (the first LED with light when none is picked).
fn shown_color(img: &ConfigImage, slot: usize, mode: i32, leds: &[bool; 24], rest: bool) -> u32 {
    match mode {
        2 => {
            let v = img.light_dynamic(slot);
            if rest { v.bg_color } else { v.color }
        }
        3 => {
            let v = img.light_hotwheel(slot);
            if rest { v.bg_color } else { v.color }
        }
        4 => {
            let colors = img.light_single(slot).colors;
            let picked = leds.iter().position(|&on| on);
            match picked {
                Some(i) => colors[i],
                None => colors.into_iter().find(|&c| c != 0).unwrap_or(0),
            }
        }
        _ => 0,
    }
}

/// Changes the intensity and keeps the hue; returns the record to write.
fn apply_level(
    img: &mut ConfigImage,
    slot: usize,
    mode: i32,
    leds: &[bool; 24],
    rest: bool,
    percent: u32,
) -> Option<&'static str> {
    const WHITE: u32 = 0x00ff_ffff;
    if mode != 4 {
        let color = match shown_color(img, slot, mode, leds, rest) {
            0 => WHITE,
            color => color,
        };
        return apply_color(img, slot, mode, leds, with_level(color, percent), rest);
    }
    let mut v = img.light_single(slot);
    v.flag = FLAG_ENABLED;
    let all = !leds.contains(&true);
    let picked = |i: usize| all || leds[i];
    // Turned off LEDs stay off next to lit ones; if all are off, light them.
    let dark = v
        .colors
        .iter()
        .enumerate()
        .all(|(i, &c)| !picked(i) || c == 0);
    for (i, c) in v.colors.iter_mut().enumerate() {
        if picked(i) {
            *c = with_level(if dark { WHITE } else { *c }, percent);
        }
    }
    img.set_light_single(slot, v);
    Some("light-single")
}

/// Which of the two colours to start editing: the lit one, so "go dark on
/// press" opens on the background.
fn focus_lit_color(ui: &AppWindow, img: &ConfigImage, slot: usize) {
    let v = img.light_dynamic(slot);
    if ui.get_light_mode() == 2 && (v.color != 0 || v.bg_color != 0) {
        ui.set_light_target(i32::from(v.color == 0));
    }
}

/// The dynamic theme has two colours: the one shown in response to input and
/// the one at rest (the official app's "Tracing RGB" and "Background RGB").
/// Black is off, so one of them black gives "light up" or "go dark" on press.
/// Returns (response, rest), keeping whichever colour was in use.
fn press_colors(color: u32, bg: u32, light_on_press: bool) -> (u32, u32) {
    let lit = [color, bg]
        .into_iter()
        .find(|&c| c != 0)
        .unwrap_or(0x00ff_ffff);
    if light_on_press { (lit, 0) } else { (0, lit) }
}

/// Fills the lights page from the shown slot.
fn show_lights(ui: &AppWindow, st: &State) {
    let Some(img) = &st.image else { return };
    let hotwheel = img.light_hotwheel(st.slot);
    let dynamic = img.light_dynamic(st.slot);
    let (color, bg) = if ui.get_light_mode() == 3 {
        (hotwheel.color, hotwheel.bg_color)
    } else {
        (dynamic.color, dynamic.bg_color)
    };
    ui.set_light_color(to_color(color));
    ui.set_light_bg(to_color(bg));
    let shown = shown_color(
        img,
        st.slot,
        ui.get_light_mode(),
        &st.leds,
        ui.get_light_target() == 1,
    );
    ui.set_light_level(light_level(shown) as i32);
    ui.set_light_speed(i32::from(hotwheel.speed.clamp(1, 15)));
    let leds: Vec<slint::Color> = img
        .light_single(st.slot)
        .colors
        .iter()
        .map(|&c| to_color(c))
        .collect();
    ui.set_light_leds(ModelRc::new(VecModel::from(leds)));
    ui.set_light_selected(ModelRc::new(VecModel::from(st.leds.to_vec())));
}

/// Puts `color` where the current mode takes it from; returns that record.
/// `rest` picks the background colour instead, on the modes that have one.
fn apply_color(
    img: &mut ConfigImage,
    slot: usize,
    mode: i32,
    leds: &[bool; 24],
    color: u32,
    rest: bool,
) -> Option<&'static str> {
    match mode {
        2 => {
            let mut v = img.light_dynamic(slot);
            v.flag = FLAG_ENABLED;
            if rest {
                v.bg_color = color;
            } else {
                v.color = color;
            }
            img.set_light_dynamic(slot, v);
            Some("light-dynamic")
        }
        3 => {
            let mut v = img.light_hotwheel(slot);
            v.flag = FLAG_ENABLED;
            if rest {
                v.bg_color = color;
            } else {
                v.color = color;
            }
            img.set_light_hotwheel(slot, v);
            Some("light-hotwheel")
        }
        4 => {
            let mut v = img.light_single(slot);
            v.flag = FLAG_ENABLED;
            // Nothing selected: every LED.
            let all = !leds.contains(&true);
            for (c, &on) in v.colors.iter_mut().zip(leds) {
                if all || on {
                    *c = color;
                }
            }
            img.set_light_single(slot, v);
            Some("light-single")
        }
        _ => None,
    }
}

fn init_lights(ui: &AppWindow, st: &Shared) {
    let set_color = |ui: &AppWindow, s: &Shared, color: u32| {
        let mut st = s.borrow_mut();
        let (slot, mode, leds) = (st.slot, ui.get_light_mode(), st.leds);
        let rest = ui.get_light_target() == 1;
        let Some(img) = st.image.as_mut() else { return };
        let Some(record) = apply_color(img, slot, mode, &leds, color, rest) else {
            return;
        };
        ui.set_profile_dirty(true);
        show_lights(ui, &st);
        drop(st);
        ui.invoke_apply_section(record.into());
    };

    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_pick_light_color(move |c| {
        if let Some(ui) = weak.upgrade() {
            let level = match ui.get_light_level() {
                0 => 100,
                level => level.unsigned_abs(),
            };
            set_color(&ui, &s, with_level(from_color(c), level));
        }
    });
    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_light_hex(move |text| {
        let Some(ui) = weak.upgrade() else { return };
        match parse_hex(&text) {
            Some(color) => set_color(&ui, &s, color),
            None => status(&ui, "Use o formato #RRGGBB, por exemplo #ff7a00.", true),
        }
    });
    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_light_press_style(move |light_on_press| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        let slot = st.slot;
        let Some(img) = st.image.as_mut() else { return };
        let mut v = img.light_dynamic(slot);
        v.flag = FLAG_ENABLED;
        (v.color, v.bg_color) = press_colors(v.color, v.bg_color, light_on_press);
        img.set_light_dynamic(slot, v);
        ui.set_profile_dirty(true);
        focus_lit_color(&ui, img, slot);
        show_lights(&ui, &st);
        drop(st);
        ui.invoke_apply_section("light-dynamic".into());
    });
    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_light_level_commit(move |level| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        let (slot, mode, leds) = (st.slot, ui.get_light_mode(), st.leds);
        let rest = ui.get_light_target() == 1;
        let Some(img) = st.image.as_mut() else { return };
        let Some(record) = apply_level(img, slot, mode, &leds, rest, level.unsigned_abs()) else {
            return;
        };
        ui.set_profile_dirty(true);
        show_lights(&ui, &st);
        drop(st);
        ui.invoke_apply_section(record.into());
    });
    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_light_target_changed(move || {
        if let Some(ui) = weak.upgrade() {
            show_lights(&ui, &s.borrow());
        }
    });
    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_light_speed_edited(move |speed| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        let slot = st.slot;
        let Some(img) = st.image.as_mut() else { return };
        let mut v = img.light_hotwheel(slot);
        v.flag = FLAG_ENABLED;
        v.speed = byte(speed, 15).max(1);
        img.set_light_hotwheel(slot, v);
        ui.set_profile_dirty(true);
        ui.set_light_speed(i32::from(v.speed));
    });
    let weak = ui.as_weak();
    ui.on_light_speed_commit(move || {
        if let Some(ui) = weak.upgrade() {
            ui.invoke_apply_section("light-hotwheel".into());
        }
    });
    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_toggle_led(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        if let Some(on) = st.leds.get_mut(i.max(0) as usize) {
            *on = !*on;
        }
        show_lights(&ui, &st);
    });
    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_select_leds(move |group| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        for (i, on) in st.leds.iter_mut().enumerate() {
            *on = match group {
                0 => i < 12,
                1 => i >= 12,
                _ => false,
            };
        }
        show_lights(&ui, &st);
    });

    // The mode lives outside the profile image and has its own message.
    let failed: Arc<Mutex<Option<String>>> = Arc::default();
    let requested = Arc::new(Mutex::new(0));
    let (weak, out, mode) = (ui.as_weak(), failed.clone(), requested.clone());
    ui.on_set_light_mode(move |wanted| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_loading() || ui.get_light_mode() == wanted {
            return;
        }
        let light = match wanted {
            2 => LightMode::Dynamic,
            3 => LightMode::Hotwheel,
            4 => LightMode::Custom,
            _ => LightMode::Off,
        };
        *mode.lock().unwrap() = wanted;
        ui.set_loading(true);
        ui.set_writing(true);
        let (weak, out) = (weak.clone(), out.clone());
        std::thread::spawn(move || {
            let result = o8_service::Manager::new().and_then(|mut m| m.write_theme(light));
            *out.lock().unwrap() = result.err().map(|e| e.to_string());
            let _ = weak.upgrade_in_event_loop(|ui| ui.invoke_light_mode_written());
        });
    });
    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_light_mode_written(move || {
        let Some(ui) = weak.upgrade() else { return };
        ui.set_loading(false);
        ui.set_writing(false);
        match failed.lock().unwrap().take() {
            Some(e) => status(
                &ui,
                format!("Não foi possível mudar o modo de luz: {e}"),
                true,
            ),
            None => {
                ui.set_light_mode(*requested.lock().unwrap());
                status(&ui, "Gravado no controle.", false);
            }
        }
        show_lights(&ui, &s.borrow());
    });
}

/// Outcome of creating or deleting a profile: the slot and the image read back.
type SlotChange = Arc<Mutex<Option<Result<(usize, ConfigImage, &'static str), String>>>>;

fn init_slots(ui: &AppWindow, st: &Shared) {
    let outcome: SlotChange = Arc::default();

    // None deletes; Some((name, copy source)) creates.
    let (weak, s, out) = (ui.as_weak(), st.clone(), outcome.clone());
    let change = move |new: Option<(String, Option<usize>)>| {
        let Some(ui) = weak.upgrade() else { return };
        let st = s.borrow();
        if ui.get_loading() || !is_linked(&st) || st.controller.is_none() {
            return;
        }
        let slot = st.slot;
        let dir = match data_dir() {
            Ok(d) => d.join("backups"),
            Err(e) => return status(&ui, e, true),
        };
        ui.set_loading(true);
        ui.set_writing(true);
        status(&ui, "Gravando no controle…", false);
        let (weak, out) = (weak.clone(), out.clone());
        std::thread::spawn(move || {
            let result = o8_service::Manager::new()
                .and_then(|mut m| match new {
                    Some((name, from)) => m
                        .create_profile(slot, &name, from, &dir)
                        .map(|img| (slot, img, "Perfil criado no controle.")),
                    None => m
                        .delete_profile(slot, &dir)
                        .map(|img| (slot, img, "Perfil apagado.")),
                })
                .map_err(|e| e.to_string());
            *out.lock().unwrap() = Some(result);
            let _ = weak.upgrade_in_event_loop(|ui| ui.invoke_profile_changed());
        });
    };

    let create = change.clone();
    let weak = ui.as_weak();
    ui.on_create_profile(move |name, copy| {
        let Some(ui) = weak.upgrade() else { return };
        let name = match name.trim() {
            "" => format!("Perfil {}", ui.get_profile_slot() + 1),
            name => name.to_owned(),
        };
        let from = copy.then(|| ui.get_copy_source().max(0) as usize);
        create(Some((name, from)));
    });
    ui.on_delete_profile(move || change(None));

    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_profile_changed(move || {
        let Some(ui) = weak.upgrade() else { return };
        ui.set_loading(false);
        ui.set_writing(false);
        let Some(done) = outcome.lock().unwrap().take() else {
            return;
        };
        match done {
            Ok((slot, image, message)) => {
                if let Ok(cache) = cache_path() {
                    let _ = std::fs::write(cache, image.as_bytes());
                }
                let mut st = s.borrow_mut();
                // "Undo" for this slot now means as it was just written.
                if let Some(base) = st.baseline.as_mut() {
                    for section in u2_image::Section::ALL {
                        let range = section.range(slot);
                        base.as_bytes_mut()[range.clone()]
                            .copy_from_slice(&image.as_bytes()[range]);
                    }
                }
                st.controller = Some(image.clone());
                st.image = Some(image);
                st.queue.retain(|j| j.slot != slot);
                ui.set_profile_dirty(false);
                crate::macros::forget();
                show_slot(&ui, &st);
                status(&ui, message, false);
            }
            Err(e) => status(&ui, format!("Não foi possível mudar o perfil: {e}"), true),
        }
    });
}

/// Result of a write, handed from the worker thread to the UI thread.
struct Written {
    job: Job,
    /// Message to show; None on success.
    error: Option<String>,
    /// The image read back, when the controller has the requested values.
    after: Option<ConfigImage>,
}

/// Writes one record of `wanted`. The service saves a backup first, reads
/// back afterwards and restores the old bytes if they do not match.
fn write_job(job: Job, wanted: ConfigImage) -> Written {
    let fail = |message: String| Written {
        job,
        error: Some(message),
        after: None,
    };
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let backup = match data_dir() {
        Ok(d) => d.join("backups").join(format!(
            "antes-{}-{}-{secs}.bin",
            job.kind.file_name(),
            job.slot
        )),
        Err(e) => return fail(e),
    };
    let mut before = None;
    let report = o8_service::Manager::new().and_then(|mut m| {
        let confirm = |b: &ConfigImage, _: &ConfigImage| {
            before = Some(b.clone());
            true
        };
        let slot = job.slot;
        match job.kind {
            Kind::Buttons => m.write_buttons(slot, wanted.buttons(slot), &backup, confirm),
            Kind::Vibration => m.write_rumble(slot, wanted.rumble(slot), &backup, confirm),
            Kind::Name => m.write_name(slot, &wanted.name(slot), &backup, confirm),
            kind
            @ (Kind::LightDynamic | Kind::LightHotwheel | Kind::LightSingle | Kind::Motion) => {
                m.write_record_from(slot, kind.section(), &wanted, &backup, confirm)
            }
            kind => {
                let (section, pair) = if kind == Kind::Sticks {
                    (RangeSection::Sticks, wanted.sticks(slot))
                } else {
                    (RangeSection::Triggers, wanted.triggers(slot))
                };
                let change = RangeChange::Set {
                    left: Some(pair.left),
                    right: Some(pair.right),
                };
                m.write_ranges(slot, section, change, &backup, confirm)
            }
        }
    });
    let report = match report {
        Ok(Some(r)) => r,
        // Already there: the screen and the controller agree.
        Ok(None) => {
            return Written {
                job,
                error: None,
                after: before,
            };
        }
        Err(e) if e.to_string().contains("está vazio") => {
            return fail("Esse perfil está vazio no controle: nada foi gravado.".into());
        }
        Err(e) => return fail(format!("Não foi possível gravar: {e}")),
    };
    let restored = |ok: bool| {
        if ok {
            "Os valores antigos foram restaurados.".to_string()
        } else {
            format!(
                "Não deu para confirmar a restauração. Cópia em {}",
                backup.display()
            )
        }
    };
    match report.verdict {
        Verdict::Verified { .. } => {
            // Keep the start-up cache in step with the controller.
            if let (Some(after), Ok(cache)) = (&report.after, cache_path()) {
                let _ = std::fs::write(cache, after.as_bytes());
            }
            Written {
                job,
                error: None,
                after: report.after,
            }
        }
        Verdict::Mismatch { restored: ok, .. } => {
            fail(format!("A gravação não conferiu. {}", restored(ok)))
        }
        Verdict::Failed {
            error,
            restored: ok,
        } => fail(format!("A gravação falhou ({error}). {}", restored(ok))),
    }
}

/// Some record of `img` still has to reach the controller. Bytes the app does
/// not write (the profile in use, macros) do not count: the controller changes
/// them on its own.
fn pending(img: &ConfigImage, controller: &ConfigImage) -> bool {
    KINDS
        .into_iter()
        .any(|kind| (0..SLOTS).any(|slot| !same_record(img, controller, kind, slot)))
}

/// Brings the "unsaved changes" warning up to date on the controller's own
/// profile. An edit that changes nothing, or is written, leaves no warning.
/// On another file the warning stays until the file is saved.
fn refresh_dirty(ui: &AppWindow, st: &State) {
    if is_linked(st)
        && let (Some(img), Some(controller)) = (&st.image, &st.controller)
    {
        ui.set_profile_dirty(pending(img, controller));
    }
}

fn same_record(a: &ConfigImage, b: &ConfigImage, kind: Kind, slot: usize) -> bool {
    let range = kind.section().range(slot);
    a.as_bytes()[range.clone()] == b.as_bytes()[range]
}

/// The open profile is the controller's own (not some other file).
fn is_linked(st: &State) -> bool {
    st.path.is_some() && st.path == cache_path().ok()
}

fn show_link(ui: &AppWindow, st: &State) {
    ui.set_linked(is_linked(st) && st.controller.is_some());
    let differs = |kind| match (&st.baseline, &st.controller) {
        (Some(a), Some(b)) => is_linked(st) && !same_record(a, b, kind, st.slot),
        _ => false,
    };
    ui.set_can_revert_sticks(differs(Kind::Sticks));
    ui.set_can_revert_triggers(differs(Kind::Triggers));
    ui.set_can_revert_buttons(differs(Kind::Buttons));
    ui.set_can_revert_vibration(differs(Kind::Vibration));
    ui.set_can_revert_lights(LIGHT_KINDS.into_iter().any(differs));
    ui.set_can_revert_motion(differs(Kind::Motion));
}

type Outcome = Arc<Mutex<Option<Written>>>;

/// Starts the next queued write, if nothing is talking to the controller.
fn start_next(ui: &AppWindow, st: &mut State, outcome: &Outcome) {
    if ui.get_loading() {
        return;
    }
    while let Some(job) = st.queue.pop_front() {
        let (Some(img), Some(controller)) = (&st.image, &st.controller) else {
            return;
        };
        let wanted = match (&st.baseline, job.revert) {
            (Some(base), true) => base.clone(),
            (None, true) => continue,
            (_, false) => img.clone(),
        };
        if same_record(&wanted, controller, job.kind, job.slot) {
            continue;
        }
        // `loading` keeps a synchronisation from starting during the write.
        ui.set_loading(true);
        ui.set_writing(true);
        let (weak, out) = (ui.as_weak(), outcome.clone());
        std::thread::spawn(move || {
            *out.lock().unwrap() = Some(write_job(job, wanted));
            let _ = weak.upgrade_in_event_loop(|ui| ui.invoke_write_finished());
        });
        return;
    }
}

fn init_writing(ui: &AppWindow, st: &Shared) {
    let outcome: Outcome = Arc::default();

    let (weak, s, out) = (ui.as_weak(), st.clone(), outcome.clone());
    ui.on_apply_section(move |name| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        if !is_linked(&st) || st.controller.is_none() {
            status(
                &ui,
                "Mudança só no app: o controle não foi lido ou outro arquivo está aberto.",
                false,
            );
            return;
        }
        let job = Job {
            slot: st.slot,
            kind: Kind::from_name(&name),
            revert: false,
        };
        // The values are read when the write starts, so one entry is enough.
        if !st.queue.contains(&job) {
            st.queue.push_back(job);
        }
        status(&ui, "", false);
        start_next(&ui, &mut st, &out);
        refresh_dirty(&ui, &st);
    });

    let (weak, s, out) = (ui.as_weak(), st.clone(), outcome.clone());
    ui.on_revert_section(move |name| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        let slot = st.slot;
        let kinds = if name == "lights" {
            LIGHT_KINDS.to_vec()
        } else {
            vec![Kind::from_name(&name)]
        };
        let st_ref = &mut *st;
        let (Some(base), Some(img)) = (&st_ref.baseline, st_ref.image.as_mut()) else {
            return;
        };
        for kind in kinds {
            kind.copy(base, img, slot);
            st_ref.queue.retain(|j| (j.slot, j.kind) != (slot, kind));
            st_ref.queue.push_back(Job {
                slot,
                kind,
                revert: true,
            });
        }
        show_slot(&ui, &st);
        start_next(&ui, &mut st, &out);
        refresh_dirty(&ui, &st);
    });

    let (weak, s, out) = (ui.as_weak(), st.clone(), outcome.clone());
    ui.on_write_finished(move || {
        let Some(ui) = weak.upgrade() else { return };
        ui.set_loading(false);
        ui.set_writing(false);
        let Some(done) = out.lock().unwrap().take() else {
            return;
        };
        let mut st = s.borrow_mut();
        let Job { slot, kind, .. } = done.job;
        match done.error {
            None => {
                if let Some(after) = done.after {
                    st.controller = Some(after);
                }
                status(&ui, "Gravado no controle.", false);
            }
            Some(message) => {
                // Show what the controller really has.
                st.queue.retain(|j| (j.slot, j.kind) != (slot, kind));
                let st_ref = &mut *st;
                if let (Some(controller), Some(img)) = (&st_ref.controller, st_ref.image.as_mut()) {
                    kind.copy(controller, img, slot);
                }
                show_slot(&ui, &st);
                status(&ui, message, true);
            }
        }
        refresh_dirty(&ui, &st);
        show_link(&ui, &st);
        start_next(&ui, &mut st, &out);
    });

    // A synchronisation just read the controller into the cache file.
    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_synced(move || {
        let Some(ui) = weak.upgrade() else { return };
        let Ok(image) = cache_path().and_then(|p| load(&p)) else {
            return;
        };
        let mut st = s.borrow_mut();
        st.baseline.get_or_insert_with(|| image.clone());
        st.controller = Some(image);
        show_link(&ui, &st);
        start_next(&ui, &mut st, &outcome);
        refresh_dirty(&ui, &st);
    });
}

type Shared = Rc<RefCell<State>>;

fn enabled(flag: u32) -> bool {
    flag == FLAG_ENABLED
}

fn state_label(flag: u32) -> SharedString {
    if enabled(flag) {
        "personalizado"
    } else {
        "padrão"
    }
    .into()
}

/// Display name of a button code, in Portuguese where the name is not a
/// label printed on the controller.
fn name_of(code: u32) -> String {
    match code {
        button::NONE => "Nenhum".into(),
        button::SCREENSHOT => "Captura".into(),
        button::TURBO_SINGLE => "Turbo".into(),
        button::TURBO_AUTO => "Turbo auto".into(),
        button::UP => "Cima".into(),
        button::DOWN => "Baixo".into(),
        button::LEFT => "Esquerda".into(),
        button::RIGHT => "Direita".into(),
        _ => button::describe(code)
            .unwrap_or_else(|| "Nenhum".into())
            .replace("Auto-turbo", "Turbo auto"),
    }
}

/// Keys the controller actually uses: the stored ones only when the
/// section is marked as customised.
fn effective_keys(img: &ConfigImage, slot: usize) -> [u32; u2_image::KEYS] {
    let b = img.buttons(slot);
    if enabled(b.flag) {
        b.keys
    } else {
        u2_image::default_keys(img.gamepad_mode())
    }
}

fn shown(p: RangePair, default: Range8) -> (Range8, Range8) {
    if enabled(p.flag) {
        (p.left, p.right)
    } else {
        (default, default)
    }
}

/// Buttons that can switch the motion sensor on, as the official app lists them.
const MOTION_BUTTONS: &[(u32, &str)] = &[
    (0x0020_0000, "L4"),
    (0x4000_0000, "R4"),
    (0x0400_0000, "PL"),
    (0x0200_0000, "PR"),
    (button::L1, "L1"),
    (button::R1, "R1"),
    (button::L2, "L2"),
    (button::R2, "R2"),
    (button::L3, "L3"),
    (button::R3, "R3"),
    (button::A, "A"),
    (button::B, "B"),
    (button::X, "X"),
    (button::Y, "Y"),
    (button::UP, "↑"),
    (button::DOWN, "↓"),
    (button::LEFT, "←"),
    (button::RIGHT, "→"),
];

/// The record for what the motion page shows. `mode` is 0 off, 1 right
/// stick, 2 left stick; off is stored the way the official app stores it.
fn motion_record(
    mode: i32,
    activation: i32,
    keys: u32,
    sensitivity: i32,
    dead: i32,
) -> u2_image::Gyro {
    if mode == 0 {
        return u2_image::Gyro {
            flag: u2_image::FLAG_DISABLED,
            keys_map: 0,
            trigger_mode: 0,
            sensitivity: 5,
            dead_compensate: 40,
            mapping_type: 0,
        };
    }
    u2_image::Gyro {
        flag: FLAG_ENABLED,
        keys_map: match keys {
            // The official defaults: R2 for the right stick, L2 for the left.
            0 if mode == 1 => button::R2,
            0 => button::L2,
            keys => keys,
        },
        trigger_mode: if activation == 2 { 2 } else { 1 },
        sensitivity: byte(sensitivity, 10).max(1),
        dead_compensate: byte(dead, 100),
        mapping_type: if mode == 2 { 2 } else { 1 },
    }
}

fn show_motion(ui: &AppWindow, img: &ConfigImage, slot: usize) {
    let g = img.gyro(slot);
    let on = g.flag == FLAG_ENABLED && (1..=2).contains(&g.mapping_type);
    ui.set_gyro_mode(if on { i32::from(g.mapping_type) } else { 0 });
    ui.set_gyro_activation(if g.trigger_mode == 2 { 2 } else { 1 });
    let button = MOTION_BUTTONS.iter().position(|b| b.0 == g.keys_map);
    ui.set_gyro_button(button.map_or(-1, |i| i as i32));
    let (sensitivity, dead) = if on {
        (g.sensitivity.clamp(1, 10), g.dead_compensate.min(100))
    } else {
        (5, 40)
    };
    ui.set_gyro_sensitivity(i32::from(sensitivity));
    ui.set_gyro_dead(i32::from(dead));
}

fn init_motion(ui: &AppWindow, st: &Shared) {
    ui.set_gyro_buttons(ModelRc::new(VecModel::from(
        MOTION_BUTTONS
            .iter()
            .map(|b| SharedString::from(b.1))
            .collect::<Vec<_>>(),
    )));
    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_gyro_changed(move || {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        let slot = st.slot;
        let Some(img) = st.image.as_mut() else { return };
        // A combination set elsewhere has no chip: keep it until one is picked.
        let keys = usize::try_from(ui.get_gyro_button())
            .ok()
            .and_then(|i| MOTION_BUTTONS.get(i))
            .map_or(img.gyro(slot).keys_map, |b| b.0);
        let record = motion_record(
            ui.get_gyro_mode(),
            ui.get_gyro_activation(),
            keys,
            ui.get_gyro_sensitivity(),
            ui.get_gyro_dead(),
        );
        if record == img.gyro(slot) {
            return;
        }
        img.set_gyro(slot, record);
        ui.set_profile_dirty(true);
        show_motion(&ui, img, slot);
        drop(st);
        ui.invoke_apply_section("motion".into());
    });
}

fn light_info(img: &ConfigImage, slot: usize) -> String {
    let rows = [
        ("Dinâmica", img.light_dynamic(slot).flag),
        ("Roda", img.light_hotwheel(slot).flag),
        ("Cor única", img.light_single(slot).flag),
    ];
    rows.iter()
        .map(|(n, f)| format!("{n}: {}", state_label(*f)))
        .collect::<Vec<_>>()
        .join("\n")
}

fn cards_for(img: &ConfigImage) -> Vec<SlotCard> {
    (0..SLOTS)
        .map(|i| SlotCard {
            name: if img.slot_in_use(i) {
                img.name(i).into()
            } else {
                SharedString::new()
            },
            active: img.current_slot() as usize == i,
            used: img.slot_in_use(i),
        })
        .collect()
}

fn form_for(img: &ConfigImage, slot: usize) -> SlotForm {
    let (sl, sr) = shown(img.sticks(slot), DEFAULT_STICK);
    let (tl, tr) = shown(img.triggers(slot), DEFAULT_TRIGGER);
    let ru = img.rumble(slot);
    let (rl, rr) = if enabled(ru.flag) {
        (ru.left, ru.right)
    } else {
        (1.0, 1.0)
    };
    SlotForm {
        name: img.name(slot).into(),
        stick_l0: sl.start.into(),
        stick_l1: sl.end.into(),
        stick_r0: sr.start.into(),
        stick_r1: sr.end.into(),
        trig_l0: tl.start.into(),
        trig_l1: tl.end.into(),
        trig_r0: tr.start.into(),
        trig_r1: tr.end.into(),
        rumble_l: rl,
        rumble_r: rr,
        sticks_state: state_label(img.sticks(slot).flag),
        triggers_state: state_label(img.triggers(slot).flag),
        rumble_state: state_label(ru.flag),
        buttons_state: state_label(img.buttons(slot).flag),
        light_info: light_info(img, slot).into(),
    }
}

/// Choices 1..=16 are plain buttons whose bits can be OR-ed into a combo.
const COMBINABLE: std::ops::RangeInclusive<usize> = 1..=16;

fn combo_mask() -> u32 {
    CHOICES[COMBINABLE].iter().fold(0, |m, (c, _)| m | c)
}

/// True for a code made only of combinable buttons (A, A+B, ...).
fn is_combo_code(code: u32) -> bool {
    code != 0 && code & combo_mask() == code
}

/// Adds the button to the code, or removes it when already there.
/// Anything that is not a plain combination (turbo, stick directions, empty)
/// is dropped first, so the result is always a valid combination.
fn toggle_bit(code: u32, bit: u32) -> u32 {
    let base = if is_combo_code(code) { code } else { 0 };
    base ^ bit
}

/// Which entries of the choice list belong to the current function.
fn active_for(code: u32) -> Vec<bool> {
    CHOICES
        .iter()
        .enumerate()
        .map(|(i, &(bit, _))| {
            if i == 0 {
                code == 0
            } else if COMBINABLE.contains(&i) {
                is_combo_code(code) && code & bit == bit
            } else {
                code == bit
            }
        })
        .collect()
}

/// Printed name of the inputs that have no default function: the small extra
/// bumpers L4/R4 and the two back paddles (the product page lists both).
/// Order from the official app (`AxisMappingSetting.getKeyMapString`: P1 = PR,
/// P2 = PL, P3 = L4, P4 = R4; table slots 18..21 are P1..P4).
fn tag_for(index: usize) -> &'static str {
    match index {
        18 => "PR",
        19 => "PL",
        20 => "L4",
        21 => "R4",
        _ => "",
    }
}

fn rows_for(img: &ConfigImage, slot: usize) -> Vec<ButtonRow> {
    let defaults = u2_image::default_keys(img.gamepad_mode());
    effective_keys(img, slot)
        .iter()
        .zip(defaults)
        .enumerate()
        .map(|(i, (&k, d))| ButtonRow {
            index: i as i32,
            default_name: name_of(d).into(),
            tag: tag_for(i).into(),
            current: name_of(k).into(),
            changed: k != d,
            active: ModelRc::new(VecModel::from(active_for(k))),
        })
        .collect()
}

fn byte(v: i32, max: i32) -> u8 {
    v.clamp(0, max) as u8
}

/// A range whose end is below its start would be rejected by the official
/// app's sliders; keep the pair ordered.
fn range(a: i32, b: i32, max: i32) -> Range8 {
    let (a, b) = (byte(a, max), byte(b, max));
    Range8 {
        start: a.min(b),
        end: a.max(b),
    }
}

/// Writes the part of `form` named by `which` into the image.
/// Motor strength as the official app stores it: level 0..=5 times 0.2.
fn motor_level(v: f32) -> f32 {
    (v.clamp(0.0, 1.0) * 5.0).round() / 5.0
}

fn apply_form(img: &mut ConfigImage, slot: usize, form: &SlotForm, which: &str) {
    match which {
        "name" => img.set_name(slot, &form.name),
        "sticks" => img.set_sticks(
            slot,
            RangePair {
                flag: FLAG_ENABLED,
                left: range(form.stick_l0, form.stick_l1, 128),
                right: range(form.stick_r0, form.stick_r1, 128),
            },
        ),
        "triggers" => img.set_triggers(
            slot,
            RangePair {
                flag: FLAG_ENABLED,
                left: range(form.trig_l0, form.trig_l1, 255),
                right: range(form.trig_r0, form.trig_r1, 255),
            },
        ),
        "rumble" => img.set_rumble(
            slot,
            Rumble {
                flag: FLAG_ENABLED,
                left: motor_level(form.rumble_l),
                right: motor_level(form.rumble_r),
            },
        ),
        _ => {}
    }
}

fn set_button(img: &mut ConfigImage, slot: usize, index: usize, code: u32) {
    let mut map = ButtonMap {
        flag: FLAG_ENABLED,
        keys: effective_keys(img, slot),
    };
    if let Some(k) = map.keys.get_mut(index) {
        *k = code;
    }
    img.set_buttons(slot, map);
}

fn show_slot(ui: &AppWindow, st: &State) {
    let Some(img) = &st.image else { return };
    ui.set_profile_slot(st.slot as i32);
    ui.set_form(form_for(img, st.slot));
    ui.set_buttons(ModelRc::new(VecModel::from(rows_for(img, st.slot))));
    ui.set_cards(ModelRc::new(VecModel::from(cards_for(img))));
    ui.set_slot_used(img.slot_in_use(st.slot));
    // Copy from the profile in use, or else from the first one there is.
    let current = usize::from(img.current_slot()).min(SLOTS - 1);
    ui.set_copy_source(copy_source(img, current).map_or(-1, |i| i as i32));
    show_lights(ui, st);
    if let Some(img) = &st.image {
        show_motion(ui, img, st.slot);
    }
    show_link(ui, st);
}

/// The profile a new one can be copied from: the one in use, or else the
/// first there is. None when the controller has no profile at all.
fn copy_source(img: &ConfigImage, current: usize) -> Option<usize> {
    std::iter::once(current)
        .chain(0..SLOTS)
        .find(|&i| img.slot_in_use(i))
}

fn status(ui: &AppWindow, text: impl Into<SharedString>, error: bool) {
    ui.set_profile_status(text.into());
    ui.set_profile_error(error);
}

fn expand(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME")
            .map(|h| Path::new(&h).join(rest))
            .unwrap_or_else(|| p.into()),
        None => p.into(),
    }
}

fn load(path: &Path) -> Result<ConfigImage, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    ConfigImage::from_bytes(&bytes).ok_or_else(|| {
        format!(
            "{}: não é um arquivo de perfil ({} bytes, esperado {})",
            path.display(),
            bytes.len(),
            u2_image::IMAGE_LEN
        )
    })
}

/// Saves with a fresh CRC. The first save over an existing file keeps a
/// `.bak` copy of it.
fn save(path: &Path, img: &mut ConfigImage) -> Result<(), String> {
    img.update_crc();
    if path.exists() {
        let mut bak = path.as_os_str().to_owned();
        bak.push(".bak");
        let bak = PathBuf::from(bak);
        if !bak.exists() {
            std::fs::copy(path, &bak).map_err(|e| format!("{}: {e}", bak.display()))?;
        }
    }
    std::fs::write(path, img.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn data_dir() -> Result<PathBuf, String> {
    let share = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")))
        .ok_or_else(|| "Sem pasta de dados do usuário.".to_string())?;
    let dir = share.join("open-bitdo");
    // The project's former name: take its backups and profiles along.
    let former = share.join("open-8bitdo");
    if !dir.exists() && former.is_dir() {
        let _ = std::fs::rename(&former, &dir);
    }
    Ok(dir)
}

/// Last profiles read from the controller. Opened at start-up so the app is
/// useful before (or without) the controller answering.
fn cache_path() -> Result<PathBuf, String> {
    Ok(data_dir()?.join("ultima-leitura.bin"))
}

/// Where "Salvar" writes when the open file is the cache, so the next
/// synchronisation cannot overwrite the user's edits.
fn edits_path() -> Result<PathBuf, String> {
    Ok(data_dir()?.join("meu-perfil.bin"))
}

/// Reads the profiles from the controller (read-only) into the cache file.
fn read_from_controller() -> Result<PathBuf, String> {
    use o8_core::Error;
    let mut manager = o8_service::Manager::new().map_err(|e| e.to_string())?;
    let image = manager.read_config().map_err(|e| match e {
        Error::Disconnected => "Nenhum controle 8BitDo encontrado.".to_string(),
        Error::Timeout => {
            "O controle não respondeu à leitura. Use o cabo ou o receptor 2.4G, com o controle ligado, e tente de novo.".to_string()
        }
        other => other.to_string(),
    })?;
    let path = cache_path()?;
    let dir = path.parent().ok_or("Sem pasta de dados do usuário.")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Write then rename, so a crash never leaves a half-written cache.
    let tmp = path.with_extension("bin.tmp");
    std::fs::write(&tmp, image.as_bytes()).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// The last read of the controller did not work.
static READ_FAILED: AtomicBool = AtomicBool::new(false);

/// How often the controller's arrival is looked for.
const WATCH_INTERVAL: Duration = Duration::from_secs(2);

/// Reads the controller when it shows up, as long as the screen holds its
/// profiles (or nothing yet): another open file is left alone.
fn watch_controller(ui: &AppWindow, st: Shared) -> Timer {
    let mut watcher = Watcher::new(watch::present());
    let timer = Timer::default();
    let weak = ui.as_weak();
    timer.start(TimerMode::Repeated, WATCH_INTERVAL, move || {
        let Some(ui) = weak.upgrade() else { return };
        {
            let st = st.borrow();
            if ui.get_loading() || ui.get_writing() || (st.image.is_some() && !is_linked(&st)) {
                return;
            }
        }
        if watcher.tick(watch::present(), READ_FAILED.load(Ordering::Acquire)) {
            sync(&ui, false);
        }
    });
    timer
}

/// Shows the saved profiles right away (`use_cache`), then reads the
/// controller in the background and refreshes them. Never writes to the controller.
pub fn sync(ui: &AppWindow, use_cache: bool) {
    if ui.get_loading() {
        return;
    }
    if use_cache
        && let Ok(path) = cache_path()
        && path.exists()
    {
        let p = path.to_string_lossy().to_string();
        ui.set_profile_path(p.clone().into());
        ui.invoke_open_profile(p.into());
    }
    ui.set_loading(true);
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let result = read_from_controller();
        let theme = o8_service::Manager::new().and_then(|mut m| m.read_theme());
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_loading(false);
            // 0 means unknown: no controller to ask.
            ui.set_light_mode(theme.map_or(0, i32::from));
            let had_profile = ui.get_profile_loaded();
            READ_FAILED.store(result.is_err(), Ordering::Release);
            match result {
                Ok(_) if ui.get_profile_dirty() => {
                    status(
                        &ui,
                        "Há edições não salvas: o perfil do controle não foi recarregado.",
                        false,
                    );
                    ui.invoke_synced();
                }
                Ok(path) => {
                    let page = ui.get_page();
                    let p = path.to_string_lossy().to_string();
                    ui.set_profile_path(p.clone().into());
                    ui.invoke_open_profile(p.into());
                    if had_profile {
                        ui.set_page(page);
                    }
                    status(&ui, "Sincronizado com o controle.", false);
                    ui.invoke_synced();
                }
                Err(e) if had_profile => {
                    status(&ui, format!("{e} Mostrando o último perfil salvo."), false)
                }
                Err(e) => status(&ui, e, true),
            }
        });
    });
}

pub fn init(ui: &AppWindow) -> Timer {
    let st: Shared = Rc::default();
    init_writing(ui, &st);
    init_lights(ui, &st);
    init_motion(ui, &st);
    init_slots(ui, &st);
    ui.set_choices(ModelRc::new(VecModel::from(
        CHOICES
            .iter()
            .map(|(_, n)| SharedString::from(*n))
            .collect::<Vec<_>>(),
    )));

    let (weak, s) = (ui.as_weak(), st.clone());
    let weak_browse = ui.as_weak();
    ui.on_browse_profile(move || {
        let weak = weak_browse.clone();
        // The dialog blocks, so it runs off the UI thread.
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title("Abrir perfil")
                .add_filter("Perfil do controle (.bin)", &["bin"])
                .add_filter("Todos os arquivos", &["*"])
                .pick_file();
            let Some(path) = picked else { return };
            let _ = weak.upgrade_in_event_loop(move |ui| {
                let p = path.to_string_lossy().to_string();
                ui.set_profile_path(p.clone().into());
                ui.invoke_open_profile(p.into());
            });
        });
    });
    let weak_read = ui.as_weak();
    ui.on_read_controller(move || {
        if let Some(ui) = weak_read.upgrade() {
            sync(&ui, false);
        }
    });
    ui.on_open_profile(move |p| {
        let Some(ui) = weak.upgrade() else { return };
        let path = expand(p.trim());
        match load(&path) {
            Ok(img) => {
                let mut st = s.borrow_mut();
                st.slot = (img.current_slot() as usize).min(SLOTS - 1);
                ui.set_profile_active_slot(img.current_slot() as i32);
                st.image = Some(img);
                st.path = Some(path.clone());
                ui.set_profile_loaded(true);
                ui.set_page(2);
                ui.set_profile_dirty(false);
                show_slot(&ui, &st);
                status(&ui, format!("Aberto: {}", path.display()), false);
            }
            Err(e) => status(&ui, e, true),
        }
    });

    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_save_profile(move |p| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        let path = if p.trim().is_empty() {
            st.path.clone().unwrap_or_default()
        } else {
            expand(p.trim())
        };
        // The cache is rewritten at every synchronisation: save edits elsewhere,
        // and keep the screen linked to the controller.
        let (path, keep_link) = match (cache_path(), edits_path()) {
            (Ok(cache), Ok(edits)) if path == cache => (edits, true),
            _ => (path, false),
        };
        let Some(img) = st.image.as_mut() else { return };
        match save(&path, img) {
            Ok(()) => {
                ui.set_profile_dirty(false);
                status(
                    &ui,
                    format!(
                        "Salvo em {}. Só o arquivo mudou; o controle não foi alterado.",
                        path.display()
                    ),
                    false,
                );
                if !keep_link {
                    st.path = Some(path);
                }
            }
            Err(e) => status(&ui, e, true),
        }
    });

    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_select_slot(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        st.slot = (i.max(0) as usize).min(SLOTS - 1);
        show_slot(&ui, &st);
    });

    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_form_changed(move |which| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        let slot = st.slot;
        let Some(img) = st.image.as_mut() else { return };
        apply_form(img, slot, &ui.get_form(), &which);
        ui.set_profile_dirty(true);
        // Refresh the "custom" labels without resetting the sliders.
        let mut f = ui.get_form();
        let fresh = form_for(img, slot);
        f.sticks_state = fresh.sticks_state;
        f.triggers_state = fresh.triggers_state;
        f.rumble_state = fresh.rumble_state;
        ui.set_form(f);
        ui.set_cards(ModelRc::new(VecModel::from(cards_for(img))));
    });

    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_reset_button(move |row| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        let slot = st.slot;
        let Some(img) = st.image.as_mut() else { return };
        let index = row.max(0) as usize;
        let Some(&code) = u2_image::default_keys(img.gamepad_mode()).get(index) else {
            return;
        };
        set_button(img, slot, index, code);
        ui.set_profile_dirty(true);
        show_slot(&ui, &st);
        drop(st);
        ui.invoke_apply_section("buttons".into());
    });

    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_toggle_button(move |row, choice| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        let slot = st.slot;
        let Some(img) = st.image.as_mut() else { return };
        let Some(&(bit, _)) = CHOICES.get(choice.max(0) as usize) else {
            return;
        };
        let row = row.max(0) as usize;
        let now = effective_keys(img, slot).get(row).copied().unwrap_or(0);
        set_button(img, slot, row, toggle_bit(now, bit));
        ui.set_profile_dirty(true);
        show_slot(&ui, &st);
        drop(st);
        ui.invoke_apply_section("buttons".into());
    });

    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_pick_button(move |row, choice| {
        let Some(ui) = weak.upgrade() else { return };
        let mut st = s.borrow_mut();
        let slot = st.slot;
        let Some(img) = st.image.as_mut() else { return };
        let Some(&(code, _)) = CHOICES.get(choice.max(0) as usize) else {
            return;
        };
        set_button(img, slot, row.max(0) as usize, code);
        ui.set_profile_dirty(true);
        show_slot(&ui, &st);
        drop(st);
        ui.invoke_apply_section("buttons".into());
    });

    watch_controller(ui, st)
}

/// `open-bitdo FILE` opens a saved profile straight away.
pub fn open_from_args(ui: &AppWindow) {
    if let Some(arg) = std::env::args().nth(1) {
        ui.set_profile_path(arg.clone().into());
        ui.invoke_open_profile(arg.into());
    } else {
        // No file given: show the last saved profiles and sync with the controller.
        sync(ui, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank() -> ConfigImage {
        ConfigImage::from_bytes(&[0u8; u2_image::IMAGE_LEN]).unwrap()
    }

    #[test]
    fn combos_add_and_remove_buttons() {
        let ab = button::A | button::B;
        assert_eq!(toggle_bit(button::A, button::B), ab);
        assert_eq!(toggle_bit(ab, button::A), button::B);
        assert_eq!(toggle_bit(button::B, button::B), 0);
        // Non-combinable codes are replaced, not mixed in.
        assert_eq!(toggle_bit(button::TURBO_AUTO, button::A), button::A);
        assert_eq!(toggle_bit(0, button::X), button::X);
        assert_eq!(name_of(ab), "B+A");
        let on = active_for(ab);
        assert!(on[2] && on[1] && !on[3] && !on[0]);
    }

    #[test]
    fn untouched_sections_show_defaults() {
        let img = blank();
        let rows = rows_for(&img, 0);
        assert_eq!(rows.len(), u2_image::KEYS);
        assert!(rows.iter().all(|r| !r.changed));
        let f = form_for(&img, 0);
        assert_eq!((f.stick_l0, f.stick_l1), (0, 128));
        assert_eq!((f.trig_r0, f.trig_r1), (0, 255));
        assert_eq!(f.rumble_l, 1.0);
        assert_eq!(f.buttons_state, "padrão");
    }

    #[test]
    fn remapping_one_button_enables_the_map_and_keeps_the_rest() {
        let mut img = blank();
        let before = effective_keys(&img, 1);
        set_button(&mut img, 1, 0, button::B);
        let after = effective_keys(&img, 1);
        assert_eq!(after[0], button::B);
        assert_eq!(after[1..], before[1..]);
        assert!(enabled(img.buttons(1).flag));
        assert_eq!(rows_for(&img, 1).iter().filter(|r| r.changed).count(), 1);
        // Other slots are untouched.
        assert!(!enabled(img.buttons(0).flag));
    }

    #[test]
    fn stick_edits_keep_start_below_end() {
        let mut img = blank();
        let mut f = form_for(&img, 2);
        f.stick_l0 = 100;
        f.stick_l1 = 20;
        f.trig_r1 = 900;
        apply_form(&mut img, 2, &f, "sticks");
        apply_form(&mut img, 2, &f, "triggers");
        let st = img.sticks(2);
        assert_eq!((st.left.start, st.left.end), (20, 100));
        assert_eq!(img.triggers(2).right.end, 255);
        assert!(enabled(st.flag));
    }

    #[test]
    fn name_roundtrip() {
        let mut img = blank();
        let mut f = form_for(&img, 0);
        f.name = "FPS".into();
        apply_form(&mut img, 0, &f, "name");
        assert_eq!(img.name(0), "FPS");
    }

    #[test]
    fn save_writes_valid_crc_and_keeps_a_backup() {
        let dir = std::env::temp_dir().join(format!("o8-profile-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("p.bin");
        std::fs::write(&path, [7u8; u2_image::IMAGE_LEN]).unwrap();
        let mut img = load(&path).unwrap();
        set_button(&mut img, 0, 0, button::Y);
        save(&path, &mut img).unwrap();
        assert_eq!(std::fs::read(dir.join("p.bin.bak")).unwrap()[0], 7);
        let again = load(&path).unwrap();
        assert_eq!(effective_keys(&again, 0)[0], button::Y);
        assert!(load(&dir.join("missing")).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_empty_controller_offers_nothing_to_copy() {
        let mut img = blank();
        for slot in 0..SLOTS {
            img.set_slot_flag(slot, 0);
        }
        assert_eq!(copy_source(&img, 0), None);
        img.set_slot_flag(2, FLAG_ENABLED);
        assert_eq!(copy_source(&img, 0), Some(2));
    }

    #[test]
    fn only_records_the_app_writes_are_pending() {
        let controller = blank();
        let mut img = controller.clone();
        // The profile in use changes on the controller itself.
        img.as_bytes_mut()[0x12] ^= 1;
        assert!(!pending(&img, &controller));
        img.set_name(2, "Corrida");
        assert!(pending(&img, &controller));
    }

    #[test]
    fn motor_strength_snaps_to_six_levels() {
        assert_eq!(motor_level(0.0), 0.0);
        assert_eq!(motor_level(0.43), 0.4);
        assert_eq!(motor_level(1.7), 1.0);
        assert_eq!(motor_level(-1.0), 0.0);
    }

    #[test]
    fn motion_record_follows_the_official_app() {
        let off = motion_record(0, 2, button::A, 9, 90);
        assert_eq!(off.flag, u2_image::FLAG_DISABLED);
        assert_eq!(
            (off.keys_map, off.sensitivity, off.dead_compensate),
            (0, 5, 40)
        );
        let on = motion_record(1, 0, 0, 99, 200);
        assert_eq!(
            (on.flag, on.mapping_type, on.trigger_mode),
            (FLAG_ENABLED, 1, 1)
        );
        assert_eq!(on.keys_map, button::R2);
        assert_eq!((on.sensitivity, on.dead_compensate), (10, 100));
        assert_eq!(motion_record(2, 2, 0, 0, -3).keys_map, button::L2);
    }

    #[test]
    fn light_colors_and_hex() {
        assert_eq!(from_color(to_color(0x00cc_6200)), 0x00cc_6200);
        assert_eq!(parse_hex("#FF7a00"), Some(0x00ff_7a00));
        assert_eq!(parse_hex("0047ff"), Some(0x0000_47ff));
        assert_eq!(parse_hex("#fff"), None);
        assert_eq!(parse_hex("#+12345"), None);
    }

    #[test]
    fn color_goes_to_the_selected_leds_or_to_all() {
        let mut img = blank();
        let mut leds = [false; 24];
        assert_eq!(
            apply_color(&mut img, 0, 4, &leds, 0x10, false),
            Some("light-single")
        );
        assert!(img.light_single(0).colors.iter().all(|&c| c == 0x10));
        leds[13] = true;
        apply_color(&mut img, 0, 4, &leds, 0x20, false);
        let colors = img.light_single(0).colors;
        assert_eq!((colors[13], colors[12]), (0x20, 0x10));
        assert_eq!(apply_color(&mut img, 0, 5, &leds, 0x30, false), None);
    }

    #[test]
    fn intensity_keeps_the_hue() {
        assert_eq!(light_level(0x00ff_7a00), 100);
        assert_eq!(with_level(0x00ff_7a00, 50), 0x0080_3d00);
        assert_eq!(light_level(0x0080_3d00), 50);
        assert_eq!(with_level(0x00ff_ffff, 5), 0x000d_0d0d);
        assert_eq!(with_level(0, 80), 0);
        for p in 1..=100 {
            assert_eq!(light_level(with_level(0x0012_3456, p)), p);
        }
        let mut img = blank();
        let mut leds = [false; 24];
        apply_color(&mut img, 0, 4, &leds, 0x00ff_0000, false);
        leds[1] = true;
        apply_level(&mut img, 0, 4, &leds, false, 50);
        let colors = img.light_single(0).colors;
        assert_eq!((colors[0], colors[1]), (0x00ff_0000, 0x0080_0000));
        // The slider also works on a colour that is off.
        apply_level(&mut img, 0, 2, &leds, true, 50);
        assert_eq!(img.light_dynamic(0).bg_color, 0x0080_8080);
    }

    #[test]
    fn background_color_and_press_style() {
        let mut img = blank();
        let leds = [false; 24];
        apply_color(&mut img, 0, 2, &leds, 0x11, false);
        apply_color(&mut img, 0, 2, &leds, 0x22, true);
        let v = img.light_dynamic(0);
        assert_eq!((v.color, v.bg_color), (0x11, 0x22));
        assert_eq!(press_colors(0x11, 0, false), (0, 0x11));
        assert_eq!(press_colors(0, 0x11, true), (0x11, 0));
        assert_eq!(press_colors(0x11, 0x22, true), (0x11, 0));
        assert_eq!(press_colors(0, 0, true), (0x00ff_ffff, 0));
    }
}
