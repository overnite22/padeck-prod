//! Serveur HTTP + WebSocket.
//!
//! - `/` : client deck (téléphone), authentifié par jeton d'appareil.
//! - `/editor` et `/api/*` d'administration : uniquement depuis le PC lui-même (loopback).

use crate::app::{lan_ip, App, Event};
use crate::model::{Config, Profile};
use axum::{
    body::Bytes,
    extract::{ws::Message, ws::WebSocket, ConnectInfo, Path, Query, State, WebSocketUpgrade},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use futures_util::{SinkExt, StreamExt};
use rust_embed::Embed;
use serde::Deserialize;
use serde_json::json;
use std::net::SocketAddr;
use std::sync::Arc;

#[derive(Embed)]
#[folder = "web/"]
struct Assets;

type S = State<Arc<App>>;
type Peer = ConnectInfo<SocketAddr>;

pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/", get(|| async { asset("client/index.html".into()) }))
        .route("/client/{*f}", get(|Path(f): Path<String>| async move { asset(format!("client/{f}")) }))
        .route("/icon.png", get(icon_png))
        .route("/icons/{name}", get(icon_file))
        .route("/editor", get(editor_index))
        .route("/editor/{*f}", get(editor_asset))
        .route("/api/pair", post(pair))
        .route("/api/me", get(me))
        .route("/ws", get(ws))
        // --- administration (loopback) ---
        .route("/api/info", get(info))
        .route("/api/profile", get(get_profile).put(put_profile))
        .route("/api/settings", get(get_settings).put(put_settings))
        .route("/api/pairing", post(start_pairing))
        .route("/api/devices", get(devices))
        .route("/api/devices/{id}", delete(revoke))
        .route("/api/icons", get(list_icons))
        .route("/api/icons/{name}", post(upload_icon).delete(delete_icon))
        .route("/api/press", post(test_press))
        .route("/api/firewall", get(firewall_status).post(firewall_allow))
        .route("/api/discord", get(discord_status))
        .route("/api/voicemod", get(voicemod_status))
        .route("/api/voicemod/reconnect", post(voicemod_reconnect))
        .route("/vm/voice/{id}", get(voicemod_bitmap))
        .route("/live/cover", get(live_cover))
        .route("/api/live", get(live_values))
        .route("/api/spotify", get(spotify_status))
        .route("/api/obs", get(obs_status))
        .route("/api/obs/reconnect", post(obs_reconnect))
        .route("/api/spotify/login", post(spotify_login))
        .route("/api/spotify/logout", post(spotify_logout))
        .route("/spotify/callback", get(spotify_callback))
        .route("/api/update", get(update_check).post(update_apply))
        .route("/api/discord/{action}", post(discord_action))
        .with_state(app)
}

fn local(peer: &SocketAddr) -> Result<(), Response> {
    if peer.ip().is_loopback() {
        Ok(())
    } else {
        Err((StatusCode::FORBIDDEN, "Réservé au PC où tourne Padeck (ouvrir via le menu de l'icône)").into_response())
    }
}

macro_rules! guard {
    ($peer:expr) => {
        if let Err(r) = local(&$peer.0) {
            return r;
        }
    };
}

