#!/usr/bin/env bash
# Generic oDoT server & web-host updater.
#
# Default mode downloads prebuilt GitHub Release tarballs via `manifest.json`, verifies SHA-256
# checksums, replaces binaries atomically, checks `/api/v1/readyz` & `/config.json`, and
# automatically rolls back `.bak` backups if health verification fails.
#
# Optional `--from-source` mode preserves local source builds on machines with Rust + Trunk.

set -euo pipefail

COMPONENT="all"
VERSION="latest"
FROM_SOURCE=0
DRY_RUN=0

REPO="${ODOT_GITHUB_REPO:-KAI-SHUNG/oDoT}"
MANIFEST_URL="${ODOT_UPDATE_MANIFEST_URL:-}"
BIN_DIR="${ODOT_BIN_DIR:-/usr/local/bin}"
WEB_DIST_DIR="${ODOT_WEB_DIST_DIR:-/var/www/odot}"
SERVER_SERVICE="${ODOT_SERVER_SERVICE:-odot-server}"
WEB_SERVICE="${ODOT_WEB_SERVICE:-odot-web}"
SERVER_HEALTH_URL="${ODOT_SERVER_HEALTH_URL:-http://127.0.0.1:8081/api/v1/readyz}"
WEB_HEALTH_URL="${ODOT_WEB_HEALTH_URL:-http://127.0.0.1:8080/config.json}"
REPO_DIR="${ODOT_REPO_DIR:-$HOME/oDoT}"

usage() {
  cat <<'EOF'
Usage: update.sh [options]

Options:
  --component <all|server|web>   Component(s) to update (default: all)
  --version <latest|vX.Y.Z>      Target release version (default: latest)
  --bin-dir <path>               Binary install directory (default: /usr/local/bin)
  --web-dist <path>              Web static dist directory (default: /var/www/odot)
  --manifest-url <url>           Override manifest.json URL (or set ODOT_UPDATE_MANIFEST_URL)
  --from-source                  Build from local git checkout instead of downloading Release tarballs
  --dry-run                      Print planned actions without modifying files or restarting services
  -h, --help                     Show this help message

Environment overrides:
  ODOT_GITHUB_REPO, ODOT_UPDATE_MANIFEST_URL, ODOT_BIN_DIR, ODOT_WEB_DIST_DIR,
  ODOT_SERVER_SERVICE, ODOT_WEB_SERVICE, ODOT_SERVER_HEALTH_URL, ODOT_WEB_HEALTH_URL,
  ODOT_REPO_DIR
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --component) COMPONENT="${2:-}"; shift 2 ;;
    --version) VERSION="${2:-}"; shift 2 ;;
    --bin-dir) BIN_DIR="${2:-}"; shift 2 ;;
    --web-dist) WEB_DIST_DIR="${2:-}"; shift 2 ;;
    --manifest-url) MANIFEST_URL="${2:-}"; shift 2 ;;
    --from-source) FROM_SOURCE=1; shift ;;
    --dry-run) DRY_RUN=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Unknown option: $1" >&2; usage >&2; exit 2 ;;
  esac
done

case "$COMPONENT" in
  all|server|web) ;;
  *) echo "Invalid --component '$COMPONENT' (expected: all, server, or web)" >&2; exit 2 ;;
esac

SUDO=""
if [[ "${EUID:-$(id -u)}" -ne 0 ]] && command -v sudo >/dev/null 2>&1; then
  SUDO="sudo"
fi

want_server() { [[ "$COMPONENT" == "all" || "$COMPONENT" == "server" ]]; }
want_web() { [[ "$COMPONENT" == "all" || "$COMPONENT" == "web" ]]; }

wait_health() {
  local url="$1"
  local label="$2"
  local attempts=15
  for ((i=1; i<=attempts; i++)); do
    if curl -fsS --max-time 2 "$url" >/dev/null 2>&1; then
      echo "    [ok] $label healthy ($url)"
      return 0
    fi
    sleep 1
  done
  echo "    [err] $label failed health check after ${attempts}s ($url)" >&2
  return 1
}

detect_arch() {
  case "$(uname -m)" in
    x86_64|amd64) echo "x86_64" ;;
    aarch64|arm64) echo "aarch64" ;;
    *) uname -m ;;
  esac
}

