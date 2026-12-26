#!/usr/bin/env bash
set -euo pipefail

# ──────────────────────────────────────────────────────────────────────────
#  wire v3.0.0 — Flagship Interactive Linux Installer
#  Usage:
#    curl -fsSL https://raw.githubusercontent.com/ishatxt/wire/main/install.sh | bash
#    bash install.sh [--install | --update | --uninstall] [--appimage | --cli]
#  Override repository with WIRE_REPO="owner/repo"
# ──────────────────────────────────────────────────────────────────────────

REPO="${WIRE_REPO:-ishatxt/wire}"
INSTALLER_VERSION="3.0.0"
ACTION=""
PREF_KIND=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --install|-i) ACTION="install" ;;
    --update|-u) ACTION="update" ;;
    --uninstall|--remove) ACTION="uninstall" ;;
    --appimage) PREF_KIND="appimage" ;;
    --cli) PREF_KIND="cli" ;;
    --help|-h)
      cat <<'EOF'
wire v3.0.0 Installer (Linux x86_64)

Usage:
  install.sh [--install | --update | --uninstall] [--appimage | --cli]

Environment:
  WIRE_REPO          GitHub repository (default: ishatxt/wire)
  WIRE_INSTALL_DIR   Destination directory (default: ~/.local/bin)
  NO_COLOR           Disable ANSI colors
EOF
      exit 0
      ;;
    *)
      printf "Unknown option: %s\n" "$1" >&2
      exit 1
      ;;
  esac
  shift
done

# ── Obsidian Monochrome + Soft Rose-Pearl Palette ────────────────────────
USE_COLOR=0
if [[ -t 1 && -z "${NO_COLOR:-}" ]]; then
  USE_COLOR=1
fi

if [[ "$USE_COLOR" -eq 1 ]]; then
  C_RESET=$'\033[0m'
  C_BOLD=$'\033[1m'
  C_PEARL=$'\033[38;5;218m'
  C_BONE=$'\033[1;37m'
  C_SLATE=$'\033[38;5;244m'
  C_EMERALD=$'\033[38;5;78m'
  C_AMBER=$'\033[38;5;223m'
  C_CRIMSON=$'\033[38;5;210m'
  # Upgrade to truecolor Blush Pearl #F2B5D4 when supported
  if [[ "${COLORTERM:-}" == *"truecolor"* || "${COLORTERM:-}" == *"24bit"* ]]; then
    C_PEARL=$'\033[38;2;242;181;212m'
    C_BONE=$'\033[38;2;245;245;247m'
    C_EMERALD=$'\033[38;2;52;211;153m'
    C_AMBER=$'\033[38;2;245;208;169m'
    C_CRIMSON=$'\033[38;2;251;113;133m'
  fi
else
  C_RESET=""
  C_BOLD=""
  C_PEARL=""
  C_BONE=""
  C_SLATE=""
  C_EMERALD=""
  C_AMBER=""
  C_CRIMSON=""
fi

INSTALL_DIR="${WIRE_INSTALL_DIR:-$HOME/.local/bin}"
BIN_PATH="${INSTALL_DIR}/wire"
APPIMAGE_PATH="${INSTALL_DIR}/wire.AppImage"
DESKTOP_DIR="$HOME/.local/share/applications"
DESKTOP_FILE="${DESKTOP_DIR}/wire.desktop"
ICON_DIR="$HOME/.local/share/icons/hicolor/scalable/apps"
ICON_FILE="${ICON_DIR}/wire.svg"

TMP_DIR=""
cleanup() {
  if [[ -n "$TMP_DIR" && -d "$TMP_DIR" ]]; then
    rm -rf "$TMP_DIR"
  fi
}
trap cleanup EXIT INT TERM

