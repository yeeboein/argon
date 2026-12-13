//! Argon: a desktop client for Claude, Gemini and GPT.
//!
//! No API keys and no credential handling: each provider's *official CLI*
//! (claude / gemini / codex) does the sign-in and the work using your own
//! subscription login. Argon launches them and renders what they stream back.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, State, Url, WebviewBuilder, WebviewUrl};

// ───────────────────────── data model ─────────────────────────

#[derive(Serialize, Deserialize, Clone, Default)]
struct Msg {
    role: String, // user | assistant | tool | info | error
    #[serde(default)]
    text: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    tool_id: String,
    #[serde(default)]
    result: Option<String>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Chat {
    id: String,
    title: String,
    provider: String,
    #[serde(default = "code_kind")]
    kind: String, // "chat" (Argon Chat) | "code" (Argon Code)
    #[serde(default)]
    session: Option<String>,
    updated: u64,
    #[serde(default)]
    messages: Vec<Msg>,
}

fn code_kind() -> String {
    "code".into()
}

struct Store {
    chats: Mutex<Vec<Chat>>,
    path: PathBuf,
    procs: Mutex<std::collections::HashMap<String, Child>>,
    stopped: Mutex<HashSet<String>>,
    market: Mutex<Option<Value>>,
    demo: bool,
}

impl Store {
    fn save(&self) {
        if self.demo {
            return;
        }
        if let Some(p) = self.path.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let data = serde_json::to_string_pretty(&*self.chats.lock().unwrap()).unwrap_or_default();
        let _ = std::fs::write(&self.path, data);
    }
}

type S<'a> = State<'a, Arc<Store>>;

static COUNTER: AtomicU64 = AtomicU64::new(0);
fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
fn new_id() -> String {
    let n = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{:x}{:x}", n, COUNTER.fetch_add(1, Ordering::Relaxed))
}
fn trunc(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        format!("{}…", s.chars().take(n).collect::<String>())
    } else {
        s.to_string()
    }
}
fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_else(|_| "/".into()))
}

// ───────────────────────── providers ─────────────────────────

const PROVIDERS: [(&str, &str, &str, &str); 3] = [
    ("claude", "Claude", "claude", "npm install -g @anthropic-ai/claude-code"),
    ("gemini", "Gemini", "gemini", "npm install -g @google/gemini-cli"),
    ("gpt", "GPT", "codex", "npm install -g @openai/codex"),
];

fn bin(p: &str) -> Option<&'static str> {
    PROVIDERS.iter().find(|x| x.0 == p).map(|x| x.2)
}
fn label(p: &str) -> &'static str {
    PROVIDERS.iter().find(|x| x.0 == p).map(|x| x.1).unwrap_or("AI")
}
fn installed(b: &str) -> bool {
    has_bin(b)
}

fn logged_in(p: &str) -> bool {
    match p {
        "claude" => pcmd("claude")
            .args(["auth", "status", "--json"])
            .output()
            .ok()
            .and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok())
            .and_then(|v| v["loggedIn"].as_bool())
            .unwrap_or(false),
        "gpt" => pcmd("codex")
            .args(["login", "status"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false),
        // Gemini CLI keeps its Google OAuth login here. (An API key would not count: no paid APIs.)
        "gemini" => home().join(".gemini/oauth_creds.json").exists(),
        _ => false,
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tauri::async_runtime::spawn_blocking(f).await.expect("task panicked")
}

#[tauri::command]
async fn app_info(store: S<'_>) -> Result<Value, String> {
    let demo = store.demo;
    let user = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).or_else(|_| std::env::var("LOGNAME")).unwrap_or_else(|_| "you".into());
    // The three providers are probed in parallel so start-up stays fast.
    let list = blocking(move || {
        thread::scope(|sc| {
            let hs: Vec<_> = PROVIDERS
                .iter()
                .map(|(id, lab, b, hint)| {
                    sc.spawn(move || {
                        let inst = demo || installed(b);
                        let li = demo || (inst && logged_in(id));
                        json!({"id": id, "label": lab, "installed": inst, "logged_in": li, "install": hint})
                    })
                })
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect::<Vec<_>>()
        })
    })
    .await;
    Ok(json!({"user": user, "providers": list, "home": home(), "demo": std::env::var("ARGON_DEMO").ok().filter(|_| demo)}))
}

#[tauri::command]
async fn auth_status(store: S<'_>, provider: String) -> Result<bool, String> {
    if store.demo {
        return Ok(true);
    }
    Ok(blocking(move || logged_in(&provider)).await)
}

#[cfg(target_os = "macos")]
fn open_terminal(cmd: &str) -> bool {
    pcmd("osascript")
        .args(["-e", &format!("tell application \"Terminal\" to do script \"{cmd}\""), "-e", "tell application \"Terminal\" to activate"])
        .spawn()
        .is_ok()
}
#[cfg(windows)]
fn open_terminal(cmd: &str) -> bool {
    // `start` opens a new console window that stays open after the tool exits.
    Command::new("cmd").args(["/C", "start", "Argon", "cmd", "/K", cmd]).spawn().is_ok()
}
#[cfg(all(unix, not(target_os = "macos")))]
fn open_terminal(cmd: &str) -> bool {
    let tries: Vec<(&str, Vec<&str>)> = vec![
        ("xdg-terminal-exec", vec![cmd]),
        ("x-terminal-emulator", vec!["-e", cmd]),
        ("gnome-terminal", vec!["--", cmd]),
        ("kgx", vec!["-e", cmd]),
        ("konsole", vec!["-e", cmd]),
        ("xfce4-terminal", vec!["-e", cmd]),
        ("kitty", vec![cmd]),
        ("alacritty", vec!["-e", cmd]),
        ("foot", vec![cmd]),
        ("wezterm", vec!["start", "--", cmd]),
        ("tilix", vec!["-e", cmd]),
        ("terminator", vec!["-e", cmd]),
        ("lxterminal", vec!["-e", cmd]),
        ("xterm", vec!["-e", cmd]),
    ];
    tries.iter().any(|(t, a)| pcmd(t).args(a).spawn().is_ok())
}

