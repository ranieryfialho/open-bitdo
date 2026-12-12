//! Development aid, compiled in debug builds only (see `tools/ui-shot.sh`).

use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};

use crate::AppWindow;

/// Development aid: `O8_SNAPSHOT=out.ppm [O8_PAGE=n] [O8_BACK=1] [O8_SIZE=WxH]` writes a picture of the window and exits.
pub fn run(ui: &AppWindow, out: std::path::PathBuf) {
    if let Some((w, h)) = std::env::var("O8_SIZE").ok().and_then(|v| {
        let (w, h) = v.split_once('x')?;
        Some((w.parse().ok()?, h.parse().ok()?))
    }) {
        ui.window().set_size(slint::LogicalSize::new(w, h));
    }
    if let Some(p) = std::env::var("O8_PAGE").ok().and_then(|v| v.parse().ok()) {
        ui.set_page(p);
    }
    ui.set_back_view(std::env::var_os("O8_BACK").is_some());
    ui.set_light_body(std::env::var_os("O8_LIGHT").is_some());
    if let Some(p) = std::env::var("O8_PICK").ok().and_then(|v| v.parse().ok()) {
        ui.set_picking(p);
    }
    if std::env::var_os("O8_CONFIRM").is_some() {
        ui.invoke_ask_write(false);
    }
    let weak = ui.as_weak();
    let timer = Rc::new(Timer::default());
    let t = timer.clone();
    timer.start(
        TimerMode::SingleShot,
        Duration::from_millis(800),
        move || {
            let _keep = &t;
            if let Some(ui) = weak.upgrade() {
                match ui.window().take_snapshot() {
                    Ok(buf) => {
                        let mut data =
                            format!("P6\n{} {}\n255\n", buf.width(), buf.height()).into_bytes();
                        for px in buf.as_slice() {
                            data.extend_from_slice(&[px.r, px.g, px.b]);
                        }
                        let _ = std::fs::write(&out, data);
                    }
                    Err(e) => eprintln!("snapshot failed: {e}"),
                }
            }
            let _ = slint::quit_event_loop();
        },
    );
    std::mem::forget(timer);
}
