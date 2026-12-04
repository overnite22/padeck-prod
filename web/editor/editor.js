"use strict";
// Éditeur Padeck (servi uniquement en local sur le PC).

const $ = (id) => document.getElementById(id);
const h = (tag, props = {}, ...kids) => {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (k === "class") el.className = v;
    else if (k in el && k !== "list") el[k] = v;
    else el.setAttribute(k, v);
  }
  for (const c of kids.flat()) if (c != null && c !== false) el.append(c);
  return el;
};

let profile = null;
let icons = [];
let pageId = null;
let sel = null;           // index de la case sélectionnée
let saveTimer = null;
let toastTimer = null;

const ACTIONS = {
  hotkey: { label: "Raccourci clavier", def: { keys: "" } },
  text: { label: "Taper du texte", def: { text: "" } },
  media: { label: "Média / volume", def: { key: "play_pause" } },
  launch: { label: "Lancer un programme / fichier", def: { path: "", args: "" } },
  url: { label: "Ouvrir une adresse web", def: { url: "https://" } },
  powershell: { label: "Script PowerShell", def: { script: "" } },
  delay: { label: "Pause (ms)", def: { ms: 200 } },
  discord: { label: "Discord", def: { op: "mute" } },
  page: { label: "Aller à la page…", def: { page: "" } },
  back: { label: "Revenir à la page précédente", def: {} },
};
const MEDIA = {
  play_pause: "Lecture / pause", next: "Piste suivante", prev: "Piste précédente", stop: "Stop",
  vol_up: "Volume +", vol_down: "Volume −", mute: "Couper le son du PC",
};
const EMOJIS = "⏯ ⏮ ⏭ ⏹ 🔊 🔉 🔇 🎙️ 🎧 🙉 🎮 🎵 🎬 📷 🔴 ⭐ 💬 📌 🧰 📁 🌐 🖥️ 🔒 ✂️ 📝 🧮 💡 🏠 ⚙️ 🚀 🔥 ❤️ 👍 😂 🎉 ☕ 🍕".split(" ");

function toast(msg) {
  const t = $("toast");
  t.textContent = msg;
  t.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (t.hidden = true), 3000);
}

async function api(method, path, body, raw) {
  const opt = { method, headers: {} };
  if (body !== undefined) {
    if (raw) opt.body = body;
    else {
      opt.headers["Content-Type"] = "application/json";
      opt.body = JSON.stringify(body);
    }
  }
  const r = await fetch(path, opt);
  if (!r.ok) throw new Error((await r.text()) || r.statusText);
  return r.status === 204 ? null : r.json();
}

// ---------- Profil ----------

const page = () => profile.pages.find((p) => p.id === pageId) || profile.pages[0];

function scheduleSave() {
  $("save-state").textContent = "Modifications…";
  clearTimeout(saveTimer);
  saveTimer = setTimeout(save, 500);
}

async function save() {
  try {
    await api("PUT", "/api/profile", profile);
    $("save-state").textContent = "Enregistré ✓";
  } catch (e) {
    $("save-state").textContent = "Erreur : " + e.message;
  }
}

function uid(name) {
  const base = (name || "page").toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g, "").replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "page";
  let id = base, n = 2;
  while (profile.pages.some((p) => p.id === id)) id = `${base}-${n++}`;
  return id;
}

// ---------- Pages ----------

function renderPages() {
  const ul = $("page-list");
  ul.replaceChildren(
    ...profile.pages.map((p, i) =>
      h("li", { class: p.id === pageId ? "sel" : "", onclick: () => { pageId = p.id; sel = null; renderAll(); } },
        h("span", {}, p.name || p.id), i === 0 ? h("span", { class: "home" }, "accueil") : null)
    )
  );
  $("page-name").value = page().name;
  $("page-del").disabled = profile.pages.length <= 1;
  $("cols").value = profile.cols;
  $("rows").value = profile.rows;
}

