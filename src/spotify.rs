//! Spotify Web API (compte Premium du propriétaire de l'appli, règles « Development Mode » 2026).
//!
//! Authentification OAuth « PKCE » : seul le Client ID de l'appli créée par l'utilisateur est
//! nécessaire. Redirection sur l'adresse de bouclage (http://127.0.0.1:PORT/spotify/callback),
//! « localhost » étant refusé par Spotify. Un thread interroge l'état du lecteur toutes les 3 s.

use crate::app::{now, App, Event};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;

const SCOPES: &str = "user-read-playback-state user-modify-playback-state user-read-currently-playing user-library-read user-library-modify";

pub enum Cmd {
    Run { op: String, uri: String, device: Option<String> },
    Refresh,
}

#[derive(Clone, Serialize, Default)]
pub struct Status {
    /// off | needs_login | connected | error
    pub state: String,
    pub message: String,
    pub user: String,
    pub playing: Option<bool>,
    pub shuffle: Option<bool>,
    /// off | context | track
    pub repeat: Option<String>,
    pub liked: Option<bool>,
    pub track: String,
    #[serde(skip)]
    pub track_uri: String,
}

pub fn redirect_uri(port: u16) -> String {
    format!("http://127.0.0.1:{port}/spotify/callback")
}

fn accounts() -> String {
    std::env::var("PADECK_SPOTIFY_ACCOUNTS").unwrap_or_else(|_| "https://accounts.spotify.com".into())
}
fn api() -> String {
    std::env::var("PADECK_SPOTIFY_API").unwrap_or_else(|_| "https://api.spotify.com/v1".into())
}

