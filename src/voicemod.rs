//! Voicemod via sa « Control API » locale (WebSocket sur 127.0.0.1, clé développeur gratuite).

use crate::app::{App, Event};
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;

const PORTS: [u16; 11] = [59129, 20000, 39273, 42152, 43782, 46667, 35679, 37170, 38501, 33952, 30546];

pub enum Cmd {
    /// Action Voicemod (op de l'action Padeck + identifiant de voix/son).
    Run { op: String, id: String, device: Option<String> },
    /// Image d'une voix (PNG), pour les icônes de boutons.
    Bitmap { voice: String, reply: oneshot::Sender<Option<Vec<u8>>> },
    Reconnect,
}

#[derive(Clone, Serialize)]
pub struct Item {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub favorite: bool,
}

#[derive(Clone, Serialize, Default)]
pub struct Status {
    /// off | connecting | connected | error
    pub state: String,
    pub message: String,
    pub voice_changer: Option<bool>,
    pub hear: Option<bool>,
    pub background: Option<bool>,
    pub mute: Option<bool>,
    pub voice: String,
    pub voices: Vec<Item>,
    pub sounds: Vec<Item>,
}

fn set_status(app: &App, state: &str, message: impl Into<String>) {
    let mut s = app.voicemod.lock().unwrap_or_else(|e| e.into_inner());
    if state != "connected" {
        *s = Status::default();
    }
    s.state = state.into();
    s.message = message.into();
}

fn msg(action: &str, payload: Value) -> Message {
    let id = format!("padeck-{}", rand::random::<u32>());
    Message::Text(json!({ "id": id, "action": action, "payload": payload }).to_string().into())
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Essaie tous les ports en parallèle (sous Windows, un port fermé met ~2 s à répondre).
async fn connect() -> Option<Ws> {
    let tries = PORTS.iter().map(|port| {
        let url = format!("ws://127.0.0.1:{port}/v1");
        Box::pin(async move {
            match tokio::time::timeout(Duration::from_secs(3), tokio_tungstenite::connect_async(url)).await {
                Ok(Ok((ws, _))) => Ok(ws),
                _ => Err(()),
            }
        })
    });
    futures_util::future::select_ok(tries).await.ok().map(|(ws, _)| ws)
}

fn str_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// Lit un champ en acceptant les variantes de casse rencontrées dans la doc (FileName/Filename…).
fn field<'a>(o: &'a Value, names: &[&str]) -> &'a Value {
    names.iter().map(|n| &o[*n]).find(|v| !v.is_null()).unwrap_or(&Value::Null)
}

