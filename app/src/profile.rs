//! Profile editor: loads a saved configuration image, edits one slot at a
//! time and writes the file back. The controller is read (`sync`) and, for the
//! stick ranges only, written after confirmation (`init_writing`).

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use o8_service::u2_image::{self, ButtonMap, FLAG_ENABLED, Range8, RangePair, Rumble, button};
use o8_service::{ConfigImage, SticksChange, Verdict, u2_image::SLOTS};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::live::Snapshot;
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
    /// What the confirmation dialog on screen will write if accepted.
    pending: Option<Pending>,
    /// Slot and backup of the last write made from the app, to undo it.
    undo: Option<(usize, PathBuf)>,
}

#[derive(Debug, Clone)]
enum Pending {
    Sticks {
        slot: usize,
        left: Range8,
        right: Range8,
    },
    Undo {
        slot: usize,
        backup: PathBuf,
    },
}

/// Result of a write, handed from the worker thread to the UI thread.
struct Written {
    slot: usize,
    message: String,
    error: bool,
    /// The image read back, when the controller has the requested values.
    after: Option<ConfigImage>,
    /// Backup that undoes this write (not set for an undo).
    undo: Option<PathBuf>,
}

/// Writes the sticks record of one slot. The service saves a backup first,
/// reads back afterwards and restores the old bytes if they do not match.
fn write_sticks(job: Pending) -> Written {
    let (slot, undoing) = match &job {
        Pending::Sticks { slot, .. } => (*slot, false),
        Pending::Undo { slot, .. } => (*slot, true),
    };
    let fail = |message: String| Written {
        slot,
        message,
        error: true,
        after: None,
        undo: None,
    };
    let change = match job {
        Pending::Sticks { left, right, .. } => SticksChange::Set {
            left: Some(left),
            right: Some(right),
        },
        Pending::Undo { backup, .. } => match load(&backup) {
            Ok(img) => SticksChange::FromImage(Box::new(img)),
            Err(e) => return fail(e),
        },
    };
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    let backup = match data_dir() {
        Ok(d) => d
            .join("backups")
            .join(format!("antes-sticks-{slot}-{secs}.bin")),
        Err(e) => return fail(e),
    };
    let report = o8_service::Manager::new()
        .and_then(|mut m| m.write_sticks(slot, change, &backup, |_, _| true));
    let report = match report {
        Ok(Some(r)) => r,
        Ok(None) => {
            return Written {
                slot,
                message: "O controle já está com esses valores.".into(),
                error: false,
                after: None,
                undo: None,
            };
        }
        Err(e) if e.to_string().contains("is empty") => {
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
                slot,
                message: if undoing {
                    "Gravação desfeita e conferida."
                } else {
                    "Analógicos gravados no controle e conferidos."
                }
                .into(),
                error: false,
                after: report.after,
                undo: (!undoing).then_some(backup),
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

/// Equal apart from the CRC field, which a section write leaves alone.
fn same_settings(a: &ConfigImage, b: &ConfigImage) -> bool {
    a.as_bytes()[..0x0c] == b.as_bytes()[..0x0c] && a.as_bytes()[0x10..] == b.as_bytes()[0x10..]
}

fn init_writing(ui: &AppWindow, st: &Shared) {
    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_ask_write(move |undo| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_loading() {
            return;
        }
        let mut st = s.borrow_mut();
        let (job, text) = if undo {
            let Some((slot, backup)) = st.undo.clone() else {
                return;
            };
            let text = format!(
                "Perfil {}: devolver os analógicos ao que eram antes da última gravação.",
                slot + 1
            );
            (Pending::Undo { slot, backup }, text)
        } else {
            let slot = st.slot;
            let Some(img) = st.image.as_ref() else { return };
            let (left, right) = shown(img.sticks(slot), DEFAULT_STICK);
            if [left, right]
                .iter()
                .any(|r| r.end > DEFAULT_STICK.end || r.start > r.end)
            {
                status(&ui, "Faixas inválidas: nada foi gravado.", true);
                return;
            }
            let text = format!(
                "Perfil {}\nAnalógico esquerdo: {} a {}\nAnalógico direito: {} a {}",
                slot + 1,
                left.start,
                left.end,
                right.start,
                right.end
            );
            (Pending::Sticks { slot, left, right }, text)
        };
        st.pending = Some(job);
        ui.set_confirm_text(text.into());
        ui.set_confirm_write(true);
    });

    let outcome: Arc<Mutex<Option<Written>>> = Arc::default();
    let (weak, s, out) = (ui.as_weak(), st.clone(), outcome.clone());
    ui.on_do_write(move || {
        let Some(ui) = weak.upgrade() else { return };
        ui.set_confirm_write(false);
        if ui.get_loading() {
            return;
        }
        let Some(job) = s.borrow_mut().pending.take() else {
            return;
        };
        // `loading` keeps a synchronisation from starting during the write.
        ui.set_loading(true);
        ui.set_writing(true);
        let (weak, out) = (weak.clone(), out.clone());
        std::thread::spawn(move || {
            *out.lock().unwrap() = Some(write_sticks(job));
            let _ = weak.upgrade_in_event_loop(|ui| ui.invoke_write_finished());
        });
    });

    let (weak, s) = (ui.as_weak(), st.clone());
    ui.on_write_finished(move || {
        let Some(ui) = weak.upgrade() else { return };
        ui.set_loading(false);
        ui.set_writing(false);
        let Some(done) = outcome.lock().unwrap().take() else {
            return;
        };
        let mut st = s.borrow_mut();
        let mut message = done.message;
        if let Some(after) = done.after {
            if let Some(img) = st.image.as_mut() {
                // Show what the controller now has; other edits stay.
                img.set_sticks(done.slot, after.sticks(done.slot));
                let dirty = !same_settings(img, &after);
                ui.set_profile_dirty(dirty);
                if dirty {
                    message.push_str(" As outras diferenças continuam só no app.");
                }
            }
            st.undo = done.undo.map(|b| (done.slot, b));
            ui.set_can_undo(st.undo.is_some());
            show_slot(&ui, &st);
        }
        status(&ui, message, done.error);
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

fn gyro_info(img: &ConfigImage, slot: usize) -> String {
    let g = img.gyro(slot);
    format!(
        "Giroscópio: {}\nSensibilidade: {}\nCompensação da zona morta: {}",
        state_label(g.flag),
        g.sensitivity,
        g.dead_compensate
    )
}

fn macro_info(img: &ConfigImage, slot: usize) -> String {
    let m = img.macros(slot);
    let mut lines = vec![format!("Macros gravadas: {}", m.total)];
    for (i, r) in m
        .records
        .iter()
        .enumerate()
        .filter(|(_, r)| r.max_steps > 0)
    {
        let end = r.name.iter().position(|&b| b == 0).unwrap_or(r.name.len());
        lines.push(format!(
            "{}. {} ({} passos)",
            i + 1,
            String::from_utf8_lossy(&r.name[..end]),
            r.max_steps
        ));
    }
    lines.join("\n")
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
            name: img.name(i).into(),
            active: img.current_slot() as usize == i,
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
        gyro_info: gyro_info(img, slot).into(),
        macro_info: macro_info(img, slot).into(),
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
/// Which slot is which is a guess until a capture confirms it (TODO.md 2.4).
fn tag_for(index: usize) -> &'static str {
    match index {
        18 => "L4",
        19 => "R4",
        20 => "PL",
        21 => "PR",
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
                left: form.rumble_l.clamp(0.0, 2.0),
                right: form.rumble_r.clamp(0.0, 2.0),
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

fn data_dir() -> Result<PathBuf, String> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")))
        .map(|d| d.join("open-8bitdo"))
        .ok_or_else(|| "Sem pasta de dados do usuário.".to_string())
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
            "O controle não respondeu à leitura. Conecte por cabo USB e tente de novo.".to_string()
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
        let _ = weak.upgrade_in_event_loop(move |ui| {
            ui.set_loading(false);
            let had_profile = ui.get_profile_loaded();
            match result {
                Ok(_) if ui.get_profile_dirty() => status(
                    &ui,
                    "Há edições não salvas: o perfil do controle não foi recarregado.",
                    false,
                ),
                Ok(path) => {
                    let page = ui.get_page();
                    let p = path.to_string_lossy().to_string();
                    ui.set_profile_path(p.clone().into());
                    ui.invoke_open_profile(p.into());
                    if had_profile {
                        ui.set_page(page);
                    }
                    status(&ui, "Sincronizado com o controle.", false);
                }
                Err(e) if had_profile => {
                    status(&ui, format!("{e} Mostrando o último perfil salvo."), false)
                }
                Err(e) => status(&ui, e, true),
            }
        });
    });
}

pub fn init(ui: &AppWindow) {
    let st: Shared = Rc::default();
    init_writing(ui, &st);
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
        // The cache is rewritten at every synchronisation: save edits elsewhere.
        let path = match (cache_path(), edits_path()) {
            (Ok(cache), Ok(edits)) if path == cache => edits,
            _ => path,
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
                st.path = Some(path);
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
    });

    let (weak, s) = (ui.as_weak(), st);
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
    });
}

/// `open-8bitdo FILE` opens a saved profile straight away.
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
    fn crc_field_does_not_count_as_a_difference() {
        let a = blank();
        let mut b = blank();
        b.update_crc();
        assert!(same_settings(&a, &b));
        b.set_name(0, "x");
        assert!(!same_settings(&a, &b));
    }
}
