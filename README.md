# Argon

Sleek purple desktop app for **Claude, Gemini and GPT** on **Linux** (primary target), **Windows** and **macOS** (Rust + Tauri).
No API keys: each assistant runs through its official CLI using your own login.
**Argon Chat** for conversation, **Argon Code** for projects, plus a plugin store,
MCP servers, Blender/Godot/FreeCAD/VS Code/Roblox connections, an in-app browser and Claude artifacts.

<p align="center"><img src="docs/logo.png" width="120" alt="Argon logo"></p>

![Argon Code](docs/screenshots/chat.png)

<p>
<img src="docs/screenshots/artifact.png" width="49%"> <img src="docs/screenshots/plugins.png" width="49%">
<img src="docs/screenshots/connect.png" width="49%"> <img src="docs/screenshots/apps.png" width="49%">
</p>

## Install

Download the package for your distro from the [latest release](https://github.com/yeeboein/argon/releases/latest), or build from source (`git clone https://github.com/yeeboein/argon && cd argon && ./install.sh`).

| Distro | How |
|---|---|
| **Ubuntu / Debian / Mint / Pop!_OS** (22.04+, Debian 12+) | `sudo apt install ./Argon_0.2.0_amd64.deb` |
| **Arch / Manjaro / EndeavourOS / CachyOS** | `cd packaging/arch && makepkg -si` |
| **Fedora / RHEL / openSUSE** | `sudo dnf install ./Argon-0.2.0-1.x86_64.rpm` (zypper: `sudo zypper in ./Argon-…rpm`) |
| **Any distro (portable)** | `chmod +x Argon_0.2.0_amd64.AppImage && ./Argon_0.2.0_amd64.AppImage` |
| **Anything else / from source** | `./install.sh` (detects your distro, installs build deps, builds, installs to `~/.local`) |

`./install.sh --system` installs to `/usr/local`, `--clis` also installs the Claude/Gemini/GPT CLIs,
`--uninstall` removes it. Pre-built packages live in `dist/` (with `SHA256SUMS`).

**Windows** (10/11): install the `.msi` or `-setup.exe` from the release page. Needs [Node.js](https://nodejs.org) to install the Claude/Gemini/GPT CLIs (`winget install OpenJS.NodeJS.LTS`), and Git for Windows to clone repos.
The installers are unsigned, so SmartScreen shows "unknown publisher" — click *More info → Run anyway*.

**macOS** (11+): open the `.dmg` (Apple silicon or Intel build) and drag Argon to Applications. The app is unsigned, so the first launch needs *right-click → Open*
(or `xattr -cr /Applications/Argon.app`). CLIs: `brew install node`, then use the in-app **Install for me** button.

> Linux is the best-tested platform. The Windows and macOS builds are produced by CI (`.github/workflows/release.yml`) and are less tested.

Linux needs WebKitGTK **4.1** (Ubuntu 22.04+, Debian 12+, Fedora 36+, any current Arch). Works on X11 and Wayland.
Native packages are preferred on Arch; the AppImage is a fallback.

## First run
1. Open Argon, pick an assistant from the bottom-left `username | Claude` menu.
2. If its CLI is missing, press **Install for me** (needs Node.js/npm; installs to `~/.local`, no root) —
   or `npm install -g @anthropic-ai/claude-code @google/gemini-cli @openai/codex`.
3. **Log in** — sign-in happens in your browser through the official tool.

Argon repairs its PATH at start-up (login-shell PATH, `~/.local/bin`, nvm, cargo…), so CLIs installed
in the usual places are found even when launched from the app menu.

## Build packages yourself
    cargo install tauri-cli --version "^2" --locked
    cargo tauri build      # Linux: target/release/bundle/{deb,rpm,appimage} · Windows: {msi,nsis} · macOS: {dmg,macos}

Windows/macOS need the usual Tauri prerequisites (MSVC build tools + WebView2 / Xcode command line tools).

Build deps — Arch: `webkit2gtk-4.1 gtk3 libsoup3 openssl librsvg base-devel` ·
Debian/Ubuntu: `libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev libssl-dev librsvg2-dev build-essential` ·
Fedora: `webkit2gtk4.1-devel gtk3-devel libsoup3-devel openssl-devel librsvg2-devel`.

## Troubleshooting
- **Blank/flickering window** (NVIDIA/Wayland): Argon already sets `WEBKIT_DISABLE_DMABUF_RENDERER=1`; if it persists try `GDK_BACKEND=x11 argon`.
- **File picker doesn't open**: install `xdg-desktop-portal` and a backend for your desktop.
- **Gemini sign-in** opens a terminal running `gemini` (it has no login command); pick "Login with Google".

## License
MIT © yeeboein. Argon is an independent project and is not affiliated with Anthropic, Google, OpenAI or xAI; it drives their official command-line tools using your own accounts.
