//! Connexion directe au client Discord local (RPC sur le canal nommé `discord-ipc-N`).
//!
//! Discord réserve ce RPC aux applis validées… sauf pour le propriétaire de l'appli :
//! chacun crée donc sa propre appli sur discord.com/developers et colle son identifiant
//! et son secret dans Padeck. Au premier lancement, Discord demande d'autoriser l'accès.

use crate::app::{now, App, Event};
use crate::model::DiscordCfg;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, WriteHalf};
use tokio::sync::mpsc;

const SCOPES: [&str; 3] = ["rpc", "rpc.voice.read", "rpc.voice.write"];
pub const REDIRECT_URI: &str = "http://localhost";

pub enum Cmd {
    Toggle { op: String, device: Option<String> },
    Leave { device: Option<String> },
    Join { channel: String, device: Option<String> },
    Reconnect,
    Forget,
}

#[derive(Clone, Serialize, Default)]
pub struct Status {
    /// off | connecting | authorizing | connected | error
    pub state: String,
    pub message: String,
    pub user: String,
    pub mute: Option<bool>,
    pub deaf: Option<bool>,
}

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

async fn connect() -> Option<Box<dyn Stream>> {
    #[cfg(windows)]
    for i in 0..10 {
        if let Ok(c) = tokio::net::windows::named_pipe::ClientOptions::new().open(format!(r"\\.\pipe\discord-ipc-{i}")) {
            return Some(Box::new(c));
        }
    }
    #[cfg(unix)]
    {
        let mut paths = Vec::new();
        if let Ok(p) = std::env::var("PADECK_DISCORD_IPC") {
            paths.push(p);
        }
        for var in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
            if let Ok(d) = std::env::var(var) {
                paths.extend((0..10).map(|i| format!("{d}/discord-ipc-{i}")));
            }
        }
        paths.extend((0..10).map(|i| format!("/tmp/discord-ipc-{i}")));
        for p in paths {
            if let Ok(s) = tokio::net::UnixStream::connect(&p).await {
                return Some(Box::new(s));
            }
        }
    }
    None
}

async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, op: u32, v: &Value) -> std::io::Result<()> {
    let body = v.to_string().into_bytes();
    let mut buf = Vec::with_capacity(8 + body.len());
    buf.extend_from_slice(&op.to_le_bytes());
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(&body);
    w.write_all(&buf).await?;
    w.flush().await
}

