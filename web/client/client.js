"use strict";
// Client Padeck : grille de boutons pilotant l'agent du PC via WebSocket.

const $ = (id) => document.getElementById(id);
const params = new URLSearchParams(location.search);

let token = params.get("t") || localStorage.getItem("padeck.token") || "";
let profile = null;
let states = {};
let live = {};          // valeurs en direct envoyées par le PC
let stack = [];          // pile des pages visitées
let ws = null;
let retry = 0;
let toastTimer = null;

function show(id) {
  for (const p of ["deck", "pairing", "install"]) $(p).hidden = p !== id;
}

function toast(msg) {
  const t = $("toast");
  t.textContent = msg;
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (t.hidden = true), 3500);
}

function saveToken(t) {
  token = t;
  localStorage.setItem("padeck.token", t);
  // Le jeton reste dans l'adresse : sur iOS, l'icône d'écran d'accueil a son propre stockage
  // et ne reprend que l'URL de la page au moment de l'ajout.
  history.replaceState(null, "", "/?t=" + encodeURIComponent(t));
}

function forgetToken() {
  token = "";
  localStorage.removeItem("padeck.token");
  history.replaceState(null, "", "/");
}

// ---------- Appairage ----------

function defaultName() {
  const ua = navigator.userAgent;
  if (/iPad/.test(ua)) return "iPad";
  if (/iPhone/.test(ua)) return "iPhone";
  if (/Android/.test(ua)) return "Android";
  return "Navigateur";
}

async function pair(code, name) {
  const r = await fetch("/api/pair", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ code, name }),
  });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(j.error || "Échec de l'appairage");
  return j.token;
}

function showPairing(prefill) {
  show("pairing");
  $("pair-name").value = localStorage.getItem("padeck.name") || defaultName();
  if (prefill) $("pair-code").value = prefill;
}

$("pair-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  $("pair-err").textContent = "";
  const name = $("pair-name").value.trim();
  localStorage.setItem("padeck.name", name);
  try {
    saveToken(await pair($("pair-code").value.trim(), name));
    if (navigator.standalone) start();
    else show("install");
  } catch (err) {
    $("pair-err").textContent = err.message;
  }
});

$("install-skip").addEventListener("click", start);

// ---------- Deck ----------

function pageById(id) {
  return profile.pages.find((p) => p.id === id) || profile.pages[0];
}

function currentPage() {
  return pageById(stack[stack.length - 1]);
}

function render() {
  if (!profile) return;
  const page = currentPage();
  if (!page) return;
  stack[stack.length - 1] = page.id;
  $("title").textContent = page.name || "Padeck";
  $("back").hidden = stack.length <= 1;
  const grid = $("grid");
  const cols = profile.cols, rows = profile.rows;
  grid.style.gridTemplateColumns = `repeat(${cols}, minmax(0, 1fr))`;
  grid.style.gridTemplateRows = `repeat(${rows}, minmax(0, 1fr))`;
  grid.replaceChildren();
  for (let i = 0; i < cols * rows; i++) {
    const b = page.buttons[String(i)];
    const el = document.createElement("button");
    el.className = "key";
    if (!b) {
      el.classList.add("empty");
      el.disabled = true;
      grid.append(el);
      continue;
    }
    const on = b.toggle && states[`${page.id}:${i}`];
    const face = on && b.on ? { ...b, ...stripEmpty(b.on) } : b;
    el.style.background = face.bg || "#1f2937";
    el.style.color = face.fg || "#fff";
    if (face.icon) {
      const ico = document.createElement("div");
      ico.className = "ico";
      const src = iconSrc(face.icon);
      if (src) {
        const img = document.createElement("img");
        img.src = src;
        img.alt = "";
        img.draggable = false;
        ico.append(img);
      } else {
        ico.textContent = face.icon;
      }
      el.append(ico);
    }
    if (face.label) {
      const l = document.createElement("div");
      l.className = "lbl";
      l.textContent = face.label;
      el.append(l);
    }
    if (!face.icon) el.classList.add("only-label");
    if (b.live) {
      el.dataset.live = b.live;
      el._face = face;
      fillLive(el);
    }
    if ((b.actions || []).some((a) => a.type === "page")) {
      const f = document.createElement("span");
      f.className = "folder";
      f.textContent = "▸";
      el.append(f);
    }
    el.addEventListener("pointerdown", (e) => {
      e.preventDefault();
      el.classList.add("down");
      press(page, i, b);
    });
    const up = () => el.classList.remove("down");
    el.addEventListener("pointerup", up);
    el.addEventListener("pointerleave", up);
    el.addEventListener("pointercancel", up);
    grid.append(el);
  }
}

function stripEmpty(o) {
  const r = {};
  for (const [k, v] of Object.entries(o)) if (v) r[k] = v;
  return r;
}

function press(page, idx, b) {
  if (navigator.vibrate) navigator.vibrate(12);
  const acts = b.actions || [];
  // Les actions de navigation sont locales ; le reste part au PC.
  if (acts.some((a) => a.type !== "page" && a.type !== "back")) {
    if (ws && ws.readyState === 1) ws.send(JSON.stringify({ t: "press", page: page.id, idx }));
    else toast("PC non connecté");
  }
  for (const a of acts) {
    if (a.type === "page" && a.page) {
      stack.push(a.page);
      setTimeout(render, 60);
    } else if (a.type === "back") {
      if (stack.length > 1) stack.pop();
      setTimeout(render, 60);
    }
  }
}

$("back").addEventListener("click", () => {
  if (stack.length > 1) stack.pop();
  render();
});

