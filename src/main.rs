#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! Padeck : agent stream deck pour Windows, piloté depuis un téléphone sur le réseau local.

mod actions;
mod app;
mod autostart;
mod discord;
mod firewall;
mod icon;
mod input;
mod live;
mod model;
mod obs;
mod server;
mod spotify;
#[cfg(windows)]
mod tray;
mod update;
mod voicemod;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("PADECK_DIR") {
        return PathBuf::from(d);
    }
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join(if cfg!(windows) { "Padeck" } else { "padeck" })
}

fn init_log(dir: &std::path::Path) {
    let file = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("padeck.log"));
    let b = tracing_subscriber::fmt().with_ansi(false).with_target(false);
    match file {
        Ok(f) if cfg!(windows) && !cfg!(debug_assertions) => b.with_writer(std::sync::Mutex::new(f)).init(),
        _ => b.init(),
    }
}

fn main() {
    let dir = data_dir();
    let _ = std::fs::create_dir_all(&dir);
    init_log(&dir);
    let app = match app::App::load(dir.clone()) {
        Ok(a) => Arc::new(a),
        Err(e) => {
            tracing::error!("dossier de données {} : {e}", dir.display());
            std::process::exit(1);
        }
    };
    let editor_url = format!("http://127.0.0.1:{}/editor", app.port);

    // Une seule instance : si le port est pris, on ouvre juste l'éditeur de celle qui tourne.
    let addr = SocketAddr::from(([0, 0, 0, 0], app.port));
    let after_update = std::env::args().any(|a| a == "--after-update");
    if after_update {
        std::thread::spawn(update::cleanup);
    }
    // Après une mise à jour, l'ancienne version libère le port dans la seconde.
    let mut bound = std::net::TcpListener::bind(addr);
    for _ in 0..(if after_update { 60 } else { 0 }) {
        if !matches!(&bound, Err(e) if e.kind() == std::io::ErrorKind::AddrInUse) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        bound = std::net::TcpListener::bind(addr);
    }
    let listener = match bound {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            tracing::warn!("port {} déjà utilisé : Padeck tourne sans doute déjà", app.port);
            let _ = open::that_detached(&editor_url);
            return;
        }
        Err(e) => {
            tracing::error!("écoute sur {addr} : {e}");
            std::process::exit(1);
        }
    };
    listener.set_nonblocking(true).expect("nonblocking");
    tracing::info!("Padeck {} — données {} — client {}", update::current(), dir.display(), format!("http://{}:{}/", app::lan_ip(), app.port));

    let rt = tokio::runtime::Runtime::new().expect("runtime");
    if let Some(rx) = app.dc_rx.lock().ok().and_then(|mut r| r.take()) {
        rt.spawn(discord::run(app.clone(), rx));
    }
    if let Some(rx) = app.vm_rx.lock().ok().and_then(|mut r| r.take()) {
        rt.spawn(voicemod::run(app.clone(), rx));
    }
    if let Some(rx) = app.obs_rx.lock().ok().and_then(|mut r| r.take()) {
        rt.spawn(obs::run(app.clone(), rx));
    }
    live::run(app.clone());
    if let Some(rx) = app.sp_rx.lock().ok().and_then(|mut r| r.take()) {
        spotify::run(app.clone(), rx);
    }
    let router = server::router(app.clone());
    rt.spawn(async move {
        let l = tokio::net::TcpListener::from_std(listener).expect("listener");
        if let Err(e) = axum::serve(l, router.into_make_service_with_connect_info::<SocketAddr>()).await {
            tracing::error!("serveur : {e}");
        }
    });

    let first_run = std::env::args().any(|a| a == "--editor");
    if first_run {
        let _ = open::that_detached(&editor_url);
    }

    #[cfg(windows)]
    tray::run(&editor_url, &dir);
    #[cfg(not(windows))]
    {
        let _ = rt.block_on(tokio::signal::ctrl_c());
    }
    rt.shutdown_timeout(std::time::Duration::from_secs(1));
    std::process::exit(0);
}

/// Arrêt de l'agent (après une mise à jour).
pub fn quit() {
    #[cfg(windows)]
    tray::quit();
    #[cfg(not(windows))]
    std::process::exit(0);
}