#[tauri::command]
async fn login(app: AppHandle, provider: String) -> Result<String, String> {
    let b = bin(&provider).ok_or("unknown provider")?;
    let args: Vec<&str> = match provider.as_str() {
        "claude" => vec!["auth", "login", "--claudeai"],
        "gpt" => vec!["login"],
        _ => vec![], // gemini signs in interactively on first run
    };
    if provider == "gemini" {
        return Ok(if open_terminal(b) {
            "A terminal opened running `gemini`. Choose “Login with Google”, finish in your browser, then come back here.".into()
        } else {
            "Open a terminal, run `gemini`, choose “Login with Google”, then come back here.".into()
        });
    }
    let mut child = pcmd(b)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| format!("Could not run `{b}`. Is it installed?"))?;
    let (out, err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let (a1, p1) = (app.clone(), provider.clone());
    let h = thread::spawn(move || {
        for l in BufReader::new(err).lines().map_while(Result::ok) {
            let _ = a1.emit("login-line", json!({"provider": p1, "line": l}));
        }
    });
    thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            let _ = app.emit("login-line", json!({"provider": provider, "line": l}));
        }
        let _ = h.join();
        let _ = child.wait();
        let _ = app.emit("login-done", json!({"provider": provider}));
    });
    Ok(String::new())
}

/// Installs a provider's official CLI into ~/.local (no root, works on every distro that has npm).
#[tauri::command]
async fn install_cli(provider: String) -> Result<String, String> {
    let pkg = match provider.as_str() {
        "claude" => "@anthropic-ai/claude-code",
        "gemini" => "@google/gemini-cli",
        "gpt" => "@openai/codex",
        _ => return Err("unknown provider".into()),
    };
    blocking(move || {
        if !has_bin("npm") {
            let hint = if cfg!(windows) { "winget install OpenJS.NodeJS.LTS" } else if cfg!(target_os = "macos") { "brew install node" } else { "Ubuntu/Debian: sudo apt install nodejs npm · Arch: sudo pacman -S nodejs npm · Fedora: sudo dnf install nodejs npm" };
            return Err(format!("npm was not found. Install Node.js first ({hint})."));
        }
        // Linux/macOS: into ~/.local (no root). Windows: npm's default per-user global folder (%APPDATA%\\npm).
        let prefix = home().join(".local").to_string_lossy().to_string();
        let args: Vec<&str> = if cfg!(windows) { vec!["install", "-g", pkg] } else { vec!["install", "-g", "--prefix", &prefix, pkg] };
        let (ok, o, e) = run("npm", &args, 600, None);
        outcome(ok, o, e)
    })
    .await
}

#[tauri::command]
async fn logout(provider: String) -> Result<(), String> {
    blocking(move || match provider.as_str() {
        "claude" => { let _ = pcmd("claude").args(["auth", "logout"]).output(); }
        "gpt" => { let _ = pcmd("codex").arg("logout").output(); }
        "gemini" => { let _ = std::fs::remove_file(home().join(".gemini/oauth_creds.json")); }
        _ => {}
    })
    .await;
    Ok(())
}

// ───────────────────────── chats ─────────────────────────

fn summary(c: &Chat) -> Value {
    json!({"id": c.id, "title": c.title, "provider": c.provider, "kind": c.kind, "updated": c.updated})
}

#[tauri::command]
fn list_chats(store: S<'_>) -> Vec<Value> {
    let mut v: Vec<Value> = store.chats.lock().unwrap().iter().map(summary).collect();
    v.sort_by_key(|x| std::cmp::Reverse(x["updated"].as_u64().unwrap_or(0)));
    v
}
#[tauri::command]
fn get_chat(store: S<'_>, id: String) -> Option<Chat> {
    store.chats.lock().unwrap().iter().find(|c| c.id == id).cloned()
}
#[tauri::command]
fn new_chat(store: S<'_>, provider: String, kind: String) -> Result<Chat, String> {
    if bin(&provider).is_none() {
        return Err("unknown provider".into());
    }
    let kind = if kind == "chat" { kind } else { "code".into() };
    let c = Chat { id: new_id(), title: "New chat".into(), provider, kind, session: None, updated: now(), messages: vec![] };
    store.chats.lock().unwrap().push(c.clone());
    store.save();
    Ok(c)
}
#[tauri::command]
fn rename_chat(store: S<'_>, id: String, title: String) {
    let t = trunc(title.trim(), 80);
    if t.is_empty() {
        return;
    }
    if let Some(c) = store.chats.lock().unwrap().iter_mut().find(|c| c.id == id) {
        c.title = t;
    }
    store.save();
}
#[tauri::command]
fn delete_chat(store: S<'_>, id: String) {
    if let Some(mut ch) = store.procs.lock().unwrap().remove(&id) {
        let _ = ch.kill();
    }
    store.chats.lock().unwrap().retain(|c| c.id != id);
    store.save();
}
#[tauri::command]
fn transfer_chat(app: AppHandle, store: S<'_>, id: String, to: String) -> Result<(), String> {
    if bin(&to).is_none() {
        return Err("unknown provider".into());
    }
    {
        let mut cs = store.chats.lock().unwrap();
        let c = cs.iter_mut().find(|c| c.id == id).ok_or("no such chat")?;
        let from = label(&c.provider);
        c.provider = to.clone();
        c.session = None; // the new provider starts fresh and receives the transcript as context
        c.messages.push(Msg { role: "info".into(), text: format!("Transferred from {from} to {}. Earlier messages are passed along as context.", label(&to)), ..Default::default() });
    }
    store.save();
    let _ = app.emit("chats-changed", json!({}));
    Ok(())
}

fn apply(c: &mut Chat, op: &Value) {
    c.updated = now();
    match op["op"].as_str() {
        Some("push") => {
            if let Ok(m) = serde_json::from_value::<Msg>(op["msg"].clone()) {
                c.messages.push(m);
            }
        }
        Some("append") => {
            let t = op["text"].as_str().unwrap_or("");
            match c.messages.last_mut() {
                Some(m) if m.role == "assistant" => m.text.push_str(t),
                _ => c.messages.push(Msg { role: "assistant".into(), text: t.into(), ..Default::default() }),
            }
        }
        Some("result") => {
            let id = op["tool_id"].as_str().unwrap_or("");
            if let Some(m) = c.messages.iter_mut().rev().find(|m| m.role == "tool" && m.tool_id == id) {
                m.result = Some(trunc(op["result"].as_str().unwrap_or(""), 4000));
            }
        }
        Some("session") => c.session = op["id"].as_str().map(String::from),
        Some("title") => c.title = op["title"].as_str().unwrap_or("New chat").into(),
        _ => {}
    }
}

