//! Règle entrante du pare-feu Windows pour que le téléphone puisse joindre l'agent.

use serde::Serialize;

#[derive(Serialize, Default)]
pub struct Status {
    pub supported: bool,
    /// La règle « Padeck » existe.
    pub rule: bool,
    /// Au moins une connexion est classée « Public » (la règle ne s'y applique pas).
    pub public_network: bool,
}

#[cfg(windows)]
mod imp {
    use super::Status;
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const NO_WINDOW: u32 = 0x0800_0000;

    fn ps(script: &str) -> Option<String> {
        let o = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .creation_flags(NO_WINDOW)
            .output()
            .ok()?;
        Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
    }

    pub fn status() -> Status {
        let rule = Command::new("netsh")
            .args(["advfirewall", "firewall", "show", "rule", "name=Padeck"])
            .creation_flags(NO_WINDOW)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        let public_network = ps("(Get-NetConnectionProfile | Where-Object NetworkCategory -eq 'Public' | Measure-Object).Count")
            .and_then(|s| s.parse::<u32>().ok())
            .is_some_and(|n| n > 0);
        Status { supported: true, rule, public_network }
    }

    /// Ajoute la règle (réseaux privés/domaine) via une élévation UAC.
    pub fn allow(port: u16) -> Result<(), String> {
        let args = format!(
            "advfirewall firewall add rule name=Padeck dir=in action=allow protocol=TCP localport={port} profile=private,domain"
        );
        let script = format!(
            "$p = Start-Process netsh -ArgumentList '{args}' -Verb RunAs -WindowStyle Hidden -Wait -PassThru; exit $p.ExitCode"
        );
        let o = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .creation_flags(NO_WINDOW)
            .output()
            .map_err(|e| e.to_string())?;
        if o.status.success() && status().rule {
            Ok(())
        } else {
            Err("Autorisation refusée ou annulée".into())
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Status;
    pub fn status() -> Status {
        Status::default()
    }
    pub fn allow(_port: u16) -> Result<(), String> {
        Err("Disponible uniquement sous Windows".into())
    }
}

pub use imp::{allow, status};
