// Hide the console window on Windows builds; harmless on Linux.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod access;
mod live;
mod macros;
mod motion;
// Screenshot helper for development; not compiled into release builds.
#[cfg(debug_assertions)]
mod dev_snapshot;
mod profile;
mod rumble;
mod watch;

use std::rc::Rc;
use std::time::Duration;

use o8_core::ChargeState;
use o8_service::{BatteryReport, BatterySource, ControllerSnapshot, Manager};
use slint::{ModelRc, SharedString, Timer, TimerMode, VecModel};

slint::include_modules!();

const POLL_INTERVAL: Duration = Duration::from_secs(30);

fn main() -> Result<(), slint::PlatformError> {
    let ui = match AppWindow::new() {
        Ok(ui) => ui,
        Err(e) => fallback_to_software_renderer(e),
    };

    // Ties the window to the desktop entry (icon and name in the task bar).
    let _ = slint::set_xdg_app_id("io.github.ranieryfialho.OpenBitDo");

    // Dropping the timer would stop the watch.
    let _watch = profile::init(&ui);
    profile::open_from_args(&ui);
    macros::init(&ui);
    motion::start(&ui, |ui, snap| {
        profile::apply_live(ui, snap);
        macros::on_live(ui, snap);
    });
    live::start(ui.as_weak(), |ui, snap| {
        profile::apply_live(ui, snap);
        macros::on_live(ui, snap);
    });

    let motors = rumble::start();
    let held = motors.clone();
    // Holding L2/R2 on the vibration page vibrates, as in the official app.
    ui.on_vibration_hold(move |left, right| held.hold(rumble::Levels { left, right }));
    ui.on_vibration_test(move || {
        let both = rumble::Levels {
            left: 1.0,
            right: 1.0,
        };
        motors.pulse(both, Duration::from_millis(900));
    });

    let weak = ui.as_weak();
    ui.on_refresh(move || refresh(weak.clone()));

    let weak = ui.as_weak();
    ui.on_setup_access(move || {
        let weak = weak.clone();
        std::thread::spawn(move || {
            let result = access::install_udev_rule();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    if let Err(e) = result {
                        ui.set_error(SharedString::from(e));
                    }
                    refresh(ui.as_weak());
                }
            });
        });
    });

    let timer = Rc::new(Timer::default());
    let weak = ui.as_weak();
    timer.start(TimerMode::Repeated, POLL_INTERVAL, move || {
        refresh(weak.clone())
    });

    refresh(ui.as_weak());
    #[cfg(debug_assertions)]
    if let Some(out) = std::env::var_os("O8_SNAPSHOT") {
        dev_snapshot::run(&ui, out.into());
    }
    ui.run()
}

/// No usable OpenGL (VMs, missing Mesa): restart once with Slint's CPU renderer.
/// Slint picks its backend once per process, so a re-exec is the reliable way.
fn fallback_to_software_renderer(err: slint::PlatformError) -> ! {
    use std::os::unix::process::CommandExt;
    if std::env::var_os("SLINT_BACKEND").is_none() {
        eprintln!("OpenGL unavailable ({err}); retrying with the software renderer");
        if let Ok(exe) = std::env::current_exe() {
            let e = std::process::Command::new(exe)
                .args(std::env::args_os().skip(1))
                .env("SLINT_BACKEND", "winit-software")
                .exec();
            eprintln!("could not restart: {e}");
        }
    } else {
        eprintln!("could not open the window: {err}");
    }
    std::process::exit(1)
}

/// Scans controllers off the UI thread, then updates the window.
fn refresh(weak: slint::Weak<AppWindow>) {
    let Some(ui) = weak.upgrade() else { return };
    // Not in the middle of a read or a write of the controller.
    if ui.get_busy() || ui.get_writing() {
        return;
    }
    ui.set_busy(true);
    std::thread::spawn(move || {
        let result = Manager::new().and_then(|mut m| m.controllers());
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            match result {
                Ok(list) => {
                    let needs_permission = list
                        .iter()
                        .any(|c| matches!(c.battery, BatteryReport::NoPermission { .. }));
                    let rows: Vec<ControllerRow> = list.iter().map(to_row).collect();
                    ui.set_controllers(ModelRc::new(VecModel::from(rows)));
                    ui.set_needs_permission(needs_permission);
                    ui.set_error(SharedString::new());
                }
                Err(e) => ui.set_error(e.to_string().into()),
            }
            ui.set_busy(false);
        });
    });
}

fn to_row(c: &ControllerSnapshot) -> ControllerRow {
    let mut row = ControllerRow {
        name: c.name.clone().into(),
        connection: c.connection.to_string().into(),
        ..Default::default()
    };
    row.detail = match &c.battery {
        BatteryReport::Known { status, source } => {
            row.battery_known = status.percent.is_some();
            row.battery_percent = status.percent.unwrap_or(0).into();
            row.charging = status.state == ChargeState::Charging;
            row.low = status.is_low();
            match source {
                BatterySource::Controller => "Bateria informada pelo controle".into(),
                BatterySource::Kernel => "Bateria informada pelo Linux".into(),
            }
        }
        BatteryReport::NoPermission { .. } => "Ainda sem acesso ao controle".into(),
        BatteryReport::Unavailable { reason } => format!("Bateria indisponível: {reason}").into(),
    };
    row
}