fn emit_op(app: &AppHandle, store: &Store, chat_id: &str, op: Value) {
    if let Some(c) = store.chats.lock().unwrap().iter_mut().find(|c| c.id == chat_id) {
        apply(c, &op);
    }
    if op["op"] != "append" {
        store.save();
    }
    let _ = app.emit("chat-op", json!({"chat_id": chat_id, "op": op}));
}
fn push(role: &str, text: &str) -> Value {
    json!({"op": "push", "msg": {"role": role, "text": text}})
}
fn tool_summary(i: &Value) -> String {
    ["command", "file_path", "path", "dir_path", "pattern", "url", "query", "description"]
        .iter()
        .find_map(|k| i[*k].as_str())
        .map(|s| trunc(s, 300))
        .unwrap_or_else(|| trunc(&i.to_string(), 300))
}
fn tool_push(name: &str, id: &str, summary: &str) -> Value {
    json!({"op": "push", "msg": {"role": "tool", "name": name, "tool_id": id, "text": summary}})
}

// ───────────────────────── per-provider stream parsing ─────────────────────────

fn parse_line(provider: &str, v: &Value) -> Vec<Value> {
    let mut ops = vec![];
    match provider {
        "claude" => {
            if let Some(s) = v["session_id"].as_str() {
                ops.push(json!({"op": "session", "id": s}));
            }
            match v["type"].as_str() {
                Some("assistant") => {
                    for b in v["message"]["content"].as_array().into_iter().flatten() {
                        match b["type"].as_str() {
                            Some("text") => {
                                let t = b["text"].as_str().unwrap_or("").trim();
                                if !t.is_empty() {
                                    ops.push(push("assistant", t));
                                }
                            }
                            Some("tool_use") => ops.push(tool_push(
                                b["name"].as_str().unwrap_or("tool"),
                                b["id"].as_str().unwrap_or(""),
                                &tool_summary(&b["input"]),
                            )),
                            _ => {}
                        }
                    }
                }
                Some("user") => {
                    for b in v["message"]["content"].as_array().into_iter().flatten() {
                        if b["type"] == "tool_result" {
                            let text = match &b["content"] {
                                Value::String(s) => s.clone(),
                                Value::Array(a) => a.iter().filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join("\n"),
                                _ => String::new(),
                            };
                            ops.push(json!({"op": "result", "tool_id": b["tool_use_id"], "result": text}));
                        }
                    }
                }
                Some("result") if v["is_error"].as_bool().unwrap_or(false) => {
                    ops.push(push("error", v["result"].as_str().unwrap_or("Claude Code reported an error.")));
                }
                _ => {}
            }
        }
        "gemini" => match v["type"].as_str() {
            Some("message") if v["role"] == "assistant" => {
                if let Some(t) = v["content"].as_str() {
                    ops.push(json!({"op": "append", "text": t}));
                }
            }
            Some("tool_use") => ops.push(tool_push(
                v["tool_name"].as_str().unwrap_or("tool"),
                v["tool_id"].as_str().unwrap_or(""),
                &tool_summary(&v["parameters"]),
            )),
            Some("tool_result") => {
                let out = v["output"].as_str().or_else(|| v["error"]["message"].as_str()).unwrap_or("");
                ops.push(json!({"op": "result", "tool_id": v["tool_id"], "result": out}));
            }
            Some("error") => ops.push(push("error", v["message"].as_str().unwrap_or("Gemini reported an error."))),
            Some("result") if v["status"].as_str().map_or(false, |s| s != "success") => {
                ops.push(push("error", v["error"]["message"].as_str().unwrap_or("Gemini reported an error.")));
            }
            _ => {}
        },
        "gpt" => match v["type"].as_str() {
            Some("item.completed") => {
                let it = &v["item"];
                let id = it["id"].as_str().unwrap_or("");
                match it["type"].as_str() {
                    Some("agent_message") => {
                        let t = it["text"].as_str().unwrap_or("").trim();
                        if !t.is_empty() {
                            ops.push(push("assistant", t));
                        }
                    }
                    Some("command_execution") => {
                        ops.push(tool_push("Bash", id, it["command"].as_str().unwrap_or("")));
                        ops.push(json!({"op": "result", "tool_id": id, "result": it["aggregated_output"].as_str().unwrap_or("")}));
                    }
                    Some("file_change") => {
                        let paths: Vec<&str> = it["changes"].as_array().into_iter().flatten().filter_map(|c| c["path"].as_str()).collect();
                        ops.push(tool_push("Edit", id, &paths.join(", ")));
                    }
                    Some("mcp_tool_call") | Some("web_search") => {
                        ops.push(tool_push(it["type"].as_str().unwrap_or("tool"), id, &tool_summary(it)));
                    }
                    Some("error") => ops.push(push("error", it["message"].as_str().unwrap_or("error"))),
                    _ => {}
                }
            }
            Some("error") => ops.push(push("error", v["message"].as_str().unwrap_or("GPT reported an error."))),
            Some("turn.failed") => ops.push(push("error", v["error"]["message"].as_str().unwrap_or("The turn failed."))),
            _ => {}
        },
        _ => {}
    }
    ops
}

// ───────────────────────── sending ─────────────────────────

/// Claude only: lets the model hand back self-contained pages that Argon renders in its preview pane.
const ART_PROMPT: &str = "When the user asks for something visual or a self-contained app/document (web page, game, chart, diagram, UI mockup, small tool, SVG), deliver it as an artifact: <artifact type=\"html\" title=\"Short title\">COMPLETE single-file HTML with inline CSS and JS, no external resources</artifact> (or type=\"svg\"). Put any explanation outside the tags. Do not use artifacts for ordinary answers or for editing the user's project files.";

fn transcript(msgs: &[Msg]) -> String {
    let parts: Vec<String> = msgs
        .iter()
        .filter_map(|m| match m.role.as_str() {
            "user" => Some(format!("User: {}", m.text)),
            "assistant" => Some(format!("Assistant: {}", m.text)),
            _ => None,
        })
        .collect();
    let s = parts.join("\n\n");
    if s.len() > 24000 {
        let start = (s.len() - 24000..s.len()).find(|i| s.is_char_boundary(*i)).unwrap_or(0);
        format!("…{}", &s[start..])
    } else {
        s
    }
}

