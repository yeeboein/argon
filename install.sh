#!/usr/bin/env bash
# Argon installer for any Linux distro: installs build dependencies, builds, installs.
#   ./install.sh                 per-user install into ~/.local   (no root for the install itself)
#   ./install.sh --system        system-wide into /usr/local      (uses sudo)
#   ./install.sh --deps-only     only install build dependencies
#   ./install.sh --clis          also install the Claude, Gemini and GPT CLIs (npm, into ~/.local)
#   ./install.sh --uninstall     remove a previous install (combine with --system if needed)
#   add --yes to skip confirmation prompts
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"

SYSTEM=0 DEPS_ONLY=0 CLIS=0 UNINSTALL=0 YES=0
for a in "$@"; do case "$a" in
  --system) SYSTEM=1;; --deps-only) DEPS_ONLY=1;; --clis) CLIS=1;; --uninstall) UNINSTALL=1;; --yes|-y) YES=1;;
  -h|--help) sed -n '2,9p' "$0"; exit 0;;
  *) echo "Unknown option: $a" >&2; exit 2;;
esac; done

if [ "$SYSTEM" = 1 ]; then PREFIX=/usr/local; SUDO=sudo; else PREFIX="$HOME/.local"; SUDO=""; fi
say() { printf '\033[1;35m==>\033[0m %s\n' "$*"; }
ask() { [ "$YES" = 1 ] && return 0; read -r -p "$1 [y/N] " r; [[ "$r" =~ ^[Yy] ]]; }

if [ "$UNINSTALL" = 1 ]; then
  say "Removing Argon from $PREFIX"
  $SUDO rm -f "$PREFIX/bin/argon" "$PREFIX/share/applications/argon.desktop" "$PREFIX/share/icons/hicolor/512x512/apps/argon.png"
  say "Done. Your chats (~/.local/share/dev.argon.app) were left in place."
  exit 0
fi

# ---- detect distro family ----
. /etc/os-release 2>/dev/null || true
ID_ALL=" ${ID:-} ${ID_LIKE:-} "
fam=unknown
case "$ID_ALL" in
  *" arch "*|*" manjaro "*|*" endeavouros "*|*" cachyos "*) fam=arch;;
  *" debian "*|*" ubuntu "*|*" linuxmint "*|*" pop "*) fam=debian;;
  *" fedora "*|*" rhel "*|*" centos "*|*" nobara "*) fam=fedora;;
  *" suse "*|*" opensuse"*) fam=suse;;
  *" alpine "*) fam=alpine;;
  *" void "*) fam=void;;
  *" nixos "*) fam=nix;;
esac
say "Detected distro family: $fam (${PRETTY_NAME:-unknown})"

install_deps() {
  case "$fam" in
    arch)   sudo pacman -S --needed --noconfirm base-devel pkgconf webkit2gtk-4.1 gtk3 libsoup3 openssl librsvg git curl;;
    debian) sudo apt-get update && sudo apt-get install -y build-essential pkg-config libwebkit2gtk-4.1-dev libgtk-3-dev libsoup-3.0-dev libssl-dev librsvg2-dev git curl;;
    fedora) sudo dnf install -y gcc gcc-c++ make pkgconf-pkg-config webkit2gtk4.1-devel gtk3-devel libsoup3-devel openssl-devel librsvg2-devel git curl;;
    suse)   sudo zypper install -y gcc gcc-c++ make pkg-config webkit2gtk4_1-devel gtk3-devel libsoup-devel libopenssl-devel librsvg-devel git curl;;
    alpine) sudo apk add build-base pkgconf webkit2gtk-4.1-dev gtk+3.0-dev libsoup3-dev openssl-dev librsvg-dev git curl;;
    void)   sudo xbps-install -Sy base-devel pkg-config webkit2gtk-devel gtk+3-devel libsoup3-devel openssl-devel librsvg-devel git curl;;
    nix)    echo "NixOS: run this inside   nix-shell -p pkg-config webkitgtk_4_1 gtk3 libsoup_3 openssl librsvg cargo rustc git" >&2; exit 1;;
    *)      echo "Unknown distro. Install: a C toolchain, pkg-config, WebKitGTK 4.1, GTK3, libsoup3, OpenSSL, librsvg, git, Rust." >&2;;
  esac
}
say "Installing build dependencies (needs sudo)"
install_deps

# ---- Rust ----
if ! command -v cargo >/dev/null 2>&1; then
  if [ -x "$HOME/.cargo/bin/cargo" ]; then export PATH="$HOME/.cargo/bin:$PATH"
  elif ask "Rust is not installed. Install it with rustup (https://rustup.rs)?"; then
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
    export PATH="$HOME/.cargo/bin:$PATH"
  else echo "Rust is required to build Argon." >&2; exit 1; fi
fi
[ "$DEPS_ONLY" = 1 ] && { say "Dependencies installed."; exit 0; }

say "Building Argon (first build takes a few minutes)"
cargo build --release --locked

say "Installing to $PREFIX"
$SUDO install -Dm755 target/release/argon "$PREFIX/bin/argon"
$SUDO install -Dm644 icons/icon.png "$PREFIX/share/icons/hicolor/512x512/apps/argon.png"
tmp=$(mktemp); sed "s|^Exec=.*|Exec=$PREFIX/bin/argon|" packaging/argon.desktop > "$tmp"
$SUDO install -Dm644 "$tmp" "$PREFIX/share/applications/argon.desktop"; rm -f "$tmp"
command -v update-desktop-database >/dev/null && $SUDO update-desktop-database "$PREFIX/share/applications" 2>/dev/null || true
command -v gtk-update-icon-cache  >/dev/null && $SUDO gtk-update-icon-cache -qtf "$PREFIX/share/icons/hicolor" 2>/dev/null || true

if [ "$CLIS" = 1 ]; then
  if command -v npm >/dev/null; then
    say "Installing the Claude, Gemini and GPT command-line tools into ~/.local"
    npm install -g --prefix "$HOME/.local" @anthropic-ai/claude-code @google/gemini-cli @openai/codex
  else echo "npm not found – install Node.js, then re-run with --clis (or use the in-app \"Install for me\" button)." >&2; fi
fi

case ":$PATH:" in *":$PREFIX/bin:"*) ;; *) say "Note: add $PREFIX/bin to your PATH to start it from a terminal (the app-menu entry works regardless).";; esac
say "Done. Launch Argon from your app menu, or run: $PREFIX/bin/argon"