$("page-add").onclick = () => {
  const name = prompt("Nom de la nouvelle page ?", "Nouvelle page");
  if (!name) return;
  const id = uid(name);
  profile.pages.push({ id, name, buttons: { "0": { label: "Retour", icon: "↩️", bg: "#374151", fg: "#ffffff", actions: [{ type: "back" }] } } });
  pageId = id;
  sel = null;
  renderAll();
  scheduleSave();
};
$("page-name").oninput = (e) => {
  page().name = e.target.value;
  renderPages();
  scheduleSave();
};
$("page-del").onclick = () => {
  if (profile.pages.length <= 1) return;
  if (!confirm(`Supprimer la page « ${page().name} » et ses boutons ?`)) return;
  profile.pages = profile.pages.filter((p) => p.id !== pageId);
  pageId = profile.pages[0].id;
  sel = null;
  renderAll();
  scheduleSave();
};
for (const id of ["cols", "rows"]) {
  $(id).onchange = (e) => {
    const max = id === "cols" ? 12 : 10;
    const v = Math.max(1, Math.min(max, parseInt(e.target.value) || 1));
    const total = (id === "cols" ? v * profile.rows : profile.cols * v);
    const lost = profile.pages.reduce((n, p) => n + Object.keys(p.buttons).filter((k) => +k >= total).length, 0);
    if (lost && !confirm(`${lost} bouton(s) sortent de la grille et seront masqués (pas supprimés). Continuer ?`)) {
      e.target.value = profile[id];
      return;
    }
    profile[id] = v;
    renderAll();
    scheduleSave();
  };
}

// ---------- Grille ----------

function faceNodes(f) {
  const out = [];
  if (f.icon) {
    out.push(h("div", { class: "ico" },
      f.icon.startsWith("img:") ? h("img", { src: "/icons/" + encodeURIComponent(f.icon.slice(4)), alt: "", draggable: false }) : f.icon));
  }
  if (f.label) out.push(h("div", { class: "lbl" }, f.label));
  return out;
}

function renderGrid() {
  const g = $("grid");
  g.style.gridTemplateColumns = `repeat(${profile.cols}, 1fr)`;
  const p = page();
  const cells = [];
  for (let i = 0; i < profile.cols * profile.rows; i++) {
    const b = p.buttons[String(i)];
    const cell = h("div", {
      class: "cell" + (b ? "" : " empty") + (sel === i ? " sel" : ""),
      draggable: !!b,
      onclick: () => { sel = i; renderGrid(); renderInspector(); },
      ondragstart: (e) => e.dataTransfer.setData("text/plain", String(i)),
      ondragover: (e) => { e.preventDefault(); cell.classList.add("over"); },
      ondragleave: () => cell.classList.remove("over"),
      ondrop: (e) => {
        e.preventDefault();
        const from = e.dataTransfer.getData("text/plain");
        if (from === "" || +from === i) return renderGrid();
        const a = p.buttons[from], bb = p.buttons[String(i)];
        delete p.buttons[from];
        delete p.buttons[String(i)];
        if (a) p.buttons[String(i)] = a;
        if (bb) p.buttons[from] = bb;
        sel = i;
        renderAll();
        scheduleSave();
      },
    });
    if (b) {
      cell.style.background = b.bg || "#1f2937";
      cell.style.color = b.fg || "#fff";
      cell.append(...faceNodes(b));
      if (b.toggle) cell.append(h("span", { class: "badge", title: "Bouton à bascule" }, "⇄"));
      else if ((b.actions || []).some((a) => a.type === "page")) cell.append(h("span", { class: "badge" }, "▸"));
    } else {
      cell.textContent = "+";
    }
    cells.push(cell);
  }
  g.replaceChildren(...cells);
}

// ---------- Inspecteur ----------

function field(label, input) {
  return h("label", {}, label, input);
}

function textInput(obj, key, opts = {}) {
  return h(opts.area ? "textarea" : "input", {
    value: obj[key] ?? "",
    placeholder: opts.placeholder || "",
    oninput: (e) => { obj[key] = e.target.value; renderGrid(); scheduleSave(); },
  });
}