run_from_source() {
  export PATH="$HOME/.cargo/bin:$PATH"
  echo "==> [source] Checking git working tree in $REPO_DIR..."
  cd "$REPO_DIR"
  if [[ -n "$(git status --porcelain)" ]]; then
    echo "Refusing to update from source: git working tree in $REPO_DIR has uncommitted changes." >&2
    echo "Please commit or stash your changes first." >&2
    exit 1
  fi

  if [[ "$DRY_RUN" -eq 1 ]]; then
    echo "[dry-run] Would pull $REPO_DIR, build component=$COMPONENT, and restart services."
    exit 0
  fi

  git pull --ff-only

  if want_server; then
    echo "==> Building odot-server (release)..."
    (cd "$REPO_DIR/apps/server" && cargo build --release)
  fi
  if want_web; then
    echo "==> Building odot-web-host and web-app (release)..."
    (cd "$REPO_DIR/apps/web" && cargo build --release -p web-host)
    (cd "$REPO_DIR/apps/web/app" && trunk build --release)
  fi

  local svcs=()
  want_server && svcs+=("$SERVER_SERVICE")
  want_web && svcs+=("$WEB_SERVICE")
  echo "==> Restarting systemd services: ${svcs[*]}..."
  $SUDO systemctl restart "${svcs[@]}"
  want_server && wait_health "$SERVER_HEALTH_URL" "$SERVER_SERVICE"
  want_web && wait_health "$WEB_HEALTH_URL" "$WEB_SERVICE"
  echo "Source update complete!"
}

resolve_artifact_from_manifest() {
  local manifest_file="$1"
  local comp_key="$2"
  local arch="$3"
  python3 - "$manifest_file" "$comp_key" "$arch" <<'PY'
import json, sys
manifest = json.load(open(sys.argv[1], encoding="utf-8"))
comp = manifest.get("components", {}).get(sys.argv[2], {})
arch = sys.argv[3]
for art in comp.get("artifacts", []):
    if art.get("os") == "linux" and art.get("arch") == arch:
        print(art["url"])
        print(art["sha256"])
        print(art["name"])
        sys.exit(0)
sys.exit(1)
PY
}

