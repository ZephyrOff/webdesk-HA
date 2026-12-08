// Tabbed browser UI. All URLs are relative: the page is served under the ingress path.
// Pages are shown in iframes through the server-side reverse proxy (proxy/<hex(origin)>/...).

const $ = (id) => document.getElementById(id);

/** Create an element: h('div', {class: 'x', onclick: fn}, child, ...). */
function h(tag, props = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(props || {})) {
    if (v === false || v == null) continue;
    if (k.startsWith('on')) el.addEventListener(k.slice(2), v);
    else if (k === 'class') el.className = v;
    else if (k === 'style' && typeof v === 'object') Object.assign(el.style, v);
    else if (k in el && k !== 'list') el[k] = v;
    else el.setAttribute(k, v);
  }
  for (const c of kids.flat(Infinity)) {
    if (c == null || c === false) continue;
    el.append(c.nodeType ? c : document.createTextNode(String(c)));
  }
  return el;
}

// ---------- URL helpers ----------

const hexOf = (s) => Array.from(new TextEncoder().encode(s), (b) => b.toString(16).padStart(2, '0')).join('');
const unhex = (x) => new TextDecoder().decode(Uint8Array.from(x.match(/../g) || [], (b) => parseInt(b, 16)));

/** What the user typed -> full URL (http for local-looking hosts, https otherwise). */
function normalize(input) {
  const t = input.trim();
  if (!t) return null;
  if (/^https?:\/\//i.test(t)) return t;
  const host = t.split(/[/?#]/)[0];
  const local = /^(localhost|\d{1,3}(\.\d{1,3}){3}|\[.*\])(:\d+)?$/i.test(host)
    || /\.(local|lan|home|internal|hass\.io)(:\d+)?$/i.test(host) || !host.includes('.') || /:\d+$/.test(host);
  return (local ? 'http://' : 'https://') + t;
}

/** Relative proxy URL for a real URL. */
function proxied(url) {
  const u = new URL(url);
  return `proxy/${hexOf(u.origin)}${u.pathname}${u.search}${u.hash}`;
}

/** Real URL of the page shown in a proxied iframe (the proxy shim exposes window.__wdBase). */
function realUrl(win) {
  const loc = win.location;
  if (win.__wdBase) return win.__wdBase + loc.pathname + loc.search + loc.hash;
  const m = /\/proxy\/([0-9a-f]+)(\/.*)?$/.exec(loc.pathname);
  return m ? unhex(m[1]) + (m[2] || '/') + loc.search + loc.hash : null;
}

const hostOf = (url) => { try { return new URL(url).host; } catch { return url; } };

// ---------- storage ----------

function lsGet(key, fallback) {
  try { return JSON.parse(localStorage.getItem(key)) ?? fallback; } catch { return fallback; }
}
function lsSet(key, value) {
  try { localStorage.setItem(key, JSON.stringify(value)); } catch { /* unavailable */ }
}

async function api(path, opts = {}) {
  const res = await fetch(path, {
    ...opts,
    headers: opts.json ? { 'content-type': 'application/json' } : undefined,
    body: opts.json ? JSON.stringify(opts.json) : undefined,
  });
  const data = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(data.error || `HTTP ${res.status}`);
  return data;
}

// ---------- state ----------

let favorites = [];
const tabs = []; // { url, title, frame }
let active = null;

function say(msg, isErr = false) {
  const el = $('status');
  el.textContent = msg;
  el.classList.toggle('error', isErr);
}

function rememberUrl(url) {
  const list = [url, ...lsGet('wdb.history', []).filter((u) => u !== url)].slice(0, 60);
  lsSet('wdb.history', list);
  $('history').replaceChildren(...list.map((u) => h('option', { value: u })));
}

function persistTabs() {
  lsSet('wdb.tabs', { tabs: tabs.map((t) => ({ url: t.url, title: t.title })), active: tabs.indexOf(active) });
}

// ---------- tabs ----------

function renderTabs() {
  $('tabs').replaceChildren(
    ...tabs.map((t) => h('div', { class: 'tab' + (t === active ? ' active' : ''), title: t.url || 'Nouvel onglet',
      onclick: () => selectTab(t), onauxclick: (e) => { if (e.button === 1) closeTab(t); } },
    h('span', { class: 'title' }, t.title || 'Nouvel onglet'),
    h('button', { class: 'x', title: 'Fermer', onclick: (e) => { e.stopPropagation(); closeTab(t); } }, '✕'))),
    h('button', { id: 'newtab', title: 'Nouvel onglet', onclick: () => selectTab(newTab()) }, '+'));
}

function newTab(url = '') {
  const t = { url, title: url ? hostOf(url) : 'Nouvel onglet', frame: null };
  tabs.push(t);
  return t;
}

function ensureFrame(t) {
  if (t.frame || !t.url) return;
  const frame = h('iframe', { title: 'page', hidden: true, allow: 'fullscreen; clipboard-write', src: proxied(t.url) });
  frame.addEventListener('load', () => onFrameLoad(t, frame));
  t.frame = frame;
  $('stage').append(frame);
}

function onFrameLoad(t, frame) {
  try {
    const real = realUrl(frame.contentWindow);
    if (real) {
      t.url = real;
      t.title = frame.contentDocument.title?.trim() || hostOf(real);
      rememberUrl(real);
    }
  } catch { /* cross-origin: keep what we know */ }
  if (t === active) syncToolbar();
  renderTabs();
  persistTabs();
}

function selectTab(t) {
  active = t;
  ensureFrame(t);
  for (const x of tabs) if (x.frame) x.frame.hidden = x !== t;
  $('start').hidden = !!t.url;
  if (!t.url) renderStart();
  syncToolbar();
  renderTabs();
  persistTabs();
  if (!t.url) $('address').focus();
}

function closeTab(t) {
  const i = tabs.indexOf(t);
  t.frame?.remove();
  tabs.splice(i, 1);
  if (!tabs.length) newTab();
  if (active === t) selectTab(tabs[Math.min(i, tabs.length - 1)]);
  else { renderTabs(); persistTabs(); }
}

function navigate(t, input) {
  const url = normalize(input);
  if (!url) return;
  try { new URL(url); } catch { say('Adresse invalide.', true); return; }
  say('');
  t.url = url;
  t.title = hostOf(url);
  if (t.frame) t.frame.src = proxied(url);
  else ensureFrame(t);
  rememberUrl(url);
  selectTab(t);
}

function goHome(t) {
  t.url = '';
  t.title = 'Nouvel onglet';
  t.frame?.remove();
  t.frame = null;
  selectTab(t);
}

// ---------- toolbar ----------

function isFavorite(url) { return favorites.some((f) => f.url === url); }

function syncToolbar() {
  $('address').value = active?.url || '';
  const fav = !!active?.url && isFavorite(active.url);
  $('star').textContent = fav ? '★' : '☆';
  $('star').classList.toggle('on', fav);
  $('star').title = fav ? 'Retirer des favoris' : 'Ajouter aux favoris';
  $('star').disabled = !active?.url;
  say(active?.url || '');
}

function frameWin() { try { return active?.frame?.contentWindow || null; } catch { return null; } }

$('back').onclick = () => {
  const w = frameWin();
  if (!w) return;
  // Only traverse the iframe's own entries, never the Home Assistant page around it.
  try { if (w.navigation ? w.navigation.canGoBack : w.history.length > 1) w.history.back(); } catch { /* ignore */ }
};
$('forward').onclick = () => {
  const w = frameWin();
  try { if (w && (w.navigation ? w.navigation.canGoForward : true)) w.history.forward(); } catch { /* ignore */ }
};
$('reload').onclick = () => { if (active?.url) { say(''); navigate(active, active.url); } };
$('home').onclick = () => goHome(active);
$('go').onclick = () => navigate(active, $('address').value);
$('address').addEventListener('keydown', (e) => { if (e.key === 'Enter') navigate(active, $('address').value); });
$('external').onclick = () => {
  if (active?.url) window.open(new URL(proxied(active.url), document.baseURI).href, '_blank', 'noopener');
};
$('star').onclick = async () => {
  if (!active?.url) return;
  if (isFavorite(active.url)) {
    await saveFavorites(favorites.filter((f) => f.url !== active.url));
  } else {
    const v = await dialog('Ajouter aux favoris', [
      { key: 'name', label: 'Nom', value: active.title || hostOf(active.url) },
      { key: 'url', label: 'Adresse', value: active.url },
    ]);
    if (v) await saveFavorites([...favorites, v]);
  }
  syncToolbar();
};

// ---------- diagnostics ----------

function textDialog(title, text) {
  const area = h('textarea', { readOnly: true, spellcheck: false, value: text });
  const close = () => back.remove();
  const back = h('div', { class: 'back', onclick: (e) => { if (e.target === back) close(); } },
    h('div', { class: 'dlg wide' }, h('h2', {}, title), area,
      h('div', { class: 'row' },
        h('button', { onclick: async () => {
          area.select();
          try { await navigator.clipboard.writeText(text); say('Copié.'); } catch { document.execCommand('copy'); }
        } }, 'Copier'),
        h('button', { class: 'primary', onclick: close }, 'Fermer'))));
  $('dialog-root').append(back);
}

/** Everything useful to understand why a page does not show, in one copyable report. */
async function diagnose() {
  const t = active;
  const out = [];
  const add = (k, v) => out.push(`${k}: ${v}`);
  add('page', location.href);
  add('navigateur', navigator.userAgent);
  try { add('add-on', JSON.stringify(await api('api/info'))); } catch (e) { add('add-on', 'ERREUR ' + e.message); }
  add('onglet', t.url || '(accueil)');
  add('taille de la zone', `${$('stage').clientWidth}x${$('stage').clientHeight}`);
  if (t.url) {
    const src = proxied(t.url);
    add('url relayée', src);
    try {
      const r = await api('api/resolve?host=' + encodeURIComponent(new URL(t.url).hostname));
      const fmt = (x) => (x == null ? 'non configuré' : x.ok ? x.addresses.join(', ') : 'ÉCHEC ' + x.error);
      add('DNS ' + r.host, `serveurs configurés: ${r.servers.join(', ') || '(aucun)'}
    configuré: ${fmt(r.configured)}
    système: ${fmt(r.system)}`);
    } catch (e) { add('DNS', 'ERREUR ' + e.message); }
    try {
      const r = await fetch(src, { cache: 'no-store' });
      const body = await r.text();
      add('requête de test', `HTTP ${r.status}, ${r.headers.get('content-type')}, ${body.length} caractères`);
      add('début de la réponse', JSON.stringify(body.replace(/<script>[\s\S]*?<\/script>/, '<script>…shim…</script>').slice(0, 600)));
    } catch (e) { add('requête de test', 'ERREUR ' + e.message); }
    try {
      const f = t.frame, w = f.contentWindow, d = f.contentDocument;
      add('iframe', `${f.clientWidth}x${f.clientHeight}, masquée=${f.hidden}, état=${d.readyState}, url=${w.location.pathname}`);
      add('contenu', `texte=${d.body ? d.body.innerText.length : '-'} car., éléments=${d.body ? d.body.children.length : '-'}, html=${d.documentElement.outerHTML.length} octets, shim=${!!w.__wdBase}`);
      add('erreurs de la page', (w.__wdErrors || []).join('\n    ') || 'aucune');
    } catch (e) { add('iframe', `inaccessible (${e.name}: ${e.message})`); }
  }
  textDialog('Diagnostic', out.join('\n'));
}
$('diag').onclick = () => diagnose();

// ---------- favorites / start page ----------

async function saveFavorites(list) {
  try {
    await api('api/favorites', { method: 'PUT', json: list });
    favorites = list;
    say('Favoris enregistrés.');
  } catch (e) {
    say('Échec : ' + e.message, true);
  }
  if (!$('start').hidden) renderStart();
}

function colorFor(s) {
  let n = 0;
  for (const c of s) n = (n * 31 + c.charCodeAt(0)) >>> 0;
  return `hsl(${n % 360} 55% 45%)`;
}

/** Modal form. Resolves to {key: value} or null if cancelled. */
function dialog(title, fields, okLabel = 'Enregistrer') {
  return new Promise((resolve) => {
    const inputs = {};
    const close = (v) => { back.remove(); resolve(v); };
    const submit = () => {
      const out = {};
      for (const f of fields) out[f.key] = inputs[f.key].value.trim();
      if (fields.some((f) => !out[f.key])) return;
      if ('url' in out) {
        out.url = normalize(out.url);
        try { new URL(out.url); } catch { return; }
      }
      close(out);
    };
    const back = h('div', { class: 'back', onclick: (e) => { if (e.target === back) close(null); } },
      h('div', { class: 'dlg' },
        h('h2', {}, title),
        fields.map((f) => [h('label', {}, f.label), inputs[f.key] = h('input', {
          value: f.value || '', spellcheck: false,
          onkeydown: (e) => { if (e.key === 'Enter') submit(); if (e.key === 'Escape') close(null); },
        })]),
        h('div', { class: 'row' },
          h('button', { onclick: () => close(null) }, 'Annuler'),
          h('button', { class: 'primary', onclick: submit }, okLabel))));
    $('dialog-root').append(back);
    inputs[fields[0].key].focus();
    inputs[fields[0].key].select();
  });
}

function confirmDialog(message, okLabel) {
  return new Promise((resolve) => {
    const close = (v) => { back.remove(); resolve(v); };
    const back = h('div', { class: 'back' }, h('div', { class: 'dlg' },
      h('p', {}, message),
      h('div', { class: 'row' },
        h('button', { onclick: () => close(false) }, 'Annuler'),
        h('button', { class: 'primary', onclick: () => close(true) }, okLabel))));
    $('dialog-root').append(back);
  });
}

function openFavorite(fav, e) {
  if (e && (e.ctrlKey || e.metaKey || e.button === 1)) selectTab(newTab(fav.url));
  else navigate(active, fav.url);
}

function renderStart() {
  const tile = (fav, i) => h('div', { class: 'tile', title: fav.url,
    onclick: (e) => openFavorite(fav, e), onauxclick: (e) => { if (e.button === 1) openFavorite(fav, e); } },
  h('div', { class: 'letter', style: { background: colorFor(fav.name) } }, fav.name.slice(0, 1).toUpperCase()),
  h('div', { class: 'name' }, fav.name),
  h('div', { class: 'url' }, hostOf(fav.url)),
  h('div', { class: 'tools' },
    h('button', { title: 'Modifier', onclick: async (e) => {
      e.stopPropagation();
      const v = await dialog('Modifier le favori', [
        { key: 'name', label: 'Nom', value: fav.name }, { key: 'url', label: 'Adresse', value: fav.url }]);
      if (v) await saveFavorites(favorites.map((f, j) => (j === i ? v : f)));
    } }, '✎'),
    h('button', { title: 'Supprimer', onclick: async (e) => {
      e.stopPropagation();
      if (await confirmDialog(`Supprimer « ${fav.name} » des favoris ?`, 'Supprimer')) {
        await saveFavorites(favorites.filter((_, j) => j !== i));
      }
    } }, '✕')));

  $('start').replaceChildren(
    h('h1', {}, 'Favoris'),
    h('p', { class: 'sub' }, 'Vos applications web, accessibles en un clic. Clic du milieu ou Ctrl+clic : nouvel onglet.'),
    favorites.length ? null : h('p', { class: 'empty' }, 'Aucun favori pour le moment. Ajoutez vos applications internes.'),
    h('div', { class: 'grid' },
      favorites.map(tile),
      h('div', { class: 'tile add', onclick: async () => {
        const v = await dialog('Nouveau favori', [
          { key: 'name', label: 'Nom', value: '' }, { key: 'url', label: 'Adresse', value: '' }], 'Ajouter');
        if (v) await saveFavorites([...favorites, v]);
      } }, '+ Ajouter')));
}

// ---------- boot ----------

(async function boot() {
  $('history').replaceChildren(...lsGet('wdb.history', []).map((u) => h('option', { value: u })));
  try { favorites = await api('api/favorites'); } catch (e) { say('Favoris indisponibles : ' + e.message, true); }

  const saved = lsGet('wdb.tabs', null);
  if (saved?.tabs?.length) {
    for (const t of saved.tabs) {
      const tab = newTab(t.url || '');
      if (t.title) tab.title = t.title;
    }
  } else {
    newTab();
  }
  selectTab(tabs[Math.min(Math.max(saved?.active ?? 0, 0), tabs.length - 1)]);
})();