function colorInput(obj, key, def) {
  return h("input", {
    type: "color", value: obj[key] || def,
    oninput: (e) => { obj[key] = e.target.value; renderGrid(); scheduleSave(); },
  });
}

function hotkeyInput(obj, key) {
  const inp = textInput(obj, key, { placeholder: "ex. ctrl+shift+m" });
  const btn = h("button", { class: "ghost", title: "Appuie sur la combinaison au clavier", onclick: () => capture(inp, (v) => { obj[key] = v; scheduleSave(); }) }, "⌨ Capturer");
  return h("div", { class: "hotkey-row" }, inp, btn);
}

const CODE_NAMES = {
  ArrowUp: "up", ArrowDown: "down", ArrowLeft: "left", ArrowRight: "right", Escape: "esc", Enter: "enter",
  Space: "space", Tab: "tab", Backspace: "backspace", Delete: "delete", Insert: "insert", Home: "home", End: "end",
  PageUp: "pgup", PageDown: "pgdn", PrintScreen: "printscreen", Pause: "pause", CapsLock: "capslock",
  NumpadAdd: "numadd", NumpadSubtract: "numsub", NumpadMultiply: "nummul", NumpadDivide: "numdiv", NumpadDecimal: "numdec",
  ContextMenu: "menu", MediaPlayPause: "playpause", MediaTrackNext: "nexttrack", MediaTrackPrevious: "prevtrack",
};

function capture(inp, done) {
  inp.classList.add("capturing");
  inp.value = "Appuie sur la combinaison…";
  const onKey = (e) => {
    e.preventDefault();
    e.stopPropagation();
    if (["Control", "Shift", "Alt", "Meta", "AltGraph"].includes(e.key)) return;
    let k = null;
    if (/^Key[A-Z]$/.test(e.code)) k = e.code.slice(3).toLowerCase();
    else if (/^Digit\d$/.test(e.code)) k = e.code.slice(5);
    else if (/^Numpad\d$/.test(e.code)) k = "num" + e.code.slice(6);
    else if (/^F\d{1,2}$/.test(e.code)) k = e.code.toLowerCase();
    else k = CODE_NAMES[e.code];
    if (!k) { toast("Touche non gérée : " + e.code); return; }
    const parts = [];
    if (e.ctrlKey) parts.push("ctrl");
    if (e.shiftKey) parts.push("shift");
    if (e.altKey) parts.push("alt");
    if (e.metaKey) parts.push("win");
    parts.push(k);
    inp.value = parts.join("+");
    inp.classList.remove("capturing");
    window.removeEventListener("keydown", onKey, true);
    done(inp.value);
  };
  window.addEventListener("keydown", onKey, true);
}

function iconPicker(face) {
  const emo = h("div", { class: "emojis" }, EMOJIS.map((e) =>
    h("button", { onclick: () => { face.icon = e; renderGrid(); renderInspector(); scheduleSave(); } }, e)));
  const imgs = h("div", { class: "icons" }, icons.map((n) =>
    h("img", {
      src: "/icons/" + encodeURIComponent(n), title: n, class: face.icon === "img:" + n ? "sel" : "",
      onclick: () => { face.icon = "img:" + n; renderGrid(); renderInspector(); scheduleSave(); },
    })));
  const up = h("input", {
    type: "file", accept: "image/*", hidden: true,
    onchange: async (e) => {
      const f = e.target.files[0];
      if (!f) return;
      const name = f.name.replace(/[^A-Za-z0-9._-]+/g, "_").replace(/^\.+/, "");
      try {
        const r = await api("POST", "/api/icons/" + encodeURIComponent(name), f, true);
        icons = await api("GET", "/api/icons");
        face.icon = "img:" + r.name;
        renderGrid(); renderInspector(); scheduleSave();
      } catch (err) { toast(err.message); }
    },
  });
  return h("div", {},
    field("Icône (emoji, texte court, ou image)", textInput(face, "icon", { placeholder: "🎮" })),
    emo, imgs,
    h("label", { class: "button ghost" }, "Importer une image…", up));
}

