//! The macros page: record from the controller, edit, and store in the
//! controller.

use std::cell::RefCell;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use o8_service::u2_image::{self, button};
use o8_service::{Macro, MacroStep, macros};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::live::Snapshot;
use crate::{AppWindow, MacroRow};

/// Buttons that can play a macro, with the bit the controller knows them by.
const TRIGGERS: &[(u32, &str)] = &[
    (0x0020_0000, "L4"),
    (0x4000_0000, "R4"),
    (0x0400_0000, "PL"),
    (0x0200_0000, "PR"),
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
];

/// Taps that can be added by hand. L2 and R2 are analog, in their own field.
const TAPS: &[(u16, u16, &str)] = &[
    (button::A as u16, 0, "A"),
    (button::B as u16, 0, "B"),
    (button::X as u16, 0, "X"),
    (button::Y as u16, 0, "Y"),
    (button::L1 as u16, 0, "L1"),
    (button::R1 as u16, 0, "R1"),
    (0, 0xff00, "L2"),
    (0, 0x00ff, "R2"),
    (button::UP as u16, 0, "↑"),
    (button::DOWN as u16, 0, "↓"),
    (button::LEFT as u16, 0, "←"),
    (button::RIGHT as u16, 0, "→"),
];

/// Length of an added tap and of the pause after it.
const TAP_MS: u16 = 100;
/// The pause left after the last input of a recording.
const TAIL_MS: u16 = 50;
const MAX_MS: u128 = 60_000;
const FOREVER: u32 = u32::MAX;

struct Recording {
    /// The state being held, and since when.
    current: Option<(MacroStep, Instant)>,
}

#[derive(Default)]
struct State {
    /// Profile the list was read from.
    loaded: Option<usize>,
    stored: [Option<Macro>; macros::PER_PROFILE],
    selected: usize,
    draft: Macro,
    dirty: bool,
    recording: Option<Recording>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with_borrow_mut(f)
}

fn blank() -> Macro {
    Macro {
        trigger: TRIGGERS[0].0,
        cycles: 1,
        ..Macro::default()
    }
}

fn button_names(keys: u16) -> Vec<&'static str> {
    const NAMES: &[(u32, &str)] = &[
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
        (button::UP, "↑"),
        (button::DOWN, "↓"),
        (button::LEFT, "←"),
        (button::RIGHT, "→"),
    ];
    NAMES
        .iter()
        .filter(|(bit, _)| u32::from(keys) & bit != 0)
        .map(|&(_, n)| n)
        .collect()
}

/// Arrow of a stick position, or None at rest.
fn direction(stick: u16) -> Option<&'static str> {
    let axis = |v: u16| match v {
        0..64 => -1,
        64..192 => 0,
        _ => 1,
    };
    Some(match (axis(stick & 0xff), axis(stick >> 8)) {
        (0, 0) => return None,
        (-1, -1) => "↖",
        (0, -1) => "↑",
        (1, -1) => "↗",
        (-1, 0) => "←",
        (1, 0) => "→",
        (-1, 1) => "↙",
        (0, 1) => "↓",
        _ => "↘",
    })
}

/// What a step holds, for the list.
fn describe(step: MacroStep) -> String {
    let mut parts: Vec<String> = button_names(step.keys)
        .into_iter()
        .map(str::to_owned)
        .collect();
    for (name, value) in [("L2", step.triggers >> 8), ("R2", step.triggers & 0xff)] {
        if value > 0 {
            parts.push(format!("{name} {}%", (value * 100 + 127) / 255));
        }
    }
    for (name, stick) in [("analógico E", step.left), ("analógico D", step.right)] {
        if let Some(arrow) = direction(stick) {
            parts.push(format!("{name} {arrow}"));
        }
    }
    if parts.is_empty() {
        "pausa".to_owned()
    } else {
        parts.join(" + ")
    }
}