fn b64url(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    out
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Prépare l'URL d'autorisation (PKCE) ; le vérificateur et l'état restent en mémoire.
pub fn login_url(app: &App) -> Result<String, String> {
    let client_id = app.lock().config.spotify.client_id.trim().to_string();
    if client_id.is_empty() {
        return Err("Indique d'abord le Client ID de ton appli Spotify".into());
    }
    let mut raw = [0u8; 48];
    rand::Rng::fill(&mut rand::thread_rng(), &mut raw[..]);
    let verifier = b64url(&raw);
    let challenge = b64url(&Sha256::digest(verifier.as_bytes()));
    let state = hex::encode(&raw[..8]);
    *app.spotify_pkce.lock().unwrap_or_else(|e| e.into_inner()) = Some((state.clone(), verifier));
    Ok(format!(
        "{}/authorize?response_type=code&client_id={}&scope={}&redirect_uri={}&state={}&code_challenge_method=S256&code_challenge={}",
        accounts(),
        enc(&client_id),
        enc(SCOPES),
        enc(&redirect_uri(app.port)),
        state,
        challenge
    ))
}

fn token_request(form: &[(&str, &str)]) -> Result<Value, String> {
    match ureq::post(&format!("{}/api/token", accounts())).timeout(Duration::from_secs(15)).send_form(form) {
        Ok(r) => r.into_json().map_err(|e| e.to_string()),
        Err(ureq::Error::Status(c, r)) => Err(format!("Spotify a refusé ({c}) : {}", r.into_string().unwrap_or_default())),
        Err(e) => Err(format!("Impossible de joindre Spotify : {e}")),
    }
}

fn store_tokens(app: &App, v: &Value) -> Result<(), String> {
    let access = v["access_token"].as_str().ok_or("Jeton Spotify absent")?;
    {
        let mut g = app.lock();
        let s = &mut g.config.spotify;
        s.access_token = access.into();
        if let Some(r) = v["refresh_token"].as_str() {
            s.refresh_token = r.into();
        }
        s.expires_at = now() + v["expires_in"].as_u64().unwrap_or(3600);
    }
    app.save_config();
    Ok(())
}

/// Retour de Spotify sur http://127.0.0.1:PORT/spotify/callback.
pub fn finish_login(app: &App, code: &str, state: &str) -> Result<(), String> {
    let (expected, verifier) = app.spotify_pkce.lock().unwrap_or_else(|e| e.into_inner()).take().ok_or("Aucune connexion Spotify en cours")?;
    if expected != state {
        return Err("Réponse Spotify inattendue (état différent) : recommence".into());
    }
    let client_id = app.lock().config.spotify.client_id.clone();
    let redirect = redirect_uri(app.port);
    let v = token_request(&[
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", &redirect),
        ("client_id", &client_id),
        ("code_verifier", &verifier),
    ])?;
    store_tokens(app, &v)?;
    let _ = app.sp_tx.send(Cmd::Refresh);
    Ok(())
}

fn token(app: &App) -> Result<String, String> {
    let s = app.lock().config.spotify.clone();
    if s.refresh_token.is_empty() && s.access_token.is_empty() {
        return Err("Spotify n'est pas connecté (Réglages → Spotify → Connecter)".into());
    }
    if !s.access_token.is_empty() && s.expires_at > now() + 60 {
        return Ok(s.access_token);
    }
    let v = token_request(&[("grant_type", "refresh_token"), ("refresh_token", &s.refresh_token), ("client_id", &s.client_id)]).map_err(|e| {
        format!("Renouvellement Spotify impossible, reconnecte-toi : {e}")
    })?;
    store_tokens(app, &v)?;
    Ok(app.lock().config.spotify.access_token.clone())
}

/// Appel de l'API ; renvoie le JSON (Null si réponse vide).
fn call(app: &App, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    let t = token(app)?;
    let req = ureq::request(method, &format!("{}{path}", api())).timeout(Duration::from_secs(10)).set("Authorization", &format!("Bearer {t}"));
    let res = match body {
        Some(b) => req.send_json(b),
        None if method == "GET" => req.call(),
        None => req.set("Content-Length", "0").send_string(""),
    };
    match res {
        Ok(r) => {
            let s = r.into_string().unwrap_or_default();
            Ok(if s.trim().is_empty() { Value::Null } else { serde_json::from_str(&s).unwrap_or(Value::Null) })
        }
        Err(ureq::Error::Status(code, r)) => {
            let body = r.into_string().unwrap_or_default();
            let reason = serde_json::from_str::<Value>(&body).ok().and_then(|v| v["error"]["reason"].as_str().map(String::from)).unwrap_or_default();
            Err(match (code, reason.as_str()) {
                (404, _) | (_, "NO_ACTIVE_DEVICE") => "Aucun lecteur Spotify actif : lance une lecture dans Spotify une première fois".into(),
                (403, _) | (_, "PREMIUM_REQUIRED") => "Spotify refuse : compte Premium requis (ou utilisateur non ajouté à l'appli)".into(),
                (401, _) => "Session Spotify expirée : reconnecte-toi (Réglages)".into(),
                (429, _) => "Spotify limite les appels, réessaie dans un instant".into(),
                _ => format!("Spotify : erreur {code} {body}"),
            })
        }
        Err(e) => Err(format!("Impossible de joindre Spotify : {e}")),
    }
}

/// « https://open.spotify.com/intl-fr/playlist/ID?si=… » → « spotify:playlist:ID ».
pub fn normalize_uri(s: &str) -> String {
    let s = s.trim();
    if let Some(rest) = s.split("open.spotify.com/").nth(1) {
        let parts: Vec<&str> = rest.split(['?', '#']).next().unwrap_or("").split('/').filter(|p| !p.is_empty() && !p.starts_with("intl-")).collect();
        if parts.len() >= 2 {
            return format!("spotify:{}:{}", parts[0], parts[1]);
        }
    }
    s.to_string()
}

fn set_status(app: &App, f: impl FnOnce(&mut Status)) {
    let mut s = app.spotify.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut s);
}

fn poll(app: &App) -> Result<(), String> {
    if app.spotify_status().user.is_empty() {
        let me = call(app, "GET", "/me", None)?;
        let name = me["display_name"].as_str().or(me["id"].as_str()).unwrap_or("?").to_string();
        set_status(app, |s| s.user = name);
    }
    let p = call(app, "GET", "/me/player", None)?;
    let item = &p["item"];
    let uri = item["uri"].as_str().unwrap_or("").to_string();
    let prev_uri = app.spotify_status().track_uri;
    let liked = if uri.starts_with("spotify:track:") {
        if uri != prev_uri || app.spotify_status().liked.is_none() {
            call(app, "GET", &format!("/me/library/contains?uris={}", enc(&uri)), None).ok().and_then(|v| v[0].as_bool())
        } else {
            app.spotify_status().liked
        }
    } else {
        None
    };
    let artists: Vec<&str> = item["artists"].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str()).collect();
    set_status(app, |s| {
        s.state = "connected".into();
        s.message = format!("Connecté en tant que {}", s.user);
        s.playing = p["is_playing"].as_bool();
        s.shuffle = p["shuffle_state"].as_bool();
        s.repeat = p["repeat_state"].as_str().map(String::from);
        s.track = match item["name"].as_str() {
            Some(n) => format!("{n} — {}", artists.join(", ")),
            None => String::new(),
        };
        s.track_uri = uri;
        s.liked = liked;
    });
    Ok(())
}