#[tauri::command]
async fn send_message(
    app: AppHandle,
    store: S<'_>,
    chat_id: String,
    prompt: String,
    attachments: Vec<String>,
    mode: String,
    workspace: String,
) -> Result<(), String> {
    let prompt = prompt.trim().to_string();
    if prompt.is_empty() {
        return Ok(());
    }
    if store.procs.lock().unwrap().contains_key(&chat_id) {
        return Err("This chat is already running.".into());
    }
    let (provider, session, ctx_text, first, kind) = {
        let cs = store.chats.lock().unwrap();
        let c = cs.iter().find(|c| c.id == chat_id).ok_or("no such chat")?;
        let has_prior = c.messages.iter().any(|m| m.role == "user" || m.role == "assistant");
        let stateless = c.provider != "claude" || c.session.is_none();
        let t = if stateless && has_prior { transcript(&c.messages) } else { String::new() };
        (c.provider.clone(), c.session.clone(), t, !has_prior, c.kind.clone())
    };
    // Argon Chat runs in plain conversation mode (no tools) from your home folder.
    let workspace = if kind == "chat" { home().to_string_lossy().to_string() } else { workspace };
    if !std::path::Path::new(&workspace).is_dir() {
        return Err(format!("Workspace folder does not exist: {workspace}"));
    }
    let eff_mode: String = if kind == "chat" { "plan".into() } else { mode.clone() };
    let b = bin(&provider).ok_or("unknown provider")?;

    // Attached files are referenced by absolute path (@path) so the CLI can read them.
    let mut full = prompt.clone();
    let mut shown = prompt.clone();
    if !attachments.is_empty() {
        full.push_str("\n\nAttached files:\n");
        for a in &attachments {
            full.push_str(&format!("@{a}\n"));
        }
        shown.push_str(&format!("\n\n📎 {}", attachments.iter().map(|a| std::path::Path::new(a).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| a.clone())).collect::<Vec<_>>().join(", ")));
    }
    if !ctx_text.is_empty() {
        full = format!("Below is the earlier conversation, for context (it may have been with a different AI). Continue it naturally.\n\n<conversation>\n{ctx_text}\n</conversation>\n\nNew message from the user:\n{full}");
    }

    if kind == "chat" && provider != "claude" {
        full = format!("[Plain chat mode: answer directly in text. Do not run commands or edit files.]\n\n{full}");
    }
    let mut cmd = pcmd(b);
    let mut stdin_prompt = true;
    match provider.as_str() {
        "claude" => {
            let m = match eff_mode.as_str() { "plan" => "plan", "ask" => "default", "full" => "bypassPermissions", _ => "acceptEdits" };
            cmd.args(["-p", "--output-format", "stream-json", "--verbose", "--permission-mode", m]);
            if let Some(s) = &session {
                cmd.args(["--resume", s]);
            }
            if kind == "chat" {
                cmd.args(["--tools", ""]);
            }
            cmd.args(["--append-system-prompt", ART_PROMPT]);
            let mut dirs: Vec<String> = attachments.iter().filter_map(|a| std::path::Path::new(a).parent().map(|p| p.to_string_lossy().to_string())).collect();
            dirs.sort();
            dirs.dedup();
            for d in dirs {
                cmd.args(["--add-dir", &d]);
            }
        }
        "gemini" => {
            let m = match eff_mode.as_str() { "plan" => "plan", "ask" => "default", "full" => "yolo", _ => "auto_edit" };
            cmd.args(["--output-format", "stream-json", "--approval-mode", m]);
            cmd.arg(format!("--prompt={full}"));
            stdin_prompt = false;
        }
        _ => {
            cmd.args(["exec", "--json", "--skip-git-repo-check", "-C", &workspace]);
            match eff_mode.as_str() {
                "full" => { cmd.arg("--dangerously-bypass-approvals-and-sandbox"); }
                "edits" => { cmd.args(["-s", "workspace-write"]); }
                _ => { cmd.args(["-s", "read-only"]); }
            }
            cmd.arg("-");
        }
    }
    cmd.current_dir(&workspace)
        .stdin(if stdin_prompt { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    emit_op(&app, &store, &chat_id, push("user", &shown));
    if first {
        emit_op(&app, &store, &chat_id, json!({"op": "title", "title": trunc(prompt.lines().next().unwrap_or("New chat"), 48)}));
        let _ = app.emit("chats-changed", json!({}));
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let m = if e.kind() == std::io::ErrorKind::NotFound {
                let hint = PROVIDERS.iter().find(|x| x.0 == provider).map(|x| x.3).unwrap_or("");
                format!("`{b}` is not installed. Install it with:\n{hint}")
            } else {
                format!("Failed to start {b}: {e}")
            };
            emit_op(&app, &store, &chat_id, push("error", &m));
            let _ = app.emit("chat-done", json!({"chat_id": chat_id}));
            return Ok(());
        }
    };
    if stdin_prompt {
        if let Some(mut si) = child.stdin.take() {
            let _ = si.write_all(full.as_bytes()); // via stdin so it can never be parsed as a flag
        }
    }
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    store.procs.lock().unwrap().insert(chat_id.clone(), child);

    let st: Arc<Store> = store.inner().clone();
    thread::spawn(move || {
        let errbuf = Arc::new(Mutex::new(String::new()));
        let eb = errbuf.clone();
        let eh = thread::spawn(move || {
            for l in BufReader::new(err).lines().map_while(Result::ok) {
                let mut b = eb.lock().unwrap();
                if b.len() < 4000 {
                    b.push_str(&l);
                    b.push('\n');
                }
            }
        });
        let mut produced = false;
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str::<Value>(&l) {
                for op in parse_line(&provider, &v) {
                    if op["op"] == "push" || op["op"] == "append" {
                        produced = true;
                    }
                    emit_op(&app, &st, &chat_id, op);
                }
            }
        }
        let _ = eh.join();
        let status = st.procs.lock().unwrap().remove(&chat_id).and_then(|mut c| c.wait().ok());
        let was_stopped = st.stopped.lock().unwrap().remove(&chat_id);
        if was_stopped {
            emit_op(&app, &st, &chat_id, push("info", "Stopped."));
        } else {
            let e = errbuf.lock().unwrap().trim().to_string();
            let failed = status.map_or(true, |s| !s.success());
            if (failed || !produced) && !e.is_empty() {
                emit_op(&app, &st, &chat_id, push("error", &trunc(&e, 1500)));
            } else if !produced && failed {
                emit_op(&app, &st, &chat_id, push("error", &format!("{} exited without a reply. Are you signed in?", label(&provider))));
            }
        }
        let _ = app.emit("chat-done", json!({"chat_id": chat_id}));
    });
    Ok(())
}