/// The controller state as a step, coarse enough that stick and trigger noise
/// does not make new steps.
fn step_from(snap: Snapshot) -> MacroStep {
    let table = u2_image::default_keys(3);
    let mut keys = 0u16;
    // Rows 6 and 7 are L2 and R2, which are recorded as analog values.
    for (row, &code) in table.iter().enumerate().take(18) {
        if row != 6 && row != 7 && snap.rows >> row & 1 == 1 && code <= u32::from(u16::MAX) {
            keys |= code as u16;
        }
    }
    let trigger = |v: f32| match (v * 8.0).round() as u16 {
        0 => 0,
        n => (n * 32).min(255),
    };
    let stick = |(x, y): (f32, f32)| {
        if x.abs() < 0.2 && y.abs() < 0.2 {
            return macros::CENTER;
        }
        let axis = |v: f32| match (v * 4.0).round() as i32 {
            0 => 127u16,
            n => (127 + n * 32).clamp(0, 255) as u16,
        };
        axis(y) << 8 | axis(x)
    };
    MacroStep {
        ms: 0,
        keys,
        triggers: trigger(snap.triggers.0) << 8 | trigger(snap.triggers.1),
        left: stick(snap.left),
        right: stick(snap.right),
    }
}

fn is_rest(step: MacroStep) -> bool {
    MacroStep { ms: 0, ..step } == MacroStep::default()
}

/// Feeds one state into the recording; true when the list changed.
fn record(steps: &mut Vec<MacroStep>, rec: &mut Recording, next: MacroStep, now: Instant) -> bool {
    match rec.current {
        // Waiting for the first input.
        None if is_rest(next) => false,
        None => {
            rec.current = Some((next, now));
            false
        }
        Some((held, _)) if held == next => false,
        Some((held, since)) => {
            let ms = now.duration_since(since).as_millis().clamp(1, MAX_MS) as u16;
            steps.push(MacroStep { ms, ..held });
            rec.current = Some((next, now));
            true
        }
    }
}

/// Closes the step being held. The time until "stop" was clicked is not part
/// of the macro, and it must end with everything released.
fn finish(steps: &mut Vec<MacroStep>, rec: Recording, now: Instant) {
    if let Some((held, since)) = rec.current {
        let held_ms = now.duration_since(since).as_millis().clamp(1, MAX_MS) as u16;
        if is_rest(held) {
            steps.push(MacroStep {
                ms: TAIL_MS,
                ..held
            });
        } else {
            steps.push(MacroStep {
                ms: held_ms,
                ..held
            });
            steps.push(MacroStep {
                ms: TAIL_MS,
                ..MacroStep::default()
            });
        }
    }
    steps.truncate(macros::MAX_STEPS);
}

fn show_steps(ui: &AppWindow, st: &State) {
    let rows: Vec<MacroRow> = st
        .draft
        .steps
        .iter()
        .map(|&s| MacroRow {
            text: describe(s).into(),
            ms: s.ms.to_string().into(),
        })
        .collect();
    ui.set_macro_steps(ModelRc::new(VecModel::from(rows)));
    let total: u32 = st.draft.steps.iter().map(|s| u32::from(s.ms)).sum();
    ui.set_macro_total(total as i32);
    ui.set_macro_dirty(st.dirty);
}

fn titles(st: &State) -> Vec<SharedString> {
    st.stored
        .iter()
        .enumerate()
        .map(|(i, m)| match m {
            Some(m) => {
                let trigger = TRIGGERS
                    .iter()
                    .find(|t| t.0 == m.trigger)
                    .map_or("?", |t| t.1);
                let name = if m.name.is_empty() {
                    format!("Macro {}", i + 1)
                } else {
                    m.name.clone()
                };
                format!("{name} · {trigger}").into()
            }
            None => format!("Macro {} · vazia", i + 1).into(),
        })
        .collect()
}

fn show(ui: &AppWindow, st: &State) {
    ui.set_macro_titles(ModelRc::new(VecModel::from(titles(st))));
    ui.set_macro_selected(st.selected as i32);
    ui.set_macro_name(st.draft.name.clone().into());
    let trigger = TRIGGERS.iter().position(|t| t.0 == st.draft.trigger);
    ui.set_macro_trigger(trigger.map_or(-1, |i| i as i32));
    let (mode, times) = match st.draft.cycles {
        FOREVER => (1, 2),
        0 | 1 => (0, 2),
        n => (2, n),
    };
    ui.set_macro_mode(mode);
    ui.set_macro_times(times.min(9999) as i32);
    ui.set_macro_interval(st.draft.interval_ms.min(MAX_MS as u32) as i32);
    ui.set_macro_exists(st.stored[st.selected].is_some());
    ui.set_macro_recording(st.recording.is_some());
    show_steps(ui, st);
}