fn asset(path: String) -> Response {
    match Assets::get(&path) {
        Some(f) => {
            let mime = mime_guess::from_path(&path).first_or_octet_stream();
            ([(header::CONTENT_TYPE, mime.as_ref().to_string()), (header::CACHE_CONTROL, "no-cache".into())], f.data)
                .into_response()
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn editor_index(peer: Peer) -> Response {
    guard!(peer);
    asset("editor/index.html".into())
}

async fn editor_asset(peer: Peer, Path(f): Path<String>) -> Response {
    guard!(peer);
    asset(format!("editor/{f}"))
}

async fn icon_png() -> Response {
    ([(header::CONTENT_TYPE, "image/png")], crate::icon::png(180)).into_response()
}

fn safe_name(n: &str) -> Option<String> {
    let ok = !n.is_empty()
        && n.len() <= 80
        && !n.starts_with('.')
        && n.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    let ext = n.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    (ok && ["png", "jpg", "jpeg", "gif", "webp", "svg"].contains(&ext.as_str())).then(|| n.to_string())
}

async fn icon_file(State(app): S, Path(name): Path<String>) -> Response {
    let Some(n) = safe_name(&name) else { return StatusCode::NOT_FOUND.into_response() };
    match tokio::fs::read(app.dir.join("icons").join(&n)).await {
        Ok(data) => {
            let mime = mime_guess::from_path(&n).first_or_octet_stream();
            (
                [
                    (header::CONTENT_TYPE, mime.as_ref().to_string()),
                    (header::CACHE_CONTROL, "max-age=3600".into()),
                    // Un SVG importé ne doit pas pouvoir exécuter de script.
                    (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'".into()),
                ],
                data,
            )
                .into_response()
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

// ---------- Côté téléphone ----------

#[derive(Deserialize)]
struct PairReq {
    code: String,
    #[serde(default)]
    name: String,
}

async fn pair(State(app): S, Json(r): Json<PairReq>) -> Response {
    match app.pair(&r.code, &r.name) {
        Ok(token) => Json(json!({ "token": token })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

#[derive(Deserialize)]
struct TokenQ {
    #[serde(default)]
    token: String,
}

async fn me(State(app): S, Query(q): Query<TokenQ>) -> Response {
    match app.auth(&q.token) {
        Some((id, name)) => Json(json!({ "id": id, "name": name })).into_response(),
        None => StatusCode::UNAUTHORIZED.into_response(),
    }
}

async fn ws(State(app): S, Query(q): Query<TokenQ>, up: WebSocketUpgrade) -> Response {
    let Some((id, name)) = app.auth(&q.token) else { return StatusCode::UNAUTHORIZED.into_response() };
    up.on_upgrade(move |s| client_loop(app, s, id, name))
}

fn profile_msg(app: &App) -> String {
    let p = app.lock().profile.clone();
    let live = app.live.lock().unwrap_or_else(|e| e.into_inner()).clone();
    json!({ "t": "profile", "profile": p, "states": app.states(), "live": live }).to_string()
}

async fn client_loop(app: Arc<App>, socket: WebSocket, id: String, name: String) {
    tracing::info!("appareil connecté : {name}");
    let (mut tx, mut rx) = socket.split();
    let mut events = app.tx.subscribe();
    if tx.send(Message::Text(profile_msg(&app).into())).await.is_err() {
        return;
    }
    let mut ping = tokio::time::interval(std::time::Duration::from_secs(20));
    loop {
        tokio::select! {
            msg = rx.next() => {
                let Some(Ok(msg)) = msg else { break };
                let Message::Text(t) = msg else { continue };
                let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) else { continue };
                if v["t"] == "press" {
                    if let (Some(page), Some(idx)) = (v["page"].as_str(), v["idx"].as_u64()) {
                        app.press(page, idx as u32, Some(id.clone()));
                    }
                }
            }
            ev = events.recv() => {
                let out = match ev {
                    Ok(Event::Profile) => profile_msg(&app),
                    Ok(Event::State { key, on }) => json!({ "t": "state", "key": key, "on": on }).to_string(),
                    Ok(Event::Live(values)) => json!({ "t": "live", "values": values }).to_string(),
                    Ok(Event::Toast { device, msg }) => {
                        if device.as_ref().is_some_and(|d| *d != id) { continue }
                        json!({ "t": "toast", "msg": msg }).to_string()
                    }
                    Ok(Event::Revoked { device }) => {
                        if device != id { continue }
                        let _ = tx.send(Message::Text(json!({ "t": "unpaired" }).to_string().into())).await;
                        break;
                    }
                    // Retard : on renvoie tout l'état.
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => profile_msg(&app),
                    Err(_) => break,
                };
                if tx.send(Message::Text(out.into())).await.is_err() { break }
            }
            _ = ping.tick() => {
                if tx.send(Message::Ping(Bytes::new())).await.is_err() { break }
            }
        }
    }
    tracing::info!("appareil déconnecté : {name}");
}

// ---------- Administration (loopback) ----------

async fn info(peer: Peer, State(app): S) -> Response {
    guard!(peer);
    let host = app.lock().config.host.clone();
    let host = if host.trim().is_empty() { lan_ip() } else { host.trim().to_string() };
    Json(json!({
        "version": crate::update::current(),
        "url": format!("http://{host}:{}/", app.port),
        "port": app.port,
        "dir": app.dir.display().to_string(),
        "autostart": crate::autostart::enabled(),
    }))
    .into_response()
}

async fn get_profile(peer: Peer, State(app): S) -> Response {
    guard!(peer);
    Json(app.lock().profile.clone()).into_response()
}

async fn put_profile(peer: Peer, State(app): S, Json(p): Json<Profile>) -> Response {
    guard!(peer);
    if p.cols == 0 || p.rows == 0 || p.cols > 12 || p.rows > 10 {
        return (StatusCode::BAD_REQUEST, "Grille invalide (1-12 colonnes, 1-10 lignes)").into_response();
    }
    if p.pages.is_empty() {
        return (StatusCode::BAD_REQUEST, "Il faut au moins une page").into_response();
    }
    app.set_profile(p);
    StatusCode::NO_CONTENT.into_response()
}

async fn get_settings(peer: Peer, State(app): S) -> Response {
    guard!(peer);
    let c = app.lock().config.clone();
    let d = &c.discord;
    // Le secret et les jetons ne sortent jamais de l'agent.
    Json(json!({
        "port": c.port,
        "host": c.host,
        "discord": {
            "mode": d.mode,
            "mute_hotkey": d.mute_hotkey,
            "deafen_hotkey": d.deafen_hotkey,
            "client_id": d.client_id,
            "has_secret": !d.client_secret.is_empty(),
            "authorized": !d.access_token.is_empty(),
            "redirect_uri": crate::discord::REDIRECT_URI,
        },
        "voicemod": { "enabled": c.voicemod.enabled, "has_key": !c.voicemod.client_key.is_empty() },
        "obs": { "enabled": c.obs.enabled, "host": c.obs.host, "port": c.obs.port, "has_password": !c.obs.password.is_empty() },
        "spotify": {
            "enabled": c.spotify.enabled,
            "client_id": c.spotify.client_id,
            "authorized": !c.spotify.refresh_token.is_empty(),
            "redirect_uri": crate::spotify::redirect_uri(app.port),
        },
    }))
    .into_response()
}

#[derive(Deserialize)]
struct DiscordReq {
    mode: String,
    mute_hotkey: String,
    deafen_hotkey: String,
    #[serde(default)]
    client_id: String,
    /// Vide = garder le secret actuel.
    #[serde(default)]
    client_secret: String,
}

#[derive(Deserialize)]
struct ObsReq {
    enabled: bool,
    #[serde(default)]
    host: String,
    #[serde(default)]
    port: u16,
    /// Vide = garder le mot de passe actuel.
    #[serde(default)]
    password: String,
}

#[derive(Deserialize)]
struct SpotifyReq {
    enabled: bool,
    #[serde(default)]
    client_id: String,
}

#[derive(Deserialize)]
struct VoicemodReq {
    enabled: bool,
    /// Vide = garder la clé actuelle.
    #[serde(default)]
    client_key: String,
}

#[derive(Deserialize)]
struct SettingsReq {
    port: u16,
    host: String,
    discord: DiscordReq,
    #[serde(default)]
    voicemod: Option<VoicemodReq>,
    #[serde(default)]
    spotify: Option<SpotifyReq>,
    #[serde(default)]
    obs: Option<ObsReq>,
    #[serde(default)]
    autostart: Option<bool>,
}

async fn put_settings(peer: Peer, State(app): S, Json(s): Json<SettingsReq>) -> Response {
    guard!(peer);
    for k in [&s.discord.mute_hotkey, &s.discord.deafen_hotkey] {
        if !k.trim().is_empty() {
            if let Err(e) = crate::input::parse_combo(k) {
                return (StatusCode::BAD_REQUEST, e).into_response();
            }
        }
    }
    if s.port < 1024 {
        return (StatusCode::BAD_REQUEST, "Port invalide (1024-65535)").into_response();
    }
    if !["hotkey", "rpc"].contains(&s.discord.mode.as_str()) {
        return (StatusCode::BAD_REQUEST, "Mode Discord invalide").into_response();
    }
    let id = s.discord.client_id.trim().to_string();
    if !id.is_empty() && !id.chars().all(|c| c.is_ascii_digit()) {
        return (StatusCode::BAD_REQUEST, "L'identifiant d'appli Discord est un nombre (Application ID)").into_response();
    }
    {
        let mut g = app.lock();
        let c: &mut Config = &mut g.config;
        c.port = s.port;
        c.host = s.host.trim().to_string();
        let d = &mut c.discord;
        if d.client_id != id || !s.discord.client_secret.trim().is_empty() {
            // Autre appli ou autre secret : l'autorisation précédente ne vaut plus.
            d.access_token.clear();
            d.refresh_token.clear();
            d.expires_at = 0;
        }
        d.mode = s.discord.mode;
        d.mute_hotkey = s.discord.mute_hotkey.trim().to_string();
        d.deafen_hotkey = s.discord.deafen_hotkey.trim().to_string();
        d.client_id = id;
        if !s.discord.client_secret.trim().is_empty() {
            d.client_secret = s.discord.client_secret.trim().to_string();
        }
    }
    app.save_config();
    if let Some(v) = s.voicemod {
        {
            let mut g = app.lock();
            g.config.voicemod.enabled = v.enabled;
            if !v.client_key.trim().is_empty() {
                g.config.voicemod.client_key = v.client_key.trim().to_string();
            }
        }
        app.save_config();
        let _ = app.vm_tx.send(crate::voicemod::Cmd::Reconnect);
    }
    if let Some(o) = s.obs {
        {
            let mut g = app.lock();
            let c = &mut g.config.obs;
            c.enabled = o.enabled;
            c.host = if o.host.trim().is_empty() { "127.0.0.1".into() } else { o.host.trim().to_string() };
            c.port = if o.port == 0 { 4455 } else { o.port };
            if !o.password.is_empty() {
                c.password = o.password;
            }
        }
        app.save_config();
        let _ = app.obs_tx.send(crate::obs::Cmd::Reconnect);
    }
    if let Some(sp) = s.spotify {
        {
            let mut g = app.lock();
            let c = &mut g.config.spotify;
            let id = sp.client_id.trim().to_string();
            if c.client_id != id {
                c.access_token.clear();
                c.refresh_token.clear();
                c.expires_at = 0;
            }
            c.enabled = sp.enabled;
            c.client_id = id;
        }
        app.save_config();
        let _ = app.sp_tx.send(crate::spotify::Cmd::Refresh);
    }
    let _ = app.dc_tx.send(crate::discord::Cmd::Reconnect);
    if let Some(on) = s.autostart {
        if let Err(e) = crate::autostart::set(on) {
            return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response();
        }
    }
    StatusCode::NO_CONTENT.into_response()
}

async fn start_pairing(peer: Peer, State(app): S) -> Response {
    guard!(peer);
    let code = app.start_pairing();
    let host = app.lock().config.host.clone();
    let host = if host.trim().is_empty() { lan_ip() } else { host.trim().to_string() };
    let url = format!("http://{host}:{}/?pair={code}", app.port);
    let svg = qrcode::QrCode::new(url.as_bytes())
        .map(|q| q.render::<qrcode::render::svg::Color>().min_dimensions(240, 240).quiet_zone(true).build())
        .unwrap_or_default();
    Json(json!({ "code": code, "url": url, "svg": svg, "expires_in": app.pairing_remaining() })).into_response()
}

async fn devices(peer: Peer, State(app): S) -> Response {
    guard!(peer);
    Json(json!({ "devices": app.devices(), "pairing": app.pairing_remaining() })).into_response()
}

async fn revoke(peer: Peer, State(app): S, Path(id): Path<String>) -> Response {
    guard!(peer);
    if app.revoke(&id) { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND }.into_response()
}

async fn list_icons(peer: Peer, State(app): S) -> Response {
    guard!(peer);
    Json(app.icons()).into_response()
}

async fn upload_icon(peer: Peer, State(app): S, Path(name): Path<String>, body: Bytes) -> Response {
    guard!(peer);
    let Some(n) = safe_name(&name) else {
        return (StatusCode::BAD_REQUEST, "Nom de fichier invalide (png, jpg, gif, webp, svg)").into_response();
    };
    if body.len() > 2 * 1024 * 1024 {
        return (StatusCode::PAYLOAD_TOO_LARGE, "Icône trop lourde (2 Mo max)").into_response();
    }
    match tokio::fs::write(app.dir.join("icons").join(&n), &body).await {
        Ok(_) => Json(json!({ "name": n })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn delete_icon(peer: Peer, State(app): S, Path(name): Path<String>) -> Response {
    guard!(peer);
    let Some(n) = safe_name(&name) else { return StatusCode::BAD_REQUEST.into_response() };
    let _ = tokio::fs::remove_file(app.dir.join("icons").join(n)).await;
    StatusCode::NO_CONTENT.into_response()
}

#[derive(Deserialize)]
struct PressReq {
    page: String,
    idx: u32,
}

async fn test_press(peer: Peer, State(app): S, Json(r): Json<PressReq>) -> Response {
    guard!(peer);
    app.press(&r.page, r.idx, None);
    StatusCode::NO_CONTENT.into_response()
}

async fn firewall_status(peer: Peer) -> Response {
    guard!(peer);
    let s = tokio::task::spawn_blocking(crate::firewall::status).await.unwrap_or_default();
    Json(s).into_response()
}

async fn firewall_allow(peer: Peer, State(app): S) -> Response {
    guard!(peer);
    let port = app.port;
    match tokio::task::spawn_blocking(move || crate::firewall::allow(port)).await {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn discord_status(peer: Peer, State(app): S) -> Response {
    guard!(peer);
    Json(app.discord_status()).into_response()
}

async fn discord_action(peer: Peer, State(app): S, Path(action): Path<String>) -> Response {
    guard!(peer);
    let cmd = match action.as_str() {
        "reconnect" => crate::discord::Cmd::Reconnect,
        "forget" => crate::discord::Cmd::Forget,
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let _ = app.dc_tx.send(cmd);
    StatusCode::NO_CONTENT.into_response()
}

static UPDATE_CACHE: std::sync::Mutex<Option<(std::time::Instant, crate::update::Check)>> = std::sync::Mutex::new(None);

#[derive(Deserialize)]
struct UpdateQ {
    #[serde(default)]
    force: String,
}

async fn update_check(peer: Peer, Query(q): Query<UpdateQ>) -> Response {
    guard!(peer);
    let force = !matches!(q.force.as_str(), "" | "0" | "false");
    if !force {
        if let Some((t, c)) = UPDATE_CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            if t.elapsed() < std::time::Duration::from_secs(1800) {
                return Json(c.clone()).into_response();
            }
        }
    }
    match tokio::task::spawn_blocking(crate::update::check).await {
        Ok(Ok(c)) => {
            *UPDATE_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some((std::time::Instant::now(), c.clone()));
            Json(c).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_GATEWAY, e).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn update_apply(peer: Peer) -> Response {
    guard!(peer);
    match tokio::task::spawn_blocking(crate::update::apply).await {
        Ok(Ok(v)) => {
            // On laisse partir la réponse puis on cède la place à la nouvelle version.
            tokio::spawn(async {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                crate::quit();
            });
            Json(json!({ "version": v })).into_response()
        }
        Ok(Err(e)) => (StatusCode::BAD_REQUEST, e).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn voicemod_status(peer: Peer, State(app): S) -> Response {
    guard!(peer);
    Json(app.voicemod_status()).into_response()
}

async fn voicemod_reconnect(peer: Peer, State(app): S) -> Response {
    guard!(peer);
    let _ = app.vm_tx.send(crate::voicemod::Cmd::Reconnect);
    StatusCode::NO_CONTENT.into_response()
}

/// Image d'une voix Voicemod (icône de bouton), mise en cache après la première demande.
async fn voicemod_bitmap(State(app): S, Path(id): Path<String>) -> Response {
    let id = id.trim_end_matches(".png").to_string();
    if id.is_empty() || id.len() > 100 {
        return StatusCode::NOT_FOUND.into_response();
    }
    let cached = app.vm_bitmaps.lock().unwrap_or_else(|e| e.into_inner()).get(&id).cloned();
    let png = match cached {
        Some(p) => Some(p),
        None => {
            let (tx, rx) = tokio::sync::oneshot::channel();
            let _ = app.vm_tx.send(crate::voicemod::Cmd::Bitmap { voice: id.clone(), reply: tx });
            let p = tokio::time::timeout(std::time::Duration::from_secs(5), rx).await.ok().and_then(|r| r.ok()).flatten();
            if let Some(p) = &p {
                app.vm_bitmaps.lock().unwrap_or_else(|e| e.into_inner()).insert(id, p.clone());
            }
            p
        }
    };
    match png {
        Some(p) => ([(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "max-age=86400")], p).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Pochette du morceau en cours (l'URL change avec le morceau : cache long côté téléphone).
async fn live_cover(State(app): S) -> Response {
    let (_, data) = app.cover.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if data.is_empty() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let mime = if data.starts_with(&[0x89, b'P', b'N', b'G']) { "image/png" } else { "image/jpeg" };
    ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "max-age=86400")], data).into_response()
}

async fn live_values(peer: Peer, State(app): S) -> Response {
    guard!(peer);
    Json(app.live.lock().unwrap_or_else(|e| e.into_inner()).clone()).into_response()
}

async fn spotify_status(peer: Peer, State(app): S) -> Response {
    guard!(peer);
    Json(app.spotify_status()).into_response()
}

async fn spotify_login(peer: Peer, State(app): S) -> Response {
    guard!(peer);
    match crate::spotify::login_url(&app) {
        Ok(url) => Json(json!({ "url": url })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

async fn spotify_logout(peer: Peer, State(app): S) -> Response {
    guard!(peer);
    {
        let mut g = app.lock();
        let c = &mut g.config.spotify;
        c.access_token.clear();
        c.refresh_token.clear();
        c.expires_at = 0;
    }
    app.save_config();
    let _ = app.sp_tx.send(crate::spotify::Cmd::Refresh);
    StatusCode::NO_CONTENT.into_response()
}

#[derive(Deserialize)]
struct CallbackQ {
    #[serde(default)]
    code: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    error: String,
}

/// Page de retour de Spotify (ouverte dans le navigateur du PC).
async fn spotify_callback(peer: Peer, State(app): S, Query(q): Query<CallbackQ>) -> Response {
    guard!(peer);
    let result = if !q.error.is_empty() {
        Err(if q.error == "access_denied" { "Accès refusé dans Spotify".to_string() } else { format!("Spotify : {}", q.error) })
    } else {
        let a = app.clone();
        tokio::task::spawn_blocking(move || crate::spotify::finish_login(&a, &q.code, &q.state)).await.unwrap_or_else(|e| Err(e.to_string()))
    };
    let (title, msg) = match &result {
        Ok(()) => ("Spotify connecté ✅", "Tu peux fermer cet onglet et revenir à l'éditeur Padeck.".to_string()),
        Err(e) => ("Connexion Spotify impossible", e.clone()),
    };
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    axum::response::Html(format!(
        "<!doctype html><meta charset=utf-8><title>Padeck</title><body style=\"font:16px system-ui;background:#0b0f17;color:#e5e7eb;display:grid;place-items:center;height:90vh\"><div style=\"text-align:center\"><h1>{}</h1><p>{}</p></div>",
        esc(title),
        esc(&msg)
    ))
    .into_response()
}

async fn obs_status(peer: Peer, State(app): S) -> Response {
    guard!(peer);
    Json(app.obs_status()).into_response()
}

async fn obs_reconnect(peer: Peer, State(app): S) -> Response {
    guard!(peer);
    let _ = app.obs_tx.send(crate::obs::Cmd::Reconnect);
    StatusCode::NO_CONTENT.into_response()
}
