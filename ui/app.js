'use strict';
const T = window.__TAURI__;
const invoke = T.core.invoke, listen = T.event.listen;
const $ = s => document.querySelector(s);
const esc = s => String(s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const sleep = ms => new Promise(r => setTimeout(r, ms));
const SPARK = '<svg class="spark" viewBox="0 0 24 24"><use href="#spark"/></svg>';
const COLORS = { claude: '#c4a5ff', gemini: '#7aa7ff', gpt: '#6ee7b7' };

const S = {
  user: 'you', home: '/', providers: [], active: localStorage.provider || 'claude',
  chats: [], cur: null, running: new Set(), attachments: [],
  workspace: localStorage.workspace || '', mode: localStorage.mode || 'edits',
  kind: localStorage.kind || 'code', arts: [], opened: new Set(), P: { tab: 'plugins', q: '', installedOnly: false }, browserOpen: false, login: {}, search: '', openTools: new Set(), demo: false,
};
const prov = id => S.providers.find(p => p.id === id) || { id, label: id, installed: true, logged_in: false };
const activeProv = () => prov(S.active);

/* ───────── markdown (escape first, then format) ───────── */
function inline(t) {
  return t.replace(/`([^`]+)`/g, '<code>$1</code>').replace(/\*\*([^*]+)\*\*/g, '<b>$1</b>')
    .replace(/(^|[^*])\*([^*\n]+)\*/g, '$1<i>$2</i>')
    .replace(/\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)/g, '<a href="$2">$1</a>')
    .replace(/(^|\s)(https?:\/\/[^\s<]+)/g, '$1<a href="$2">$2</a>');
}
function extractArtifacts(src) {
  return src.replace(/<artifact\s+type="(html|svg)"(?:\s+title="([^"]*)")?\s*>([\s\S]*?)(?:<\/artifact>|$)/g, (m, type, title, content) => {
    S.arts.push({ type, title: title || 'Artifact', content: content.trim(), done: m.endsWith('</artifact>') });
    return `\n\n\u0001${S.arts.length - 1}\u0001\n\n`;
  });
}
function artCard(i) {
  const a = S.arts[i];
  return `<div class="artifact"><span class="a-ic"><svg class="ic" viewBox="0 0 24 24"><rect x="4" y="4" width="16" height="16" rx="3"/><path d="M4 9h16"/></svg></span><div class="a-t"><b>${esc(a.title)}</b><small>Artifact · ${a.type.toUpperCase()}${a.done ? '' : ' · writing…'}</small></div><button class="btn primary sm" data-art-open="${i}" ${a.done ? '' : 'disabled'}>Open</button></div>`;
}
function md(src) {
  const blocks = [];
  src = extractArtifacts(src);
  const s = esc(src).replace(/```[\w+-]*\n([\s\S]*?)```/g, (_, c) => { blocks.push(`<pre><code>${c}</code></pre>`); return `\u0000${blocks.length - 1}\u0000`; });
  return s.split(/\n{2,}/).map(par => {
    const p = par.trim(); if (!p) return '';
    if (/^\u0000\d+\u0000$/.test(p)) return p;
    if (/^\u0001\d+\u0001$/.test(p)) return artCard(+p.slice(1, -1));
    const lines = p.split('\n');
    if (lines.every(l => /^\s*[-*] /.test(l))) return '<ul>' + lines.map(l => '<li>' + inline(l.replace(/^\s*[-*] /, '')) + '</li>').join('') + '</ul>';
    if (lines.every(l => /^\s*\d+\. /.test(l))) return '<ol>' + lines.map(l => '<li>' + inline(l.replace(/^\s*\d+\. /, '')) + '</li>').join('') + '</ol>';
    const h = p.match(/^(#{1,4}) (.*)$/);
    if (h && lines.length === 1) { const n = h[1].length + 1; return `<h${n}>${inline(h[2])}</h${n}>`; }
    return '<p>' + inline(p).replace(/\n/g, '<br>') + '</p>';
  }).join('').replace(/\u0000(\d+)\u0000/g, (_, i) => blocks[i]);
}

/* ───────── helpers ───────── */
function toast(t, ms = 2600) { const e = $('#toast'); e.textContent = t; e.classList.remove('hidden'); clearTimeout(toast.t); toast.t = setTimeout(() => e.classList.add('hidden'), ms); }
async function withBrowserHidden(fn) {
  const was = S.browserOpen; if (was) await invoke('browser_hide');
  try { return await fn(); } finally { if (was) { await syncBrowser(true); } }
}
function dialog(title, msg, value, okLabel = 'OK') {
  return withBrowserHidden(() => new Promise(res => {
    const d = $('#dlg'); $('#dlgTitle').textContent = title; $('#dlgMsg').textContent = msg || '';
    const inp = $('#dlgInput'); inp.classList.toggle('hidden', value === null); inp.value = value || ''; $('#dlgOk').textContent = okLabel;
    d.onclose = () => res(d.returnValue === 'ok' ? (value === null ? true : inp.value) : null);
    d.returnValue = 'cancel'; d.showModal(); if (value !== null) { inp.focus(); inp.select(); }
  }));
}
const ago = t => { const s = Date.now() / 1000 - t; return s < 86400 ? 'Today' : s < 172800 ? 'Yesterday' : s < 604800 ? 'This week' : 'Older'; };
const base = p => p.split(/[\\/]/).filter(Boolean).pop() || p;
const IS_MAC = /Mac|iPhone|iPad/.test(navigator.platform), MOD = IS_MAC ? '⌘' : 'Ctrl';
const isAbs = p => /^(\/|[A-Za-z]:[\\/])/.test(p);

/* ───────── sidebar ───────── */
function renderSidebar() {
  const p = activeProv();
  $('#chatsLabel').textContent = `${p.label} · ${S.kind === 'chat' ? 'Chat' : 'Code'}`;
  const q = S.search.toLowerCase();
  const list = S.chats.filter(c => c.provider === S.active && (c.kind || 'code') === S.kind && c.title.toLowerCase().includes(q));
  document.querySelectorAll('#kinds button').forEach(b => b.classList.toggle('on', b.dataset.kind === S.kind));
  let html = '', last = '';
  for (const c of list) {
    const g = ago(c.updated); if (g !== last) { html += `<div class="group">${g}</div>`; last = g; }
    html += `<div class="chat ${S.cur && S.cur.id === c.id ? 'active' : ''}" data-id="${c.id}"><span class="t">${esc(c.title)}</span>${S.running.has(c.id) ? '<span class="busy"></span>' : ''}<button class="dots" data-dots="${c.id}" title="More">⋯</button></div>`;
  }
  $('#chatList').innerHTML = html || `<div class="empty-list">${q ? 'No matches.' : 'No chats yet. Start a new one!'}</div>`;
  $('#account').innerHTML = `<span class="avatar">${esc(S.user[0] || '?').toUpperCase()}</span><span class="who">${esc(S.user)}<i>|</i>${esc(p.label)}</span><svg viewBox="0 0 24 24" class="ic"><path d="m6 15 6-6 6 6"/></svg>`;
}
async function refreshChats() { S.chats = await invoke('list_chats'); renderSidebar(); }
async function refreshProviders() { const i = await invoke('app_info'); S.providers = i.providers; if (!$('#accountMenu').classList.contains('hidden')) renderAccountMenu(); renderStage(); return i; }

function renderAccountMenu() {
  let h = '<div class="mh">Switch assistant</div>';
  for (const p of S.providers) {
    const st = !p.installed ? '<span class="sub">Not installed</span>' : p.logged_in ? `<span class="sub">${p.id === S.active ? '✓ ' : ''}Signed in</span>` : `<span class="btn-sm" data-login="${p.id}">Log in</span>`;
    h += `<button class="mi" data-pick="${p.id}"><span class="dot" style="background:${COLORS[p.id]}"></span>${esc(p.label)}${st}</button>`;
  }
  const a = activeProv();
  h += '<div class="sep"></div>';
  if (a.logged_in) h += `<button class="mi" data-logout="${a.id}">Log out of ${esc(a.label)}</button>`;
  h += '<button class="mi" data-act="refresh">Refresh sign-in status</button>';
  $('#accountMenu').innerHTML = h;
}

/* ───────── context menu ───────── */
function openCtx(x, y, id) {
  const c = S.chats.find(c => c.id === id); if (!c) return;
  const others = S.providers.filter(p => p.id !== c.provider);
  let h = `<button class="mi" data-cm="rename" data-id="${id}">Rename</button><div class="sep"></div><div class="mh">Transfer to</div>`;
  h += others.map(p => `<button class="mi" data-cm="transfer" data-to="${p.id}" data-id="${id}"><span class="dot" style="background:${COLORS[p.id]}"></span>${esc(p.label)}</button>`).join('');
  h += `<div class="sep"></div><button class="mi danger" data-cm="delete" data-id="${id}">Delete</button>`;
  const m = $('#ctx'); m.innerHTML = h; m.classList.remove('hidden');
  m.style.left = Math.min(x, innerWidth - 230) + 'px'; m.style.top = Math.min(y, innerHeight - m.offsetHeight - 10) + 'px';
}
const closeMenus = () => { $('#ctx').classList.add('hidden'); $('#accountMenu').classList.add('hidden'); };

async function chatAction(act, id, to) {
  const c = S.chats.find(c => c.id === id); if (!c) return;
  if (act === 'rename') {
    const t = await dialog('Rename chat', '', c.title, 'Rename'); if (!t) return;
    await invoke('rename_chat', { id, title: t }); if (S.cur?.id === id) S.cur.title = t.trim();
  } else if (act === 'delete') {
    if (!await dialog('Delete chat?', `“${c.title}” will be permanently deleted.`, null, 'Delete')) return;
    await invoke('delete_chat', { id }); if (S.cur?.id === id) S.cur = null;
  } else if (act === 'transfer') {
    await invoke('transfer_chat', { id, to }); if (S.cur?.id === id) S.cur = null;
    toast(`Moved to ${prov(to).label}. Switch to it from the account menu.`);
  }
  await refreshChats(); renderStage();
}

/* ───────── chat view ───────── */
function greeting() { const h = new Date().getHours(); return h < 5 ? 'Burning the midnight oil' : h < 12 ? 'Good morning' : h < 18 ? 'Good afternoon' : 'Good evening'; }
const INSTALL = id => prov(id).install;

function renderStage() {
  const p = activeProv(), stage = $('#stage'), sc = $('#scroller');
  if (S.booting) { $('#composerWrap').classList.add('hidden'); stage.innerHTML = '<div class="empty" style="padding-top:22vh">Starting Argon…</div>'; return; }
  S.arts = [];
  const isChat = S.kind === 'chat';
  $('#kindTag').textContent = isChat ? 'Argon Chat' : 'Argon Code';
  for (const id of ['#mode', '#workspace', '#connect']) $(id).classList.toggle('hidden', isChat);
  $('#plugins').classList.toggle('hidden', false);
  $('#input').placeholder = isChat ? 'Message ' + p.label + '…' : 'Ask ' + p.label + ' to read, edit or run something in your project…';
  $('#title').textContent = S.cur ? S.cur.title : 'New chat';
  $('#workspace').innerHTML = `<svg viewBox="0 0 24 24" class="ic"><path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>${esc(base(S.workspace))}`;
  $('#workspace').title = 'Working folder: ' + S.workspace;
  $('#mode').value = S.mode;
  $('#modeNote').textContent = S.mode === 'full' ? '⚠ can run any command' : '';
  const canChat = p.installed && p.logged_in;
  $('#composerWrap').classList.toggle('hidden', !canChat);
  if (!canChat) { $('#title').textContent = `${p.label} · sign in`; stage.innerHTML = signinCard(p); return; }
  if (!S.cur || !S.cur.messages.length) {
    stage.innerHTML = `<div class="welcome"><svg class="big" viewBox="0 0 24 24"><use href="#spark"/></svg><h1>${greeting()}, ${esc(S.user)}</h1><p>${isChat ? `Argon Chat · ${esc(p.label)}` : `Argon Code · ${esc(p.label)} · working in <b>${esc(base(S.workspace))}</b>`}</p>
      <div class="sugg">${(isChat ? [
        ['Explain a concept simply', 'Explain how public-key cryptography works, simply.'],
        ['Draft an email', 'Help me draft a polite email asking for a deadline extension.'],
        ['Brainstorm ideas', 'Brainstorm 10 side-project ideas for a weekend.'],
        ...(S.active === 'claude' ? [['Build an app (artifact)', 'Make a small pomodoro timer web page.']] : [])
      ] : [
        ['Explain this project', 'Explain what this project does and how it is organized.'],
        ['Find & fix bugs', 'Find and fix any bugs you can spot here.'],
        ['Write tests', 'Write tests for the most important code in this folder.'],
        ['Summarize files', 'Summarize the files in this folder.']
      ]).map(x => `<button data-sugg="${esc(x[1])}">${esc(x[0])}</button>`).join('')}</div></div>`;
    updateSendBtn(); return;
  }
  const nearBottom = sc.scrollHeight - sc.scrollTop - sc.clientHeight < 140;
  stage.innerHTML = S.cur.messages.map((m, i) => {
    switch (m.role) {
      case 'user': return `<div class="row user"><div class="bubble">${esc(m.text)}</div></div>`;
      case 'assistant': return `<div class="row asst">${SPARK}<div class="prose">${md(m.text)}</div></div>`;
      case 'tool': {
        const pv = isAbs(m.text) ? `<span class="pv" data-preview="${esc(m.text)}">Preview</span>` : '';
        return `<details class="tool" data-i="${i}" ${S.openTools.has(i) ? 'open' : ''}><summary><span class="tn">${esc(m.name)}</span><span class="ts">${esc(m.text)}</span>${pv}</summary><pre>${esc(m.result ?? 'running…')}</pre></details>`;
      }
      case 'info': return `<div class="info">${esc(m.text)}</div>`;
      default: return `<div class="err">${esc(m.text)}</div>`;
    }
  }).join('') + (S.running.has(S.cur.id) ? '<div class="typing"><i></i><i></i><i></i></div>' : '');
  if (nearBottom || S.forceScroll) { sc.scrollTop = sc.scrollHeight; S.forceScroll = false; }
  updateSendBtn();
}
function signinCard(p) {
  const L = S.login[p.id] || { lines: [], pending: false };
  const log = L.lines.length ? `<pre class="log">${L.lines.map(l => /^https?:\/\//.test(l.trim()) ? `<a href="${esc(l.trim())}">${esc(l.trim())}</a>` : esc(l)).join('\n')}</pre>` : '';
  if (!p.installed) return `<div class="signin"><svg class="big" style="width:40px;color:var(--accent2)" viewBox="0 0 24 24"><use href="#spark"/></svg><h2>${esc(p.label)} isn’t installed</h2><p>Argon talks to ${esc(p.label)} through its official command-line tool. Install it, then refresh:</p><p><code>${esc(INSTALL(p.id))}</code></p><button class="btn primary" data-install="${p.id}" ${S.installing === p.id ? 'disabled' : ''}>${S.installing === p.id ? 'Installing…' : 'Install for me'}</button> <button class="btn" data-act="refresh">I installed it</button></div>`;
  return `<div class="signin"><svg style="width:40px;height:40px;color:var(--accent2)" viewBox="0 0 24 24"><use href="#spark"/></svg><h2>Sign in to ${esc(p.label)}</h2><p>Use your own ${esc(p.label)} account. Sign-in happens in your browser through the official tool — Argon never sees your password or token, and no API key is needed.</p><button class="btn primary" data-login="${p.id}" ${L.pending ? 'disabled' : ''}>${L.pending ? 'Waiting for sign-in…' : 'Log in with ' + esc(p.label)}</button>${log}</div>`;
}
let rafQ = 0; const schedule = () => { if (!rafQ) rafQ = requestAnimationFrame(() => { rafQ = 0; renderStage(); }); };
function updateSendBtn() {
  const run = S.cur && S.running.has(S.cur.id), b = $('#send');
  b.classList.toggle('stop', !!run);
  b.innerHTML = run ? '<svg viewBox="0 0 24 24" class="ic"><rect x="7" y="7" width="10" height="10" rx="2" fill="currentColor"/></svg>' : '<svg viewBox="0 0 24 24" class="ic"><path d="M12 19V5M5 12l7-7 7 7"/></svg>';
  b.title = run ? 'Stop' : 'Send';
}
function renderChips() { $('#chips').innerHTML = S.attachments.map((a, i) => `<span class="fchip">📎 ${esc(base(a))}<button data-rm="${i}">✕</button></span>`).join(''); }

async function openChat(id) {
  S.cur = await invoke('get_chat', { id }); S.openTools.clear(); S.forceScroll = true;
  renderSidebar(); renderStage(); $('#input').focus();
}
function newChatView() { S.cur = null; S.openTools.clear(); renderSidebar(); renderStage(); $('#input').focus(); }

async function send() {
  const inp = $('#input'), text = inp.value.trim();
  if (S.cur && S.running.has(S.cur.id)) { await invoke('stop_chat', { id: S.cur.id }); return; }
  if (!text) return;
  if (!S.workspace) S.workspace = S.home;
  if (!S.cur) { S.cur = await invoke('new_chat', { provider: S.active, kind: S.kind }); await refreshChats(); }
  const id = S.cur.id, atts = S.attachments.splice(0);
  inp.value = ''; autosize(); renderChips();
  S.running.add(id); S.forceScroll = true; renderSidebar();
  try { await invoke('send_message', { chatId: id, prompt: text, attachments: atts, mode: S.mode, workspace: S.workspace }); }
  catch (e) { S.running.delete(id); toast(String(e), 5000); renderSidebar(); renderStage(); }
}
function autosize() { const i = $('#input'); i.style.height = 'auto'; i.style.height = Math.min(i.scrollHeight, 220) + 'px'; }

/* ───────── backend events ───────── */
function applyOp(c, op) {
  if (op.op === 'push') c.messages.push(op.msg);
  else if (op.op === 'append') { const l = c.messages[c.messages.length - 1]; if (l && l.role === 'assistant') l.text += op.text; else c.messages.push({ role: 'assistant', text: op.text }); }
  else if (op.op === 'result') { const m = [...c.messages].reverse().find(m => m.role === 'tool' && m.tool_id === op.tool_id); if (m) m.result = op.result; }
  else if (op.op === 'title') c.title = op.title;
}
listen('chat-op', e => { const { chat_id, op } = e.payload; if (S.cur && S.cur.id === chat_id) { applyOp(S.cur, op); schedule(); } });
listen('chat-done', async e => { S.running.delete(e.payload.chat_id); await refreshChats(); if (S.cur?.id === e.payload.chat_id) { S.cur = await invoke('get_chat', { id: S.cur.id }); S.forceScroll = true; renderStage(); autoOpenArtifact(); } });
listen('chats-changed', refreshChats);
listen('login-line', e => { const { provider, line } = e.payload; (S.login[provider] ||= { lines: [], pending: true }).lines.push(line); renderStage(); });
listen('login-done', () => refreshProviders());
listen('browser-url', e => { $('#url').value = e.payload; });

async function startLogin(id) {
  S.login[id] = { lines: [], pending: true }; renderStage(); closeMenus(); S.active = id; localStorage.provider = id; renderSidebar();
  try { const m = await invoke('login', { provider: id }); if (m) S.login[id].lines.push(m); } catch (e) { S.login[id].lines.push(String(e)); S.login[id].pending = false; }
  renderStage();
  for (let i = 0; i < 100 && S.login[id]?.pending; i++) {          // poll until the CLI reports signed in
    await sleep(2500); await refreshProviders();
    if (prov(id).logged_in) { S.login[id].pending = false; toast(`Signed in to ${prov(id).label}`); renderStage(); renderSidebar(); await refreshChats(); }
  }
  if (S.login[id]) S.login[id].pending = false; renderStage();
}

/* ───────── browser panel ───────── */
function normUrl(v) {
  v = v.trim(); if (!v) return null;
  if (/^(https?|file):\/\//i.test(v)) return v;
  if (/^[A-Za-z]:[\\/]/.test(v)) return 'file:///' + encodeURI(v.replace(/\\/g, '/'));
  if (v.startsWith('/')) return 'file://' + encodeURI(v);
  if (/^(localhost|127\.0\.0\.1|\[::1\])(:\d+)?(\/|$)/i.test(v)) return 'http://' + v;
  if (/^[\w-]+(\.[\w-]+)+(:\d+)?(\/.*)?$/.test(v)) return 'https://' + v;
  return 'https://duckduckgo.com/?q=' + encodeURIComponent(v);
}
async function syncBrowser(show, url) {
  if (!S.browserOpen) return;
  const r = $('#browserBody').getBoundingClientRect();
  if (show) await invoke('browser_show', { url: url || null, x: r.x, y: r.y, w: r.width, h: r.height }).catch(e => toast(String(e)));
  else await invoke('browser_bounds', { x: r.x, y: r.y, w: r.width, h: r.height });
}
async function openBrowser(url) {
  const target = url ? normUrl(url) : null;
  S.browserOpen = true; $('#browser').classList.remove('hidden'); $('#dragbar').classList.remove('hidden'); $('#toggleBrowser').classList.add('on');
  await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
  if (target) $('#url').value = target;
  await syncBrowser(true, target);
}
async function closeBrowser() {
  S.browserOpen = false; $('#browser').classList.add('hidden'); $('#dragbar').classList.add('hidden'); $('#toggleBrowser').classList.remove('on');
  await invoke('browser_hide');
}
new ResizeObserver(() => syncBrowser(false)).observe($('#browserBody'));
addEventListener('resize', () => syncBrowser(false));
$('#dragbar').addEventListener('mousedown', e => {
  e.preventDefault();
  const mv = ev => { const w = Math.max(340, Math.min(innerWidth - 640, innerWidth - ev.clientX)); $('#browser').style.width = w + 'px'; };
  const up = () => { removeEventListener('mousemove', mv); removeEventListener('mouseup', up); syncBrowser(false); };
  addEventListener('mousemove', mv); addEventListener('mouseup', up);
});

/* ───────── artifacts (Claude) ───────── */
async function openArtifact(i) {
  const a = S.arts[i]; if (!a) return;
  try { const path = await invoke('save_artifact', { title: a.title, kind: a.type, content: a.content }); await openBrowser(path); }
  catch (e) { toast(String(e), 5000); }
}
function autoOpenArtifact() {
  if (S.active !== 'claude' || !S.cur) return;
  const key = S.cur.id + ':' + S.cur.messages.length;
  const last = S.arts.length - 1;
  if (last >= 0 && S.arts[last].done && !S.opened.has(key)) { S.opened.add(key); openArtifact(last); }
}

/* ───────── modal shell ───────── */
const modal = { open: false };
async function openModal(title, tabs, render) {
  if (S.browserOpen) await invoke('browser_hide');
  modal.open = true; modal.render = render; modal.tabs = tabs;
  $('#mTitle').textContent = title; $('#modal').classList.remove('hidden'); renderModal();
}
async function closeModal() { modal.open = false; $('#modal').classList.add('hidden'); if (S.browserOpen) await syncBrowser(true); }
function renderModal() {
  $('#mTabs').innerHTML = modal.tabs.map(t => `<button data-mtab="${t.id}" class="${t.id === modal.tab ? 'on' : ''}">${esc(t.label)}</button>`).join('');
  $('#mTabs').classList.toggle('hidden', modal.tabs.length < 2);
  modal.render();
}
const btn = (label, attrs, cls = '') => `<button class="btn sm ${cls}" ${attrs}>${esc(label)}</button>`;

/* ───────── plugin store ───────── */
const MCP_PRESETS = [
  { name: 'filesystem', desc: 'Read and write files in a folder you choose (your home by default).', cmd: () => ['npx', '-y', '@modelcontextprotocol/server-filesystem', S.home] },
  { name: 'memory', desc: 'A knowledge-graph memory that persists across chats.', cmd: () => ['npx', '-y', '@modelcontextprotocol/server-memory'] },
  { name: 'sequential-thinking', desc: 'Structured step-by-step reasoning for hard problems.', cmd: () => ['npx', '-y', '@modelcontextprotocol/server-sequential-thinking'] },
  { name: 'playwright', desc: 'Let the assistant drive a real browser (Microsoft Playwright).', cmd: () => ['npx', '-y', '@playwright/mcp@latest'] },
  { name: 'git', desc: 'Read history, diffs and branches of local git repos.', cmd: () => ['uvx', 'mcp-server-git'] },
  { name: 'fetch', desc: 'Fetch web pages and convert them to clean text.', cmd: () => ['uvx', 'mcp-server-fetch'] },
  { name: 'time', desc: 'Current time and time-zone conversion.', cmd: () => ['uvx', 'mcp-server-time'] },
  { name: 'docker', desc: 'Manage Docker containers, images and volumes.', cmd: () => ['uvx', 'mcp-server-docker'] },
  { name: 'context7', desc: 'Up-to-date library documentation for coding.', cmd: () => ['npx', '-y', '@upstash/context7-mcp'] },
];
const APPS = [
  { group: '3D & creative', name: 'blender', title: 'Blender', desc: 'Model, texture, light and script scenes in Blender by chatting. Ask for a low-poly castle or a product render.', cmd: ['uvx', 'mcp-for-blender'], runtime: 'uvx', app: 'blender',
    setup: 'In Blender: Edit → Preferences → Add-ons → Install, pick addon.py from the repo, enable it, then open the 3D-view sidebar → BlenderMCP → Connect.', link: 'https://github.com/ahujasid/blender-mcp', linkLabel: 'Get the Blender add-on' },
  { group: '3D & creative', name: 'freecad', title: 'FreeCAD', desc: 'Create and edit parametric CAD models, run scripts and inspect documents.', cmd: ['uvx', 'freecad-mcp'], runtime: 'uvx', app: 'freecad',
    setup: 'Install the FreeCAD add-on from the repo, then start its RPC server inside FreeCAD.', link: 'https://github.com/neka-nat/freecad-mcp', linkLabel: 'Get the FreeCAD add-on' },
  { group: 'Game engines', name: 'godot', title: 'Godot', desc: 'Launch the Godot editor, run projects and read debug output.', cmd: ['npx', '-y', '@coding-solo/godot-mcp'], runtime: 'npx', app: 'godot',
    setup: 'Needs Godot installed. Set GODOT_PATH if it is not on your PATH.', link: 'https://github.com/Coding-Solo/godot-mcp', linkLabel: 'Godot MCP on GitHub' },
  { group: 'Game engines', name: 'roblox-studio', title: 'Roblox Studio', desc: 'Inspect and edit Roblox Studio places. Roblox does not ship Studio for Linux, so this needs a compatible setup.', cmd: ['rbx-studio-mcp', '--stdio'], runtime: null, bin: 'roblox_mcp',
    setup: 'Install Roblox’s Studio MCP server so rbx-studio-mcp is on your PATH.', link: 'https://github.com/Roblox/studio-rust-mcp-server', linkLabel: 'Get the MCP server' },
];
async function openPlugins(tab) {
  const p = activeProv();
  const tabs = [...(p.id === 'gpt' ? [] : [{ id: 'plugins', label: p.id === 'claude' ? 'Plugins' : 'Extensions' }]), { id: 'apps', label: 'Apps & 3D' }, { id: 'mcp', label: 'MCP servers' }];
  modal.tab = typeof tab === 'string' ? tab : tabs[0].id; S.P.pdata = null; S.P.mcp = null; S.P.err = ''; S.P.ide = null;
  await openModal(`${p.label} plugin store`, tabs, renderPlugins);
}
async function loadPlugins(refresh) {
  const id = S.active; S.P.loading = true; S.P.err = ''; renderPlugins();
  try {
    if (id === 'claude') S.P.pdata = await invoke('claude_plugins', { query: S.P.q, installedOnly: S.P.installedOnly, refresh: !!refresh });
    else if (id === 'gemini') S.P.pdata = { raw: await invoke('gemini_extensions') };
  } catch (e) { S.P.err = String(e); }
  S.P.loading = false; if (modal.open) renderPlugins();
}
async function loadMcp() { try { S.P.mcp = await invoke('mcp_list', { provider: S.active }); } catch (e) { S.P.mcp = []; } if (modal.open && modal.tab === 'mcp') renderPlugins(); }
function renderPlugins() {
  const id = S.active, body = $('#mBody'), P = S.P;
  document.querySelectorAll('#mTabs button').forEach(b => b.classList.toggle('on', b.dataset.mtab === modal.tab));
  if (modal.tab === 'apps') {
    if (!P.mcp || !P.ide) { body.innerHTML = '<div class="empty">Checking your apps…</div>'; if (!P.mcp) loadMcp(); if (!P.ide) invoke('ide_status').then(i => { P.ide = i; if (modal.open && modal.tab === 'apps') renderPlugins(); }); return; }
    let last = '';
    body.innerHTML = `<div class="note-box">Connect ${esc(activeProv().label)} to the desktop apps you create in. Each one runs as a small helper (MCP server) that talks to the app on your computer.</div>` +
      APPS.map(a => {
        const on = P.mcp.includes(a.name), rt = a.runtime ? P.ide[a.runtime] : P.ide[a.bin], found = a.app ? P.ide[a.app] : rt;
        const g = a.group !== last ? `<div class="label" style="margin:16px 0 2px">${esc(a.group)}</div>` : ''; last = a.group;
        return g + `<div class="item"><div class="meta"><b>${esc(a.title)}</b><span class="mk">${on ? 'Connected' : ''}</span><small>${esc(a.desc)}</small><small>${a.app ? (found ? '✓ ' + esc(a.title) + ' detected' : esc(a.title) + ' not found in PATH') : ''}${a.runtime && !rt ? ' · needs <code>' + a.runtime + '</code>' : ''}</small><small>${esc(a.setup)}</small></div>
          <div style="display:flex;flex-direction:column;gap:6px;align-items:flex-end">${on ? btn('Disconnect', `data-mcp-rm="${a.name}"`, 'danger') : btn('Connect', `data-app-add="${a.name}" ${(a.runtime && !rt) || (!a.runtime && !rt) ? 'disabled' : ''}`, 'primary')}${a.app && found ? btn('Launch', `data-app-open="${a.app}"`) : ''}${btn(a.linkLabel, `data-open-url="${a.link}"`)}</div></div>`;
      }).join('');
    return;
  }
  if (modal.tab === 'mcp') {
    if (!P.mcp) { body.innerHTML = '<div class="empty">Loading MCP servers…</div>'; loadMcp(); return; }
    const has = n => P.mcp.includes(n);
    body.innerHTML = `<div class="note-box">MCP servers give ${esc(activeProv().label)} new abilities (files, browsers, docs, memory). Installed servers live in your own ${esc(activeProv().label)} config.</div>` +
      MCP_PRESETS.map(m => `<div class="item"><div class="meta"><b>${esc(m.name)}</b><small>${esc(m.desc)}</small></div>${has(m.name) ? btn('Remove', `data-mcp-rm="${m.name}"`, 'danger') : btn('Add', `data-mcp-add="${m.name}"`, 'primary')}</div>`).join('') +
      `<div class="item"><div class="meta"><b>Custom server</b><small>Name and the command that starts it, e.g. <code>npx -y some-mcp-server</code></small><div class="sbox" style="margin:8px 0 0"><input id="cName" placeholder="name" style="max-width:150px" class="field"><input id="cCmd" placeholder="command and arguments" class="field"></div></div>${btn('Add', 'data-mcp-custom', 'primary')}</div>` +
      (P.mcp.filter(n => !MCP_PRESETS.some(m => m.name === n) && !APPS.some(a => a.name === n)).length ? `<div class="label" style="margin-top:16px">Other installed servers</div>` + P.mcp.filter(n => !MCP_PRESETS.some(m => m.name === n) && !APPS.some(a => a.name === n)).map(n => `<div class="item"><div class="meta"><b>${esc(n)}</b></div>${btn('Remove', `data-mcp-rm="${esc(n)}"`, 'danger')}</div>`).join('') : '');
    return;
  }
  if (id === 'claude') {
    const d = P.pdata;
    let list = P.loading && !d ? '<div class="empty">Loading the plugin marketplace… (first load can take a few seconds)</div>' : P.err ? `<div class="empty" style="color:var(--red)">${esc(P.err)}</div>` : '';
    if (d && !P.err) {
      list = (d.items.length ? d.items.map(it => `<div class="item"><div class="meta"><b>${esc(it.name)}</b><span class="mk">${esc(it.market)}</span><small>${esc(it.description)}</small></div>${it.installed ? `<span class="pill">Installed</span>` + btn('Remove', `data-pl-un="${esc(it.id)}"`, 'danger') : btn('Install', `data-pl-in="${esc(it.id)}"`, 'primary')}</div>`).join('') : '<div class="empty">No plugins match.</div>') +
        (d.total > d.items.length ? `<div class="empty small">Showing ${d.items.length} of ${d.total}. Refine your search to see more.</div>` : '');
    }
    body.innerHTML = `<div class="sbox"><input id="plQ" placeholder="Search ${d ? d.total : ''} plugins…" value="${esc(P.q)}"><button class="btn ${P.installedOnly ? 'primary' : ''}" data-pl-inst>Installed${d ? ' (' + d.installed_count + ')' : ''}</button></div>${list}
      <div class="label" style="margin-top:18px">Add a marketplace</div><div class="sbox"><input id="mkSrc" placeholder="owner/repo, URL or path"><button class="btn" data-mk-add>Add</button></div>`;
    const q = $('#plQ'); if (q && P.focusQ) { q.focus(); q.setSelectionRange(q.value.length, q.value.length); }
    if (!d && !P.loading) loadPlugins(false);
    return;
  }
  if (id === 'gemini') {
    if (!P.pdata) { body.innerHTML = '<div class="empty">Loading extensions…</div>'; if (!P.loading) loadPlugins(); return; }
    body.innerHTML = `<div class="note-box">Gemini CLI extensions bundle prompts, tools and MCP servers. Browse the public gallery, then paste a GitHub URL to install.</div>
      <div class="label">Installed</div><pre class="raw">${esc(P.pdata.raw || 'None')}</pre>
      <div class="sbox" style="margin-top:14px"><input id="gxUrl" placeholder="https://github.com/owner/extension"><button class="btn primary" data-gx-in>Install</button></div>
      <div class="sbox"><input id="gxName" placeholder="extension name to remove"><button class="btn danger" data-gx-un>Uninstall</button><button class="btn" data-open-url="https://geminicli.com/extensions">Browse gallery</button></div>`;
  }
}
async function plAct(provider, action, target, okMsg) {
  toast('Working…', 60000);
  try { await invoke('plugin_action', { provider, action, target }); toast(okMsg); }
  catch (e) { toast(String(e).slice(0, 220), 7000); }
  S.P.pdata = null; if (modal.open) { renderPlugins(); }
  if (provider === 'claude' && action !== 'market_add') loadPlugins(false); else loadPlugins(action === 'market_add');
}
async function mcpAct(kind, name, cmd) {
  toast('Working…', 60000);
  try { kind === 'add' ? await invoke('mcp_add', { provider: S.active, name, command: cmd }) : await invoke('mcp_remove', { provider: S.active, name }); toast(kind === 'add' ? `Added ${name}` : `Removed ${name}`); }
  catch (e) { toast(String(e).slice(0, 220), 7000); }
  S.P.mcp = null; renderPlugins();
}

/* ───────── connections ───────── */
async function openConnect() {
  modal.tab = 'all'; S.C = { ide: null, repo: null };
  await openModal('Connect', [{ id: 'all', label: 'Connections' }], renderConnect);
  const [ide, repo] = await Promise.all([invoke('ide_status'), invoke('repo_info', { path: S.workspace })]);
  S.C = { ide, repo }; if (modal.open) renderConnect();
}
function renderConnect() {
  const { ide, repo } = S.C, a = activeProv(), ws = esc(S.workspace);
  const repoLine = !repo ? 'Checking…' : repo.git ? `On branch <b>${esc(repo.branch)}</b>${repo.dirty ? ' · uncommitted changes' : ''}${repo.remote ? '<br><span class="small">' + esc(repo.remote) + '</span>' : ''}` : 'This folder is not a git repository.';
  $('#mBody').innerHTML = `<div class="grid">
    <div class="card"><h4><span class="cic" style="background:#4b3b78">⎇</span>Git repository</h4><p>${repoLine}</p>
      <div class="sbox" style="margin:4px 0 0"><input id="cloneUrl" placeholder="https://github.com/owner/repo"></div>
      <div class="acts">${btn('Clone into folder', 'data-act2="clone"', 'primary')}${btn('Open local repo…', 'data-act2="repo"')}</div></div>
    <div class="card"><h4><span class="cic" style="background:#6d4fd0">▤</span>Files on this PC</h4><p>Working folder:<br><span class="small">${ws}</span></p>
      <div class="acts">${btn('Choose folder…', 'data-act2="folder"', 'primary')}${btn('Attach files…', 'data-act2="attach"')}</div></div>
    <div class="card"><h4><span class="cic" style="background:#2b7cd6">VS</span>VS Code</h4><p class="status ${ide?.vscode ? 'ok' : ''}">${!ide ? 'Checking…' : ide.vscode ? `Detected (<code>${esc(ide.vscode)}</code>)` : 'Not found in PATH'}</p><p>Open the working folder in VS Code to review what ${esc(a.label)} changed.</p>
      <div class="acts">${btn('Open folder in VS Code', `data-act2="vscode" ${ide?.vscode ? '' : 'disabled'}`, 'primary')}${ide && !ide.vscode ? btn('Get VS Code', 'data-open-url="https://code.visualstudio.com/"') : ''}</div></div>
    <div class="card"><h4><span class="cic" style="background:#e0443e">Rb</span>Roblox Studio</h4><p class="status ${ide?.roblox_mcp ? 'ok' : ''}">${!ide ? 'Checking…' : ide.roblox_mcp ? 'Studio MCP server found' : 'Studio MCP server not installed'}</p><p>Roblox doesn’t ship Studio for Linux${ide?.vinegar ? ' (Vinegar detected)' : ''}. If you run it, connect Roblox’s MCP server to ${esc(a.label)}.</p>
      <div class="acts">${btn('Connect to ' + a.label, `data-act2="roblox" ${ide?.roblox_mcp ? '' : 'disabled'}`, 'primary')}${btn('Get the MCP server', 'data-open-url="https://github.com/Roblox/studio-rust-mcp-server"')}</div></div>
    <div class="card"><h4><span class="cic" style="background:#ea7600">Bl</span>Blender</h4><p class="status ${ide?.blender ? 'ok' : ''}">${!ide ? 'Checking…' : ide.blender ? 'Blender detected' : 'Blender not found in PATH'}${ide && !ide.uvx ? ' · needs <code>uv</code>' : ''}</p><p>Let ${esc(a.label)} model and script scenes in Blender. Install the add-on, then press Connect in Blender’s sidebar.</p>
      <div class="acts">${btn('Connect to ' + a.label, `data-app-add="blender" ${ide?.uvx ? '' : 'disabled'}`, 'primary')}${ide?.blender ? btn('Launch', 'data-app-open="blender"') : ''}${btn('Get add-on', 'data-open-url="https://github.com/ahujasid/blender-mcp"')}</div></div>
    <div class="card"><h4><span class="cic" style="background:#478cbf">Gd</span>Godot</h4><p class="status ${ide?.godot ? 'ok' : ''}">${!ide ? 'Checking…' : ide.godot ? 'Godot detected' : 'Godot not found in PATH'}${ide && !ide.npx ? ' · needs <code>npx</code>' : ''}</p><p>Run and debug Godot projects from chat.</p>
      <div class="acts">${btn('Connect to ' + a.label, `data-app-add="godot" ${ide?.npx ? '' : 'disabled'}`, 'primary')}${ide?.godot ? btn('Launch', 'data-app-open="godot"') : ''}${btn('More apps…', 'data-more-apps')}</div></div>
  </div>`;
}
async function connectAct(act) {
  try {
    if (act === 'clone') {
      const url = $('#cloneUrl').value.trim(); if (!url) return;
      toast('Cloning…', 120000);
      const dest = await invoke('clone_repo', { url, parent: S.workspace });
      S.workspace = dest; localStorage.workspace = dest; toast('Cloned. Working folder set to the new repo.');
      S.C.repo = await invoke('repo_info', { path: dest }); renderStage(); renderConnect();
    } else if (act === 'repo' || act === 'folder') {
      const d = await T.dialog.open({ directory: true, defaultPath: S.workspace || S.home, title: act === 'repo' ? 'Choose a git repository' : 'Choose a working folder' });
      if (d) { S.workspace = d; localStorage.workspace = d; S.C.repo = await invoke('repo_info', { path: d }); renderStage(); renderConnect(); }
    } else if (act === 'attach') {
      const f = await T.dialog.open({ multiple: true, defaultPath: S.workspace || S.home, title: 'Attach files' });
      if (f) { for (const x of [].concat(f)) if (!S.attachments.includes(x)) S.attachments.push(x); renderChips(); toast('Attached. Send a message to include them.'); }
    } else if (act === 'vscode') { await invoke('open_vscode', { path: S.workspace }); toast('Opening VS Code…'); }
    else if (act === 'roblox') { toast('Connecting…', 60000); await invoke('connect_roblox', { provider: S.active }); toast(`Roblox Studio MCP connected to ${activeProv().label}`); }
  } catch (e) { toast(String(e).slice(0, 220), 7000); }
}

/* ───────── wiring ───────── */
document.addEventListener('click', async e => {
  const t = e.target;
  const a = t.closest('a[href]'); if (a) { e.preventDefault(); openBrowser(a.getAttribute('href')); return; }
  const ao = t.closest('[data-art-open]'); if (ao) { openArtifact(+ao.dataset.artOpen); return; }
  const ou = t.closest('[data-open-url]'); if (ou) { if (modal.open) await closeModal(); openBrowser(ou.dataset.openUrl); return; }
  const mt = t.closest('[data-mtab]'); if (mt) { modal.tab = mt.dataset.mtab; renderModal(); return; }
  const kd = t.closest('[data-kind]'); if (kd) { S.kind = kd.dataset.kind; localStorage.kind = S.kind; S.cur = null; renderSidebar(); renderStage(); return; }
  const a2 = t.closest('[data-act2]'); if (a2) { connectAct(a2.dataset.act2); return; }
  const pi = t.closest('[data-pl-in]'); if (pi) { plAct('claude', 'install', pi.dataset.plIn, 'Installed'); return; }
  const pu = t.closest('[data-pl-un]'); if (pu) { plAct('claude', 'uninstall', pu.dataset.plUn, 'Removed'); return; }
  if (t.closest('[data-pl-inst]')) { S.P.installedOnly = !S.P.installedOnly; loadPlugins(false); return; }
  if (t.closest('[data-mk-add]')) { const v = $('#mkSrc').value.trim(); if (v) plAct('claude', 'market_add', v, 'Marketplace added'); return; }
  if (t.closest('[data-gx-in]')) { const v = $('#gxUrl').value.trim(); if (v) plAct('gemini', 'install', v, 'Extension installed'); return; }
  if (t.closest('[data-gx-un]')) { const v = $('#gxName').value.trim(); if (v) plAct('gemini', 'uninstall', v, 'Extension removed'); return; }
  const aa = t.closest('[data-app-add]'); if (aa) { const a = APPS.find(x => x.name === aa.dataset.appAdd); mcpAct('add', a.name, a.cmd); return; }
  const ao2 = t.closest('[data-app-open]'); if (ao2) { invoke('open_app', { app: ao2.dataset.appOpen }).then(() => toast('Launching…')).catch(e => toast(String(e), 5000)); return; }
  if (t.closest('[data-more-apps]')) { closeModal().then(() => openPlugins('apps')); return; }
  const ma = t.closest('[data-mcp-add]'); if (ma) { const m = MCP_PRESETS.find(x => x.name === ma.dataset.mcpAdd); mcpAct('add', m.name, m.cmd()); return; }
  const mr = t.closest('[data-mcp-rm]'); if (mr) { mcpAct('rm', mr.dataset.mcpRm); return; }
  if (t.closest('[data-mcp-custom]')) { const n = $('#cName').value.trim(), c = $('#cCmd').value.trim().split(/\s+/).filter(Boolean); if (n && c.length) mcpAct('add', n, c); return; }
  const ins = t.closest('[data-install]'); if (ins) {
    const id = ins.dataset.install; S.installing = id; renderStage();
    try { await invoke('install_cli', { provider: id }); toast(prov(id).label + ' installed to ~/.local'); } catch (e) { toast(String(e).slice(0, 300), 9000); }
    S.installing = null; await refreshProviders(); return;
  }
  const lg = t.closest('[data-login]'); if (lg) { e.stopPropagation(); startLogin(lg.dataset.login); return; }
  const pk = t.closest('[data-pick]'); if (pk) {
    S.active = pk.dataset.pick; localStorage.provider = S.active; S.cur = null; closeMenus(); renderSidebar(); renderStage(); return;
  }
  const lo = t.closest('[data-logout]'); if (lo) { closeMenus(); if (await dialog(`Log out of ${prov(lo.dataset.logout).label}?`, 'You can sign in again any time.', null, 'Log out')) { await invoke('logout', { provider: lo.dataset.logout }); await refreshProviders(); toast('Logged out'); } return; }
  const act = t.closest('[data-act]')?.dataset.act; if (act === 'refresh') { closeMenus(); await refreshProviders(); renderSidebar(); return; }
  const cm = t.closest('[data-cm]'); if (cm) { closeMenus(); chatAction(cm.dataset.cm, cm.dataset.id, cm.dataset.to); return; }
  const dots = t.closest('[data-dots]'); if (dots) { e.stopPropagation(); const r = dots.getBoundingClientRect(); openCtx(r.right, r.bottom + 4, dots.dataset.dots); return; }
  const ch = t.closest('.chat'); if (ch) { openChat(ch.dataset.id); closeMenus(); return; }
  const sg = t.closest('[data-sugg]'); if (sg) { $('#input').value = sg.dataset.sugg; autosize(); $('#input').focus(); return; }
  const rm = t.closest('[data-rm]'); if (rm) { S.attachments.splice(+rm.dataset.rm, 1); renderChips(); return; }
  const pv = t.closest('[data-preview]'); if (pv) { e.preventDefault(); openBrowser(pv.dataset.preview); return; }
  const nav = t.closest('[data-nav]'); if (nav) { invoke('browser_nav', { action: nav.dataset.nav }); return; }
  if (!t.closest('.popup')) closeMenus();
});
document.addEventListener('toggle', e => { const d = e.target; if (d.matches?.('details.tool')) { const i = +d.dataset.i; d.open ? S.openTools.add(i) : S.openTools.delete(i); } }, true);
document.addEventListener('contextmenu', e => { const ch = e.target.closest('.chat'); e.preventDefault(); if (ch) { closeMenus(); openCtx(e.clientX, e.clientY, ch.dataset.id); } });

$('#account').onclick = e => { e.stopPropagation(); const m = $('#accountMenu'); if (m.classList.contains('hidden')) { renderAccountMenu(); m.classList.remove('hidden'); refreshProviders(); } else m.classList.add('hidden'); };
$('#newChat').onclick = newChatView;
$('#search').oninput = e => { S.search = e.target.value; renderSidebar(); };
$('#send').onclick = send;
$('#input').addEventListener('input', autosize);
$('#input').addEventListener('keydown', e => { if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); send(); } });
$('#mode').onchange = e => { S.mode = e.target.value; localStorage.mode = S.mode; renderStage(); };
$('#title').onclick = () => S.cur && chatAction('rename', S.cur.id);
$('#plugins').onclick = openPlugins;
$('#connect').onclick = openConnect;
$('#mClose').onclick = closeModal;
$('#modal').addEventListener('mousedown', e => { if (e.target.id === 'modal') closeModal(); });
document.addEventListener('input', e => { if (e.target.id === 'plQ') { S.P.q = e.target.value; S.P.focusQ = true; clearTimeout(S.P.t); S.P.t = setTimeout(() => loadPlugins(false), 250); } });
$('#toggleBrowser').onclick = () => S.browserOpen ? closeBrowser() : openBrowser();
$('#closeBrowser').onclick = closeBrowser;
$('#url').addEventListener('keydown', e => { if (e.key === 'Enter') openBrowser($('#url').value); });
$('#workspace').onclick = () => withBrowserHidden(async () => {
  const d = await T.dialog.open({ directory: true, defaultPath: S.workspace || S.home, title: 'Choose a working folder' });
  if (d) { S.workspace = d; localStorage.workspace = d; renderStage(); }
});
$('#attach').onclick = () => withBrowserHidden(async () => {
  const f = await T.dialog.open({ multiple: true, defaultPath: S.workspace || S.home, title: 'Attach files' });
  if (f) { for (const x of [].concat(f)) if (!S.attachments.includes(x)) S.attachments.push(x); renderChips(); }
});
$('#openFile').onclick = () => withBrowserHidden(async () => {
  const f = await T.dialog.open({ defaultPath: S.workspace || S.home, title: 'Preview a file' });
  if (f) setTimeout(() => openBrowser(f), 50);
});
addEventListener('keydown', e => {
  if (!(e.ctrlKey || (IS_MAC && e.metaKey))) { if (e.key === 'Escape') { closeMenus(); if (modal.open) closeModal(); } return; }
  const k = e.key.toLowerCase();
  if (k === 'b') { e.preventDefault(); $('#toggleBrowser').click(); }
  else if (k === 'n') { e.preventDefault(); newChatView(); }
  else if (k === 'k') { e.preventDefault(); $('#search').focus(); }
});

$('#newChat kbd').textContent = MOD + (IS_MAC ? '' : ' ') + 'N';
$('#toggleBrowser').title = `Browser / preview (${MOD}+B)`;
(async function init() {
  S.booting = true; renderStage();
  const i = await invoke('app_info');
  Object.assign(S, { user: i.user, home: i.home, providers: i.providers, demo: i.demo });
  S.booting = false;
  if (!S.workspace) S.workspace = S.home;
  if (!prov(S.active).logged_in) { const f = S.providers.find(p => p.logged_in); if (f) S.active = f.id; }
  await refreshChats(); renderSidebar(); renderStage();
  if (i.demo) {   // screenshot scenarios (ARGON_DEMO=chat|menu|ctx|browser|signin)
    const first = S.chats.find(c => c.provider === S.active && c.kind === S.kind); if (first) await openChat(first.id);
    if (i.demo === 'menu') { renderAccountMenu(); $('#accountMenu').classList.remove('hidden'); }
    if (i.demo === 'ctx') { const r = document.querySelector('.chat:nth-of-type(2)').getBoundingClientRect(); openCtx(r.left + 90, r.top + 14, S.chats.find(c => c.provider === S.active).id); }
    if (i.demo === 'browser') await openBrowser('file:///home/user/argon-tauri/demo/page.html');
    if (i.demo === 'live') { S.cur = null; S.workspace = '/home/user/argon-tauri/demo'; renderStage(); $('#input').value = 'Read page.html and tell me in one sentence what the page shows.'; await send(); }
    if (i.demo === 'chatmode') { S.kind = 'chat'; S.cur = null; renderSidebar(); const c = S.chats.find(c => c.kind === 'chat' && c.provider === 'claude'); await openChat(c.id); }
    if (i.demo === 'artifact') { S.kind = 'chat'; renderSidebar(); const c = S.chats.find(c => c.kind === 'chat' && c.provider === 'claude'); await openChat(c.id); await openArtifact(0); }
    if (i.demo === 'apps') { await openPlugins('apps'); S.P.mcp = ['blender']; S.P.ide = { uvx: true, npx: true, blender: true, godot: false, freecad: false, roblox_mcp: false }; renderPlugins(); }
    if (i.demo === 'plugins') await openPlugins();
    if (i.demo === 'mcp') { await openPlugins(); modal.tab = 'mcp'; S.P.mcp = ['memory']; renderPlugins(); }
    if (i.demo === 'connect') { S.workspace = S.home + '/projects/webapp'; await openConnect(); S.C = { ide: { vscode: 'code', roblox_mcp: false, vinegar: false, uvx: true, npx: true, blender: true, godot: false }, repo: { git: true, branch: 'main', dirty: true, remote: 'git@github.com:acme/webapp.git' } }; renderConnect(); }
    if (i.demo === 'signin') { S.providers.find(p => p.id === 'gemini').logged_in = false; S.active = 'gemini'; renderSidebar(); renderStage(); }
  }
})();