fn select(ui: &AppWindow, st: &mut State, index: usize) {
    st.selected = index.min(macros::PER_PROFILE - 1);
    st.draft = st.stored[st.selected].clone().unwrap_or_else(blank);
    st.dirty = false;
    st.recording = None;
    show(ui, st);
}

fn say(ui: &AppWindow, message: impl Into<SharedString>, error: bool) {
    ui.set_macro_status(message.into());
    ui.set_macro_error(error);
}

/// The list on screen no longer matches the controller: read it again when
/// the page is next shown.
pub fn forget() {
    with(|st| st.loaded = None);
}

/// Live input, on the UI thread.
pub fn on_live(ui: &AppWindow, snap: Snapshot) {
    with(|st| {
        if ui.get_page() != 3 {
            return;
        }
        let Some(rec) = st.recording.as_mut() else {
            return;
        };
        if record(&mut st.draft.steps, rec, step_from(snap), Instant::now()) {
            st.dirty = true;
            if st.draft.steps.len() >= macros::MAX_STEPS {
                st.recording = None;
                ui.set_macro_recording(false);
                say(ui, "A gravação parou: uma macro tem até 200 passos.", false);
            }
            show_steps(ui, st);
        }
    });
}

type Outcome<T> = Arc<Mutex<Option<Result<T, String>>>>;

fn backup_dir() -> Result<std::path::PathBuf, String> {
    Ok(crate::profile::data_dir()?.join("backups"))
}

fn busy(ui: &AppWindow, on: bool) {
    ui.set_loading(on);
    ui.set_writing(on);
}

