//! Informations en direct affichées sur les boutons (CPU, RAM, GPU, réseau, lecture en cours…).
//!
//! Un thread dédié échantillonne chaque seconde les seules sources utilisées par le profil
//! et diffuse les valeurs qui ont changé. L'heure et la date sont calculées par le téléphone.

use crate::app::{App, Event};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Serialize, PartialEq, Default, Debug)]
pub struct Value {
    pub text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// Pourcentage pour la jauge (0-100).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pct: Option<f32>,
    /// Image (pochette) : URL servie par l'agent.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub img: String,
}

pub type Values = BTreeMap<String, Value>;

/// Sources calculées par l'agent (« time » et « date » le sont par le téléphone).
pub const SOURCES: [&str; 6] = ["cpu", "ram", "gpu", "gpu_temp", "net", "media"];

fn pct(v: f64) -> Value {
    let v = v.clamp(0.0, 100.0);
    Value { text: format!("{:.0} %", v), pct: Some(v as f32), ..Default::default() }
}

fn rate(b: f64) -> String {
    if b >= 1e6 {
        format!("{:.1} Mo/s", b / 1e6).replace('.', ",")
    } else if b >= 1e3 {
        format!("{:.0} Ko/s", b / 1e3)
    } else {
        format!("{:.0} o/s", b)
    }
}

/// Mesures brutes fournies par la plateforme.
#[derive(Default)]
pub struct Sample {
    pub cpu: Option<f64>,
    pub ram: Option<(f64, u64, u64)>,
    pub gpu: Option<f64>,
    pub gpu_temp: Option<u32>,
    pub net: Option<(f64, f64)>,
    pub media: Option<Media>,
}

#[derive(Clone, PartialEq, Default)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub cover: Option<Vec<u8>>,
}

fn to_values(s: &Sample, wanted: &HashSet<String>, cover_hash: &str) -> Values {
    let mut v = Values::new();
    let want = |k: &str| wanted.contains(k);
    if want("cpu") {
        if let Some(c) = s.cpu {
            v.insert("cpu".into(), pct(c));
        }
    }
    if want("ram") {
        if let Some((p, used, total)) = s.ram {
            let gb = |b: u64| format!("{:.1}", b as f64 / 1_073_741_824.0).replace('.', ",");
            v.insert("ram".into(), Value { detail: format!("{} / {} Go", gb(used), gb(total)), ..pct(p) });
        }
    }
    if want("gpu") {
        if let Some(g) = s.gpu {
            v.insert("gpu".into(), pct(g));
        }
    }
    if want("gpu_temp") {
        if let Some(t) = s.gpu_temp {
            v.insert("gpu_temp".into(), Value { text: format!("{t} °C"), pct: Some((t as f32).min(100.0)), ..Default::default() });
        }
    }
    if want("net") {
        if let Some((down, up)) = s.net {
            v.insert("net".into(), Value { text: format!("↓ {}", rate(down)), detail: format!("↑ {}", rate(up)), ..Default::default() });
        }
    }
    if want("media") {
        let m = s.media.clone().unwrap_or_default();
        let text = if m.title.is_empty() { "Rien en lecture".to_string() } else { m.title.clone() };
        let img = if m.cover.is_some() { format!("/live/cover?v={cover_hash}") } else { String::new() };
        v.insert("media".into(), Value { text, detail: m.artist.clone(), pct: None, img });
    }
    v
}

fn wanted_sources(app: &App) -> HashSet<String> {
    let g = app.lock();
    g.profile
        .pages
        .iter()
        .flat_map(|p| p.buttons.values())
        .map(|b| b.live.clone())
        .filter(|l| SOURCES.contains(&l.as_str()))
        .collect()
}

