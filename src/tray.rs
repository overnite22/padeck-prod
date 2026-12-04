//! Icône dans la zone de notification Windows + boucle de messages.

use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, PostThreadMessageW, TranslateMessage, MSG, WM_QUIT};

static MAIN_THREAD: AtomicU32 = AtomicU32::new(0);

/// Termine proprement la boucle de messages (l'icône disparaît de la zone de notification).
pub fn quit() {
    let id = MAIN_THREAD.load(Ordering::SeqCst);
    if id == 0 || unsafe { PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0)) }.is_err() {
        std::process::exit(0);
    }
}

pub fn run(editor_url: &str, data_dir: &std::path::Path) {
    let open_item = MenuItem::new("Ouvrir l'éditeur", true, None);
    let auto_item = CheckMenuItem::new("Lancer avec Windows", true, crate::autostart::enabled(), None);
    let log_item = MenuItem::new("Ouvrir le dossier de données", true, None);
    let quit_item = MenuItem::new("Quitter Padeck", true, None);
    let menu = Menu::new();
    let _ = menu.append_items(&[
        &open_item,
        &auto_item,
        &log_item,
        &PredefinedMenuItem::separator(),
        &quit_item,
    ]);

    let icon = Icon::from_rgba(crate::icon::rgba(32, false), 32, 32).expect("icône");
    let _tray = TrayIconBuilder::new()
        .with_tooltip("Padeck")
        .with_icon(icon)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()
        .expect("zone de notification");

    MAIN_THREAD.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
    let mut msg = MSG::default();
    loop {
        let r = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if r.0 <= 0 {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                let _ = open::that_detached(editor_url);
            }
        }
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if ev.id == open_item.id() {
                let _ = open::that_detached(editor_url);
            } else if ev.id == auto_item.id() {
                let want = auto_item.is_checked();
                if crate::autostart::set(want).is_err() {
                    auto_item.set_checked(!want);
                }
            } else if ev.id == log_item.id() {
                let _ = open::that_detached(data_dir);
            } else if ev.id == quit_item.id() {
                return;
            }
        }
    }
}