pub fn init(ui: &AppWindow) {
    ui.set_macro_triggers(ModelRc::new(VecModel::from(
        TRIGGERS
            .iter()
            .map(|t| SharedString::from(t.1))
            .collect::<Vec<_>>(),
    )));
    ui.set_macro_taps(ModelRc::new(VecModel::from(
        TAPS.iter()
            .map(|t| SharedString::from(t.2))
            .collect::<Vec<_>>(),
    )));
    with(|st| {
        st.draft = blank();
        show(ui, st);
    });

    let read: Outcome<(usize, [Option<Macro>; macros::PER_PROFILE])> = Arc::default();
    let (weak, out) = (ui.as_weak(), read.clone());
    ui.on_macros_open(move || {
        let Some(ui) = weak.upgrade() else { return };
        let slot = ui.get_profile_slot().max(0) as usize;
        if ui.get_loading() || !ui.get_linked() || with(|st| st.loaded == Some(slot)) {
            return;
        }
        with(|st| {
            st.loaded = None;
            st.stored = Default::default();
            select(&ui, st, 0);
        });
        ui.set_loading(true);
        say(&ui, "Lendo as macros do controle…", false);
        let (weak, out) = (weak.clone(), out.clone());
        std::thread::spawn(move || {
            let result = o8_service::Manager::new()
                .and_then(|mut m| m.read_macros(slot))
                .map(|list| (slot, list))
                .map_err(|e| e.to_string());
            *out.lock().unwrap() = Some(result);
            let _ = weak.upgrade_in_event_loop(|ui| ui.invoke_macros_read());
        });
    });
    let weak = ui.as_weak();
    ui.on_macros_read(move || {
        let Some(ui) = weak.upgrade() else { return };
        ui.set_loading(false);
        match read.lock().unwrap().take() {
            Some(Ok((slot, list))) => with(|st| {
                st.loaded = Some(slot);
                st.stored = list;
                select(&ui, st, 0);
                say(&ui, "", false);
            }),
            Some(Err(e)) => say(&ui, format!("Não foi possível ler as macros: {e}"), true),
            None => {}
        }
    });

    let weak = ui.as_weak();
    ui.on_macro_select(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        with(|st| select(&ui, st, i.max(0) as usize));
        say(&ui, "", false);
    });
    let weak = ui.as_weak();
    ui.on_macro_renamed(move |name| {
        let Some(ui) = weak.upgrade() else { return };
        with(|st| {
            if st.draft.name != name.as_str() {
                st.draft.name = name.chars().take(u2_image::NAME_CHARS).collect();
                st.dirty = true;
                ui.set_macro_dirty(true);
            }
        });
    });
    let weak = ui.as_weak();
    ui.on_macro_set_trigger(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        with(|st| {
            if let Some(&(bit, _)) = TRIGGERS.get(i.max(0) as usize) {
                st.draft.trigger = bit;
                st.dirty = true;
                show(&ui, st);
            }
        });
    });
    let weak = ui.as_weak();
    ui.on_macro_set_repeat(move |mode, times, interval| {
        let Some(ui) = weak.upgrade() else { return };
        with(|st| {
            let cycles = match mode {
                1 => FOREVER,
                2 => times.clamp(2, 9999) as u32,
                _ => 1,
            };
            let interval_ms = if mode == 0 {
                0
            } else {
                interval.clamp(0, MAX_MS as i32) as u32
            };
            // Leaving a field calls this even when nothing was typed.
            if (cycles, interval_ms) != (st.draft.cycles, st.draft.interval_ms) {
                st.draft.cycles = cycles;
                st.draft.interval_ms = interval_ms;
                st.dirty = true;
            }
            show(&ui, st);
        });
    });
    let weak = ui.as_weak();
    ui.on_macro_record(move || {
        let Some(ui) = weak.upgrade() else { return };
        with(|st| match st.recording.take() {
            Some(rec) => {
                finish(&mut st.draft.steps, rec, Instant::now());
                st.dirty = true;
                show(&ui, st);
                say(&ui, "", false);
            }
            None => {
                st.draft.steps.clear();
                st.recording = Some(Recording { current: None });
                st.dirty = true;
                show(&ui, st);
                say(
                    &ui,
                    "Gravando: aperte os botões no controle e depois clique em Parar.",
                    false,
                );
            }
        });
    });
    let weak = ui.as_weak();
    ui.on_macro_tap(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        with(|st| {
            let Some(&(keys, triggers, _)) = TAPS.get(i.max(0) as usize) else {
                return;
            };
            if st.draft.steps.len() + 2 > macros::MAX_STEPS {
                say(&ui, "Uma macro tem até 200 passos.", true);
                return;
            }
            st.draft.steps.push(MacroStep {
                ms: TAP_MS,
                keys,
                triggers,
                ..MacroStep::default()
            });
            st.draft.steps.push(MacroStep {
                ms: TAP_MS,
                ..MacroStep::default()
            });
            st.dirty = true;
            show_steps(&ui, st);
        });
    });
    let weak = ui.as_weak();
    ui.on_macro_step_ms(move |i, text| {
        let Some(ui) = weak.upgrade() else { return };
        with(|st| {
            let Some(step) = st.draft.steps.get_mut(i.max(0) as usize) else {
                return;
            };
            let ms = text
                .trim()
                .parse::<u32>()
                .map(|v| v.clamp(1, 60_000) as u16);
            if let Ok(ms) = ms
                && ms != step.ms
            {
                step.ms = ms;
                st.dirty = true;
                show_steps(&ui, st);
            }
        });
    });
    let weak = ui.as_weak();
    ui.on_macro_step_delete(move |i| {
        let Some(ui) = weak.upgrade() else { return };
        with(|st| {
            let i = i.max(0) as usize;
            if i < st.draft.steps.len() {
                st.draft.steps.remove(i);
                st.dirty = true;
                show_steps(&ui, st);
            }
        });
    });

    let written: Outcome<(usize, usize, Option<Macro>)> = Arc::default();
    let (weak, out) = (ui.as_weak(), written.clone());
    let store = move |ui: &AppWindow, index: usize, slot: usize, new: Option<Macro>| {
        let dir = match backup_dir() {
            Ok(dir) => dir,
            Err(e) => return say(ui, e, true),
        };
        busy(ui, true);
        say(ui, "Gravando no controle…", false);
        let (weak, out) = (weak.clone(), out.clone());
        std::thread::spawn(move || {
            let result = o8_service::Manager::new()
                .and_then(|mut m| m.save_macro(slot, index, new.as_ref(), &dir))
                .map(|()| (slot, index, new))
                .map_err(|e| e.to_string());
            *out.lock().unwrap() = Some(result);
            let _ = weak.upgrade_in_event_loop(|ui| ui.invoke_macro_written());
        });
    };
    let save = store.clone();
    let weak = ui.as_weak();
    ui.on_macro_save(move || {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_loading() {
            return;
        }
        let ready = with(|st| {
            let slot = st.loaded?;
            if st.draft.steps.is_empty() || st.recording.is_some() {
                say(&ui, "Grave ou adicione pelo menos um passo.", true);
                return None;
            }
            let clash = st.stored.iter().enumerate().any(|(i, m)| {
                i != st.selected && m.as_ref().is_some_and(|m| m.trigger == st.draft.trigger)
            });
            if clash {
                say(&ui, "Outra macro deste perfil já usa esse botão.", true);
                return None;
            }
            let mut new = st.draft.clone();
            if new.name.is_empty() {
                new.name = format!("Macro {}", st.selected + 1);
            }
            Some((st.selected, slot, new))
        });
        if let Some((index, slot, new)) = ready {
            save(&ui, index, slot, Some(new));
        }
    });
    let weak = ui.as_weak();
    ui.on_macro_delete(move || {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_loading() {
            return;
        }
        if let Some((index, slot)) = with(|st| Some((st.selected, st.loaded?))) {
            store(&ui, index, slot, None);
        }
    });
    let weak = ui.as_weak();
    ui.on_macro_written(move || {
        let Some(ui) = weak.upgrade() else { return };
        busy(&ui, false);
        match written.lock().unwrap().take() {
            Some(Ok((slot, index, new))) => with(|st| {
                if st.loaded == Some(slot) {
                    let removed = new.is_none();
                    st.stored[index] = new;
                    select(&ui, st, index);
                    let done = if removed {
                        "Macro apagada do controle."
                    } else {
                        "Gravada no controle."
                    };
                    say(&ui, done, false);
                }
            }),
            // The draft stays, so nothing typed or recorded is lost.
            Some(Err(e)) => say(&ui, format!("Não foi possível gravar: {e}"), true),
            None => {}
        }
    });
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn held(keys: u16) -> MacroStep {
        MacroStep {
            keys,
            ..MacroStep::default()
        }
    }

    #[test]
    fn recording_times_each_state_and_ends_released() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let mut steps = Vec::new();
        let mut rec = Recording { current: None };
        // Idle before the first press does not count.
        assert!(!record(&mut steps, &mut rec, held(0), at(0)));
        record(&mut steps, &mut rec, held(0x2000), at(500));
        record(&mut steps, &mut rec, held(0x2000), at(550));
        record(&mut steps, &mut rec, held(0), at(620));
        record(&mut steps, &mut rec, held(0x1000), at(700));
        finish(&mut steps, rec, at(900));
        let got: Vec<(u16, u16)> = steps.iter().map(|s| (s.keys, s.ms)).collect();
        assert_eq!(got, [(0x2000, 120), (0, 80), (0x1000, 200), (0, TAIL_MS)]);
    }

    #[test]
    fn snapshots_become_steps() {
        let snap = Snapshot {
            // Bottom face button, L2 row and d-pad up.
            rows: 1 | 1 << 6 | 1 << 14,
            left: (1.0, 0.05),
            right: (0.1, -0.1),
            triggers: (1.0, 0.0),
        };
        let step = step_from(snap);
        assert_eq!(step.keys, (button::A | button::UP) as u16);
        assert_eq!(step.triggers, 0xff00);
        assert_eq!((step.left, step.right), (0x7fff, macros::CENTER));
        assert_eq!(describe(step), "A + ↑ + L2 100% + analógico E →");
        assert_eq!(describe(MacroStep::default()), "pausa");
    }
}
