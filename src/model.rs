//! Données persistées : réglages de l'agent et profil (pages + boutons).

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const DEFAULT_PORT: u16 = 8787;

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Port HTTP/WebSocket (changement pris en compte au redémarrage).
    pub port: u16,
    /// Adresse annoncée dans le QR code ; vide = détection automatique.
    pub host: String,
    pub devices: Vec<Device>,
    pub discord: DiscordCfg,
    pub voicemod: VoicemodCfg,
    pub spotify: SpotifyCfg,
    pub obs: ObsCfg,
}

impl Default for Config {
    fn default() -> Self {
        Self { port: DEFAULT_PORT, host: String::new(), devices: Vec::new(), discord: DiscordCfg::default(), voicemod: VoicemodCfg::default(), spotify: SpotifyCfg::default(), obs: ObsCfg::default() }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DiscordCfg {
    /// « hotkey » (raccourcis globaux) ou « rpc » (connexion directe au client Discord).
    pub mode: String,
    /// Raccourci global « Rendre muet » réglé dans Discord.
    pub mute_hotkey: String,
    /// Raccourci global « Mettre en sourdine » réglé dans Discord.
    pub deafen_hotkey: String,
    /// Appli créée par l'utilisateur sur discord.com/developers (mode rpc).
    pub client_id: String,
    pub client_secret: String,
    pub access_token: String,
    pub refresh_token: String,
    /// Expiration du jeton d'accès (secondes Unix).
    pub expires_at: u64,
}

impl Default for DiscordCfg {
    fn default() -> Self {
        Self {
            mode: "hotkey".into(),
            mute_hotkey: "ctrl+shift+f13".into(),
            deafen_hotkey: "ctrl+shift+f14".into(),
            client_id: String::new(),
            client_secret: String::new(),
            access_token: String::new(),
            refresh_token: String::new(),
            expires_at: 0,
        }
    }
}

impl DiscordCfg {
    pub fn rpc(&self) -> bool {
        self.mode == "rpc"
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ObsCfg {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub password: String,
}

impl Default for ObsCfg {
    fn default() -> Self {
        Self { enabled: false, host: "127.0.0.1".into(), port: 4455, password: String::new() }
    }
}

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SpotifyCfg {
    pub enabled: bool,
    /// Client ID de l'appli créée par l'utilisateur sur developer.spotify.com.
    pub client_id: String,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: u64,
}

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct VoicemodCfg {
    pub enabled: bool,
    /// Clé « Control API » obtenue auprès de Voicemod (personnelle).
    pub client_key: String,
}

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub token_hash: String,
    pub created: u64,
    pub last_seen: u64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub cols: u32,
    pub rows: u32,
    pub pages: Vec<Page>,
}

impl Default for Profile {
    fn default() -> Self {
        Self { cols: 5, rows: 3, pages: vec![] }
    }
}

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Page {
    pub id: String,
    pub name: String,
    /// Clé = index de la case (0 = en haut à gauche), en texte pour le JSON.
    pub buttons: BTreeMap<String, Button>,
}

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Face {
    pub label: String,
    /// Emoji/texte, ou « img:nom.png » pour une icône importée.
    pub icon: String,
    pub bg: String,
    pub fg: String,
}

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Button {
    #[serde(flatten)]
    pub face: Face,
    pub actions: Vec<Action>,
    /// Bouton à deux états : chaque appui bascule, la face `on` s'affiche quand il est actif.
    pub toggle: bool,
    pub on: Option<Face>,
    /// Information en direct affichée sur le bouton (cpu, ram, gpu, gpu_temp, net, media, time, date…).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub live: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    Hotkey { keys: String },
    Text { text: String },
    Launch { path: String, #[serde(default)] args: String },
    Url { url: String },
    Media { key: String },
    Powershell { script: String },
    Delay { ms: u64 },
    /// Navigation : gérée par le client, ignorée par l'agent.
    Page { page: String },
    Back,
    Discord { op: String, #[serde(default, skip_serializing_if = "String::is_empty")] channel: String },
    /// op : toggle_vc | toggle_hear | toggle_background | toggle_mute | random | voice | sound | stop_sounds
    Voicemod { op: String, #[serde(default, skip_serializing_if = "String::is_empty")] id: String },
    /// op : play_pause | next | prev | shuffle | repeat | like | play_uri
    Spotify { op: String, #[serde(default, skip_serializing_if = "String::is_empty")] uri: String },
    /// op : scene | record | pause_record | stream | virtualcam | replay_save | studio_transition | mute | source
    Obs {
        op: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        name: String,
        /// Scène de la source (op « source ») ; vide = scène en cours.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        scene: String,
    },
    #[serde(other)]
    Unknown,
}

fn btn(label: &str, icon: &str, bg: &str, actions: Vec<Action>) -> Button {
    Button {
        face: Face { label: label.into(), icon: icon.into(), bg: bg.into(), fg: "#ffffff".into() },
        actions,
        ..Default::default()
    }
}

fn media(k: &str) -> Vec<Action> {
    vec![Action::Media { key: k.into() }]
}

pub fn default_profile() -> Profile {
    let mut main = Page { id: "main".into(), name: "Accueil".into(), ..Default::default() };
    let b = &mut main.buttons;
    b.insert("0".into(), btn("Précédent", "⏮", "#1f2937", media("prev")));
    b.insert("1".into(), btn("Lecture", "⏯", "#1f2937", media("play_pause")));
    b.insert("2".into(), btn("Suivant", "⏭", "#1f2937", media("next")));
    b.insert("3".into(), btn("Vol −", "🔉", "#1f2937", media("vol_down")));
    b.insert("4".into(), btn("Vol +", "🔊", "#1f2937", media("vol_up")));
    let mut mic = btn("Micro", "🎙️", "#5865f2", vec![Action::Discord { op: "mute".into(), channel: String::new() }]);
    mic.toggle = true;
    mic.on = Some(Face { label: "Muet".into(), icon: "🔇".into(), bg: "#dc2626".into(), fg: "#ffffff".into() });
    b.insert("5".into(), mic);
    let mut deaf = btn("Casque", "🎧", "#5865f2", vec![Action::Discord { op: "deafen".into(), channel: String::new() }]);
    deaf.toggle = true;
    deaf.on = Some(Face { label: "Sourdine".into(), icon: "🙉".into(), bg: "#dc2626".into(), fg: "#ffffff".into() });
    b.insert("6".into(), deaf);
    b.insert("7".into(), btn("Capture", "✂️", "#0f766e", vec![Action::Hotkey { keys: "win+shift+s".into() }]));
    b.insert("8".into(), btn("Muet PC", "🔇", "#1f2937", media("mute")));
    b.insert("9".into(), btn("Outils", "🧰", "#7c3aed", vec![Action::Page { page: "outils".into() }]));

    let mut tools = Page { id: "outils".into(), name: "Outils".into(), ..Default::default() };
    let t = &mut tools.buttons;
    t.insert("0".into(), btn("Retour", "↩️", "#374151", vec![Action::Back]));
    t.insert("1".into(), btn("Calculatrice", "🧮", "#0369a1", vec![Action::Launch { path: "calc.exe".into(), args: String::new() }]));
    t.insert("2".into(), btn("Bloc-notes", "📝", "#0369a1", vec![Action::Launch { path: "notepad.exe".into(), args: String::new() }]));
    t.insert("3".into(), btn("Tâches", "📊", "#0369a1", vec![Action::Hotkey { keys: "ctrl+shift+esc".into() }]));
    t.insert("4".into(), btn("Verrouiller", "🔒", "#b45309", vec![Action::Hotkey { keys: "win+l".into() }]));
    t.insert("5".into(), btn("Bureau", "🖥️", "#0369a1", vec![Action::Hotkey { keys: "win+d".into() }]));
    t.insert("6".into(), btn("Web", "🌐", "#0369a1", vec![Action::Url { url: "https://www.google.fr".into() }]));

    Profile { cols: 5, rows: 3, pages: vec![main, tools] }
}
