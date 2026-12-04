//! Lancement au démarrage de session (clé Run de l'utilisateur, sans droits admin).

#[cfg(windows)]
mod imp {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

    fn reg(args: &[&str]) -> std::io::Result<std::process::Output> {
        Command::new("reg").args(args).creation_flags(0x0800_0000).output()
    }

    pub fn enabled() -> bool {
        reg(&["query", KEY, "/v", "Padeck"]).map(|o| o.status.success()).unwrap_or(false)
    }

    pub fn set(on: bool) -> Result<(), String> {
        let out = if on {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let val = format!("\"{}\"", exe.display());
            reg(&["add", KEY, "/v", "Padeck", "/t", "REG_SZ", "/d", &val, "/f"])
        } else {
            if !enabled() {
                return Ok(());
            }
            reg(&["delete", KEY, "/v", "Padeck", "/f"])
        }
        .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn enabled() -> bool {
        false
    }
    pub fn set(_on: bool) -> Result<(), String> {
        Err("Disponible uniquement sous Windows".into())
    }
}

pub use imp::{enabled, set};
