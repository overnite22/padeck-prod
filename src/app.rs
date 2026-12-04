//! État partagé de l'agent : réglages, profil, appareils appairés, états des boutons.

use crate::model::*;
use rand::Rng;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::broadcast;

const PAIRING_TTL: Duration = Duration::from_secs(300);
const PAIRING_MAX_TRIES: u32 = 5;

#[derive(Clone, Debug)]
pub enum Event {
    /// Le profil a changé : tous les clients le rechargent.
    Profile,
    State { key: String, on: bool },
    /// Message affiché sur un appareil (None = tous).
    Toast { device: Option<String>, msg: String },
    Revoked { device: String },
}

pub struct Pairing {
    pub code: String,
    pub expires: Instant,
    pub tries: u32,
}

pub struct Inner {
    pub config: Config,
    pub profile: Profile,
    pub states: HashMap<String, bool>,
    pub pairing: Option<Pairing>,
}

pub struct App {
    pub dir: PathBuf,
    pub port: u16,
    pub inner: Mutex<Inner>,
    pub tx: broadcast::Sender<Event>,
    pub discord: Mutex<crate::discord::Status>,
    pub dc_tx: tokio::sync::mpsc::UnboundedSender<crate::discord::Cmd>,
    pub dc_rx: Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<crate::discord::Cmd>>>,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn hash_token(t: &str) -> String {
    hex::encode(Sha256::digest(t.as_bytes()))
}

fn random_hex(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    rand::thread_rng().fill(&mut b[..]);
    hex::encode(b)
}

fn load_json<T: serde::de::DeserializeOwned>(p: &Path) -> Option<T> {
    let s = std::fs::read_to_string(p).ok()?;
    match serde_json::from_str(&s) {
        Ok(v) => Some(v),
        Err(e) => {
            tracing::error!("{} illisible : {e} (copie gardée en .bak)", p.display());
            let _ = std::fs::copy(p, p.with_extension("json.bak"));
            None
        }
    }
}

fn save_json<T: Serialize>(p: &Path, v: &T) -> std::io::Result<()> {
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(v)?)?;
    std::fs::rename(&tmp, p)
}

#[derive(Serialize)]
pub struct DeviceView {
    pub id: String,
    pub name: String,
    pub created: u64,
    pub last_seen: u64,
}

impl App {
    pub fn load(dir: PathBuf) -> std::io::Result<App> {
        std::fs::create_dir_all(dir.join("icons"))?;
        let config: Config = load_json(&dir.join("config.json")).unwrap_or_default();
        let profile: Profile = load_json(&dir.join("profile.json")).unwrap_or_else(default_profile);
        let (tx, _) = broadcast::channel(256);
        let (dc_tx, dc_rx) = tokio::sync::mpsc::unbounded_channel();
        let app = App {
            port: config.port,
            dir,
            inner: Mutex::new(Inner { config, profile, states: HashMap::new(), pairing: None }),
            tx,
            discord: Mutex::new(Default::default()),
            dc_tx,
            dc_rx: Mutex::new(Some(dc_rx)),
        };
        app.save_config();
        app.save_profile();
        Ok(app)
    }

    pub fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn save_config(&self) {
        let c = self.lock().config.clone();
        if let Err(e) = save_json(&self.dir.join("config.json"), &c) {
            tracing::error!("sauvegarde config : {e}");
        }
    }

    pub fn save_profile(&self) {
        let p = self.lock().profile.clone();
        if let Err(e) = save_json(&self.dir.join("profile.json"), &p) {
            tracing::error!("sauvegarde profil : {e}");
        }
    }

    pub fn emit(&self, e: Event) {
        let _ = self.tx.send(e);
    }

    pub fn set_profile(&self, p: Profile) {
        {
            let mut g = self.lock();
            // On oublie les états des boutons qui ne sont plus à bascule.
            let keep: Vec<String> = p
                .pages
                .iter()
                .flat_map(|pg| pg.buttons.iter().filter(|(_, b)| b.toggle).map(move |(k, _)| format!("{}:{}", pg.id, k)))
                .collect();
            g.states.retain(|k, _| keep.contains(k));
            g.profile = p;
        }
        self.save_profile();
        let st = self.discord_status();
        if let (Some(m), Some(d)) = (st.mute, st.deaf) {
            self.apply_discord_state(m, d);
        }
        self.emit(Event::Profile);
    }

    // ---------- Appairage ----------

    pub fn start_pairing(&self) -> String {
        let code = format!("{:06}", rand::thread_rng().gen_range(0..1_000_000));
        self.lock().pairing = Some(Pairing { code: code.clone(), expires: Instant::now() + PAIRING_TTL, tries: 0 });
        code
    }

    pub fn pairing_remaining(&self) -> Option<u64> {
        let g = self.lock();
        g.pairing.as_ref().and_then(|p| p.expires.checked_duration_since(Instant::now())).map(|d| d.as_secs())
    }