print_banner() {
  printf "\n"
  printf "  %s██╗    ██╗%s  %s· · %s%s●%s  %swire%s %sv%s%s\n" "$C_BONE" "$C_RESET" "$C_SLATE" "$C_RESET" "$C_PEARL" "$C_RESET" "$C_BOLD$C_BONE" "$C_RESET" "$C_SLATE" "$INSTALLER_VERSION" "$C_RESET"
  printf "  %s██║    ██║%s  %s· ● ·%s  %sDIRECT OS CONTROL · AT WIRE SPEED%s\n" "$C_BONE" "$C_RESET" "$C_SLATE" "$C_RESET" "$C_SLATE" "$C_RESET"
  printf "  %s██║ █╗ ██║%s  %s───────────────────────────────────%s\n" "$C_BONE" "$C_RESET" "$C_SLATE" "$C_RESET"
  printf "  %s██║███╗██║%s  %srepo:%s %s\n" "$C_SLATE" "$C_RESET" "$C_SLATE" "$C_RESET" "$REPO"
  printf "  %s╚███╔███╔╝%s  %sdest:%s %s\n" "$C_PEARL" "$C_RESET" "$C_SLATE" "$C_RESET" "$INSTALL_DIR"
  printf "  %s ╚══╝╚══╝ %s\n\n" "$C_SLATE" "$C_RESET"
}

info() { printf "  %s▸%s %s\n" "$C_PEARL" "$C_RESET" "$1"; }
ok()   { printf "  %s✓%s %s\n" "$C_EMERALD" "$C_RESET" "$1"; }
warn() { printf "  %s!%s %s\n" "$C_AMBER" "$C_RESET" "$1" >&2; }
die()  { printf "  %s✗%s %s\n" "$C_CRIMSON" "$C_RESET" "$1" >&2; exit 1; }

# Read input reliably even when piped via `curl -fsSL ... | bash`
prompt_read() {
  local prompt_text="$1"
  local __out_var="$2"
  local val=""
  if [[ -r /dev/tty ]]; then
    printf "%s" "$prompt_text" > /dev/tty
    IFS= read -r val < /dev/tty || true
  elif [[ -t 0 ]]; then
    printf "%s" "$prompt_text"
    IFS= read -r val || true
  fi
  printf -v "$__out_var" "%s" "$val"
}

# Fetch latest release tag from GitHub API (falls back to "latest")
fetch_latest_tag() {
  local api_url="https://api.github.com/repos/${REPO}/releases/latest"
  local tag=""
  if command -v curl >/dev/null 2>&1; then
    tag="$(curl -fsSL --max-time 8 "$api_url" 2>/dev/null \
      | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' \
      | head -n 1 || true)"
  fi
  printf "%s" "${tag:-latest}"
}

installed_version() {
  if [[ -x "$BIN_PATH" ]]; then
    "$BIN_PATH" --version 2>/dev/null | awk '{print $2}' | tr -d 'v' | head -n 1 || true
  elif [[ -x "$APPIMAGE_PATH" ]]; then
    "$APPIMAGE_PATH" --version 2>/dev/null | awk '{print $2}' | tr -d 'v' | head -n 1 || true
  fi
}

# Download with animated braille spinner + Signal Orange progress bar
download_with_progress() {
  local url="$1"
  local dest="$2"
  local label="$3"

  if [[ "$USE_COLOR" -eq 0 ]]; then
    info "Downloading ${label}..."
    curl -fSL "$url" -o "$dest" || return 1
    return 0
  fi

  local err_file="${TMP_DIR}/curl.err"
  local frames=('⠋' '⠙' '⠹' '⠸' '⠼' '⠴' '⠦' '⠧' '⠇' '⠏')
  local i=0
  local width=24

  # Query content length if available (best effort)
  local total_bytes
  total_bytes="$(curl -fsIL --max-time 5 "$url" 2>/dev/null \
    | awk 'tolower($1)=="content-length:" {val=$2} END {gsub(/\r/,"",val); print val}' || true)"

  curl -fsSL "$url" -o "$dest" 2>"$err_file" &
  local pid=$!

  while kill -0 "$pid" 2>/dev/null; do
    local frame="${frames[$((i % ${#frames[@]}))]}"
    local cur_bytes=0
    if [[ -f "$dest" ]]; then
      cur_bytes="$(wc -c < "$dest" 2>/dev/null | tr -d ' ' || echo 0)"
    fi
    local bar=""
    local pct_label=""
    if [[ -n "$total_bytes" && "$total_bytes" -gt 0 ]]; then
      local pct=$((cur_bytes * 100 / total_bytes))
      [[ "$pct" -gt 100 ]] && pct=100
      local filled=$((pct * width / 100))
      local empty=$((width - filled))
      bar="$(printf '%*s' "$filled" '' | tr ' ' '█')$(printf '%*s' "$empty" '' | tr ' ' '░')"
      pct_label="$(printf "%3d%%" "$pct")"
    else
      local pos=$((i % width))
      local left=$((pos))
      local right=$((width - pos - 3))
      [[ "$right" -lt 0 ]] && right=0
      bar="$(printf '%*s' "$left" '' | tr ' ' '░')███$(printf '%*s' "$right" '' | tr ' ' '░')"
      bar="${bar:0:$width}"
      pct_label="$((cur_bytes / 1024)) KB"
    fi
    printf "\r  %s%s%s Downloading %s %s[%s]%s %s   " \
      "$C_PEARL" "$frame" "$C_RESET" "$label" "$C_PEARL" "$bar" "$C_RESET" "$pct_label"
    i=$((i + 1))
    sleep 0.08
  done

  if wait "$pid"; then
    local full_bar
    full_bar="$(printf '%*s' "$width" '' | tr ' ' '█')"
    printf "\r  %s✓%s Downloaded %s %s[%s]%s 100%%      \n" \
      "$C_EMERALD" "$C_RESET" "$label" "$C_EMERALD" "$full_bar" "$C_RESET"
    return 0
  else
    printf "\n"
    if [[ -s "$err_file" ]]; then
      warn "$(cat "$err_file")"
    fi
    return 1
  fi
}