function faceEditor(face, title) {
  return h("div", { class: "face" },
    title ? h("h4", {}, title) : null,
    field("Texte", textInput(face, "label")),
    iconPicker(face),
    h("div", { class: "row" },
      field("Fond", colorInput(face, "bg", "#1f2937")),
      field("Texte", colorInput(face, "fg", "#ffffff"))));
}

function actionEditor(b, a, i) {
  const list = b.actions;
  const fields = [];
  const t = a.type;
  if (t === "hotkey") fields.push(field("Combinaison", hotkeyInput(a, "keys")));
  if (t === "text") fields.push(field("Texte à taper", textInput(a, "text", { area: true })));
  if (t === "launch") {
    fields.push(field("Programme, fichier ou raccourci .lnk", textInput(a, "path", { placeholder: "C:\\Program Files\\…\\app.exe" })));
    fields.push(field("Arguments (facultatif)", textInput(a, "args")));
  }
  if (t === "url") fields.push(field("Adresse", textInput(a, "url")));
  if (t === "powershell") fields.push(field("Script (lancé sans fenêtre)", textInput(a, "script", { area: true })));
  if (t === "delay") fields.push(field("Durée en millisecondes", h("input", { type: "number", min: 0, max: 60000, value: a.ms, oninput: (e) => { a.ms = Math.max(0, parseInt(e.target.value) || 0); scheduleSave(); } })));
  if (t === "media") fields.push(field("Touche", select(MEDIA, a, "key")));
  if (t === "discord") {
    fields.push(field("Action", select({ mute: "Micro on/off", deafen: "Casque on/off (sourdine)", leave: "Quitter le salon vocal", join: "Rejoindre un salon vocal" }, a, "op", true)));
    if (a.op === "join") fields.push(field("ID du salon (Discord : clic droit sur le salon → Copier l'identifiant, mode développeur requis)", textInput(a, "channel", { placeholder: "123456789012345678" })));
    if (a.op === "leave" || a.op === "join") fields.push(h("p", { class: "small muted" }, "Nécessite la connexion directe (Réglages → Discord)."));
    else if (b.toggle) fields.push(h("p", { class: "small muted" }, "En connexion directe, l'état du bouton suit le vrai état de Discord."));
  }
  if (t === "page") {
    const opts = Object.fromEntries(profile.pages.filter((p) => p.id !== pageId).map((p) => [p.id, p.name || p.id]));
    if (!a.page || !opts[a.page]) a.page = Object.keys(opts)[0] || "";
    fields.push(Object.keys(opts).length ? field("Page", select(opts, a, "page")) : h("p", { class: "small muted" }, "Crée d'abord une autre page."));
  }
  const typeSel = h("select", {
    onchange: (e) => {
      list[i] = { type: e.target.value, ...structuredClone(ACTIONS[e.target.value].def) };
      renderInspector(); renderGrid(); scheduleSave();
    },
  }, Object.entries(ACTIONS).map(([k, v]) => h("option", { value: k, selected: k === t }, v.label)));
  const move = (d) => {
    const j = i + d;
    if (j < 0 || j >= list.length) return;
    [list[i], list[j]] = [list[j], list[i]];
    renderInspector(); scheduleSave();
  };
  return h("div", { class: "action" },
    h("div", { class: "head" }, typeSel,
      h("button", { class: "ghost", title: "Monter", onclick: () => move(-1) }, "↑"),
      h("button", { class: "ghost", title: "Descendre", onclick: () => move(1) }, "↓"),
      h("button", { class: "ghost danger", title: "Supprimer", onclick: () => { list.splice(i, 1); renderInspector(); renderGrid(); scheduleSave(); } }, "✕")),
    fields);
}

function select(opts, obj, key, rerender) {
  return h("select", { onchange: (e) => { obj[key] = e.target.value; renderGrid(); if (rerender) renderInspector(); scheduleSave(); } },
    Object.entries(opts).map(([k, v]) => h("option", { value: k, selected: obj[key] === k }, v)));
}

