//! One-time setup of the udev rule for formats that cannot ship it
//! (AppImage, Flatpak, tarball). Native packages install it themselves.

use std::io::Write;
use std::process::{Command, Stdio};

const RULE: &str = include_str!("../../packaging/udev/60-open-bitdo.rules");
const TARGET: &str = "/etc/udev/rules.d/60-open-bitdo.rules";

/// Writes the rule as root through polkit (`pkexec`), then re-triggers udev.
/// The rule travels on stdin so this also works from inside a Flatpak sandbox.
pub fn install_udev_rule() -> Result<(), String> {
    let script = format!(
        "cat > {TARGET} && udevadm control --reload-rules && udevadm trigger --subsystem-match=hidraw"
    );
    let mut cmd = if std::env::var_os("FLATPAK_ID").is_some() {
        let mut c = Command::new("flatpak-spawn");
        c.args(["--host", "pkexec", "sh", "-c", &script]);
        c
    } else {
        let mut c = Command::new("pkexec");
        c.args(["sh", "-c", &script]);
        c
    };
    let mut child = cmd
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("não foi possível abrir o pkexec: {e}"))?;
    child
        .stdin
        .take()
        .expect("stdin is piped")
        .write_all(RULE.as_bytes())
        .map_err(|e| e.to_string())?;
    let status = child.wait().map_err(|e| e.to_string())?;
    match status.code() {
        Some(0) => Ok(()),
        // pkexec: 126 = dismissed by the user, 127 = not authorized.
        Some(126) | Some(127) => Err("A configuração de acesso foi cancelada.".into()),
        _ => Err(format!("A configuração de acesso falhou ({status}).")),
    }
}
