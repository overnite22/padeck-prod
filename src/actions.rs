//! Exécution des actions d'un bouton (appelé depuis un thread bloquant).

use crate::input;
use crate::discord::Cmd;
use crate::model::{Action, DiscordCfg};
use std::process::Command;
use std::time::Duration;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct Ctx {
    pub discord: DiscordCfg,
    pub dc: tokio::sync::mpsc::UnboundedSender<Cmd>,
    pub vm: tokio::sync::mpsc::UnboundedSender<crate::voicemod::Cmd>,
    pub sp: std::sync::mpsc::Sender<crate::spotify::Cmd>,
    pub obs: tokio::sync::mpsc::UnboundedSender<crate::obs::Cmd>,
    pub device: Option<String>,
}

pub fn run(a: &Action, ctx: &Ctx) -> Result<(), String> {
    let discord = &ctx.discord;
    match a {
        Action::Hotkey { keys } => input::hotkey(keys),
        Action::Text { text } => input::text(text),
        Action::Media { key } => input::media(key),
        Action::Delay { ms } => {
            std::thread::sleep(Duration::from_millis((*ms).min(60_000)));
            Ok(())
        }
        Action::Url { url } => {
            let u = url.trim();
            if !(u.starts_with("http://") || u.starts_with("https://") || u.contains(':')) {
                return Err(format!("URL invalide : {u}"));
            }
            open::that_detached(u).map_err(|e| format!("Ouverture de {u} : {e}"))
        }
        Action::Launch { path, args } => launch(path.trim(), args),
        Action::Powershell { script } => powershell(script),
        Action::Discord { op, channel } if discord.rpc() => {
            let device = ctx.device.clone();
            let cmd = match op.as_str() {
                "mute" | "deafen" => Cmd::Toggle { op: op.clone(), device },
                "leave" => Cmd::Leave { device },
                "join" if !channel.trim().is_empty() => Cmd::Join { channel: channel.trim().to_string(), device },
                "join" => return Err("Identifiant du salon vocal manquant".into()),
                o => return Err(format!("Action Discord inconnue : {o}")),
            };
            ctx.dc.send(cmd).map_err(|_| "Module Discord arrêté".to_string())
        }
        Action::Discord { op, .. } => {
            let keys = match op.as_str() {
                "mute" => &discord.mute_hotkey,
                "deafen" => &discord.deafen_hotkey,
                "leave" | "join" => return Err("Salons vocaux : active la connexion directe à Discord (Réglages)".into()),
                o => return Err(format!("Action Discord inconnue : {o}")),
            };
            if keys.trim().is_empty() {
                return Err("Raccourci Discord non configuré (Réglages de l'éditeur)".into());
            }
            input::hotkey(keys)
        }
        Action::Voicemod { op, id } => {
            if matches!(op.as_str(), "voice" | "sound") && id.trim().is_empty() {
                return Err("Choisis la voix ou le son dans l'éditeur".into());
            }
            ctx.vm
                .send(crate::voicemod::Cmd::Run { op: op.clone(), id: id.trim().to_string(), device: ctx.device.clone() })
                .map_err(|_| "Module Voicemod arrêté".to_string())
        }
        Action::Spotify { op, uri } => {
            if op == "play_uri" && uri.trim().is_empty() {
                return Err("Colle le lien Spotify de la playlist dans l'éditeur".into());
            }
            ctx.sp
                .send(crate::spotify::Cmd::Run { op: op.clone(), uri: uri.clone(), device: ctx.device.clone() })
                .map_err(|_| "Module Spotify arrêté".to_string())
        }
        Action::Obs { op, name, scene } => {
            if matches!(op.as_str(), "scene" | "mute" | "source") && name.trim().is_empty() {
                return Err("Choisis la scène ou la source OBS dans l'éditeur".into());
            }
            ctx.obs
                .send(crate::obs::Cmd::Run { op: op.clone(), name: name.clone(), scene: scene.clone(), device: ctx.device.clone() })
                .map_err(|_| "Module OBS arrêté".to_string())
        }
        Action::Page { .. } | Action::Back | Action::Unknown => Ok(()),
    }
}

fn launch(path: &str, args: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("Aucun programme indiqué".into());
    }
    let args = split_args(args);
    if args.is_empty() {
        // Gère .exe, .lnk, documents, dossiers… via l'association Windows.
        return open::that_detached(path).map_err(|e| format!("Lancement de {path} : {e}"));
    }
    let mut c = Command::new(path);
    c.args(&args);
    #[cfg(windows)]
    c.creation_flags(0x0000_0008); // DETACHED_PROCESS
    c.spawn().map(|_| ()).map_err(|e| format!("Lancement de {path} : {e}"))
}

fn powershell(script: &str) -> Result<(), String> {
    let mut c = Command::new(if cfg!(windows) { "powershell" } else { "pwsh" });
    c.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script]);
    #[cfg(windows)]
    c.creation_flags(CREATE_NO_WINDOW);
    let mut child = c.spawn().map_err(|e| format!("PowerShell : {e}"))?;
    // On n'attend pas la fin du script, mais on récupère le processus pour éviter les zombies.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Découpe des arguments en respectant les guillemets doubles.
pub fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut has = false;
    for ch in s.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                has = true;
            }
            c if c.is_whitespace() && !quoted => {
                if has {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            c => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::split_args;
    #[test]
    fn args() {
        assert_eq!(split_args(r#"-a "C:\Program Files\x" b"#), vec!["-a", r"C:\Program Files\x", "b"]);
        assert_eq!(split_args("  "), Vec::<String>::new());
        assert_eq!(split_args(r#""""#), vec![""]);
    }
}
