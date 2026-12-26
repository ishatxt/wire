#!/usr/bin/env sh
set -eu

# wire installer for Linux (x86_64)
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/ishan/wire/main/install.sh | sh
#   sh install.sh --update
#   sh install.sh --uninstall
# Override repository with WIRE_REPO="owner/repo"

REPO="${WIRE_REPO:-ishan/wire}"
BIN_NAME="wire"
ACTION="install"

for arg in "$@"; do
  case "$arg" in
    --update|-u) ACTION="update" ;;
    --uninstall|--remove) ACTION="uninstall" ;;
    --help|-h)
      printf "Usage: install.sh [--update | --uninstall]\n"
      printf "Environment:\n"
      printf "  WIRE_REPO         GitHub repository (default: %s)\n" "$REPO"
      printf "  WIRE_INSTALL_DIR  Destination directory (default: ~/.local/bin or /usr/local/bin)\n"
      exit 0
      ;;
    *)
      printf "Unknown option: %s\n" "$arg" >&2
      exit 1
      ;;
  esac
done

# Obsidian / Signal Orange (#FF4D00) ANSI styling when attached to a TTY
if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then
  C_RESET="$(printf '\033[0m')"
  C_BOLD="$(printf '\033[1m')"
  C_ORANGE="$(printf '\033[38;2;255;77;0m')"
  C_BONE="$(printf '\033[38;2;244;244;240m')"
  C_DIM="$(printf '\033[38;2;138;143;158m')"
  C_EMERALD="$(printf '\033[38;2;16;185;129m')"
  C_AMBER="$(printf '\033[38;2;245;158;11m')"
  C_RED="$(printf '\033[38;2;244;63;94m')"
else
  C_RESET=""
  C_BOLD=""
  C_ORANGE=""
  C_BONE=""
  C_DIM=""
  C_EMERALD=""
  C_AMBER=""
  C_RED=""
fi

banner() {
  printf "\n"
  printf "%s%s  ◈ wire%s %s— ultra-fast MCP device controller%s\n" "$C_BOLD" "$C_ORANGE" "$C_RESET" "$C_DIM" "$C_RESET"
  printf "%s  ────────────────────────────────────────────%s\n" "$C_DIM" "$C_RESET"
}

info() {
  printf "  %s▸%s %s\n" "$C_ORANGE" "$C_RESET" "$1"
}

ok() {
  printf "  %s✓%s %s\n" "$C_EMERALD" "$C_RESET" "$1"
}

warn() {
  printf "  %s!%s %s\n" "$C_AMBER" "$C_RESET" "$1" >&2
}

die() {
  printf "  %s✗%s %s\n" "$C_RED" "$C_RESET" "$1" >&2
  exit 1
}

resolve_install_dir() {
  if [ -n "${WIRE_INSTALL_DIR:-}" ]; then
    printf "%s" "$WIRE_INSTALL_DIR"
    return
  fi
  if [ -w "/usr/local/bin" ]; then
    printf "/usr/local/bin"
  else
    printf "%s/.local/bin" "$HOME"
  fi
}

INSTALL_DIR="$(resolve_install_dir)"
TARGET_PATH="${INSTALL_DIR}/${BIN_NAME}"

banner

if [ "$ACTION" = "uninstall" ]; then
  REMOVED=0
  for candidate in "$TARGET_PATH" "$HOME/.local/bin/${BIN_NAME}" "/usr/local/bin/${BIN_NAME}"; do
    if [ -f "$candidate" ] || [ -L "$candidate" ]; then
      rm -f "$candidate"
      ok "Removed ${candidate}"
      REMOVED=1
    fi
  done
  if [ "$REMOVED" -eq 0 ]; then
    warn "No existing wire binary found in standard paths."
  else
    printf "\n  %sNote:%s ~/.wire vault & config were preserved. Remove manually if desired.\n\n" "$C_DIM" "$C_RESET"
  fi
  exit 0
fi

case "$REPO" in
  *"<OWNER>"*)
    warn "Placeholder repository '${REPO}' detected. Set WIRE_REPO=ishan/wire to download a published release."
    die "Aborted before download."
    ;;
esac

command -v curl >/dev/null 2>&1 || die "curl is required but not installed."
command -v tar >/dev/null 2>&1 || die "tar is required but not installed."

OS_RAW="$(uname -s)"
ARCH_RAW="$(uname -m)"