verify_sha256() {
  local asset_name="$1"
  local file_path="$2"
  local base_url="$3"
  local sums_file="${TMP_DIR}/checksums.txt"

  if ! curl -fsSL --max-time 10 "${base_url}/checksums.txt" -o "$sums_file" 2>/dev/null; then
    warn "checksums.txt not available; skipping SHA-256 verification."
    return 0
  fi

  local expected
  expected="$(grep -E "[[:space:]]${asset_name}\$" "$sums_file" | awk '{print $1}' | head -n 1 || true)"
  if [[ -z "$expected" ]]; then
    warn "No checksum entry for ${asset_name}; skipping verification."
    return 0
  fi

  local actual=""
  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$file_path" | awk '{print $1}')"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 "$file_path" | awk '{print $1}')"
  fi

  if [[ -z "$actual" ]]; then
    warn "sha256sum not found; skipping verification."
    return 0
  fi
  if [[ "$actual" != "$expected" ]]; then
    die "SHA-256 mismatch for ${asset_name} (expected ${expected}, got ${actual})."
  fi
  ok "Verified SHA-256 checksum"
}

install_desktop_entry() {
  local exec_path="$1"
  mkdir -p "$DESKTOP_DIR" "$ICON_DIR"
  cat > "$ICON_FILE" <<'EOF'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="256" height="256" fill="none">
  <rect width="256" height="256" rx="64" fill="#050506"/>
  <rect x="8" y="8" width="240" height="240" rx="56" fill="#0B0B0D" stroke="rgba(255,255,255,0.12)" stroke-width="6"/>
  <path d="M48 88L80 184L120 108L160 184L192 88" stroke="#FFFFFF" stroke-width="13" stroke-linecap="round" stroke-linejoin="round"/>
  <path d="M66 88L87 156L120 92L153 156L174 88" stroke="rgba(255,255,255,0.34)" stroke-width="5" stroke-linecap="round" stroke-linejoin="round"/>
  <circle cx="192" cy="44" r="6" fill="rgba(255,255,255,0.28)"/>
  <circle cx="208" cy="44" r="6" fill="rgba(255,255,255,0.52)"/>
  <circle cx="224" cy="44" r="6" fill="#F2B5D4"/>
  <circle cx="192" cy="60" r="6" fill="rgba(255,255,255,0.18)"/>
  <circle cx="208" cy="60" r="6" fill="rgba(255,255,255,0.72)"/>
  <circle cx="224" cy="60" r="6" fill="rgba(255,255,255,0.32)"/>
  <circle cx="192" cy="76" r="6" fill="rgba(255,255,255,0.14)"/>
  <circle cx="208" cy="76" r="6" fill="rgba(255,255,255,0.28)"/>
  <circle cx="224" cy="76" r="6" fill="rgba(255,255,255,0.18)"/>
</svg>
EOF
  cat > "$DESKTOP_FILE" <<EOF
[Desktop Entry]
Type=Application
Name=wire
Comment=Direct OS Control & MCP Device Controller
Exec=${exec_path}
Icon=wire
Categories=Development;Utility;
Terminal=false
StartupWMClass=wire
EOF
  chmod 0644 "$DESKTOP_FILE" "$ICON_FILE"
  if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$DESKTOP_DIR" >/dev/null 2>&1 || true
  fi
  ok "Installed desktop shortcut (${DESKTOP_FILE})"
}