function setStatus(s) {
  $("status").className = "dot " + s;
}

function connect() {
  setStatus("wait");
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  ws = new WebSocket(`${proto}//${location.host}/ws?token=${encodeURIComponent(token)}`);
  ws.onopen = () => {
    retry = 0;
    setStatus("ok");
  };
  ws.onmessage = (ev) => {
    let m;
    try { m = JSON.parse(ev.data); } catch { return; }
    if (m.t === "profile") {
      profile = m.profile;
      states = m.states || {};
      live = m.live || {};
      if (!stack.length) stack = [profile.pages[0]?.id];
      // Si la page affichée a été supprimée, on revient à l'accueil.
      if (!profile.pages.some((p) => p.id === stack[stack.length - 1])) stack = [profile.pages[0]?.id];
      render();
    } else if (m.t === "live") {
      Object.assign(live, m.values);
      updateLive();
    } else if (m.t === "state") {
      states[m.key] = m.on;
      render();
    } else if (m.t === "toast") {
      toast(m.msg);
    } else if (m.t === "unpaired") {
      forgetToken();
      ws.onclose = null;
      ws.close();
      showPairing();
    }
  };
  ws.onclose = () => {
    setStatus("");
    ws = null;
    const delay = Math.min(1000 * 2 ** retry++, 10000);
    setTimeout(async () => {
      // Jeton révoqué pendant l'absence ?
      const r = await fetch("/api/me?token=" + encodeURIComponent(token)).catch(() => null);
      if (r && r.status === 401) {
        forgetToken();
        showPairing();
      } else {
        connect();
      }
    }, delay);
  };
}

let wakeLock = null;
async function keepAwake() {
  try {
    if ("wakeLock" in navigator && document.visibilityState === "visible") {
      wakeLock = await navigator.wakeLock.request("screen");
    }
  } catch { /* non supporté : tant pis */ }
}
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "visible") {
    keepAwake();
    // iOS coupe les sockets en arrière-plan : on se reconnecte tout de suite au retour.
    if (!ws && token && profile !== undefined && !$("deck").hidden) connect();
  }
});

async function start() {
  show("deck");
  keepAwake();
  if (!ws) connect();
}

async function boot() {
  const code = params.get("pair");
  if (code) {
    history.replaceState(null, "", token ? "/?t=" + encodeURIComponent(token) : "/");
    showPairing(code);
    $("pair-name").focus();
    return;
  }
  if (!token) return showPairing();
  const r = await fetch("/api/me?token=" + encodeURIComponent(token)).catch(() => null);
  if (r && r.status === 401) {
    forgetToken();
    return showPairing();
  }
  saveToken(token);
  start();
}

boot();

// « img:fichier » = icône importée, « vm:id » = image d'une voix Voicemod.
function iconSrc(icon) {
  if (icon.startsWith("img:")) return "/icons/" + encodeURIComponent(icon.slice(4));
  if (icon.startsWith("vm:")) return "/vm/voice/" + encodeURIComponent(icon.slice(3)) + ".png";
  return null;
}

// ---------- Informations en direct ----------

const JOURS = ["dim.", "lun.", "mar.", "mer.", "jeu.", "ven.", "sam."];
const MOIS = ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];

function liveValue(src) {
  const d = new Date();
  if (src === "time") return { text: d.toLocaleTimeString("fr-FR", { hour: "2-digit", minute: "2-digit" }), detail: "" };
  if (src === "date") return { text: `${JOURS[d.getDay()]} ${d.getDate()}`, detail: `${MOIS[d.getMonth()]} ${d.getFullYear()}` };
  return live[src];
}

function fillLive(el) {
  const v = liveValue(el.dataset.live);
  const face = el._face || {};
  el.replaceChildren();
  el.classList.add("live");
  el.classList.toggle("media", el.dataset.live === "media");
  el.classList.remove("only-label", "cover");
  el.style.backgroundImage = "";
  if (!v) {
    el.append(Object.assign(document.createElement("div"), { className: "val muted", textContent: "…" }));
    if (face.label) el.append(Object.assign(document.createElement("div"), { className: "lbl", textContent: face.label }));
    return;
  }
  if (v.img) {
    el.classList.add("cover");
    el.style.backgroundImage = `linear-gradient(rgba(0,0,0,.15), rgba(0,0,0,.75)), url("${v.img}")`;
  } else if (face.icon) {
    const ico = document.createElement("div");
    ico.className = "ico small";
    const src = iconSrc(face.icon);
    if (src) ico.append(Object.assign(document.createElement("img"), { src, alt: "", draggable: false }));
    else ico.textContent = face.icon;
    el.append(ico);
  }
  el.append(Object.assign(document.createElement("div"), { className: "val", textContent: v.text }));
  if (v.detail) el.append(Object.assign(document.createElement("div"), { className: "det", textContent: v.detail }));
  if (face.label && !v.img) el.append(Object.assign(document.createElement("div"), { className: "lbl", textContent: face.label }));
  if (v.pct != null) {
    const g = document.createElement("div");
    g.className = "gauge";
    const bar = document.createElement("span");
    bar.style.width = Math.max(2, Math.min(100, v.pct)) + "%";
    bar.className = v.pct >= 85 ? "hot" : v.pct >= 60 ? "warm" : "";
    g.append(bar);
    el.append(g);
  }
}

function updateLive() {
  for (const el of document.querySelectorAll(".key[data-live]")) fillLive(el);
}
setInterval(() => {
  for (const el of document.querySelectorAll('.key[data-live="time"], .key[data-live="date"]')) fillLive(el);
}, 5000);