#[tauri::command]
fn stop_chat(store: S<'_>, id: String) {
    if let Some(c) = store.procs.lock().unwrap().get_mut(&id) {
        store.stopped.lock().unwrap().insert(id.clone());
        let _ = c.kill();
    }
}

// ───────────────────────── in-app browser (child webview) ─────────────────────────

fn parse_url(u: &str) -> Result<Url, String> {
    let url = Url::parse(u).map_err(|e| e.to_string())?;
    match url.scheme() {
        "http" | "https" | "file" => Ok(url),
        s => Err(format!("Blocked URL scheme: {s}")),
    }
}

#[tauri::command]
fn browser_show(app: AppHandle, url: Option<String>, x: f64, y: f64, w: f64, h: f64) -> Result<(), String> {
    let target = match &url { Some(u) => Some(parse_url(u)?), None => None };
    if let Some(wv) = app.get_webview("browser") {
        wv.set_position(LogicalPosition::new(x, y)).map_err(|e| e.to_string())?;
        wv.set_size(LogicalSize::new(w, h)).map_err(|e| e.to_string())?;
        wv.show().map_err(|e| e.to_string())?;
        if let Some(t) = target {
            let js = format!("location.href = {}", serde_json::to_string(t.as_str()).unwrap());
            wv.eval(&js).map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    let window = app.get_window("main").ok_or("no main window")?;
    let start = target.unwrap_or_else(|| Url::parse("https://duckduckgo.com").unwrap());
    let a2 = app.clone();
    let builder = WebviewBuilder::new("browser", WebviewUrl::External(start)).on_navigation(move |u| {
        let ok = matches!(u.scheme(), "http" | "https" | "file" | "about" | "blob" | "data");
        if ok {
            let _ = a2.emit("browser-url", u.to_string());
        }
        ok
    });
    window
        .add_child(builder, LogicalPosition::new(x, y), LogicalSize::new(w, h))
        .map_err(|e| e.to_string())?;
    Ok(())
}
#[tauri::command]
fn browser_bounds(app: AppHandle, x: f64, y: f64, w: f64, h: f64) {
    if let Some(wv) = app.get_webview("browser") {
        let _ = wv.set_position(LogicalPosition::new(x, y));
        let _ = wv.set_size(LogicalSize::new(w.max(1.0), h.max(1.0)));
    }
}
#[tauri::command]
fn browser_hide(app: AppHandle) {
    if let Some(wv) = app.get_webview("browser") {
        let _ = wv.hide();
    }
}
#[tauri::command]
fn browser_nav(app: AppHandle, action: String) {
    if let Some(wv) = app.get_webview("browser") {
        let js = match action.as_str() {
            "back" => "history.back()",
            "forward" => "history.forward()",
            _ => "location.reload()",
        };
        let _ = wv.eval(js);
    }
}


// ───────────────────────── plugin store / MCP / integrations ─────────────────────────

fn strip_ansi(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            if it.peek() == Some(&'[') {
                for d in it.by_ref() {
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}
/// Runs a CLI with a hard timeout (no dependency on coreutils `timeout`, so it works on macOS/Windows too).
/// Returns (success, stdout, stderr).
fn run(bin: &str, args: &[&str], secs: u32, cwd: Option<&str>) -> (bool, String, String) {
    let mut c = pcmd(bin);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => return (false, String::new(), e.to_string()),
    };
    let (mut so, mut se) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let t1 = thread::spawn(move || { let mut b = Vec::new(); let _ = so.read_to_end(&mut b); String::from_utf8_lossy(&b).to_string() });
    let t2 = thread::spawn(move || { let mut b = Vec::new(); let _ = se.read_to_end(&mut b); String::from_utf8_lossy(&b).to_string() });
    let deadline = Instant::now() + Duration::from_secs(secs as u64);
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if Instant::now() >= deadline => { timed_out = true; let _ = child.kill(); let _ = child.wait(); break None; }
            Ok(None) => thread::sleep(Duration::from_millis(40)),
            Err(_) => break None,
        }
    };
    let out = t1.join().unwrap_or_default();
    let mut err = t2.join().unwrap_or_default();
    if timed_out {
        err.push_str("\n(timed out)");
    }
    (status.map_or(false, |st| st.success()), strip_ansi(&out), strip_ansi(&err))
}
fn safe_arg(s: &str) -> Result<(), String> {
    if s.trim().is_empty() || s.starts_with('-') || s.chars().any(|c| c.is_control()) {
        Err("Invalid value".into())
    } else {
        Ok(())
    }
}
fn is_exec(p: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        p.is_file() && std::fs::metadata(p).map(|m| m.permissions().mode() & 0o111 != 0).unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        p.is_file()
    }
}
/// Instant PATH lookup (no process spawn). On Windows also tries .exe/.cmd/.bat (npm installs .cmd shims).
fn find_bin(name: &str) -> Option<PathBuf> {
    if name.contains('/') || name.contains('\\') {
        let p = PathBuf::from(name);
        return if is_exec(&p) { Some(p) } else { None };
    }
    let exts: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat", ".com"] } else { &[""] };
    let paths = std::env::var_os("PATH")?;
    for d in std::env::split_paths(&paths) {
        for e in exts {
            let f = d.join(format!("{name}{e}"));
            if is_exec(&f) {
                return Some(f);
            }
        }
    }
    None
}
fn has_bin(b: &str) -> bool {
    find_bin(b).is_some()
}
/// Builds a Command for a CLI: resolves the real file (Windows .cmd shims) and hides console windows.
fn pcmd<S: AsRef<std::ffi::OsStr>>(prog: S) -> Command {
    let name = prog.as_ref().to_string_lossy().to_string();
    #[allow(unused_mut)]
    let mut c = Command::new(find_bin(&name).unwrap_or_else(|| PathBuf::from(&name)));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}