ensure_platform_linux_amd64() {
  local os_raw arch_raw
  os_raw="$(uname -s)"
  arch_raw="$(uname -m)"
  case "$os_raw" in
    Linux*) ;;
    *) die "Unsupported OS '${os_raw}'. Use install.ps1 on Windows." ;;
  esac
  case "$arch_raw" in
    x86_64|amd64) ;;
    *) die "No prebuilt release for '${arch_raw}'. Build from source with: cargo build --release" ;;
  esac
  command -v curl >/dev/null 2>&1 || die "curl is required but not installed."
}

do_install_or_update() {
  local is_update="$1"
  ensure_platform_linux_amd64

  TMP_DIR="$(mktemp -d)"
  local tag
  tag="$(fetch_latest_tag)"
  local base_url
  if [[ "$tag" == "latest" ]]; then
    base_url="https://github.com/${REPO}/releases/latest/download"
  else
    base_url="https://github.com/${REPO}/releases/download/${tag}"
  fi

  local cur_ver
  cur_ver="$(installed_version || true)"
  local clean_tag="${tag#v}"

  if [[ "$is_update" == "1" && -n "$cur_ver" && "$tag" != "latest" && "$cur_ver" == "$clean_tag" ]]; then
    printf "\n"
    ok "${C_BOLD}Already up to date${C_RESET} (wire v${cur_ver})"
    printf "\n"
    return 0
  fi

  if [[ "$is_update" == "1" && -n "$cur_ver" ]]; then
    info "Updating wire: v${cur_ver} -> ${tag}"
  else
    info "Latest release: ${C_BOLD}${tag}${C_RESET}"
  fi

  local kind="$PREF_KIND"
  if [[ -z "$kind" ]]; then
    if [[ "$is_update" == "1" && -f "$APPIMAGE_PATH" ]]; then
      kind="appimage"
    elif [[ "$is_update" == "1" ]]; then
      kind="cli"
    else
      printf "\n"
      printf "  %sChoose package format:%s\n" "$C_BOLD$C_BONE" "$C_RESET"
      printf "    %s[1]%s Desktop AppImage %s(recommended — icon + ~/.local/bin/wire)%s\n" "$C_PEARL" "$C_RESET" "$C_SLATE" "$C_RESET"
      printf "    %s[2]%s CLI Binary tarball %s(wire-linux-amd64.tar.gz)%s\n\n" "$C_PEARL" "$C_RESET" "$C_SLATE" "$C_RESET"
      local pick=""
      prompt_read "  Select [1-2] (default 1): " pick
      case "${pick:-1}" in
        2) kind="cli" ;;
        *) kind="appimage" ;;
      esac
      printf "\n"
    fi
  fi

  mkdir -p "$INSTALL_DIR"

  if [[ "$kind" == "appimage" ]]; then
    local asset="wire-x86_64.AppImage"
    download_with_progress "${base_url}/${asset}" "${TMP_DIR}/${asset}" "$asset" \
      || die "Failed to download ${base_url}/${asset}"
    verify_sha256 "$asset" "${TMP_DIR}/${asset}" "$base_url"
    install -m 0755 "${TMP_DIR}/${asset}" "$APPIMAGE_PATH"
    ln -sf "$APPIMAGE_PATH" "$BIN_PATH"
    install_desktop_entry "$APPIMAGE_PATH"
    ok "Installed Desktop AppImage to ${APPIMAGE_PATH}"
  else
    command -v tar >/dev/null 2>&1 || die "tar is required for CLI tarball extraction."
    local asset="wire-linux-amd64.tar.gz"
    download_with_progress "${base_url}/${asset}" "${TMP_DIR}/${asset}" "$asset" \
      || die "Failed to download ${base_url}/${asset}"
    verify_sha256 "$asset" "${TMP_DIR}/${asset}" "$base_url"
    info "Extracting ${asset}..."
    tar -xzf "${TMP_DIR}/${asset}" -C "$TMP_DIR"
    if [[ ! -f "${TMP_DIR}/wire" ]]; then
      local found
      found="$(find "$TMP_DIR" -maxdepth 3 -type f -name wire | head -n 1 || true)"
      [[ -n "$found" ]] || die "Archive did not contain a 'wire' binary."
      mv "$found" "${TMP_DIR}/wire"
    fi
    install -m 0755 "${TMP_DIR}/wire" "$BIN_PATH"
    ok "Installed CLI binary to ${BIN_PATH}"
  fi

  if ver_out="$("$BIN_PATH" --version 2>&1)"; then
    ok "Verified: ${C_BOLD}${ver_out}${C_RESET}"
  else
    warn "Binary installed, but '--version' exited non-zero (check FUSE for AppImage or run with APPIMAGE_EXTRACT_AND_RUN=1)."
  fi

  case ":${PATH}:" in
    *":${INSTALL_DIR}:"*) ;;
    *)
      printf "\n"
      warn "${INSTALL_DIR} is not on your PATH yet."
      printf "    %sexport PATH=\"%s:\$PATH\"%s\n" "$C_PEARL" "$INSTALL_DIR" "$C_RESET"
      ;;
  esac

  printf "\n  %sLaunch wire:%s\n" "$C_BOLD$C_BONE" "$C_RESET"
  if [[ "$kind" == "appimage" ]]; then
    printf "    %sDouble-click 'wire' in your app menu, or run:%s %swire%s\n\n" "$C_SLATE" "$C_RESET" "$C_PEARL" "$C_RESET"
  else
    printf "    %swire%s %s(GUI) or%s %swire start%s %s(headless)%s\n\n" "$C_PEARL" "$C_RESET" "$C_SLATE" "$C_RESET" "$C_PEARL" "$C_RESET" "$C_SLATE" "$C_RESET"
  fi
}