function renderInspector() {
  const box = $("inspector");
  if (sel === null) {
    box.replaceChildren(h("p", { class: "muted" }, "Sélectionne une case de la grille."));
    return;
  }
  const p = page();
  const key = String(sel);
  const b = p.buttons[key];
  if (!b) {
    box.replaceChildren(
      h("h3", {}, `Case ${sel + 1}`),
      h("button", { onclick: () => {
        p.buttons[key] = { label: "Nouveau", icon: "⭐", bg: "#1f2937", fg: "#ffffff", actions: [{ type: "hotkey", keys: "" }] };
        renderGrid(); renderInspector(); scheduleSave();
      } }, "+ Créer un bouton"));
    return;
  }
  b.actions ||= [];
  const toggle = h("label", { class: "check" },
    h("input", { type: "checkbox", checked: !!b.toggle, onchange: (e) => {
      b.toggle = e.target.checked;
      if (b.toggle && !b.on) b.on = { label: b.label, icon: b.icon, bg: "#dc2626", fg: "#ffffff" };
      renderInspector(); renderGrid(); scheduleSave();
    } }),
    "Bouton à bascule (2 états)");
  box.replaceChildren(...[
    h("h3", {}, `Case ${sel + 1}`,
      h("span", {},
        h("button", { class: "ghost", title: "Exécuter maintenant sur ce PC", onclick: () => api("POST", "/api/press", { page: p.id, idx: sel }).catch((e) => toast(e.message)) }, "▶ Tester"),
        " ",
        h("button", { class: "ghost danger", onclick: () => { delete p.buttons[key]; renderGrid(); renderInspector(); scheduleSave(); } }, "Supprimer"))),
    faceEditor(b),
    toggle,
    b.toggle ? faceEditor(b.on, "Apparence quand actif") : null,
    b.toggle ? h("p", { class: "small muted" }, "L'état bascule à chaque appui (sauf Discord en connexion directe, qui suit le vrai état).") : null,
    h("h4", {}, "Actions (exécutées dans l'ordre)"),
    b.actions.map((a, i) => actionEditor(b, a, i)),
    h("button", { class: "ghost", onclick: () => { b.actions.push({ type: "hotkey", keys: "" }); renderInspector(); scheduleSave(); } }, "+ Ajouter une action")].flat().filter(Boolean));
}

function renderAll() {
  renderPages();
  renderGrid();
  renderInspector();
}

// ---------- Onglets ----------

for (const b of document.querySelectorAll(".tabs button")) {
  b.onclick = () => {
    document.querySelectorAll(".tabs button").forEach((x) => x.classList.toggle("active", x === b));
    document.querySelectorAll(".tab").forEach((t) => (t.hidden = t.id !== "tab-" + b.dataset.tab));
    if (b.dataset.tab === "devices") loadDevices();
    if (b.dataset.tab === "settings") loadSettings();
  };
}

// ---------- Appareils ----------

let pairTimer = null;
let knownDevices = 0;

const fmt = (s) => (s ? new Date(s * 1000).toLocaleString("fr-FR", { dateStyle: "short", timeStyle: "short" }) : "—");

async function loadDevices() {
  const r = await api("GET", "/api/devices");
  $("device-list").replaceChildren(
    ...(r.devices.length ? r.devices.map((d) =>
      h("tr", {}, h("td", {}, d.name), h("td", {}, fmt(d.created)), h("td", {}, fmt(d.last_seen)),
        h("td", {}, h("button", { class: "ghost danger", onclick: async () => {
          if (!confirm(`Révoquer « ${d.name} » ? Il devra être appairé de nouveau.`)) return;
          await api("DELETE", "/api/devices/" + d.id);
          loadDevices();
        } }, "Révoquer"))))
      : [h("tr", {}, h("td", { colSpan: 4, class: "muted" }, "Aucun appareil pour l'instant."))]));
  return r;
}

