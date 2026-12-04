//! OBS Studio via obs-websocket v5 (intégré depuis OBS 28 : Outils → Paramètres du serveur WebSocket).

use crate::app::{App, Event};
use crate::model::Action;
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

/// Abonnements : General(1) | Scenes(4) | Inputs(8) | Outputs(64) | SceneItems(128).
const EVENTS: u32 = 1 | 4 | 8 | 64 | 128;

pub enum Cmd {
    Run { op: String, name: String, scene: String, device: Option<String> },
    Reconnect,
}

#[derive(Clone, Serialize, Default)]
pub struct Status {
    /// off | connecting | connected | error
    pub state: String,
    pub message: String,
    pub scene: String,
    pub scenes: Vec<String>,
    pub inputs: Vec<String>,
    pub recording: Option<bool>,
    pub record_paused: Option<bool>,
    pub streaming: Option<bool>,
    pub virtualcam: Option<bool>,
    /// Source audio → coupée ?
    pub mutes: BTreeMap<String, bool>,
    /// « scène\u{1}source » → visible ?
    pub items: BTreeMap<String, bool>,
}

pub fn item_key(scene: &str, source: &str) -> String {
    format!("{scene}\u{1}{source}")
}

fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// Réponse au défi d'authentification obs-websocket.
pub fn auth_string(password: &str, salt: &str, challenge: &str) -> String {
    let secret = b64(&Sha256::digest(format!("{password}{salt}").as_bytes()));
    b64(&Sha256::digest(format!("{secret}{challenge}").as_bytes()))
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct Session {
    ws: Ws,
    next: u64,
}

fn status_mut(app: &App) -> std::sync::MutexGuard<'_, Status> {
    app.obs.lock().unwrap_or_else(|e| e.into_inner())
}

/// Applique un événement OBS ; renvoie vrai si un état affiché a pu changer.
fn handle_event(app: &App, kind: &str, d: &Value) -> bool {
    let mut s = status_mut(app);
    match kind {
        "CurrentProgramSceneChanged" => s.scene = d["sceneName"].as_str().unwrap_or("").into(),
        "SceneListChanged" => {
            s.scenes = d["scenes"].as_array().into_iter().flatten().rev().filter_map(|x| x["sceneName"].as_str().map(String::from)).collect();
        }
        "RecordStateChanged" => {
            s.recording = d["outputActive"].as_bool();
            match d["outputState"].as_str() {
                Some("OBS_WEBSOCKET_OUTPUT_PAUSED") => s.record_paused = Some(true),
                Some("OBS_WEBSOCKET_OUTPUT_RESUMED") | Some("OBS_WEBSOCKET_OUTPUT_STOPPED") => s.record_paused = Some(false),
                _ => {}
            }
        }
        "StreamStateChanged" => s.streaming = d["outputActive"].as_bool(),
        "VirtualcamStateChanged" => s.virtualcam = d["outputActive"].as_bool(),
        "InputMuteStateChanged" => {
            if let (Some(n), Some(m)) = (d["inputName"].as_str(), d["inputMuted"].as_bool()) {
                s.mutes.insert(n.into(), m);
            }
        }
        "SceneItemEnableStateChanged" => {
            // L'événement donne l'id de l'élément : on retrouve son nom via la table connue.
            if let (Some(scene), Some(id), Some(on)) = (d["sceneName"].as_str(), d["sceneItemId"].as_i64(), d["sceneItemEnabled"].as_bool()) {
                let key = app.obs_item_ids.lock().unwrap_or_else(|e| e.into_inner()).get(&(scene.to_string(), id)).cloned();
                if let Some(source) = key {
                    s.items.insert(item_key(scene, &source), on);
                }
            }
        }
        "InputCreated" | "InputRemoved" | "InputNameChanged" => {
            drop(s);
            let _ = app.obs_tx.send(Cmd::Run { op: "_refresh_inputs".into(), name: String::new(), scene: String::new(), device: None });
            return false;
        }
        "ExitStarted" => {
            s.message = "OBS se ferme".into();
        }
        _ => return false,
    }
    true
}