do_uninstall() {
  local removed=0
  for candidate in "$BIN_PATH" "$APPIMAGE_PATH" "$DESKTOP_FILE" "$ICON_FILE" "/usr/local/bin/wire"; do
    if [[ -e "$candidate" || -L "$candidate" ]]; then
      rm -f "$candidate"
      ok "Removed ${candidate}"
      removed=1
    fi
  done

  if [[ "$removed" -eq 0 ]]; then
    warn "No existing wire installation found."
  fi

  if [[ -d "$HOME/.wire" ]]; then
    local ans=""
    prompt_read "  Also delete ~/.wire config, vault, and keys? [y/N]: " ans
    if [[ "$ans" =~ ^[Yy]$ ]]; then
      rm -rf "$HOME/.wire"
      ok "Removed ~/.wire"
    else
      info "Preserved ~/.wire config and vault."
    fi
  fi
  printf "\n"
}

show_menu() {
  printf "  %s┌────────────────────────────────────────┐%s\n" "$C_SLATE" "$C_RESET"
  printf "  %s│%s  %s[1]%s Download & Install wire           %s│%s\n" "$C_SLATE" "$C_RESET" "$C_PEARL" "$C_RESET" "$C_SLATE" "$C_RESET"
  printf "  %s│%s  %s[2]%s Update wire                       %s│%s\n" "$C_SLATE" "$C_RESET" "$C_PEARL" "$C_RESET" "$C_SLATE" "$C_RESET"
  printf "  %s│%s  %s[3]%s Uninstall wire                    %s│%s\n" "$C_SLATE" "$C_RESET" "$C_CRIMSON" "$C_RESET" "$C_SLATE" "$C_RESET"
  printf "  %s│%s  %s[4]%s Cancel                            %s│%s\n" "$C_SLATE" "$C_RESET" "$C_SLATE" "$C_RESET" "$C_SLATE" "$C_RESET"
  printf "  %s└────────────────────────────────────────┘%s\n\n" "$C_SLATE" "$C_RESET"

  local choice=""
  prompt_read "  Choose an option [1-4]: " choice
  printf "\n"
  case "$choice" in
    1) ACTION="install" ;;
    2) ACTION="update" ;;
    3) ACTION="uninstall" ;;
    4|"")
      printf "  %sCancelled. No changes made.%s\n\n" "$C_SLATE" "$C_RESET"
      exit 0
      ;;
    *)
      die "Invalid selection '${choice}'. Expected 1-4."
      ;;
  esac
}

# ── Main ──────────────────────────────────────────────────────────────────
print_banner

if [[ -z "$ACTION" ]]; then
  if [[ -r /dev/tty || -t 0 ]]; then
    show_menu
  else
    ACTION="install"
  fi
fi

case "$ACTION" in
  install) do_install_or_update 0 ;;
  update) do_install_or_update 1 ;;
  uninstall) do_uninstall ;;
esac