$("pair-start").onclick = async () => {
  const before = (await api("GET", "/api/devices")).devices.length;
  knownDevices = before;
  const r = await api("POST", "/api/pairing");
  $("pair-qr").innerHTML = r.svg; // SVG généré par l'agent local
  $("pair-code").textContent = r.code;
  $("pair-url").textContent = r.url.replace(/\?pair=.*/, "");
  $("pair-url").href = r.url;
  $("pair-box").hidden = false;
  clearInterval(pairTimer);
  let left = r.expires_in;
  const tick = async () => {
    $("pair-left").textContent = `${Math.floor(left / 60)} min ${String(left % 60).padStart(2, "0")} s`;
    if (left-- <= 0) { $("pair-box").hidden = true; clearInterval(pairTimer); return; }
    if (left % 2 === 0) {
      const d = await loadDevices();
      if (d.devices.length > knownDevices) {
        $("pair-box").hidden = true;
        clearInterval(pairTimer);
        toast("Appareil appairé ✓");
      }
    }
  };
  tick();
  pairTimer = setInterval(tick, 1000);
};

// ---------- Réglages ----------

async function loadSettings() {
  const [s, info] = await Promise.all([api("GET", "/api/settings"), api("GET", "/api/info")]);
  const dc = s.discord;
  for (const r of document.querySelectorAll("[name=dc-mode]")) r.checked = r.value === dc.mode;
  $("dc-id").value = dc.client_id;
  $("dc-secret").value = "";
  $("dc-secret").placeholder = dc.has_secret ? "•••••••• (enregistré — laisser vide pour le garder)" : "";
  $("dc-redirect").textContent = dc.redirect_uri;
  showDcMode();
  $("dc-mute").value = s.discord.mute_hotkey;
  $("dc-deaf").value = s.discord.deafen_hotkey;
  $("host").value = s.host;
  $("port").value = s.port;
  $("autostart").checked = info.autostart;
  $("client-url").textContent = info.url;
  $("data-dir").textContent = info.dir;
}

for (const id of ["dc-mute", "dc-deaf"]) {
  const inp = $(id);
  const btn = h("button", { class: "ghost", onclick: () => capture(inp, () => {}) }, "⌨ Capturer");
  const row = h("div", { class: "hotkey-row" });
  inp.replaceWith(row);
  row.append(inp, btn);
}

$("settings-save").onclick = async () => {
  try {
    await api("PUT", "/api/settings", {
      port: parseInt($("port").value) || 8787,
      host: $("host").value,
      discord: {
        mode: dcMode(),
        mute_hotkey: $("dc-mute").value.trim(),
        deafen_hotkey: $("dc-deaf").value.trim(),
        client_id: $("dc-id").value.trim(),
        client_secret: $("dc-secret").value.trim(),
      },
      autostart: $("autostart").checked,
    });
    $("settings-msg").textContent = "Enregistré ✓";
    loadSettings();
  } catch (e) {
    $("settings-msg").textContent = "Erreur : " + e.message;
  }
};

$("export").onclick = () => {
  const blob = new Blob([JSON.stringify(profile, null, 2)], { type: "application/json" });
  const a = h("a", { href: URL.createObjectURL(blob), download: "padeck-profil.json" });
  a.click();
  URL.revokeObjectURL(a.href);
};

$("import").onchange = async (e) => {
  const f = e.target.files[0];
  if (!f) return;
  try {
    const p = JSON.parse(await f.text());
    if (!Array.isArray(p.pages) || !p.pages.length) throw new Error("Fichier sans pages");
    if (!confirm("Remplacer tout le deck actuel par ce profil ?")) return;
    await api("PUT", "/api/profile", p);
    profile = await api("GET", "/api/profile");
    pageId = profile.pages[0].id;
    sel = null;
    renderAll();
    toast("Profil importé ✓");
  } catch (err) {
    toast("Import impossible : " + err.message);
  } finally {
    e.target.value = "";
  }
};

window.addEventListener("keydown", (e) => {
  if ((e.ctrlKey || e.metaKey) && e.key === "s") {
    e.preventDefault();
    clearTimeout(saveTimer);
    save();
  }
});

(async () => {
  const [p, ic, info] = await Promise.all([api("GET", "/api/profile"), api("GET", "/api/icons"), api("GET", "/api/info")]);
  profile = p;
  icons = ic;
  pageId = profile.pages[0]?.id;
  $("version").textContent = "v" + info.version;
  renderAll();
})();

