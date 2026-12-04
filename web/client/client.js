"use strict";
// Client Padeck : grille de boutons pilotant l'agent du PC via WebSocket.

const $ = (id) => document.getElementById(id);
const params = new URLSearchParams(location.search);

let token = params.get("t") || localStorage.getItem("padeck.token") || "";
let profile = null;
let states = {};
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
      if (face.icon.startsWith("img:")) {
        const img = document.createElement("img");
        img.src = "/icons/" + encodeURIComponent(face.icon.slice(4));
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
      if (!stack.length) stack = [profile.pages[0]?.id];
      // Si la page affichée a été supprimée, on revient à l'accueil.
      if (!profile.pages.some((p) => p.id === stack[stack.length - 1])) stack = [profile.pages[0]?.id];
      render();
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