case "$OS_RAW" in
  Linux*) OS="linux" ;;
  Darwin*) die "No prebuilt macOS release is published. Build from source with: cargo build --release" ;;
  *) die "Unsupported operating system: ${OS_RAW}. Use install.ps1 on Windows." ;;
esac

case "$ARCH_RAW" in
  x86_64|amd64) ARCH="amd64" ;;
  *) die "No prebuilt binary for CPU architecture '${ARCH_RAW}'. Build from source with: cargo build --release" ;;
esac

ARCHIVE="wire-${OS}-${ARCH}.tar.gz"
BASE_URL="https://github.com/${REPO}/releases/latest/download"
ARCHIVE_URL="${BASE_URL}/${ARCHIVE}"
CHECKSUMS_URL="${BASE_URL}/checksums.txt"

info "Platform detected: ${C_BOLD}${OS}/${ARCH}${C_RESET}"
info "Source repository: ${C_BOLD}${REPO}${C_RESET}"

TMP_DIR="$(mktemp -d 2>/dev/null || mktemp -d -t wire-install)"
cleanup() {
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT INT TERM

info "Downloading ${ARCHIVE}..."
curl -fsSL "$ARCHIVE_URL" -o "${TMP_DIR}/${ARCHIVE}" \
  || die "Failed to download ${ARCHIVE_URL}. Verify the release exists for ${OS}/${ARCH}."

if curl -fsSL "$CHECKSUMS_URL" -o "${TMP_DIR}/checksums.txt" 2>/dev/null; then
  EXPECTED_HASH="$(grep " ${ARCHIVE}\$" "${TMP_DIR}/checksums.txt" | awk '{print $1}' | head -n 1 || true)"
  if [ -n "$EXPECTED_HASH" ]; then
    ACTUAL_HASH=""
    if command -v sha256sum >/dev/null 2>&1; then
      ACTUAL_HASH="$(sha256sum "${TMP_DIR}/${ARCHIVE}" | awk '{print $1}')"
    elif command -v shasum >/dev/null 2>&1; then
      ACTUAL_HASH="$(shasum -a 256 "${TMP_DIR}/${ARCHIVE}" | awk '{print $1}')"
    fi
    if [ -n "$ACTUAL_HASH" ]; then
      if [ "$ACTUAL_HASH" != "$EXPECTED_HASH" ]; then
        die "SHA-256 mismatch for ${ARCHIVE} (expected ${EXPECTED_HASH}, got ${ACTUAL_HASH})."
      fi
      ok "Verified SHA-256 checksum"
    else
      warn "Neither sha256sum nor shasum found; skipping checksum verification."
    fi
  else
    warn "No entry for ${ARCHIVE} in checksums.txt; skipping checksum verification."
  fi
else
  warn "checksums.txt not available; skipping checksum verification."
fi

info "Extracting binary..."
tar -xzf "${TMP_DIR}/${ARCHIVE}" -C "$TMP_DIR"

if [ ! -f "${TMP_DIR}/${BIN_NAME}" ]; then
  FOUND_BIN="$(find "$TMP_DIR" -maxdepth 3 -type f -name "$BIN_NAME" | head -n 1 || true)"
  [ -n "$FOUND_BIN" ] || die "Archive did not contain a '${BIN_NAME}' executable."
  mv "$FOUND_BIN" "${TMP_DIR}/${BIN_NAME}"
fi

mkdir -p "$INSTALL_DIR"
install -m 0755 "${TMP_DIR}/${BIN_NAME}" "$TARGET_PATH"

if [ "$ACTION" = "update" ]; then
  ok "Updated wire at ${TARGET_PATH}"
else
  ok "Installed wire to ${TARGET_PATH}"
fi

if VERSION_OUT="$("$TARGET_PATH" --version 2>&1)"; then
  ok "Verified: ${C_BOLD}${VERSION_OUT}${C_RESET}"
else
  die "Installed binary failed to run (${VERSION_OUT})."
fi

case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *)
    printf "\n"
    warn "${INSTALL_DIR} is not on your PATH yet."
    printf "    %sexport PATH=\"%s:\$PATH\"%s\n" "$C_ORANGE" "$INSTALL_DIR" "$C_RESET"
    ;;
esac

printf "\n  %sNext steps:%s\n" "$C_BOLD" "$C_RESET"
printf "    %swire init && wire start%s\n\n" "$C_ORANGE" "$C_RESET"