// ---------- Pare-feu Windows ----------

async function checkFirewall() {
  const s = await api("GET", "/api/firewall").catch(() => null);
  const box = $("fw-banner");
  if (!s || !s.supported) return;
  const parts = [];
  if (!s.rule) {
    parts.push(h("span", {}, "⚠ Le pare-feu Windows empêche le téléphone de joindre Padeck."),
      h("button", { onclick: async (e) => {
        e.target.disabled = true;
        e.target.textContent = "Confirme la demande Windows…";
        try { await api("POST", "/api/firewall"); toast("Pare-feu autorisé ✓"); }
        catch (err) { toast(err.message); }
        checkFirewall();
      } }, "Autoriser (droits admin)"));
  }
  if (s.public_network) {
    parts.push(h("span", {}, "⚠ Ce PC considère son réseau comme « Public » : Paramètres Windows → Réseau et Internet → ta connexion → « Réseau privé »."));
  }
  box.replaceChildren(...parts);
  box.hidden = !parts.length;
}
checkFirewall();
window.addEventListener("focus", checkFirewall);

// ---------- Discord (réglages) ----------

const dcMode = () => document.querySelector("[name=dc-mode]:checked")?.value || "hotkey";

function showDcMode() {
  $("dc-rpc").hidden = dcMode() !== "rpc";
  $("dc-hotkey").hidden = dcMode() !== "hotkey";
}
for (const r of document.querySelectorAll("[name=dc-mode]")) r.onchange = showDcMode;

async function refreshDiscord() {
  if ($("tab-settings").hidden || $("dc-rpc").hidden) return;
  const s = await api("GET", "/api/discord").catch(() => null);
  if (!s) return;
  const el = $("dc-status");
  const labels = { off: "Connexion directe désactivée (enregistre les réglages)", connecting: "Connexion…", authorizing: "En attente d'autorisation", connected: "Connecté", error: "Erreur" };
  let txt = s.message || labels[s.state] || s.state;
  if (s.state === "connected") txt += ` · micro ${s.mute ? "coupé 🔇" : "ouvert 🎙️"} · ${s.deaf ? "en sourdine 🙉" : "son actif 🎧"}`;
  el.textContent = txt;
  el.className = "status " + s.state;
}
setInterval(refreshDiscord, 1500);

$("dc-reconnect").onclick = async () => { await api("POST", "/api/discord/reconnect"); setTimeout(refreshDiscord, 300); };
$("dc-forget").onclick = async () => {
  if (!confirm("Oublier l'autorisation Discord ? Discord la redemandera à la prochaine connexion.")) return;
  await api("POST", "/api/discord/forget");
  setTimeout(refreshDiscord, 300);
};

// ---------- Mises à jour ----------

async function checkUpdate(force) {
  const box = $("update-banner");
  let u;
  try {
    u = await api("GET", "/api/update" + (force ? "?force=true" : ""));
  } catch (e) {
    $("update-msg").textContent = e.message;
    return;
  }
  $("cur-version").textContent = u.current;
  $("update-msg").textContent = u.newer ? `version ${u.latest} disponible` : "à jour ✓";
  if (!u.newer) { box.hidden = true; return; }
  const notes = u.url ? h("a", { href: u.url, target: "_blank" }, "nouveautés") : null;
  const btn = u.can_apply
    ? h("button", { onclick: () => applyUpdate(u, btn) }, "Mettre à jour")
    : h("a", { href: u.url, target: "_blank" }, "Télécharger");
  box.replaceChildren(h("span", {}, `⬆ Padeck ${u.latest} est disponible (installée : ${u.current}).`), notes, btn);
  box.hidden = false;
}