impl Session {
    /// Envoie une requête et attend sa réponse (les événements reçus entre-temps sont appliqués).
    async fn request(&mut self, app: &App, kind: &str, data: Value) -> Result<Value, String> {
        self.next += 1;
        let id = format!("p{}", self.next);
        let m = json!({ "op": 6, "d": { "requestType": kind, "requestId": id, "requestData": data } });
        self.ws.send(Message::Text(m.to_string().into())).await.map_err(|e| format!("OBS : {e}"))?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let msg = tokio::time::timeout_at(deadline, self.ws.next())
                .await
                .map_err(|_| format!("OBS ne répond pas ({kind})"))?
                .ok_or("Connexion à OBS perdue")?
                .map_err(|e| format!("Connexion à OBS perdue : {e}"))?;
            let Message::Text(t) = msg else { continue };
            let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
            match v["op"].as_i64() {
                Some(7) if v["d"]["requestId"] == id.as_str() => {
                    let st = &v["d"]["requestStatus"];
                    if st["result"].as_bool() == Some(true) {
                        return Ok(v["d"]["responseData"].clone());
                    }
                    let comment = st["comment"].as_str().unwrap_or("");
                    return Err(format!("OBS refuse {kind} : {comment} ({})", st["code"]));
                }
                Some(5) => {
                    if handle_event(app, v["d"]["eventType"].as_str().unwrap_or(""), &v["d"]["eventData"]) {
                        app.refresh_synced();
                    }
                }
                _ => {}
            }
        }
    }

    async fn refresh_inputs(&mut self, app: &App) -> Result<(), String> {
        let r = self.request(app, "GetInputList", json!({})).await?;
        let mut inputs: Vec<String> = r["inputs"].as_array().into_iter().flatten().filter_map(|x| x["inputName"].as_str().map(String::from)).collect();
        inputs.sort_by_key(|a| a.to_lowercase());
        status_mut(app).inputs = inputs;
        Ok(())
    }

    /// Identifiant d'un élément de scène (mis en cache pour décoder les événements).
    async fn item_id(&mut self, app: &App, scene: &str, source: &str) -> Result<i64, String> {
        let r = self
            .request(app, "GetSceneItemId", json!({ "sceneName": scene, "sourceName": source }))
            .await
            .map_err(|e| if e.contains("perdue") { e } else { format!("Source « {source} » introuvable dans la scène « {scene} »") })?;
        let id = r["sceneItemId"].as_i64().ok_or("Source introuvable dans cette scène")?;
        app.obs_item_ids.lock().unwrap_or_else(|e| e.into_inner()).insert((scene.to_string(), id), source.to_string());
        Ok(id)
    }

    /// Lit l'état des sources audio et des éléments de scène utilisés par les boutons.
    async fn refresh_buttons(&mut self, app: &App) -> Result<(), String> {
        let (mutes, items) = app.obs_targets();
        for input in mutes {
            if let Ok(r) = self.request(app, "GetInputMute", json!({ "inputName": input })).await {
                if let Some(m) = r["inputMuted"].as_bool() {
                    status_mut(app).mutes.insert(input, m);
                }
            }
        }
        for (scene, source) in items {
            if let Ok(id) = self.item_id(app, &scene, &source).await {
                if let Ok(r) = self.request(app, "GetSceneItemEnabled", json!({ "sceneName": scene, "sceneItemId": id })).await {
                    if let Some(on) = r["sceneItemEnabled"].as_bool() {
                        status_mut(app).items.insert(item_key(&scene, &source), on);
                    }
                }
            }
        }
        app.refresh_synced();
        Ok(())
    }

    async fn run_cmd(&mut self, app: &App, op: &str, name: &str, scene: &str) -> Result<(), String> {
        match op {
            "scene" => self.request(app, "SetCurrentProgramScene", json!({ "sceneName": name })).await.map(|_| ()),
            "record" => self.request(app, "ToggleRecord", json!({})).await.map(|_| ()),
            "pause_record" => self.request(app, "ToggleRecordPause", json!({})).await.map(|_| ()),
            "stream" => self.request(app, "ToggleStream", json!({})).await.map(|_| ()),
            "virtualcam" => self.request(app, "ToggleVirtualCam", json!({})).await.map(|_| ()),
            "replay_save" => self.request(app, "SaveReplayBuffer", json!({})).await.map(|_| ()),
            "studio_transition" => self.request(app, "TriggerStudioModeTransition", json!({})).await.map(|_| ()),
            "mute" => self.request(app, "ToggleInputMute", json!({ "inputName": name })).await.map(|_| ()),
            "source" => {
                let scene = if scene.is_empty() { status_mut(app).scene.clone() } else { scene.to_string() };
                let id = self.item_id(app, &scene, name).await?;
                let cur = self.request(app, "GetSceneItemEnabled", json!({ "sceneName": scene, "sceneItemId": id })).await?;
                let on = !cur["sceneItemEnabled"].as_bool().unwrap_or(false);
                self.request(app, "SetSceneItemEnabled", json!({ "sceneName": scene, "sceneItemId": id, "sceneItemEnabled": on })).await?;
                status_mut(app).items.insert(item_key(&scene, name), on);
                app.refresh_synced();
                Ok(())
            }
            "_refresh_inputs" => self.refresh_inputs(app).await,
            "_refresh_buttons" => self.refresh_buttons(app).await,
            o => Err(format!("Action OBS inconnue : {o}")),
        }
    }
}

