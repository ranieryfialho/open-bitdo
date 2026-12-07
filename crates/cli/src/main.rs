use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use o8_core::ChargeState;
use o8_service::{BatteryReport, BatterySource, ConfigImage, Manager, u2_image};

/// Manage 8BitDo controllers from the terminal.
#[derive(Parser)]
#[command(name = "o8", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List connected 8BitDo controllers.
    List {
        /// Show every HID interface instead of one line per controller.
        #[arg(long)]
        interfaces: bool,
    },
    /// Show the battery level of each controller.
    Battery,
    /// Diagnostics for protocol work. Read-only queries, no settings change.
    Probe {
        #[command(subcommand)]
        what: Probe,
    },
    /// Work with saved configuration images (no controller needed).
    Config {
        #[command(subcommand)]
        what: ConfigCmd,
    },
}

#[derive(Subcommand)]
enum Probe {
    /// Send the Ultimate 2 battery query and print the raw reply bytes.
    Battery,
    /// Read the Ultimate 2 configuration (profiles) and print it.
    Config {
        /// Also save the raw 1592-byte image to this file.
        #[arg(long)]
        save: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum ConfigCmd {
    /// Decode a saved Ultimate 2 configuration image.
    Show { file: PathBuf },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Command::Config {
        what: ConfigCmd::Show { file },
    } = &cli.command
    {
        let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
        let Some(image) = ConfigImage::from_bytes(&bytes) else {
            bail!(
                "{} is {} bytes; an Ultimate 2 image is {}",
                file.display(),
                bytes.len(),
                u2_image::IMAGE_LEN
            );
        };
        print_image(&image);
        return Ok(());
    }
    let mut manager = Manager::new()?;
    match cli.command {
        Command::Config { .. } => unreachable!("handled above"),
        Command::Probe {
            what: Probe::Config { save },
        } => {
            let results = manager.probe_config()?;
            if results.is_empty() {
                println!("No 8BitDo controller found.");
            }
            let mut saved = false;
            for (dev, image) in results {
                println!(
                    "{}  {:04x}:{:04x} if={} usage={:04x}:{:04x}",
                    dev.path,
                    dev.vendor_id,
                    dev.product_id,
                    dev.interface_number,
                    dev.usage_page,
                    dev.usage
                );
                match image {
                    Ok(image) => {
                        print_image(&image);
                        if let (Some(path), false) = (&save, saved) {
                            std::fs::write(path, image.as_bytes())
                                .with_context(|| format!("writing {}", path.display()))?;
                            println!("  saved to {}", path.display());
                            saved = true;
                        }
                    }
                    Err(e) => println!("  error: {e}"),
                }
            }
        }
        Command::List { interfaces: true } => {
            for d in manager.interfaces()? {
                println!(
                    "{}  {:04x}:{:04x}  if={} usage={:04x}:{:04x}  {:<11} {}",
                    d.path,
                    d.vendor_id,
                    d.product_id,
                    d.interface_number,
                    d.usage_page,
                    d.usage,
                    d.connection.to_string(),
                    d.product_name.as_deref().unwrap_or("-"),
                );
            }
        }
        Command::List { interfaces: false } => {
            let controllers = manager.controllers()?;
            if controllers.is_empty() {
                println!("No 8BitDo controller found.");
            }
            for c in controllers {
                let guess = if c.model_confirmed {
                    ""
                } else {
                    " (model not confirmed on hardware)"
                };
                println!(
                    "{}{guess}  [{}]  {} interface(s)",
                    c.name,
                    c.connection,
                    c.interfaces.len()
                );
            }
        }
        Command::Battery => {
            for c in manager.controllers()? {
                println!("{}: {}", c.name, describe(&c.battery));
            }
        }
        Command::Probe {
            what: Probe::Battery,
        } => {
            let results = manager.probe_battery_raw()?;
            if results.is_empty() {
                println!("No 8BitDo controller found.");
            }
            for (dev, reply) in results {
                let head = format!(
                    "{}  {:04x}:{:04x} if={} usage={:04x}:{:04x}",
                    dev.path,
                    dev.vendor_id,
                    dev.product_id,
                    dev.interface_number,
                    dev.usage_page,
                    dev.usage
                );
                match reply {
                    Ok(bytes) => {
                        let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
                        println!("{head}\n  reply: {}", hex.join(" "));
                    }
                    Err(e) => println!("{head}\n  error: {e}"),
                }
            }
        }
    }
    Ok(())
}

fn describe(report: &BatteryReport) -> String {
    match report {
        BatteryReport::Known { status, source } => {
            let level = status
                .percent
                .map_or("level unknown".into(), |p| format!("{p}%"));
            let state = match status.state {
                ChargeState::Charging => ", charging",
                ChargeState::Full => ", full",
                ChargeState::Discharging => "",
                ChargeState::Unknown => "",
            };
            let src = match source {
                BatterySource::Controller => "controller",
                BatterySource::Kernel => "kernel",
            };
            format!("{level}{state} (from {src})")
        }
        BatteryReport::NoPermission { path } => {
            format!(
                "no permission to open {path}. Install the udev rule: packaging/udev/60-open-8bitdo.rules"
            )
        }
        BatteryReport::Unavailable { reason } => format!("unavailable ({reason})"),
    }
}

fn flag(v: u32) -> &'static str {
    match v {
        u2_image::FLAG_ENABLED => "custom",
        u2_image::FLAG_DISABLED => "off",
        0 => "default",
        _ => "?",
    }
}

fn print_image(img: &ConfigImage) {
    println!(
        "  mode {}  active slot {}  crc {:#06x}",
        img.gamepad_mode(),
        img.current_slot(),
        img.crc_value()
    );
    let defaults = u2_image::default_keys(img.gamepad_mode());
    for slot in 0..u2_image::SLOTS {
        let name = img.name(slot);
        println!(
            "  slot {slot}: {:?}  [flag {:#010x}]",
            if name.is_empty() { "-" } else { &name },
            img.slot_flag(slot)
        );

        let b = img.buttons(slot);
        let changed: Vec<String> = b
            .keys
            .iter()
            .zip(defaults)
            .enumerate()
            .filter(|(_, (k, d))| *k != d)
            .map(|(i, (k, d))| {
                let show = |c: u32| u2_image::button::describe(c).unwrap_or_else(|| "-".into());
                format!("#{i} {}→{}", show(d), show(*k))
            })
            .collect();
        println!(
            "    buttons  {:<7} {}",
            flag(b.flag),
            if changed.is_empty() {
                "as default".into()
            } else {
                changed.join(", ")
            }
        );

        let st = img.sticks(slot);
        println!(
            "    sticks   {:<7} L {}..{}  R {}..{}",
            flag(st.flag),
            st.left.start,
            st.left.end,
            st.right.start,
            st.right.end
        );
        let tr = img.triggers(slot);
        println!(
            "    triggers {:<7} L {}..{}  R {}..{}",
            flag(tr.flag),
            tr.left.start,
            tr.left.end,
            tr.right.start,
            tr.right.end
        );
        let ru = img.rumble(slot);
        let xr = img.xinput_rumble(slot);
        println!(
            "    rumble   {:<7} L x{:.2}  R x{:.2}  (xinput {} L {}..{} R {}..{})",
            flag(ru.flag),
            ru.left,
            ru.right,
            flag(xr.flag),
            xr.left.start,
            xr.left.end,
            xr.right.start,
            xr.right.end
        );
        let sp = img.special(slot);
        println!("    special  {:<7} {:#010x}", flag(sp.flag), sp.feature);
        let g = img.gyro(slot);
        println!(
            "    gyro     {:<7} keys {:#x} trigger {} sensitivity {} dead {} mapping {}",
            flag(g.flag),
            g.keys_map,
            g.trigger_mode,
            g.sensitivity,
            g.dead_compensate,
            g.mapping_type
        );
        let m = img.macros(slot);
        println!("    macros   {:<7} {} recorded", flag(m.flag), m.total);
        let (d, h, s) = (
            img.light_dynamic(slot),
            img.light_hotwheel(slot),
            img.light_single(slot),
        );
        println!(
            "    lights   dynamic {} #{:08x}  hotwheel {} #{:08x} speed {}  single {}",
            flag(d.flag),
            d.color,
            flag(h.flag),
            h.color,
            h.speed,
            flag(s.flag)
        );
    }
}