async function applyUpdate(u, btn) {
  if (!confirm(`Installer Padeck ${u.latest} ? Padeck redémarre quelques secondes ; les téléphones se reconnectent tout seuls.`)) return;
  btn.disabled = true;
  btn.textContent = "Téléchargement…";
  try {
    await api("POST", "/api/update");
  } catch (e) {
    toast("Mise à jour impossible : " + e.message);
    btn.disabled = false;
    btn.textContent = "Mettre à jour";
    return;
  }
  btn.textContent = "Redémarrage…";
  // On attend que la nouvelle version réponde, puis on recharge l'éditeur.
  for (let i = 0; i < 60; i++) {
    await new Promise((r) => setTimeout(r, 1000));
    const info = await api("GET", "/api/info").catch(() => null);
    if (info && info.version === u.latest) {
      location.reload();
      return;
    }
  }
  toast("La nouvelle version ne répond pas encore : relance Padeck depuis le menu Démarrer.");
}

$("update-check").onclick = () => checkUpdate(true);
checkUpdate(false);

// ---------- Pages modèles ----------

const btn = (label, icon, bg, actions, extra = {}) => ({ label, icon, bg, fg: "#ffffff", actions, ...extra });
const hk = (keys) => [{ type: "hotkey", keys }];
const onFace = (label, icon, bg) => ({ toggle: true, on: { label, icon, bg, fg: "#ffffff" } });

const TEMPLATES = {
  voicemod: {
    name: "Voicemod",
    folder: btn("Voicemod", "🎭", "#7c3aed", []),
    help: "Dans Voicemod : Paramètres → Raccourcis clavier. Pour chaque action, clique dans la case du raccourci puis appuie sur le bouton correspondant du téléphone (ou tape la combinaison affichée dans l'éditeur). Pour les voix et les sons : clic droit sur la voix/le son → raccourci, même principe.",
    buttons: [
      btn("Retour", "↩️", "#374151", [{ type: "back" }]),
      btn("Voix OFF", "🎭", "#4b5563", hk("ctrl+alt+f13"), onFace("Voix ON", "🎭", "#7c3aed")),
      btn("M'entendre", "👂", "#4b5563", hk("ctrl+alt+f14"), onFace("Je m'entends", "👂", "#0e7490")),
      btn("Effets fond", "🌫️", "#4b5563", hk("ctrl+alt+f15"), onFace("Effets ON", "🌫️", "#0e7490")),
      btn("Voix au hasard", "🎲", "#6d28d9", hk("ctrl+alt+f16")),
      btn("Voix 1", "🤖", "#6d28d9", hk("ctrl+alt+f17")),
      btn("Voix 2", "👹", "#6d28d9", hk("ctrl+alt+f18")),
      btn("Voix 3", "🐿️", "#6d28d9", hk("ctrl+alt+f19")),
      btn("Voix 4", "👽", "#6d28d9", hk("ctrl+alt+f20")),
      btn("Voix 5", "🎅", "#6d28d9", hk("ctrl+alt+f21")),
      btn("Son 1", "📢", "#b45309", hk("ctrl+alt+f22")),
      btn("Son 2", "🥁", "#b45309", hk("ctrl+alt+f23")),
      btn("Son 3", "😂", "#b45309", hk("ctrl+alt+f24")),
      btn("Stop sons", "⏹", "#991b1b", hk("shift+alt+f13")),
    ],
  },
};

$("tpl").onchange = (e) => {
  const t = TEMPLATES[e.target.value];
  e.target.value = "";
  if (!t) return;
  const id = uid(t.name);
  const buttons = {};
  t.buttons.slice(0, profile.cols * profile.rows).forEach((b, i) => (buttons[String(i)] = structuredClone(b)));
  profile.pages.push({ id, name: t.name, buttons });
  // Bouton « dossier » sur la première case libre de l'accueil.
  const home = profile.pages[0];
  for (let i = 0; i < profile.cols * profile.rows; i++) {
    if (!home.buttons[String(i)]) {
      home.buttons[String(i)] = { ...structuredClone(t.folder), actions: [{ type: "page", page: id }] };
      break;
    }
  }
  pageId = id;
  sel = null;
  renderAll();
  scheduleSave();
  alert(`Page « ${t.name} » ajoutée.\n\n${t.help}`);
};