/// Applique un message reçu de Voicemod à l'état connu. Renvoie vrai si un état de bouton a pu changer.
fn handle(app: &App, v: &Value, bitmaps: &mut HashMap<String, Vec<oneshot::Sender<Option<Vec<u8>>>>>) -> bool {
    let kind = v["actionType"].as_str().or(v["action"].as_str()).unwrap_or("");
    let o = &v["actionObject"];
    let value = o["value"].as_bool();
    let mut s = app.voicemod.lock().unwrap_or_else(|e| e.into_inner());
    match kind {
        "voiceChangerEnabledEvent" => s.voice_changer = Some(true),
        "voiceChangerDisabledEvent" => s.voice_changer = Some(false),
        "toggleVoiceChanger" if value.is_some() => s.voice_changer = value,
        "toggleHearMyVoice" if value.is_some() => s.hear = value,
        "hearMySelfEnabledEvent" => s.hear = Some(true),
        "hearMySelfDisabledEvent" => s.hear = Some(false),
        "toggleBackground" if value.is_some() => s.background = value,
        "toggleMute" | "toggleMuteMic" if value.is_some() => s.mute = value,
        "voiceChangedEvent" | "getCurrentVoice" => {
            let id = str_of(field(o, &["voiceID", "voiceId"]));
            if id.is_empty() {
                return false;
            }
            s.voice = id;
        }
        "getVoices" => {
            let cur = str_of(field(o, &["currentVoice"]));
            let cur = if cur.is_empty() { str_of(&v["currentVoice"]) } else { cur };
            if !cur.is_empty() {
                s.voice = cur;
            }
            if let Some(list) = o["voices"].as_array() {
                s.voices = list
                    .iter()
                    .filter(|x| x["enabled"].as_bool().unwrap_or(true))
                    .map(|x| Item {
                        id: str_of(&x["id"]),
                        name: str_of(field(x, &["friendlyName", "name"])),
                        favorite: x["favorited"].as_bool().unwrap_or(false),
                    })
                    .filter(|x| !x.id.is_empty())
                    .collect();
                s.voices.sort_by(|a, b| b.favorite.cmp(&a.favorite).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
            }
        }
        "getMemes" => {
            if let Some(list) = o["listOfMemes"].as_array() {
                let memes: Vec<Item> = list
                    .iter()
                    .map(|x| Item { id: str_of(field(x, &["FileName", "Filename", "fileName"])), name: str_of(field(x, &["Name", "name"])), favorite: false })
                    .filter(|x| !x.id.is_empty())
                    .collect();
                if !memes.is_empty() {
                    s.sounds = memes;
                }
            }
        }
        "getAllSoundboard" => {
            // Seulement si getMemes n'a rien donné : on prend les sons des soundboards.
            if s.sounds.is_empty() {
                if let Some(boards) = o["soundboards"].as_array() {
                    for b in boards {
                        let board = str_of(field(b, &["Name", "name"]));
                        for x in b["sounds"].as_array().into_iter().flatten() {
                            let id = str_of(field(x, &["Id", "id"]));
                            if !id.is_empty() {
                                let name = str_of(field(x, &["Name", "name"]));
                                s.sounds.push(Item { id, name: format!("{board} · {name}"), favorite: false });
                            }
                        }
                    }
                }
            }
        }
        "getBitmap" => {
            let id = str_of(field(o, &["voiceID", "voiceId"]));
            let r = &o["result"];
            let b64 = r["default"].as_str().or(r["selected"].as_str()).or(r["image"].as_str()).unwrap_or("");
            let png = decode_b64(b64);
            for tx in bitmaps.remove(&id).into_iter().flatten() {
                let _ = tx.send(png.clone());
            }
            return false;
        }
        _ => return false,
    }
    true
}

pub fn decode_b64(s: &str) -> Option<Vec<u8>> {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut buf, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        if c == b'=' || c.is_ascii_whitespace() {
            continue;
        }
        let v = T.iter().position(|&x| x == c)? as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Demandes d'état envoyées après connexion et après chaque bascule (au cas où l'événement manque).
fn status_requests(op: &str) -> &'static [&'static str] {
    match op {
        "toggle_vc" => &["getVoiceChangerStatus"],
        "toggle_hear" => &["getHearMyselfStatus"],
        "toggle_background" => &["getBackgroundEffectStatus"],
        "toggle_mute" => &["getMuteMicStatus"],
        "voice" | "random" => &["getCurrentVoice"],
        _ => &[],
    }
}