async fn session(app: &Arc<App>, rx: &mut mpsc::UnboundedReceiver<Cmd>) -> Result<(), String> {
    let cfg = app.lock().config.obs.clone();
    {
        let mut s = status_mut(app);
        *s = Status { state: "connecting".into(), message: "Connexion à OBS…".into(), ..Default::default() };
    }
    let host = if cfg.host.trim().is_empty() { "127.0.0.1".to_string() } else { cfg.host.trim().to_string() };
    let url = format!("ws://{host}:{}", cfg.port);
    let (ws, _) = tokio::time::timeout(Duration::from_secs(4), tokio_tungstenite::connect_async(&url))
        .await
        .map_err(|_| "OBS ne répond pas".to_string())?
        .map_err(|_| format!("OBS n'est pas lancé ou son serveur WebSocket est désactivé ({url}) — nouvel essai toutes les 5 s"))?;
    let mut s = Session { ws, next: 0 };

    // Hello → Identify → Identified
    let hello = loop {
        let m = tokio::time::timeout(Duration::from_secs(5), s.ws.next()).await.map_err(|_| "OBS ne dit pas bonjour")?.ok_or("Connexion à OBS perdue")?;
        if let Ok(Message::Text(t)) = m {
            let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
            if v["op"] == 0 {
                break v["d"].clone();
            }
        }
    };
    let mut ident = json!({ "rpcVersion": 1, "eventSubscriptions": EVENTS });
    if let Some(a) = hello["authentication"].as_object() {
        if cfg.password.is_empty() {
            return Err("OBS demande un mot de passe : copie-le depuis OBS (Outils → Paramètres du serveur WebSocket → Afficher les infos de connexion)".into());
        }
        ident["authentication"] = json!(auth_string(&cfg.password, a["salt"].as_str().unwrap_or(""), a["challenge"].as_str().unwrap_or("")));
    }
    s.ws.send(Message::Text(json!({ "op": 1, "d": ident }).to_string().into())).await.map_err(|e| e.to_string())?;
    loop {
        let m = tokio::time::timeout(Duration::from_secs(5), s.ws.next()).await.map_err(|_| "OBS ne confirme pas la connexion")?;
        match m {
            Some(Ok(Message::Text(t))) => {
                let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
                if v["op"] == 2 {
                    break;
                }
            }
            Some(Ok(Message::Close(f))) => {
                let code = f.as_ref().map(|f| u16::from(f.code)).unwrap_or(0);
                return Err(if code == 4009 { "Mot de passe OBS incorrect".into() } else { format!("OBS a refusé la connexion ({code})") });
            }
            Some(Ok(_)) => {}
            _ => return Err("Mot de passe OBS incorrect ou connexion refusée".into()),
        }
    }

    // État initial
    let scenes = s.request(app, "GetSceneList", json!({})).await?;
    let rec = s.request(app, "GetRecordStatus", json!({})).await.ok();
    let stream = s.request(app, "GetStreamStatus", json!({})).await.ok();
    let vcam = s.request(app, "GetVirtualCamStatus", json!({})).await.ok();
    {
        let mut st = status_mut(app);
        st.scene = scenes["currentProgramSceneName"].as_str().unwrap_or("").into();
        // OBS liste les scènes du bas vers le haut : on remet l'ordre de l'interface.
        st.scenes = scenes["scenes"].as_array().into_iter().flatten().rev().filter_map(|x| x["sceneName"].as_str().map(String::from)).collect();
        st.recording = rec.as_ref().and_then(|r| r["outputActive"].as_bool());
        st.record_paused = rec.as_ref().and_then(|r| r["outputPaused"].as_bool());
        st.streaming = stream.as_ref().and_then(|r| r["outputActive"].as_bool());
        st.virtualcam = vcam.as_ref().and_then(|r| r["outputActive"].as_bool());
        st.state = "connected".into();
        st.message = "Connecté à OBS".into();
    }
    s.refresh_inputs(app).await?;
    s.refresh_buttons(app).await?;
    tracing::info!("OBS connecté");

    let mut ping = tokio::time::interval(Duration::from_secs(20));
    loop {
        tokio::select! {
            m = s.ws.next() => {
                let m = m.ok_or("Connexion à OBS perdue")?.map_err(|e| format!("Connexion à OBS perdue : {e}"))?;
                match m {
                    Message::Text(t) => {
                        let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
                        if v["op"] == 5 && handle_event(app, v["d"]["eventType"].as_str().unwrap_or(""), &v["d"]["eventData"]) {
                            app.refresh_synced();
                        }
                    }
                    Message::Close(_) => return Err("OBS a fermé la connexion".into()),
                    _ => {}
                }
            }
            c = rx.recv() => {
                match c {
                    None => return Ok(()),
                    Some(Cmd::Reconnect) => return Ok(()),
                    Some(Cmd::Run { op, name, scene, device }) => {
                        if let Err(e) = s.run_cmd(app, &op, &name, &scene).await {
                            if e.contains("perdue") { return Err(e); }
                            app.emit(Event::Toast { device, msg: e });
                        }
                    }
                }
            }
            _ = ping.tick() => {
                s.ws.send(Message::Ping(Vec::new().into())).await.map_err(|e| format!("Connexion à OBS perdue : {e}"))?;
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
            Some(Cmd::Run { op, device, .. }) => {
                if op.starts_with('_') {
                    continue;
                }
                let st = app.obs_status();
                let msg = if st.message.is_empty() { "OBS n'est pas connecté".to_string() } else { st.message };
                app.emit(Event::Toast { device, msg });
            }
        }
    }
}

pub async fn run(app: Arc<App>, mut rx: mpsc::UnboundedReceiver<Cmd>) {
    loop {
        if !app.lock().config.obs.enabled {
            *status_mut(&app) = Status { state: "off".into(), ..Default::default() };
            idle(&app, &mut rx, None).await;
            continue;
        }
        if let Err(e) = session(&app, &mut rx).await {
            tracing::warn!("OBS : {e}");
            let fatal = e.contains("Mot de passe") || e.contains("mot de passe");
            *status_mut(&app) = Status {
                state: "error".into(),
                message: if fatal { format!("{e} — corrige puis clique Reconnecter") } else { e },
                ..Default::default()
            };
            app.refresh_synced();
            idle(&app, &mut rx, (!fatal).then_some(Duration::from_secs(5))).await;
        }
    }
}

/// État d'un bouton OBS (None = inconnu ou non concerné).
pub fn value(a: &Action, s: &Status) -> Option<bool> {
    let Action::Obs { op, name, scene } = a else { return None };
    if s.state != "connected" {
        return None;
    }
    match op.as_str() {
        "scene" => Some(s.scene == *name),
        "record" => s.recording,
        "pause_record" => s.record_paused,
        "stream" => s.streaming,
        "virtualcam" => s.virtualcam,
        "mute" => s.mutes.get(name).copied(),
        "source" => {
            let sc = if scene.is_empty() { &s.scene } else { scene };
            s.items.get(&item_key(sc, name)).copied()
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn auth() {
        // Valeurs calculées indépendamment (Node : crypto sha256 + base64).
        assert_eq!(b64(b"hello"), "aGVsbG8=");
        assert_eq!(auth_string("supersecretpassword", "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI=", "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY="), "1Ct943GAT+6YQUUX47Ia/ncufilbe6+oD6lY+5kaCu4="); // gitleaks:allow (vecteur de test public)
    }
}