async fn read_frame<R: AsyncRead + Unpin>(r: &mut R) -> std::io::Result<(u32, Value)> {
    let mut h = [0u8; 8];
    r.read_exact(&mut h).await?;
    let op = u32::from_le_bytes(h[0..4].try_into().unwrap());
    let len = u32::from_le_bytes(h[4..8].try_into().unwrap()) as usize;
    if len > 4 << 20 {
        return Err(std::io::Error::other("trame Discord trop grande"));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).await?;
    Ok((op, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

fn api_base() -> String {
    std::env::var("PADECK_DISCORD_API").unwrap_or_else(|_| "https://discord.com/api".into())
}

fn token_request(form: Vec<(&'static str, String)>) -> Result<Value, String> {
    let pairs: Vec<(&str, &str)> = form.iter().map(|(k, v)| (*k, v.as_str())).collect();
    match ureq::post(&format!("{}/oauth2/token", api_base())).timeout(Duration::from_secs(15)).send_form(&pairs) {
        Ok(r) => r.into_json().map_err(|e| format!("Réponse Discord illisible : {e}")),
        Err(ureq::Error::Status(code, r)) => {
            Err(format!("Discord a refusé le jeton ({code}) : {}", r.into_string().unwrap_or_default()))
        }
        Err(e) => Err(format!("Impossible de joindre discord.com : {e}")),
    }
}

/// Échange le code d'autorisation contre des jetons (avec puis sans redirect_uri).
fn exchange_code(cfg: &DiscordCfg, code: &str) -> Result<Value, String> {
    let base = vec![
        ("client_id", cfg.client_id.clone()),
        ("client_secret", cfg.client_secret.clone()),
        ("grant_type", "authorization_code".to_string()),
        ("code", code.to_string()),
    ];
    let mut with_redirect = base.clone();
    with_redirect.push(("redirect_uri", REDIRECT_URI.to_string()));
    match token_request(with_redirect) {
        Err(e) if e.contains("redirect") => token_request(base),
        r => r,
    }
}

fn refresh(cfg: &DiscordCfg) -> Result<Value, String> {
    token_request(vec![
        ("client_id", cfg.client_id.clone()),
        ("client_secret", cfg.client_secret.clone()),
        ("grant_type", "refresh_token".to_string()),
        ("refresh_token", cfg.refresh_token.clone()),
    ])
}

fn store_tokens(app: &App, v: &Value) -> Result<String, String> {
    let access = v["access_token"].as_str().ok_or("Jeton d'accès absent de la réponse Discord")?.to_string();
    {
        let mut g = app.lock();
        let d = &mut g.config.discord;
        d.access_token = access.clone();
        if let Some(r) = v["refresh_token"].as_str() {
            d.refresh_token = r.to_string();
        }
        d.expires_at = now() + v["expires_in"].as_u64().unwrap_or(604_800);
    }
    app.save_config();
    Ok(access)
}

fn clear_tokens(app: &App) {
    {
        let mut g = app.lock();
        let d = &mut g.config.discord;
        d.access_token.clear();
        d.refresh_token.clear();
        d.expires_at = 0;
    }
    app.save_config();
}

fn set_status(app: &App, state: &str, message: impl Into<String>) {
    let mut s = app.discord.lock().unwrap_or_else(|e| e.into_inner());
    s.state = state.into();
    s.message = message.into();
    if state != "connected" {
        s.user.clear();
        s.mute = None;
        s.deaf = None;
    }
}

struct Session {
    wr: WriteHalf<Box<dyn Stream>>,
    frames: mpsc::Receiver<(u32, Value)>,
    nonce: u64,
}

impl Session {
    async fn send(&mut self, cmd: &str, args: Value, evt: Option<&str>) -> Result<String, String> {
        self.nonce += 1;
        let nonce = format!("padeck-{}", self.nonce);
        let mut m = json!({ "cmd": cmd, "args": args, "nonce": nonce });
        if let Some(e) = evt {
            m["evt"] = json!(e);
        }
        write_frame(&mut self.wr, 1, &m).await.map_err(|e| format!("Écriture vers Discord : {e}"))?;
        Ok(nonce)
    }

    /// Envoie une commande et attend sa réponse (les autres trames sont traitées au passage).
    async fn request(&mut self, app: &App, cmd: &str, args: Value, evt: Option<&str>, wait: Duration) -> Result<Value, String> {
        let nonce = self.send(cmd, args, evt).await?;
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let f = tokio::time::timeout_at(deadline, self.frames.recv())
                .await
                .map_err(|_| format!("Discord ne répond pas ({cmd})"))?
                .ok_or("Connexion à Discord perdue")?;
            if f.0 == 2 {
                return Err(close_message(&f.1));
            }
            if f.1["nonce"].as_str() == Some(nonce.as_str()) {
                if f.1["evt"] == "ERROR" {
                    return Err(error_message(&f.1["data"]));
                }
                return Ok(f.1["data"].clone());
            }
            handle_frame(app, &f.1);
        }
    }
}

fn close_message(v: &Value) -> String {
    let msg = v["message"].as_str().unwrap_or("connexion fermée");
    if msg.contains("Invalid Client ID") || v["code"] == 4000 {
        return "Identifiant d'appli Discord invalide (Réglages → Discord)".into();
    }
    format!("Discord a fermé la connexion : {msg}")
}

fn error_message(d: &Value) -> String {
    let code = d["code"].as_i64().unwrap_or(0);
    let msg = d["message"].as_str().unwrap_or("erreur inconnue");
    match code {
        5000 => "Autorisation refusée dans Discord".into(),
        4006 => "Discord refuse : appli non autorisée pour ce compte (es-tu bien le propriétaire de l'appli ?)".into(),
        _ => format!("Discord : {msg} ({code})"),
    }
}

/// Met à jour l'état connu et les boutons à bascule liés au micro/casque.
fn handle_frame(app: &App, v: &Value) {
    let d = &v["data"];
    let voice = v["evt"] == "VOICE_SETTINGS_UPDATE"
        || ((v["cmd"] == "GET_VOICE_SETTINGS" || v["cmd"] == "SET_VOICE_SETTINGS") && v["evt"].is_null());
    if voice {
        if let (Some(mute), Some(deaf)) = (d["mute"].as_bool(), d["deaf"].as_bool()) {
            {
                let mut s = app.discord.lock().unwrap_or_else(|e| e.into_inner());
                s.mute = Some(mute);
                s.deaf = Some(deaf);
            }
            app.apply_discord_state(mute, deaf);
        }
    }
}

async fn session(app: &Arc<App>, rx: &mut mpsc::UnboundedReceiver<Cmd>) -> Result<(), String> {
    let cfg = app.lock().config.discord.clone();
    set_status(app, "connecting", "Connexion à Discord…");
    let stream = connect().await.ok_or("Discord n'est pas lancé sur ce PC (nouvel essai toutes les 5 s)")?;
    let (mut rd, wr) = tokio::io::split(stream);
    let (ftx, frames) = mpsc::channel(64);
    let reader = tokio::spawn(async move {
        while let Ok(f) = read_frame(&mut rd).await {
            if ftx.send(f).await.is_err() {
                break;
            }
        }
    });
    let mut s = Session { wr, frames, nonce: 0 };
    let res = run_session(app, &cfg, &mut s, rx).await;
    reader.abort();
    res
}

async fn run_session(app: &Arc<App>, cfg: &DiscordCfg, s: &mut Session, rx: &mut mpsc::UnboundedReceiver<Cmd>) -> Result<(), String> {
    write_frame(&mut s.wr, 0, &json!({ "v": 1, "client_id": cfg.client_id }))
        .await
        .map_err(|e| format!("Poignée de main Discord : {e}"))?;
    let ready = tokio::time::timeout(Duration::from_secs(10), s.frames.recv())
        .await
        .map_err(|_| "Discord ne répond pas")?
        .ok_or("Discord a fermé la connexion")?;
    if ready.0 == 2 {
        return Err(close_message(&ready.1));
    }

    // Jeton : stocké, rafraîchi, ou nouvelle autorisation.
    let mut token = cfg.access_token.clone();
    if !token.is_empty() && cfg.expires_at < now() + 3600 {
        let c = cfg.clone();
        token = match tokio::task::spawn_blocking(move || refresh(&c)).await.map_err(|e| e.to_string())? {
            Ok(v) => store_tokens(app, &v)?,
            Err(e) => {
                tracing::warn!("rafraîchissement Discord : {e}");
                clear_tokens(app);
                String::new()
            }
        };
    }
    let mut user = Value::Null;
    for attempt in 0..2 {
        if token.is_empty() {
            if cfg.client_secret.is_empty() {
                return Err("Secret de l'appli Discord manquant (Réglages → Discord)".into());
            }
            set_status(app, "authorizing", "Accepte la demande d'autorisation dans la fenêtre Discord");
            let d = s
                .request(app, "AUTHORIZE", json!({ "client_id": cfg.client_id, "scopes": SCOPES }), None, Duration::from_secs(180))
                .await?;
            let code = d["code"].as_str().ok_or("Discord n'a pas renvoyé de code d'autorisation")?.to_string();
            let c = cfg.clone();
            let v = tokio::task::spawn_blocking(move || exchange_code(&c, &code)).await.map_err(|e| e.to_string())??;
            token = store_tokens(app, &v)?;
        }
        match s.request(app, "AUTHENTICATE", json!({ "access_token": token }), None, Duration::from_secs(10)).await {
            Ok(d) => {
                user = d["user"].clone();
                break;
            }
            Err(e) if attempt == 0 => {
                tracing::warn!("authentification Discord : {e} — nouvelle autorisation");
                clear_tokens(app);
                token.clear();
            }
            Err(e) => return Err(e),
        }
    }
    let name = user["global_name"].as_str().or(user["username"].as_str()).unwrap_or("?").to_string();
    {
        let mut st = app.discord.lock().unwrap_or_else(|e| e.into_inner());
        st.state = "connected".into();
        st.message = format!("Connecté en tant que {name}");
        st.user = name;
    }
    s.request(app, "SUBSCRIBE", json!({}), Some("VOICE_SETTINGS_UPDATE"), Duration::from_secs(10)).await?;
    let v = s.request(app, "GET_VOICE_SETTINGS", json!({}), None, Duration::from_secs(10)).await?;
    handle_frame(app, &json!({ "cmd": "GET_VOICE_SETTINGS", "data": v }));
    tracing::info!("Discord connecté");

    // Erreurs de commandes envoyées sans attendre : nonce → appareil à prévenir.
    let mut pending: HashMap<String, Option<String>> = HashMap::new();
    loop {
        tokio::select! {
            f = s.frames.recv() => {
                let Some((op, v)) = f else { return Err("Connexion à Discord perdue".into()) };
                if op == 2 { return Err(close_message(&v)); }
                if let Some(n) = v["nonce"].as_str() {
                    if let Some(device) = pending.remove(n) {
                        if v["evt"] == "ERROR" {
                            app.emit(Event::Toast { device, msg: error_message(&v["data"]) });
                            continue;
                        }
                    }
                }
                handle_frame(app, &v);
            }
            c = rx.recv() => {
                let Some(c) = c else { return Ok(()) };
                let (nonce, device) = match c {
                    Cmd::Reconnect => return Ok(()),
                    Cmd::Forget => { clear_tokens(app); return Ok(()); }
                    Cmd::Toggle { op, device } => {
                        let st = app.discord_status();
                        let args = match op.as_str() {
                            "mute" => json!({ "mute": !st.mute.unwrap_or(false) }),
                            "deafen" => json!({ "deaf": !st.deaf.unwrap_or(false) }),
                            o => { app.emit(Event::Toast { device, msg: format!("Action Discord inconnue : {o}") }); continue; }
                        };
                        (s.send("SET_VOICE_SETTINGS", args, None).await?, device)
                    }
                    Cmd::Leave { device } => (s.send("SELECT_VOICE_CHANNEL", json!({ "channel_id": null }), None).await?, device),
                    Cmd::Join { channel, device } => (
                        s.send("SELECT_VOICE_CHANNEL", json!({ "channel_id": channel, "force": true }), None).await?,
                        device,
                    ),
                };
                pending.insert(nonce, device);
            }
        }
    }
}

/// Attend une demande de reconnexion ; refuse poliment les commandes en attendant.
async fn idle(app: &App, rx: &mut mpsc::UnboundedReceiver<Cmd>, max: Option<Duration>) {
    let until = max.map(|d| tokio::time::Instant::now() + d);
    loop {
        let c = match until {
            Some(t) => match tokio::time::timeout_at(t, rx.recv()).await {
                Ok(c) => c,
                Err(_) => return,
            },
            None => rx.recv().await,
        };
        match c {
            None => std::future::pending::<()>().await,
            Some(Cmd::Reconnect) => return,
            Some(Cmd::Forget) => {
                clear_tokens(app);
                return;
            }
            Some(Cmd::Toggle { device, .. } | Cmd::Leave { device } | Cmd::Join { device, .. }) => {
                let st = app.discord_status();
                let msg = if st.message.is_empty() { "Discord n'est pas connecté".to_string() } else { st.message };
                app.emit(Event::Toast { device, msg });
            }
        }
    }
}

pub async fn run(app: Arc<App>, mut rx: mpsc::UnboundedReceiver<Cmd>) {
    loop {
        let cfg = app.lock().config.discord.clone();
        if !cfg.rpc() {
            set_status(&app, "off", "");
            idle(&app, &mut rx, None).await;
            continue;
        }
        if cfg.client_id.trim().is_empty() {
            set_status(&app, "error", "Indique l'identifiant de ton appli Discord (Réglages → Discord)");
            idle(&app, &mut rx, None).await;
            continue;
        }
        match session(&app, &mut rx).await {
            Ok(()) => {}
            Err(e) => {
                tracing::warn!("Discord : {e}");
                // Discord absent ou redémarré : on réessaie seul. Refus, mauvais identifiants… :
                // on attend que l'utilisateur corrige et clique « Reconnecter » (pas de popup en boucle).
                let retry = transient(&e);
                set_status(&app, "error", if retry { e } else { format!("{e} — corrige puis clique Reconnecter") });
                idle(&app, &mut rx, retry.then_some(Duration::from_secs(5))).await;
            }
        }
    }
}

fn transient(e: &str) -> bool {
    !e.contains("AUTHORIZE")
        && ["n'est pas lancé", "perdue", "Écriture", "Poignée", "ne répond pas", "fermé la connexion", "joindre discord.com"]
            .iter()
            .any(|p| e.contains(p))
}