pub fn run(app: Arc<App>) {
    std::thread::spawn(move || {
        imp::init_thread();
        let mut sampler = imp::Sampler::new();
        let mut last = Values::new();
        loop {
            let wanted = wanted_sources(&app);
            if wanted.is_empty() {
                if !last.is_empty() {
                    last.clear();
                    *app.live.lock().unwrap_or_else(|e| e.into_inner()) = Values::new();
                }
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
            let s = sampler.sample(&wanted);
            let mut hash = String::new();
            if let Some(m) = &s.media {
                if let Some(c) = &m.cover {
                    hash = hex::encode(&sha2::Digest::finalize(<sha2::Sha256 as sha2::Digest>::new_with_prefix(c))[..6]);
                    let mut cov = app.cover.lock().unwrap_or_else(|e| e.into_inner());
                    if cov.0 != hash {
                        *cov = (hash.clone(), c.clone());
                    }
                }
            }
            let values = to_values(&s, &wanted, &hash);
            let changed: Values = values.iter().filter(|(k, v)| last.get(*k) != Some(*v)).map(|(k, v)| (k.clone(), v.clone())).collect();
            if !changed.is_empty() {
                *app.live.lock().unwrap_or_else(|e| e.into_inner()) = values.clone();
                app.emit(Event::Live(changed));
            }
            last = values;
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

// ---------------------------------------------------------------------------
// Windows : compteurs PDH, mémoire, NVML (NVIDIA), session média WinRT.
// ---------------------------------------------------------------------------
#[cfg(windows)]
mod imp {
    use super::{Media, Sample};
    use std::collections::HashSet;
    use windows::core::{w, PCWSTR};
    use windows::Win32::System::Performance::*;
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    /// Double, sans plafond à 100 (PDH_FMT_NOCAP100 = 0x8000).
    const FMT: PDH_FMT = PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000);

    pub fn init_thread() {
        unsafe {
            let _ = windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED);
        }
    }

    struct Pdh {
        query: PDH_HQUERY,
        cpu: Option<PDH_HCOUNTER>,
        gpu: Option<PDH_HCOUNTER>,
        down: Option<PDH_HCOUNTER>,
        up: Option<PDH_HCOUNTER>,
    }

    impl Pdh {
        fn new() -> Option<Pdh> {
            let mut query = PDH_HQUERY::default();
            if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
                return None;
            }
            let add = |path: PCWSTR| {
                let mut c = PDH_HCOUNTER::default();
                (unsafe { PdhAddEnglishCounterW(query, path, 0, &mut c) } == 0).then_some(c)
            };
            let p = Pdh {
                cpu: add(w!("\\Processor Information(_Total)\\% Processor Utility")).or_else(|| add(w!("\\Processor(_Total)\\% Processor Time"))),
                gpu: add(w!("\\GPU Engine(*engtype_3D)\\Utilization Percentage")),
                down: add(w!("\\Network Interface(*)\\Bytes Received/sec")),
                up: add(w!("\\Network Interface(*)\\Bytes Sent/sec")),
                query,
            };
            unsafe { PdhCollectQueryData(query) };
            Some(p)
        }

        fn single(c: PDH_HCOUNTER) -> Option<f64> {
            let mut v = PDH_FMT_COUNTERVALUE::default();
            (unsafe { PdhGetFormattedCounterValue(c, FMT, None, &mut v) } == 0)
                .then(|| unsafe { v.Anonymous.doubleValue })
        }

        /// Somme de toutes les instances (« * ») d'un compteur.
        fn sum(c: PDH_HCOUNTER) -> Option<f64> {
            let (mut size, mut count) = (0u32, 0u32);
            unsafe { PdhGetFormattedCounterArrayW(c, FMT, &mut size, &mut count, None) };
            if size == 0 {
                return None;
            }
            let mut buf = vec![0u8; size as usize];
            let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if unsafe { PdhGetFormattedCounterArrayW(c, FMT, &mut size, &mut count, Some(items)) } != 0 {
                return None;
            }
            let s = unsafe { std::slice::from_raw_parts(items, count as usize) };
            Some(s.iter().map(|i| unsafe { i.FmtValue.Anonymous.doubleValue }).filter(|v| v.is_finite()).sum())
        }
    }

    /// Température GPU NVIDIA via nvml.dll (installée avec le pilote), chargée à la demande.
    struct Nvml {
        _lib: libloading::Library,
        temp: unsafe extern "C" fn(*mut std::ffi::c_void, u32, *mut u32) -> i32,
        dev: *mut std::ffi::c_void,
    }

    impl Nvml {
        fn load() -> Option<Nvml> {
            unsafe {
                let lib = libloading::Library::new("nvml.dll")
                    .or_else(|_| libloading::Library::new(r"C:\Program Files\NVIDIA Corporation\NVSMI\nvml.dll"))
                    .ok()?;
                let init: libloading::Symbol<unsafe extern "C" fn() -> i32> = lib.get(b"nvmlInit_v2\0").ok()?;
                if init() != 0 {
                    return None;
                }
                let by_index: libloading::Symbol<unsafe extern "C" fn(u32, *mut *mut std::ffi::c_void) -> i32> =
                    lib.get(b"nvmlDeviceGetHandleByIndex_v2\0").ok()?;
                let mut dev = std::ptr::null_mut();
                if by_index(0, &mut dev) != 0 {
                    return None;
                }
                let temp = *lib.get::<unsafe extern "C" fn(*mut std::ffi::c_void, u32, *mut u32) -> i32>(b"nvmlDeviceGetTemperature\0").ok()?;
                Some(Nvml { _lib: lib, temp, dev })
            }
        }
        fn temperature(&self) -> Option<u32> {
            let mut t = 0u32;
            (unsafe { (self.temp)(self.dev, 0, &mut t) } == 0).then_some(t)
        }
    }

    fn media() -> Option<Media> {
        use windows::Media::Control::{GlobalSystemMediaTransportControlsSessionManager as Mgr, GlobalSystemMediaTransportControlsSessionPlaybackStatus as St};
        use windows::Storage::Streams::{DataReader, InputStreamOptions};
        let mgr = Mgr::RequestAsync().ok()?.get().ok()?;
        let s = mgr.GetCurrentSession().ok()?;
        let props = s.TryGetMediaPropertiesAsync().ok()?.get().ok()?;
        let playing = s.GetPlaybackInfo().ok().and_then(|i| i.PlaybackStatus().ok()) == Some(St::Playing);
        let cover = (|| {
            let stream = props.Thumbnail().ok()?.OpenReadAsync().ok()?.get().ok()?;
            let size = stream.Size().ok()? as u32;
            if size == 0 || size > 4 << 20 {
                return None;
            }
            let reader = DataReader::CreateDataReader(&stream).ok()?;
            reader.SetInputStreamOptions(InputStreamOptions::ReadAhead).ok()?;
            let n = reader.LoadAsync(size).ok()?.get().ok()?;
            let mut buf = vec![0u8; n as usize];
            reader.ReadBytes(&mut buf).ok()?;
            Some(buf)
        })();
        Some(Media {
            title: props.Title().map(|t| t.to_string()).unwrap_or_default(),
            artist: props.Artist().map(|t| t.to_string()).unwrap_or_default(),
            playing,
            cover,
        })
    }

    pub struct Sampler {
        pdh: Option<Pdh>,
        nvml: Option<Option<Nvml>>,
        last_media: Option<(String, Option<Vec<u8>>)>,
    }

    impl Sampler {
        pub fn new() -> Self {
            Sampler { pdh: Pdh::new(), nvml: None, last_media: None }
        }

        pub fn sample(&mut self, wanted: &HashSet<String>) -> Sample {
            let w = |k: &str| wanted.contains(k);
            let mut s = Sample::default();
            if let Some(p) = &self.pdh {
                unsafe { PdhCollectQueryData(p.query) };
                if w("cpu") {
                    s.cpu = p.cpu.and_then(Pdh::single);
                }
                if w("gpu") {
                    s.gpu = p.gpu.and_then(Pdh::sum);
                }
                if w("net") {
                    if let (Some(d), Some(u)) = (p.down.and_then(Pdh::sum), p.up.and_then(Pdh::sum)) {
                        s.net = Some((d, u));
                    }
                }
            }
            if w("ram") {
                let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
                if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() {
                    s.ram = Some((m.dwMemoryLoad as f64, m.ullTotalPhys - m.ullAvailPhys, m.ullTotalPhys));
                }
            }
            if w("gpu_temp") {
                let nv = self.nvml.get_or_insert_with(Nvml::load);
                s.gpu_temp = nv.as_ref().and_then(|n| n.temperature());
            }
            if w("media") {
                let mut m = media();
                // La pochette n'est relue que quand le morceau change.
                if let Some(m) = m.as_mut() {
                    let key = format!("{}\u{1}{}", m.title, m.artist);
                    match &self.last_media {
                        Some((k, c)) if *k == key && m.cover.is_none() => m.cover = c.clone(),
                        _ => {}
                    }
                    self.last_media = Some((key, m.cover.clone()));
                }
                s.media = m;
            }
            s
        }
    }
}

// ---------------------------------------------------------------------------
// Linux (développement) : /proc pour CPU, RAM et réseau.
// ---------------------------------------------------------------------------
#[cfg(not(windows))]
mod imp {
    use super::Sample;
    use std::collections::HashSet;
    use std::time::Instant;

    pub fn init_thread() {}

    pub struct Sampler {
        cpu: Option<(u64, u64)>,
        net: Option<(u64, u64, Instant)>,
    }

    fn cpu_times() -> Option<(u64, u64)> {
        let s = std::fs::read_to_string("/proc/stat").ok()?;
        let v: Vec<u64> = s.lines().next()?.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
        let idle = v.get(3)? + v.get(4).unwrap_or(&0);
        Some((v.iter().sum(), idle))
    }

    fn net_bytes() -> Option<(u64, u64)> {
        let s = std::fs::read_to_string("/proc/net/dev").ok()?;
        let (mut rx, mut tx) = (0, 0);
        for l in s.lines().skip(2) {
            let (name, rest) = l.split_once(':')?;
            if name.trim() == "lo" {
                continue;
            }
            let f: Vec<u64> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            rx += f.first().unwrap_or(&0);
            tx += f.get(8).unwrap_or(&0);
        }
        Some((rx, tx))
    }

    impl Sampler {
        pub fn new() -> Self {
            Sampler { cpu: cpu_times(), net: net_bytes().map(|(r, t)| (r, t, Instant::now())) }
        }

        pub fn sample(&mut self, wanted: &HashSet<String>) -> Sample {
            let mut s = Sample::default();
            if wanted.contains("cpu") {
                if let (Some((t0, i0)), Some((t1, i1))) = (self.cpu, cpu_times()) {
                    let dt = t1.saturating_sub(t0);
                    if dt > 0 {
                        s.cpu = Some(100.0 * (1.0 - i1.saturating_sub(i0) as f64 / dt as f64));
                    }
                    self.cpu = Some((t1, i1));
                }
            }
            if wanted.contains("ram") {
                if let Ok(m) = std::fs::read_to_string("/proc/meminfo") {
                    let get = |k: &str| {
                        m.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok())
                    };
                    if let (Some(t), Some(a)) = (get("MemTotal:"), get("MemAvailable:")) {
                        s.ram = Some((100.0 * (t - a) as f64 / t as f64, (t - a) * 1024, t * 1024));
                    }
                }
            }
            if wanted.contains("net") {
                if let (Some((r0, t0, at)), Some((r1, t1))) = (self.net, net_bytes()) {
                    let dt = at.elapsed().as_secs_f64().max(0.001);
                    s.net = Some((r1.saturating_sub(r0) as f64 / dt, t1.saturating_sub(t0) as f64 / dt));
                    self.net = Some((r1, t1, Instant::now()));
                }
            }
            s
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn formats() {
        assert_eq!(rate(1_234_567.0), "1,2 Mo/s");
        assert_eq!(rate(56_000.0), "56 Ko/s");
        assert_eq!(pct(123.0).text, "100 %");
        let s = Sample { cpu: Some(37.4), ..Default::default() };
        let w: HashSet<String> = ["cpu", "media"].iter().map(|x| x.to_string()).collect();
        let v = to_values(&s, &w, "");
        assert_eq!(v["cpu"].text, "37 %");
        assert_eq!(v["media"].text, "Rien en lecture");
    }
}
