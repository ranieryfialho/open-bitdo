use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use o8_core::ChargeState;
use o8_service::{
    BatteryReport, BatterySource, ConfigImage, Manager, RangeChange, RangeSection, Verdict,
    u2_image,
};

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
    /// Write settings to the controller. Only the stick ranges so far; read
    /// the safety notes in `o8 write sticks --help` first.
    Write {
        #[command(subcommand)]
        what: WriteCmd,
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
    /// Read which light mode the controller is in.
    Theme,
    /// Read the start of a macro's step memory.
    Macro {
        /// Profile, 0..=2.
        #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u8).range(..3))]
        slot: u8,
        /// Macro, 0..=3.
        #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u8).range(..4))]
        index: u8,
        /// Bytes to read, up to 4096.
        #[arg(long, default_value_t = 64, value_parser = clap::value_parser!(u16).range(1..=4096))]
        len: u16,
        /// `gamepad_mode` of the profile (3 on the tested controller).
        #[arg(long, default_value_t = 3)]
        mode: u8,
    },
    /// Read the Ultimate 2 configuration (profiles) and print it.
    Config {
        /// Also save the raw 1592-byte image to this file.
        #[arg(long)]
        save: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum WriteCmd {
    /// Replace or erase the steps of one macro. Only the step memory: the
    /// macro's record in the configuration image is not touched. The old
    /// 4096 bytes are saved first and the result is read back.
    Macro {
        /// Profile, 0..=2.
        #[arg(long, value_parser = clap::value_parser!(u8).range(..3))]
        slot: u8,
        /// Macro, 0..=3.
        #[arg(long, value_parser = clap::value_parser!(u8).range(..4))]
        index: u8,
        /// Raw steps to write, 10 bytes each.
        #[arg(long, required_unless_present = "erase", conflicts_with = "erase")]
        from_file: Option<PathBuf>,
        /// Leave the macro's area empty.
        #[arg(long)]
        erase: bool,
        /// `gamepad_mode` of the profile (3 on the tested controller).
        #[arg(long, default_value_t = 3)]
        mode: u8,
        /// Where to save the old area (never overwritten).
        #[arg(long)]
        backup: PathBuf,
    },
    /// Change the stick ranges of one profile slot on the controller.
    ///
    /// Safety: the whole image is read first and saved to a backup file
    /// (never overwritten); only the 8 bytes of the sticks record are sent;
    /// the image is read back and compared, and the old bytes are put back if
    /// it does not match. Undo later with `--from-file <backup>`.
    /// First use on a real controller: this has only been tested against a
    /// simulator. Ranges are 0..128 (the factory default).
    Sticks {
        /// Profile slot to change (0, 1 or 2).
        #[arg(long)]
        slot: usize,
        /// Left stick range, e.g. 0..128 (start..end).
        #[arg(long, value_parser = parse_range, conflicts_with = "from_file")]
        left: Option<u2_image::Range8>,
        /// Right stick range, e.g. 0..128.
        #[arg(long, value_parser = parse_range, conflicts_with = "from_file")]
        right: Option<u2_image::Range8>,
        /// Copy the sticks of this slot from a saved image instead (undo).
        #[arg(long)]
        from_file: Option<PathBuf>,
        /// Where to save the image read before writing.
        /// Default: ~/.local/share/open-8bitdo/backups/antes-sticks-<slot>-<time>.bin
        #[arg(long)]
        backup: Option<PathBuf>,
        /// Do not ask for confirmation.
        #[arg(long)]
        yes: bool,
    },
}

/// `START..END`, both 0..=128 and START <= END.
fn parse_range(text: &str) -> std::result::Result<u2_image::Range8, String> {
    let (a, b) = text
        .split_once("..")
        .ok_or("use the form START..END, e.g. 0..128")?;
    let num = |t: &str| {
        t.trim()
            .parse::<u8>()
            .ok()
            .filter(|v| *v <= 128)
            .ok_or_else(|| format!("{t:?} is not a number from 0 to 128"))
    };
    let (start, end) = (num(a)?, num(b)?);
    if start > end {
        return Err("START must not be above END".into());
    }
    Ok(u2_image::Range8 { start, end })
}

fn describe_sticks(img: &ConfigImage, slot: usize) -> String {
    let p = img.sticks(slot);
    format!(
        "flag {:#010x}  L {}..{}  R {}..{}",
        p.flag, p.left.start, p.left.end, p.right.start, p.right.end
    )
}

fn default_backup(slot: usize) -> Result<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .context("no HOME to put the backup in; pass --backup")?;
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    Ok(base
        .join("open-8bitdo/backups")
        .join(format!("antes-sticks-{slot}-{secs}.bin")))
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
        Command::Write {
            what:
                WriteCmd::Macro {
                    slot,
                    index,
                    from_file,
                    erase: _,
                    mode,
                    backup,
                },
        } => {
            let data = match from_file {
                Some(path) => std::fs::read(path)?,
                None => Vec::new(),
            };
            manager.write_macro(mode, slot, index.into(), &data, &backup)?;
            println!(
                "macro {index} do slot {slot}: {} bytes gravados e conferidos",
                data.len()
            );
        }
        Command::Write {
            what:
                WriteCmd::Sticks {
                    slot,
                    left,
                    right,
                    from_file,
                    backup,
                    yes,
                },
        } => {
            let change = match from_file {
                Some(file) => {
                    let bytes = std::fs::read(&file)
                        .with_context(|| format!("reading {}", file.display()))?;
                    let img = ConfigImage::from_bytes(&bytes).with_context(|| {
                        format!("{} is not a configuration image", file.display())
                    })?;
                    RangeChange::FromImage(Box::new(img))
                }
                None if left.is_none() && right.is_none() => {
                    bail!("give --left and/or --right, or --from-file")
                }
                None => RangeChange::Set { left, right },
            };
            let backup = match backup {
                Some(p) => p,
                None => default_backup(slot)?,
            };
            let mut asked = false;
            let outcome = manager.write_ranges(
                slot,
                RangeSection::Sticks,
                change,
                &backup,
                |before, edited| {
                    asked = true;
                    println!("Slot {slot}, sticks:");
                    println!("  now:    {}", describe_sticks(before, slot));
                    println!("  after:  {}", describe_sticks(edited, slot));
                    println!("Backup of the whole image: {}", backup.display());
                    if yes {
                        return true;
                    }
                    use std::io::{BufRead, IsTerminal, Write};
                    if !std::io::stdin().is_terminal() {
                        println!("Not a terminal and no --yes: nothing written.");
                        return false;
                    }
                    print!("This writes to the controller. Type \"write\" to continue: ");
                    let _ = std::io::stdout().flush();
                    let mut line = String::new();
                    std::io::stdin().lock().read_line(&mut line).is_ok() && line.trim() == "write"
                },
            )?;
            match outcome {
                None if !asked => println!("Already like that: nothing to write."),
                None => println!("Nothing written."),
                Some(report) => match report.verdict {
                    Verdict::Verified { outside_changes } => {
                        println!("Written and read back: it matches.");
                        if !outside_changes.is_empty() {
                            println!(
                                "Note: {} byte(s) elsewhere changed by themselves, first at {:#x}.",
                                outside_changes.len(),
                                outside_changes[0]
                            );
                        }
                        println!(
                            "To undo: o8 write sticks --slot {slot} --from-file {} --yes",
                            backup.display()
                        );
                    }
                    Verdict::Mismatch {
                        bad_offsets,
                        restored,
                    } => bail!(
                        "read-back differs at {} byte(s) (first {:#x}); old values {}. Backup: {}",
                        bad_offsets.len(),
                        bad_offsets[0],
                        if restored {
                            "put back"
                        } else {
                            "NOT confirmed back"
                        },
                        backup.display()
                    ),
                    Verdict::Failed { error, restored } => bail!(
                        "write failed: {error}; old values {}. Backup: {}",
                        if restored {
                            "put back"
                        } else {
                            "NOT confirmed back"
                        },
                        backup.display()
                    ),
                },
            }
        }
        Command::Probe { what: Probe::Theme } => println!("light mode: {}", manager.read_theme()?),
        Command::Probe {
            what:
                Probe::Macro {
                    slot,
                    index,
                    len,
                    mode,
                },
        } => {
            let data = manager.read_macro(mode, slot, index.into(), len.into())?;
            for (n, row) in data.chunks(16).enumerate() {
                let hex: Vec<String> = row.iter().map(|b| format!("{b:02x}")).collect();
                println!("{:04x}  {}", n * 16, hex.join(" "));
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_parse_and_are_checked() {
        let r = parse_range("17..128").unwrap();
        assert_eq!((r.start, r.end), (17, 128));
        assert!(parse_range("0..129").is_err());
        assert!(parse_range("90..10").is_err());
        assert!(parse_range("-1..10").is_err());
        assert!(parse_range("10").is_err());
        assert!(parse_range("a..b").is_err());
    }
}