async fn session(app: &Arc<App>, rx: &mut mpsc::UnboundedReceiver<Cmd>, key: &str) -> Result<(), String> {
    set_status(app, "connecting", "Connexion à Voicemod…");
    let mut ws = connect().await.ok_or("Voicemod n'est pas lancé sur ce PC (nouvel essai toutes les 5 s)")?;
    ws.send(msg("registerClient", json!({ "clientKey": key }))).await.map_err(|e| e.to_string())?;
    // Attente du « 200 Authorized ».
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let m = tokio::time::timeout_at(deadline, ws.next())
            .await
            .map_err(|_| "Voicemod ne répond pas à l'enregistrement")?
            .ok_or("Connexion à Voicemod perdue")?
            .map_err(|e| format!("Voicemod : {e}"))?;
        let Message::Text(t) = m else { continue };
        let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
        if v["action"] == "registerClient" || v["actionType"] == "registerClient" {
            let code = v["payload"]["status"]["code"].as_i64().unwrap_or(0);
            if code == 200 {
                break;
            }
            let d = v["payload"]["status"]["description"].as_str().unwrap_or("refusé");
            return Err(format!("Clé Voicemod refusée ({code} {d}) — vérifie la clé dans Réglages"));
        }
    }
    {
        let mut s = app.voicemod.lock().unwrap_or_else(|e| e.into_inner());
        s.state = "connected".into();
        s.message = "Connecté à Voicemod".into();
    }
    tracing::info!("Voicemod connecté");
    for a in ["getVoiceChangerStatus", "getHearMyselfStatus", "getBackgroundEffectStatus", "getMuteMicStatus", "getVoices", "getCurrentVoice", "getMemes", "getAllSoundboard"] {
        ws.send(msg(a, json!({}))).await.map_err(|e| e.to_string())?;
    }

    let mut bitmaps: HashMap<String, Vec<oneshot::Sender<Option<Vec<u8>>>>> = HashMap::new();
    let mut ping = tokio::time::interval(Duration::from_secs(30));
    loop {
        tokio::select! {
            m = ws.next() => {
                let m = m.ok_or("Connexion à Voicemod perdue")?.map_err(|e| format!("Connexion à Voicemod perdue : {e}"))?;
                match m {
                    Message::Text(t) => {
                        if let Ok(v) = serde_json::from_str::<Value>(&t) {
                            if handle(app, &v, &mut bitmaps) {
                                app.refresh_synced();
                            }
                        }
                    }
                    Message::Close(_) => return Err("Voicemod a fermé la connexion".into()),
                    _ => {}
                }
            }
            c = rx.recv() => {
                let Some(c) = c else { return Ok(()) };
                match c {
                    Cmd::Reconnect => return Ok(()),
                    Cmd::Bitmap { voice, reply } => {
                        let first = !bitmaps.contains_key(&voice);
                        bitmaps.entry(voice.clone()).or_default().push(reply);
                        if first {
                            ws.send(msg("getBitmap", json!({ "voiceID": voice }))).await.map_err(|e| e.to_string())?;
                        }
                    }
                    Cmd::Run { op, id, device } => {
                        let m = match op.as_str() {
                            "toggle_vc" => msg("toggleVoiceChanger", json!({})),
                            "toggle_hear" => msg("toggleHearMyVoice", json!({})),
                            "toggle_background" => msg("toggleBackground", json!({})),
                            "toggle_mute" => msg("toggleMuteMic", json!({})),
                            "random" => msg("selectRandomVoice", json!({})),
                            "voice" => msg("loadVoice", json!({ "voiceID": id })),
                            "sound" => msg("playMeme", json!({ "FileName": id, "IsKeyDown": true })),
                            "stop_sounds" => msg("stopAllMemeSounds", json!({})),
                            o => { app.emit(Event::Toast { device, msg: format!("Action Voicemod inconnue : {o}") }); continue; }
                        };
                        ws.send(m).await.map_err(|e| e.to_string())?;
                        // Charger une voix n'a d'effet que si le changeur de voix est actif.
                        if op == "voice" && app.voicemod_status().voice_changer == Some(false) {
                            ws.send(msg("toggleVoiceChanger", json!({}))).await.map_err(|e| e.to_string())?;
                        }
                        let reqs = status_requests(&op);
                        if !reqs.is_empty() {
                            tokio::time::sleep(Duration::from_millis(150)).await;
                            for r in reqs {
                                ws.send(msg(r, json!({}))).await.map_err(|e| e.to_string())?;
                            }
                        }
                    }
                }
            }
            _ = ping.tick() => {
                ws.send(Message::Ping(Vec::new().into())).await.map_err(|e| e.to_string())?;
            }
        }
    }
}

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
            Some(Cmd::Bitmap { reply, .. }) => {
                let _ = reply.send(None);
            }
            Some(Cmd::Run { device, .. }) => {
                let st = app.voicemod_status();
                let msg = if st.message.is_empty() { "Voicemod n'est pas connecté".to_string() } else { st.message };
                app.emit(Event::Toast { device, msg });
            }
        }
    }
}

pub async fn run(app: Arc<App>, mut rx: mpsc::UnboundedReceiver<Cmd>) {
    loop {
        let cfg = app.lock().config.voicemod.clone();
        if !cfg.enabled {
            set_status(&app, "off", "");
            app.refresh_synced();
            idle(&app, &mut rx, None).await;
            continue;
        }
        if cfg.client_key.trim().is_empty() {
            set_status(&app, "error", "Colle ta clé Voicemod (Réglages → Voicemod)");
            idle(&app, &mut rx, None).await;
            continue;
        }
        if let Err(e) = session(&app, &mut rx, cfg.client_key.trim()).await {
            tracing::warn!("Voicemod : {e}");
            let fatal = e.contains("refusée");
            set_status(&app, "error", if fatal { format!("{e} puis clique Reconnecter") } else { e });
            app.refresh_synced();
            idle(&app, &mut rx, (!fatal).then_some(Duration::from_secs(5))).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::decode_b64;
    #[test]
    fn b64() {
        assert_eq!(decode_b64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(decode_b64("iVBORw0KGgo=").unwrap()[..4], [0x89, b'P', b'N', b'G']);
        assert!(decode_b64("@@").is_none());
    }
}