fn run_cmd(app: &App, op: &str, uri: &str) -> Result<(), String> {
    let st = app.spotify_status();
    match op {
        "play_pause" => call(app, "PUT", if st.playing == Some(true) { "/me/player/pause" } else { "/me/player/play" }, None).map(|_| ()),
        "next" => call(app, "POST", "/me/player/next", None).map(|_| ()),
        "prev" => call(app, "POST", "/me/player/previous", None).map(|_| ()),
        "shuffle" => call(app, "PUT", &format!("/me/player/shuffle?state={}", st.shuffle != Some(true)), None).map(|_| ()),
        "repeat" => {
            let next = match st.repeat.as_deref() {
                Some("off") | None => "context",
                Some("context") => "track",
                _ => "off",
            };
            call(app, "PUT", &format!("/me/player/repeat?state={next}"), None).map(|_| ())
        }
        "like" => {
            if !st.track_uri.starts_with("spotify:track:") {
                return Err("Aucun morceau Spotify en cours".into());
            }
            let method = if st.liked == Some(true) { "DELETE" } else { "PUT" };
            call(app, method, "/me/library", Some(json!({ "uris": [st.track_uri] })))?;
            // Relecture forcée de l'état « aimé » au prochain passage.
            set_status(app, |s| s.liked = None);
            Ok(())
        }
        "play_uri" => {
            let u = normalize_uri(uri);
            if !u.starts_with("spotify:") {
                return Err("Lien Spotify invalide (colle le lien « Partager » d'une playlist, d'un album ou d'un titre)".into());
            }
            let body = if u.starts_with("spotify:track:") || u.starts_with("spotify:episode:") { json!({ "uris": [u] }) } else { json!({ "context_uri": u }) };
            call(app, "PUT", "/me/player/play", Some(body)).map(|_| ())
        }
        o => Err(format!("Action Spotify inconnue : {o}")),
    }
}

pub fn run(app: Arc<App>, rx: Receiver<Cmd>) {
    std::thread::spawn(move || loop {
        let cfg = app.lock().config.spotify.clone();
        let active = cfg.enabled && !cfg.client_id.is_empty();
        let authorized = !cfg.refresh_token.is_empty() || !cfg.access_token.is_empty();
        if !active {
            set_status(&app, |s| *s = Status { state: "off".into(), ..Default::default() });
        } else if !authorized {
            set_status(&app, |s| *s = Status { state: "needs_login".into(), message: "Clique « Connecter Spotify »".into(), ..Default::default() });
        }
        let used = app.uses_spotify();
        // Interrogation toutes les 3 s si des boutons Spotify existent, sinon toutes les 30 s.
        let wait = if active && authorized && used { 3 } else { 30 };
        match rx.recv_timeout(Duration::from_secs(wait)) {
            Ok(Cmd::Run { op, uri, device }) => {
                if !active || !authorized {
                    app.emit(Event::Toast { device, msg: "Spotify n'est pas connecté (Réglages → Spotify)".into() });
                    continue;
                }
                if let Err(e) = run_cmd(&app, &op, &uri) {
                    app.emit(Event::Toast { device, msg: e });
                }
                std::thread::sleep(Duration::from_millis(300));
            }
            Ok(Cmd::Refresh) => {}
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let cfg = app.lock().config.spotify.clone();
        if cfg.enabled && !cfg.client_id.is_empty() && (!cfg.refresh_token.is_empty() || !cfg.access_token.is_empty()) {
            let before = app.spotify_status();
            if let Err(e) = poll(&app) {
                set_status(&app, |s| {
                    s.state = "error".into();
                    s.message = e;
                });
            }
            let after = app.spotify_status();
            if (before.playing, before.shuffle, before.repeat.clone(), before.liked) != (after.playing, after.shuffle, after.repeat.clone(), after.liked) {
                app.refresh_synced();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uris() {
        assert_eq!(normalize_uri("https://open.spotify.com/intl-fr/playlist/37i9dQZF1DX?si=abc"), "spotify:playlist:37i9dQZF1DX");
        assert_eq!(normalize_uri("https://open.spotify.com/album/1A2B"), "spotify:album:1A2B");
        assert_eq!(normalize_uri("spotify:track:xyz"), "spotify:track:xyz");
    }
    #[test]
    fn pkce_b64() {
        assert_eq!(b64url(b"hello"), "aGVsbG8");
        assert_eq!(b64url(&[0xfb, 0xff]), "-_8");
    }
}