fn mac_app(name: &str) -> bool {
    cfg!(target_os = "macos") && (std::path::Path::new(&format!("/Applications/{name}.app")).exists() || home().join(format!("Applications/{name}.app")).exists())
}
fn outcome(ok: bool, out: String, err: String) -> Result<String, String> {
    let t = trunc(format!("{out}\n{err}").trim(), 600);
    if ok { Ok(t) } else { Err(if t.is_empty() { "Command failed".into() } else { t }) }
}

#[tauri::command]
async fn claude_plugins(store: S<'_>, query: String, installed_only: bool, refresh: bool) -> Result<Value, String> {
    let st = store.inner().clone();
    blocking(move || {
        let mut cache = st.market.lock().unwrap();
        if refresh || cache.is_none() {
            let (ok, out, err) = run("claude", &["plugin", "list", "--json", "--available"], 120, None);
            match serde_json::from_str::<Value>(out.trim()) {
                Ok(v) => *cache = Some(v),
                Err(_) => return Err(if ok { "Unexpected output from `claude plugin list`".into() } else { trunc(&format!("{out}{err}"), 300) }),
            }
        }
        let v = cache.as_ref().unwrap();
        let installed: Vec<String> = v["installed"].as_array().into_iter().flatten().filter_map(|p| p["id"].as_str().map(String::from)).collect();
        let q = query.to_lowercase();
        let items: Vec<Value>;
        let total: usize;
        if installed_only {
            let all: Vec<&String> = installed.iter().filter(|i| i.to_lowercase().contains(&q)).collect();
            total = all.len();
            items = all.iter().map(|id| json!({"id": id, "name": id.split('@').next().unwrap_or(id), "market": id.split('@').nth(1).unwrap_or(""), "description": "", "installed": true})).collect();
        } else {
            let m: Vec<&Value> = v["available"].as_array().into_iter().flatten()
                .filter(|p| q.is_empty() || p["name"].as_str().unwrap_or("").to_lowercase().contains(&q) || p["description"].as_str().unwrap_or("").to_lowercase().contains(&q))
                .collect();
            total = m.len();
            items = m.iter().take(60).map(|p| {
                let id = p["pluginId"].as_str().unwrap_or("");
                json!({"id": id, "name": p["name"], "market": p["marketplaceName"], "description": trunc(p["description"].as_str().unwrap_or(""), 220), "installed": installed.iter().any(|i| i == id)})
            }).collect();
        }
        Ok(json!({"items": items, "total": total, "installed_count": installed.len()}))
    })
    .await
}

#[tauri::command]
async fn gemini_extensions() -> String {
    blocking(|| {
        let (_, o, e) = run("gemini", &["extensions", "list"], 30, None);
        format!("{o}{e}").trim().to_string()
    })
    .await
}

#[tauri::command]
async fn plugin_action(store: S<'_>, provider: String, action: String, target: String) -> Result<String, String> {
    safe_arg(&target)?;
    let st = store.inner().clone();
    blocking(move || {
        let (ok, o, e) = match (provider.as_str(), action.as_str()) {
            ("claude", "install") => run("claude", &["plugin", "install", &target], 240, None),
            ("claude", "uninstall") => run("claude", &["plugin", "uninstall", &target], 120, None),
            ("claude", "market_add") => run("claude", &["plugin", "marketplace", "add", &target], 240, None),
            ("gemini", "install") => run("gemini", &["extensions", "install", &target, "--consent"], 240, None),
            ("gemini", "uninstall") => run("gemini", &["extensions", "uninstall", &target], 120, None),
            _ => return Err("Not supported for this assistant".into()),
        };
        if ok && provider == "claude" {
            let mut c = st.market.lock().unwrap();
            if action == "market_add" {
                *c = None;
            } else if let Some(v) = c.as_mut() {
                if let Some(arr) = v["installed"].as_array_mut() {
                    arr.retain(|p| p["id"] != target.as_str());
                    if action == "install" {
                        arr.push(json!({"id": target}));
                    }
                }
            }
        }
        outcome(ok, o, e)
    })
    .await
}

#[tauri::command]
async fn mcp_list(provider: String) -> Result<Vec<String>, String> {
    blocking(move || {
        let mut names = vec![];
        match provider.as_str() {
            "gpt" => {
                let (_, o, _) = run("codex", &["mcp", "list", "--json"], 30, None);
                if let Ok(Value::Array(a)) = serde_json::from_str::<Value>(o.trim()) {
                    names = a.iter().filter_map(|x| x["name"].as_str().map(String::from)).collect();
                }
            }
            p => {
                let (b, tmo) = if p == "claude" { ("claude", 60) } else { ("gemini", 30) };
                let (_, o, _) = run(b, &["mcp", "list"], tmo, None);
                for l in o.lines() {
                    let t = l.trim_start_matches(|c: char| !c.is_alphanumeric());
                    if let Some((n, _)) = t.split_once(": ") {
                        let bad = ["Warning", "Configured", "Checking", "Note", "User-level"];
                        if !n.is_empty() && !bad.contains(&n) && n.chars().all(|c| c.is_alphanumeric() || "-_.".contains(c)) {
                            names.push(n.to_string());
                        }
                    }
                }
            }
        }
        Ok(names)
    })
    .await
}

fn mcp_add_inner(provider: &str, name: &str, cmd: &[String]) -> Result<String, String> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err("Server names may only contain letters, numbers, - and _".into());
    }
    if cmd.is_empty() {
        return Err("Enter a command".into());
    }
    safe_arg(&cmd[0])?;
    let mut a: Vec<&str> = vec![];
    let b = match provider {
        "claude" => { a.extend(["mcp", "add", "-s", "user", "-t", "stdio", name, "--"]); a.extend(cmd.iter().map(|s| s.as_str())); "claude" }
        "gemini" => {
            a.extend(["mcp", "add", "--scope", "user", name, cmd[0].as_str()]);
            if cmd.len() > 1 { a.push("--"); a.extend(cmd[1..].iter().map(|s| s.as_str())); }
            "gemini"
        }
        "gpt" => { a.extend(["mcp", "add", name, "--"]); a.extend(cmd.iter().map(|s| s.as_str())); "codex" }
        _ => return Err("unknown provider".into()),
    };
    let (ok, o, e) = run(b, &a, 60, None);
    outcome(ok, o, e)
}
#[tauri::command]
async fn mcp_add(provider: String, name: String, command: Vec<String>) -> Result<String, String> {
    blocking(move || mcp_add_inner(&provider, &name, &command)).await
}
#[tauri::command]
async fn mcp_remove(provider: String, name: String) -> Result<String, String> {
    safe_arg(&name)?;
    blocking(move || {
        let (ok, o, e) = match provider.as_str() {
            "claude" => run("claude", &["mcp", "remove", "-s", "user", &name], 60, None),
            "gemini" => run("gemini", &["mcp", "remove", "-s", "user", &name], 60, None),
            _ => run("codex", &["mcp", "remove", &name], 60, None),
        };
        outcome(ok, o, e)
    })
    .await
}

