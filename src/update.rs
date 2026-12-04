//! Mise à jour en un clic depuis les Releases GitHub de padeck-prod.
//!
//! Sous Windows, un exe en cours d'exécution peut être renommé mais pas écrasé :
//! on renomme l'actuel en `padeck.old.exe`, on pose le nouveau à sa place, on le lance
//! avec `--after-update` (il attend que le port se libère) puis l'ancien se termine.

use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::time::Duration;

const REPO: &str = "overnite22/padeck-prod";
const ASSET: &str = "padeck.exe";
const MAX_SIZE: u64 = 64 << 20;

/// Version courante (surchargeable à la compilation pour les tests).
pub fn current() -> &'static str {
    option_env!("PADECK_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
}

fn api_base() -> String {
    std::env::var("PADECK_UPDATE_API")
        .ok()
        .or(option_env!("PADECK_UPDATE_API").map(String::from))
        .unwrap_or_else(|| "https://api.github.com".into())
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(120))
        .user_agent(&format!("padeck/{}", current()))
        .build()
}

pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let s = s.trim().trim_start_matches('v');
    let core = s.split(['-', '+']).next()?;
    let mut it = core.split('.').map(|p| p.parse::<u32>().ok());
    Some((it.next()??, it.next().flatten().unwrap_or(0), it.next().flatten().unwrap_or(0)))
}

#[derive(Serialize, Clone, Default)]
pub struct Check {
    pub current: String,
    pub latest: String,
    pub newer: bool,
    pub notes: String,
    pub url: String,
    /// La mise à jour automatique est possible (Windows + exe présent dans la release).
    pub can_apply: bool,
    #[serde(skip)]
    exe_url: String,
    #[serde(skip)]
    sha_url: String,
}

pub fn check() -> Result<Check, String> {
    let url = format!("{}/repos/{REPO}/releases/latest", api_base());
    let v: serde_json::Value = match agent().get(&url).set("Accept", "application/vnd.github+json").call() {
        Ok(r) => r.into_json().map_err(|e| format!("Réponse GitHub illisible : {e}"))?,
        Err(ureq::Error::Status(404, _)) => return Err("Aucune version publiée pour l'instant".into()),
        Err(e) => return Err(format!("Impossible de joindre GitHub : {e}")),
    };
    let latest = v["tag_name"].as_str().unwrap_or("").trim_start_matches('v').to_string();
    let asset = |name: &str| {
        v["assets"]
            .as_array()
            .and_then(|a| a.iter().find(|x| x["name"] == name))
            .and_then(|x| x["browser_download_url"].as_str())
            .unwrap_or("")
            .to_string()
    };
    let newer = match (parse_version(&latest), parse_version(current())) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    };
    let exe_url = asset(ASSET);
    Ok(Check {
        current: current().into(),
        newer,
        notes: v["body"].as_str().unwrap_or("").chars().take(4000).collect(),
        url: v["html_url"].as_str().unwrap_or("").into(),
        can_apply: cfg!(windows) && !exe_url.is_empty(),
        sha_url: asset(&format!("{ASSET}.sha256")),
        exe_url,
        latest,
    })
}

fn download(url: &str) -> Result<Vec<u8>, String> {
    let r = agent().get(url).call().map_err(|e| format!("Téléchargement : {e}"))?;
    let mut buf = Vec::new();
    r.into_reader().take(MAX_SIZE + 1).read_to_end(&mut buf).map_err(|e| format!("Téléchargement : {e}"))?;
    if buf.len() as u64 > MAX_SIZE {
        return Err("Fichier de mise à jour anormalement gros".into());
    }
    Ok(buf)
}

/// Télécharge, vérifie et installe la nouvelle version, puis la lance. L'appelant doit quitter ensuite.
pub fn apply() -> Result<String, String> {
    let c = check()?;
    if !c.newer {
        return Err(format!("Déjà à jour ({})", c.current));
    }
    if !c.can_apply {
        return Err("Mise à jour automatique indisponible : télécharge l'exe depuis la page de la version".into());
    }
    let data = download(&c.exe_url)?;
    if data.len() < 100_000 || &data[..2] != b"MZ" {
        return Err("Le fichier téléchargé n'est pas un exécutable Windows".into());
    }
    if !c.sha_url.is_empty() {
        let expected = String::from_utf8_lossy(&download(&c.sha_url)?).split_whitespace().next().unwrap_or("").to_ascii_lowercase();
        let got = hex::encode(Sha256::digest(&data));
        if expected != got {
            return Err("Empreinte SHA-256 incorrecte : mise à jour annulée".into());
        }
    }
    install(&data)?;
    tracing::info!("mise à jour {} → {} installée, redémarrage", c.current, c.latest);
    Ok(c.latest)
}

fn install(data: &[u8]) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let old = exe.with_file_name("padeck.old.exe");
    let new = exe.with_file_name("padeck.new.exe");
    std::fs::write(&new, data).map_err(|e| format!("Écriture de {} : {e}", new.display()))?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).map_err(|e| {
        let _ = std::fs::remove_file(&new);
        format!("Remplacement impossible (dossier protégé ?) : {e}")
    })?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(format!("Remplacement impossible : {e}"));
    }
    if let Err(e) = std::process::Command::new(&exe).arg("--after-update").spawn() {
        // Retour arrière : on remet l'ancienne version en place.
        let _ = std::fs::rename(&exe, &new);
        let _ = std::fs::rename(&old, &exe);
        return Err(format!("Lancement de la nouvelle version : {e}"));
    }
    Ok(())
}

/// Au démarrage : supprime l'ancienne version laissée par une mise à jour.
pub fn cleanup() {
    if let Ok(exe) = std::env::current_exe() {
        let old = exe.with_file_name("padeck.old.exe");
        for _ in 0..20 {
            if !old.exists() || std::fs::remove_file(&old).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parse_version;
    #[test]
    fn versions() {
        assert_eq!(parse_version("v0.3.0"), Some((0, 3, 0)));
        assert_eq!(parse_version("1.2"), Some((1, 2, 0)));
        assert_eq!(parse_version("v1.2.3-beta"), Some((1, 2, 3)));
        assert!(parse_version("v0.10.0") > parse_version("0.9.9"));
        assert_eq!(parse_version("abc"), None);
    }
}
