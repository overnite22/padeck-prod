//! Simulation clavier : SendInput sous Windows, simple journalisation ailleurs (dev).

/// Code de touche virtuelle Windows + touche « étendue ».
#[cfg_attr(not(windows), allow(dead_code))]
pub struct Key {
    pub vk: u16,
    pub extended: bool,
}

const fn k(vk: u16) -> Key {
    Key { vk, extended: false }
}
const fn kx(vk: u16) -> Key {
    Key { vk, extended: true }
}

/// Traduit un nom de touche (« ctrl », « a », « f13 », « pgup »…) en code virtuel.
pub fn key_by_name(name: &str) -> Option<Key> {
    let n = name.trim().to_ascii_lowercase();
    let b = n.as_bytes();
    if b.len() == 1 {
        let c = b[0];
        if c.is_ascii_lowercase() {
            return Some(k(c.to_ascii_uppercase() as u16));
        }
        if c.is_ascii_digit() {
            return Some(k(c as u16));
        }
    }
    if let Some(num) = n.strip_prefix('f').and_then(|r| r.parse::<u16>().ok()) {
        if (1..=24).contains(&num) {
            return Some(k(0x70 + num - 1));
        }
    }
    if let Some(num) = n.strip_prefix("num").and_then(|r| r.parse::<u16>().ok()) {
        if num <= 9 {
            return Some(k(0x60 + num));
        }
    }
    Some(match n.as_str() {
        "ctrl" | "control" | "ctl" => k(0x11),
        "shift" | "maj" => k(0x10),
        "alt" => k(0x12),
        "altgr" | "ralt" => kx(0xA5),
        "win" | "super" | "meta" | "cmd" => kx(0x5B),
        "enter" | "return" | "entrée" | "entree" => k(0x0D),
        "esc" | "escape" | "echap" | "échap" => k(0x1B),
        "tab" => k(0x09),
        "space" | "espace" => k(0x20),
        "backspace" => k(0x08),
        "delete" | "del" | "suppr" => kx(0x2E),
        "insert" | "ins" => kx(0x2D),
        "home" => kx(0x24),
        "end" => kx(0x23),
        "pageup" | "pgup" => kx(0x21),
        "pagedown" | "pgdn" => kx(0x22),
        "up" => kx(0x26),
        "down" => kx(0x28),
        "left" => kx(0x25),
        "right" => kx(0x27),
        "printscreen" | "prtsc" | "impr" => kx(0x2C),
        "pause" => k(0x13),
        "capslock" => k(0x14),
        "numlock" => kx(0x90),
        "scrolllock" => k(0x91),
        "menu" | "apps" => kx(0x5D),
        "numadd" => k(0x6B),
        "numsub" => k(0x6D),
        "nummul" => k(0x6A),
        "numdiv" => kx(0x6F),
        "numdec" => k(0x6E),
        "playpause" => kx(0xB3),
        "nexttrack" => kx(0xB0),
        "prevtrack" => kx(0xB1),
        "stop" => kx(0xB2),
        "volumeup" => kx(0xAF),
        "volumedown" => kx(0xAE),
        "volumemute" => kx(0xAD),
        _ => return None,
    })
}

/// « ctrl+shift+m » → liste de touches dans l'ordre d'appui.
pub fn parse_combo(s: &str) -> Result<Vec<Key>, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err("Raccourci vide".into());
    }
    // « ctrl++ » : le dernier « + » est la touche plus.
    let mut parts: Vec<&str> = s.split('+').collect();
    if s.ends_with("++") {
        parts.truncate(parts.len() - 2);
        parts.push("+");
    }
    parts
        .iter()
        .map(|p| match *p {
            "+" => Ok(k(0xBB)),
            p => key_by_name(p).ok_or_else(|| format!("Touche inconnue : « {p} »")),
        })
        .collect()
}

pub fn media(key: &str) -> Result<(), String> {
    let name = match key {
        "play_pause" => "playpause",
        "next" => "nexttrack",
        "prev" => "prevtrack",
        "stop" => "stop",
        "vol_up" => "volumeup",
        "vol_down" => "volumedown",
        "mute" => "volumemute",
        o => return Err(format!("Touche média inconnue : {o}")),
    };
    hotkey(name)
}

#[cfg(windows)]
mod imp {
    use super::Key;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;

    fn ev(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 },
            },
        }
    }

    fn send(inputs: &[INPUT]) -> Result<(), String> {
        let n = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
        if n as usize != inputs.len() {
            return Err("Windows a bloqué la saisie (fenêtre administrateur au premier plan ?)".into());
        }
        Ok(())
    }

    pub fn combo(keys: &[Key]) -> Result<(), String> {
        let flag = |k: &Key| if k.extended { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) };
        let mut v: Vec<INPUT> = keys.iter().map(|k| ev(k.vk, 0, flag(k))).collect();
        v.extend(keys.iter().rev().map(|k| ev(k.vk, 0, flag(k) | KEYEVENTF_KEYUP)));
        send(&v)
    }

    pub fn text(s: &str) -> Result<(), String> {
        let mut v = Vec::new();
        for u in s.replace("\r\n", "\n").encode_utf16() {
            if u == '\n' as u16 {
                v.push(ev(0x0D, 0, KEYBD_EVENT_FLAGS(0)));
                v.push(ev(0x0D, 0, KEYEVENTF_KEYUP));
                continue;
            }
            v.push(ev(0, u, KEYEVENTF_UNICODE));
            v.push(ev(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
        }
        for chunk in v.chunks(200) {
            send(chunk)?;
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Key;
    pub fn combo(keys: &[Key]) -> Result<(), String> {
        tracing::info!("[simulation] touches {:?}", keys.iter().map(|k| format!("{:#04x}", k.vk)).collect::<Vec<_>>());
        Ok(())
    }
    pub fn text(s: &str) -> Result<(), String> {
        tracing::info!("[simulation] texte {s:?}");
        Ok(())
    }
}

pub fn hotkey(s: &str) -> Result<(), String> {
    imp::combo(&parse_combo(s)?)
}

pub fn text(s: &str) -> Result<(), String> {
    imp::text(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn combos() {
        let v = parse_combo("Ctrl+Shift+F13").unwrap();
        assert_eq!(v.iter().map(|k| k.vk).collect::<Vec<_>>(), vec![0x11, 0x10, 0x7C]);
        assert_eq!(parse_combo("ctrl++").unwrap()[1].vk, 0xBB);
        assert_eq!(parse_combo("win+l").unwrap()[1].vk, b'L' as u16);
        assert!(parse_combo("ctrl+zz").is_err());
        assert!(parse_combo("").is_err());
    }
}