#[tauri::command]
async fn ide_status() -> Value {
    blocking(|| {
        let vscode = ["code", "code-oss", "codium", "vscodium", "code-insiders"].iter().find(|b| has_bin(b)).map(|s| s.to_string()).or_else(|| if mac_app("Visual Studio Code") { Some("code".to_string()) } else { None });
        let vinegar = has_bin("vinegar") || home().join(".var/app/org.vinegarhq.Vinegar").exists();
        json!({"vscode": vscode, "roblox_mcp": has_bin("rbx-studio-mcp"), "vinegar": vinegar, "git": has_bin("git"), "uvx": has_bin("uvx"), "npx": has_bin("npx"),
            "blender": has_bin("blender") || mac_app("Blender"), "godot": has_bin("godot") || has_bin("godot4") || mac_app("Godot"), "freecad": has_bin("freecad") || has_bin("FreeCAD") || mac_app("FreeCAD")})
    })
    .await
}
#[tauri::command]
fn open_vscode(path: String) -> Result<(), String> {
    if !std::path::Path::new(&path).is_dir() {
        return Err("Folder does not exist".into());
    }
    for b in ["code", "code-oss", "codium", "vscodium", "code-insiders"] {
        if pcmd(b).arg(&path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok() {
            return Ok(());
        }
    }
    if cfg!(target_os = "macos") && pcmd("open").args(["-a", "Visual Studio Code", &path]).status().map(|s| s.success()).unwrap_or(false) {
        return Ok(());
    }
    Err("VS Code (`code`) was not found in your PATH".into())
}
/// Launches a desktop app from a fixed allow-list (never an arbitrary command).
#[tauri::command]
fn open_app(app: String) -> Result<(), String> {
    let cands: &[&str] = match app.as_str() {
        "blender" => &["blender"],
        "godot" => &["godot", "godot4"],
        "freecad" => &["freecad", "FreeCAD"],
        _ => return Err("Unknown app".into()),
    };
    for b in cands {
        if pcmd(b).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok() {
            return Ok(());
        }
    }
    if cfg!(target_os = "macos") {
        let n = match app.as_str() { "blender" => "Blender", "godot" => "Godot", _ => "FreeCAD" };
        if pcmd("open").args(["-a", n]).status().map(|s| s.success()).unwrap_or(false) {
            return Ok(());
        }
    }
    Err(format!("{app} was not found in your PATH"))
}
#[tauri::command]
async fn connect_roblox(provider: String) -> Result<String, String> {
    blocking(move || {
        if !has_bin("rbx-studio-mcp") {
            return Err("`rbx-studio-mcp` was not found in your PATH.".into());
        }
        mcp_add_inner(&provider, "roblox-studio", &["rbx-studio-mcp".to_string(), "--stdio".to_string()])
    })
    .await
}
#[tauri::command]
async fn repo_info(path: String) -> Value {
    blocking(move || {
        let g = |a: &[&str]| { let mut v = vec!["-C", path.as_str()]; v.extend(a); let (ok, o, _) = run("git", &v, 10, None); if ok { Some(o.trim().to_string()) } else { None } };
        match g(&["rev-parse", "--abbrev-ref", "HEAD"]) {
            Some(branch) => json!({"git": true, "branch": branch, "remote": g(&["remote", "get-url", "origin"]), "dirty": g(&["status", "--porcelain"]).map_or(false, |s| !s.is_empty())}),
            None => json!({"git": false}),
        }
    })
    .await
}
#[tauri::command]
async fn clone_repo(url: String, parent: String) -> Result<String, String> {
    let url = url.trim().to_string();
    if !(url.starts_with("https://") || url.starts_with("git@") || url.starts_with("ssh://")) {
        return Err("Use an https://, ssh:// or git@ repository URL".into());
    }
    let name: String = url.trim_end_matches('/').rsplit(['/', ':']).next().unwrap_or("repo").trim_end_matches(".git").chars().filter(|c| c.is_alphanumeric() || "-_.".contains(*c)).collect();
    if name.is_empty() || name.starts_with('.') {
        return Err("Could not work out a folder name from that URL".into());
    }
    let dest = PathBuf::from(&parent).join(&name);
    if dest.exists() {
        return Err(format!("{} already exists", dest.display()));
    }
    let d = dest.to_string_lossy().to_string();
    blocking(move || {
        let (ok, o, e) = run("git", &["clone", "--", &url, &d], 900, Some(&parent));
        outcome(ok, o, e).map(|_| d)
    })
    .await
}

/// Writes an artifact to a file the in-app browser can display.
#[tauri::command]
fn save_artifact(app: AppHandle, title: String, kind: String, content: String) -> Result<String, String> {
    if content.len() > 2_000_000 {
        return Err("Artifact too large".into());
    }
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?.join("artifacts");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let t = title.replace('<', "").replace('>', "");
    let html = if kind == "svg" {
        format!("<!doctype html><meta charset=utf-8><title>{t}</title><body style=\"margin:0;display:grid;place-items:center;min-height:100vh;background:#fff\">{content}</body>")
    } else {
        content
    };
    let p = dir.join(format!("{}.html", new_id()));
    std::fs::write(&p, html).map_err(|e| e.to_string())?;
    Ok(p.to_string_lossy().to_string())
}

// ───────────────────────── demo data (for screenshots only) ─────────────────────────

fn demo_chats() -> Vec<Chat> {
    let m = |r: &str, t: &str| Msg { role: r.into(), text: t.into(), ..Default::default() };
    let tool = |n: &str, t: &str, r: &str| Msg { role: "tool".into(), name: n.into(), text: t.into(), tool_id: new_id(), result: Some(r.into()) };
    let mk = |title: &str, p: &str, k: &str, age: u64, msgs: Vec<Msg>| Chat { id: new_id(), title: title.into(), provider: p.into(), kind: k.into(), session: None, updated: now() - age, messages: msgs };
    vec![
        mk("Pomodoro timer app", "claude", "chat", 5, vec![
            m("user", "Make me a cute pomodoro timer"),
            m("assistant", "Here's a clean pomodoro timer with a big countdown and a start button.\n\n<artifact type=\"html\" title=\"Pomodoro timer\"><!doctype html><body style=\"margin:0;height:100vh;display:grid;place-items:center;background:linear-gradient(135deg,#1e1b4b,#7c3aed);font-family:system-ui;color:#fff\"><div style=\"text-align:center\"><div style=\"font-size:96px;font-weight:800;letter-spacing:2px\">25:00</div><p style=\"opacity:.8\">Focus session</p><button style=\"padding:12px 30px;border:0;border-radius:14px;font-size:18px;font-weight:700;background:#fff;color:#6d28d9\">Start</button></div></body></artifact>\n\nWant a break timer or sound alerts added?"),
        ]),
        mk("Ideas for a team offsite", "claude", "chat", 7200, vec![m("user", "Give me 5 offsite ideas"), m("assistant", "1. Escape room\n2. Cooking class")]),
        mk("Fix failing login test", "claude", "code", 10, vec![
            m("user", "Clone my repo and find out why the login test is failing"),
            tool("Grep", "login", "tests/login.test.ts:14: expect(res.status).toBe(200)"),
            tool("Bash", "npm test -- login", "FAIL tests/login.test.ts\n  expected 200, received 401"),
            m("assistant", "Found it. The handler compares the password **before** hashing it, so every login is rejected.\n\nHere's the fix in `src/auth.ts`:\n\n```ts\nconst ok = await bcrypt.compare(input, user.hash);\nif (!ok) return res.status(401).end();\n```\n\nI also added a regression test. Things I changed:\n\n- `src/auth.ts` – hash check first\n- `tests/login.test.ts` – new case for wrong password\n\nAll 14 tests pass now."),
            m("user", "Nice. Can you also open the preview of the app?"),
            m("assistant", "Sure — I started the dev server on [localhost:3000](http://localhost:3000). Use the browser panel on the right to see it."),
        ]),
        mk("Refactor settings page", "claude", "code", 3600, vec![m("user", "Split the settings page into components"), m("assistant", "Done.")]),
        mk("Explain the build pipeline", "claude", "code", 90000, vec![m("user", "How does the build work?"), m("assistant", "It uses Vite.")]),
        mk("Summarize quarterly notes", "gemini", "code", 500, vec![m("user", "Summarize ~/notes/q3.md"), m("assistant", "Revenue up 12%.")]),
        mk("Write a bash backup script", "gpt", "code", 800, vec![m("user", "Write a backup script"), m("assistant", "Here you go.")]),
    ]
}

// ───────────────────────── main ─────────────────────────

/// Desktop launchers start apps with a minimal PATH, so tools installed via npm/nvm/cargo/pipx
/// (claude, gemini, codex, uvx, code, blender…) would look "missing". Merge in the user's real PATH.
fn fix_path() {
    let mut parts: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    let h = home();
    let mut extra: Vec<PathBuf> = vec![];
    #[cfg(not(windows))]
    {
        for d in [".local/bin", ".npm-global/bin", ".cargo/bin", ".bun/bin", ".volta/bin", "go/bin"] {
            extra.push(h.join(d));
        }
        for d in ["/usr/local/bin", "/usr/bin", "/bin", "/snap/bin", "/var/lib/flatpak/exports/bin", "/opt/homebrew/bin", "/opt/homebrew/sbin"] {
            extra.push(PathBuf::from(d));
        }
        // Ask the user's login shell (nvm and friends live in its rc files). Bounded to 3s.
        if let Ok(sh) = std::env::var("SHELL") {
            if sh.starts_with('/') && !sh.contains("nologin") {
                let (_, out, _) = run(&sh, &["-ilc", "printf '\\n__ARGON_PATH__%s' \"$PATH\""], 3, None);
                if out.contains("__ARGON_PATH__") {
                    if let Some(p) = out.rsplit("__ARGON_PATH__").next() {
                        extra.extend(p.trim().split(':').filter(|x| x.starts_with('/')).map(PathBuf::from));
                    }
                }
            }
        }
    }
    #[cfg(windows)]
    {
        if let Some(a) = std::env::var_os("APPDATA") {
            extra.push(PathBuf::from(a).join("npm"));
        }
        if let Some(l) = std::env::var_os("LOCALAPPDATA") {
            extra.push(PathBuf::from(&l).join("Programs").join("Microsoft VS Code").join("bin"));
        }
        extra.push(h.join(".local").join("bin"));
        extra.push(h.join(".cargo").join("bin"));
    }
    for e in extra {
        if !parts.contains(&e) && e.is_dir() {
            parts.push(e);
        }
    }
    if let Ok(j) = std::env::join_paths(parts) {
        std::env::set_var("PATH", j);
    }
}

fn main() {
    fix_path();
    // Avoids blank/flickering windows with WebKitGTK on some NVIDIA/Mesa + Wayland setups (common on Arch).
    #[cfg(target_os = "linux")]
    if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
        std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let demo = std::env::var("ARGON_DEMO").is_ok();
            let dir = app.path().app_data_dir().unwrap_or_else(|_| home().join(".argon"));
            let path = dir.join("chats.json");
            let chats: Vec<Chat> = if demo {
                demo_chats()
            } else {
                std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
            };
            app.manage(Arc::new(Store {
                chats: Mutex::new(chats),
                path,
                procs: Mutex::new(Default::default()),
                stopped: Mutex::new(Default::default()),
                market: Mutex::new(None),
                demo,
            }));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app_info, auth_status, login, install_cli, logout, list_chats, get_chat, new_chat, rename_chat, delete_chat,
            transfer_chat, send_message, stop_chat, browser_show, browser_bounds, browser_hide, browser_nav,
            claude_plugins, gemini_extensions, plugin_action, mcp_list, mcp_add, mcp_remove, ide_status, open_vscode,
            connect_roblox, open_app, repo_info, clone_repo, save_artifact
        ])
        .run(tauri::generate_context!())
        .expect("error while running Argon");
}