run_from_release() {
  for bin in curl tar sha256sum python3; do
    if ! command -v "$bin" >/dev/null 2>&1; then
      echo "Missing required tool: $bin" >&2
      exit 1
    fi
  done

  local arch
  arch="$(detect_arch)"
  if [[ -z "$MANIFEST_URL" ]]; then
    if [[ "$VERSION" == "latest" ]]; then
      MANIFEST_URL="https://github.com/${REPO}/releases/latest/download/manifest.json"
    else
      MANIFEST_URL="https://github.com/${REPO}/releases/download/${VERSION}/manifest.json"
    fi
  fi

  local tmpdir
  tmpdir="$(mktemp -d)"
  trap 'rm -rf "$tmpdir"' EXIT

  echo "==> Fetching release manifest: $MANIFEST_URL"
  curl -fsSL "$MANIFEST_URL" -o "$tmpdir/manifest.json"

  local tag
  tag="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("tag","unknown"))' "$tmpdir/manifest.json")"
  echo "==> Target release: $tag (arch=$arch, component=$COMPONENT)"

  local srv_url="" srv_sha="" srv_name=""
  local web_url="" web_sha="" web_name=""

  if want_server; then
    mapfile -t srv_info < <(resolve_artifact_from_manifest "$tmpdir/manifest.json" "server" "$arch")
    srv_url="${srv_info[0]}"
    srv_sha="${srv_info[1]}"
    srv_name="${srv_info[2]}"
  fi
  if want_web; then
    mapfile -t web_info < <(resolve_artifact_from_manifest "$tmpdir/manifest.json" "web_host" "$arch")
    web_url="${web_info[0]}"
    web_sha="${web_info[1]}"
    web_name="${web_info[2]}"
  fi

  if [[ "$DRY_RUN" -eq 1 ]]; then
    want_server && echo "[dry-run] Would install $srv_name ($srv_sha) -> $BIN_DIR/odot-server"
    want_web && echo "[dry-run] Would install $web_name ($web_sha) -> $BIN_DIR/odot-web-host & $WEB_DIST_DIR"
    exit 0
  fi

  local server_backed_up=0
  local web_bin_backed_up=0
  local web_dist_backed_up=0

  rollback() {
    echo "==> Health check failed! Rolling back previous installation..." >&2
    if [[ "$server_backed_up" -eq 1 && -f "$BIN_DIR/odot-server.bak" ]]; then
      $SUDO mv -f "$BIN_DIR/odot-server.bak" "$BIN_DIR/odot-server"
    fi
    if [[ "$web_bin_backed_up" -eq 1 && -f "$BIN_DIR/odot-web-host.bak" ]]; then
      $SUDO mv -f "$BIN_DIR/odot-web-host.bak" "$BIN_DIR/odot-web-host"
    fi
    if [[ "$web_dist_backed_up" -eq 1 && -d "${WEB_DIST_DIR}.bak" ]]; then
      $SUDO rm -rf "$WEB_DIST_DIR"
      $SUDO mv -f "${WEB_DIST_DIR}.bak" "$WEB_DIST_DIR"
    fi
    local svcs=()
    want_server && svcs+=("$SERVER_SERVICE")
    want_web && svcs+=("$WEB_SERVICE")
    $SUDO systemctl restart "${svcs[@]}" || true
    echo "==> Rollback completed. Check logs with: journalctl -u $SERVER_SERVICE -u $WEB_SERVICE -n 50" >&2
    exit 1
  }

  if want_server; then
    echo "==> Downloading & verifying $srv_name..."
    curl -fsSL "$srv_url" -o "$tmpdir/$srv_name"
    echo "$srv_sha  $tmpdir/$srv_name" | sha256sum -c -
    mkdir -p "$tmpdir/srv"
    tar -xzf "$tmpdir/$srv_name" -C "$tmpdir/srv"
    if [[ -f "$BIN_DIR/odot-server" ]]; then
      $SUDO cp -a "$BIN_DIR/odot-server" "$BIN_DIR/odot-server.bak"
      server_backed_up=1
    fi
    $SUDO install -m 0755 "$tmpdir/srv/odot-server" "$BIN_DIR/odot-server.new"
    $SUDO mv -f "$BIN_DIR/odot-server.new" "$BIN_DIR/odot-server"
  fi

  if want_web; then
    echo "==> Downloading & verifying $web_name..."
    curl -fsSL "$web_url" -o "$tmpdir/$web_name"
    echo "$web_sha  $tmpdir/$web_name" | sha256sum -c -
    mkdir -p "$tmpdir/web"
    tar -xzf "$tmpdir/$web_name" -C "$tmpdir/web"
    if [[ -f "$BIN_DIR/odot-web-host" ]]; then
      $SUDO cp -a "$BIN_DIR/odot-web-host" "$BIN_DIR/odot-web-host.bak"
      web_bin_backed_up=1
    fi
    $SUDO install -m 0755 "$tmpdir/web/odot-web-host" "$BIN_DIR/odot-web-host.new"
    $SUDO mv -f "$BIN_DIR/odot-web-host.new" "$BIN_DIR/odot-web-host"

    if [[ -d "$tmpdir/web/dist" ]]; then
      $SUDO rm -rf "${WEB_DIST_DIR}.bak" "${WEB_DIST_DIR}.new"
      $SUDO mkdir -p "$(dirname "$WEB_DIST_DIR")"
      $SUDO cp -a "$tmpdir/web/dist" "${WEB_DIST_DIR}.new"
      if [[ -d "$WEB_DIST_DIR" ]]; then
        $SUDO mv -f "$WEB_DIST_DIR" "${WEB_DIST_DIR}.bak"
        web_dist_backed_up=1
      fi
      $SUDO mv -f "${WEB_DIST_DIR}.new" "$WEB_DIST_DIR"
    fi
  fi

  local svcs=()
  want_server && svcs+=("$SERVER_SERVICE")
  want_web && svcs+=("$WEB_SERVICE")
  echo "==> Restarting systemd services: ${svcs[*]}..."
  $SUDO systemctl restart "${svcs[@]}"

  if want_server && ! wait_health "$SERVER_HEALTH_URL" "$SERVER_SERVICE"; then
    rollback
  fi
  if want_web && ! wait_health "$WEB_HEALTH_URL" "$WEB_SERVICE"; then
    rollback
  fi

  echo "Update to $tag complete! Services are healthy."
}

if [[ "$FROM_SOURCE" -eq 1 ]]; then
  run_from_source
else
  run_from_release
fi
