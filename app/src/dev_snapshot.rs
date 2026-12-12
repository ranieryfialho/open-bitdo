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
    if let Ok(script) = std::env::var("O8_SCRIPT") {
        drive(ui.as_weak(), script, out);
        return;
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
                save_picture(&ui, &out);
            }
            let _ = slint::quit_event_loop();
        },
    );
    std::mem::forget(timer);
}

fn save_picture(ui: &AppWindow, out: &std::path::Path) {
    match ui.window().take_snapshot() {
        Ok(buf) => {
            let mut data = format!("P6\n{} {}\n255\n", buf.width(), buf.height()).into_bytes();
            for px in buf.as_slice() {
                data.extend_from_slice(&[px.r, px.g, px.b]);
            }
            let _ = std::fs::write(out, data);
        }
        Err(e) => eprintln!("snapshot failed: {e}"),
    }
}

/// End-to-end testing of the real window: `O8_SCRIPT="wait:MS;click:X,Y;
/// drag:X1,Y1,X2,Y2;type:TEXT;key:enter|backspace"` feeds pointer events (logical pixels) and then writes
/// the picture to `out`.
fn drive(weak: slint::Weak<AppWindow>, script: String, out: std::path::PathBuf) {
    use slint::LogicalPosition;
    use slint::platform::{PointerEventButton, WindowEvent};

    let send = |weak: &slint::Weak<AppWindow>, event: WindowEvent| {
        let _ = weak.upgrade_in_event_loop(move |ui| ui.window().dispatch_event(event));
        std::thread::sleep(Duration::from_millis(60));
    };
    let button = PointerEventButton::Left;
    std::thread::spawn(move || {
        for step in script.split(';') {
            let Some((what, args)) = step.trim().split_once(':') else {
                continue;
            };
            let press = |text: slint::SharedString| {
                send(&weak, WindowEvent::KeyPressed { text: text.clone() });
                send(&weak, WindowEvent::KeyReleased { text });
            };
            match (what, args) {
                ("type", text) => {
                    text.chars().for_each(|c| press(c.to_string().into()));
                    continue;
                }
                ("key", "enter") => {
                    press(slint::platform::Key::Return.into());
                    continue;
                }
                ("key", "backspace") => {
                    press(slint::platform::Key::Backspace.into());
                    continue;
                }
                _ => {}
            }
            let n: Vec<f32> = args.split(',').filter_map(|v| v.parse().ok()).collect();
            match (what, n.as_slice()) {
                ("wait", [ms]) => std::thread::sleep(Duration::from_millis(*ms as u64)),
                ("click" | "drag", [x, y, rest @ ..]) => {
                    let from = LogicalPosition::new(*x, *y);
                    let to = match rest {
                        [x, y] => LogicalPosition::new(*x, *y),
                        _ => from,
                    };
                    send(&weak, WindowEvent::PointerMoved { position: from });
                    send(
                        &weak,
                        WindowEvent::PointerPressed {
                            position: from,
                            button,
                        },
                    );
                    // In steps, as a hand moves: a jump would hide drag bugs.
                    for step in 1..=8 {
                        let t = step as f32 / 8.0;
                        let position = LogicalPosition::new(
                            from.x + (to.x - from.x) * t,
                            from.y + (to.y - from.y) * t,
                        );
                        send(&weak, WindowEvent::PointerMoved { position });
                    }
                    send(
                        &weak,
                        WindowEvent::PointerReleased {
                            position: to,
                            button,
                        },
                    );
                }
                _ => eprintln!("O8_SCRIPT: bad step {step:?}"),
            }
        }
        let _ = weak.upgrade_in_event_loop(move |ui| {
            save_picture(&ui, &out);
            let _ = slint::quit_event_loop();
        });
    });
}