    /// Échange un code à usage unique contre un jeton d'appareil.
    pub fn pair(&self, code: &str, name: &str) -> Result<String, &'static str> {
        let token = random_hex(32);
        {
            let mut g = self.lock();
            let Some(p) = g.pairing.as_mut() else { return Err("Aucun appairage en cours sur le PC") };
            if Instant::now() > p.expires {
                g.pairing = None;
                return Err("Code expiré, relance l'appairage sur le PC");
            }
            if p.code != code.trim() {
                p.tries += 1;
                if p.tries >= PAIRING_MAX_TRIES {
                    g.pairing = None;
                    return Err("Trop d'essais, relance l'appairage sur le PC");
                }
                return Err("Code incorrect");
            }
            g.pairing = None;
            let name = name.trim();
            let name = if name.is_empty() { "Appareil" } else { name };
            g.config.devices.push(Device {
                id: random_hex(6),
                name: name.chars().take(40).collect(),
                token_hash: hash_token(&token),
                created: now(),
                last_seen: now(),
            });
        }
        self.save_config();
        self.emit(Event::Toast { device: None, msg: "Nouvel appareil appairé".into() });
        Ok(token)
    }

    /// Renvoie l'id de l'appareil si le jeton est valide.
    pub fn auth(&self, token: &str) -> Option<(String, String)> {
        if token.is_empty() {
            return None;
        }
        let h = hash_token(token);
        let mut g = self.lock();
        let d = g.config.devices.iter_mut().find(|d| d.token_hash == h)?;
        d.last_seen = now();
        Some((d.id.clone(), d.name.clone()))
    }

    pub fn devices(&self) -> Vec<DeviceView> {
        self.lock()
            .config
            .devices
            .iter()
            .map(|d| DeviceView { id: d.id.clone(), name: d.name.clone(), created: d.created, last_seen: d.last_seen })
            .collect()
    }

    pub fn revoke(&self, id: &str) -> bool {
        let found = {
            let mut g = self.lock();
            let n = g.config.devices.len();
            g.config.devices.retain(|d| d.id != id);
            n != g.config.devices.len()
        };
        if found {
            self.save_config();
            self.emit(Event::Revoked { device: id.into() });
        }
        found
    }

    // ---------- Boutons ----------

    pub fn states(&self) -> HashMap<String, bool> {
        self.lock().states.clone()
    }

    /// Appui sur un bouton : bascule l'état éventuel puis exécute les actions hors du runtime async.
    pub fn press(self: &std::sync::Arc<Self>, page: &str, idx: u32, device: Option<String>) {
        let (button, discord, new_state) = {
            let mut g = self.lock();
            let Some(b) = g
                .profile
                .pages
                .iter()
                .find(|p| p.id == page)
                .and_then(|p| p.buttons.get(&idx.to_string()))
                .cloned()
            else {
                return;
            };
            let discord = g.config.discord.clone();
            let mut new_state = None;
            // En mode RPC, l'état du micro/casque vient de Discord lui-même.
            let synced = discord.rpc()
                && b.actions.iter().any(|a| matches!(a, Action::Discord { op, .. } if op == "mute" || op == "deafen"));
            if b.toggle && !synced {
                let key = format!("{page}:{idx}");
                let v = !g.states.get(&key).copied().unwrap_or(false);
                g.states.insert(key.clone(), v);
                new_state = Some((key, v));
            }
            (b, discord, new_state)
        };
        if let Some((key, on)) = new_state {
            self.emit(Event::State { key, on });
        }
        let app = self.clone();
        let ctx = crate::actions::Ctx { discord, dc: self.dc_tx.clone(), device: device.clone() };
        tokio::task::spawn_blocking(move || {
            for a in &button.actions {
                if let Err(e) = crate::actions::run(a, &ctx) {
                    tracing::warn!("action en échec : {e}");
                    app.emit(Event::Toast { device: device.clone(), msg: e });
                    break;
                }
            }
        });
    }

    pub fn discord_status(&self) -> crate::discord::Status {
        self.discord.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Aligne les boutons à bascule « Discord micro/casque » sur l'état réel de Discord.
    pub fn apply_discord_state(&self, mute: bool, deaf: bool) {
        let mut changes = Vec::new();
        {
            let mut g = self.lock();
            let mut keys = Vec::new();
            for p in &g.profile.pages {
                for (k, b) in &p.buttons {
                    if !b.toggle {
                        continue;
                    }
                    for a in &b.actions {
                        if let Action::Discord { op, .. } = a {
                            match op.as_str() {
                                "mute" => keys.push((format!("{}:{k}", p.id), mute)),
                                "deafen" => keys.push((format!("{}:{k}", p.id), deaf)),
                                _ => {}
                            }
                        }
                    }
                }
            }
            for (key, on) in keys {
                if g.states.get(&key) != Some(&on) {
                    g.states.insert(key.clone(), on);
                    changes.push((key, on));
                }
            }
        }
        for (key, on) in changes {
            self.emit(Event::State { key, on });
        }
    }

    pub fn icons(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(self.dir.join("icons"))
            .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        v.sort();
        v
    }
}

/// Adresse IPv4 du PC sur le réseau local (sans envoyer de paquet).
pub fn lan_ip() -> String {
    std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("192.0.2.1:9")?;
            s.local_addr()
        })
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|_| "127.0.0.1".into())
}
