#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
FAILED=0

check_forbidden() {
  local label="$1"
  local pattern="$2"
  shift 2
  local files=("$@")
  for f in "${files[@]}"; do
    [ -f "$f" ] || continue
    if grep -E "$pattern" "$f" >/dev/null 2>&1; then
      echo "ERROR [$label]: forbidden match found in $f"
      grep -En "$pattern" "$f"
      FAILED=1
    fi
  done
}

# 1. apps/server must not reference web, desktop, crates/client, crates/client-core, or crates/ui
if [ -d "$ROOT_DIR/apps/server" ]; then
  mapfile -t SERVER_TOMLS < <(find "$ROOT_DIR/apps/server" -name Cargo.toml -not -path "*/target/*")
  check_forbidden "server" "apps/(web|desktop|win)|crates/(client|client-core|ui)|^[[:space:]]*(client|client-core|ui)[[:space:]]*=" "${SERVER_TOMLS[@]}"
fi

# 2. apps/web must not reference apps/server or apps/desktop
if [ -d "$ROOT_DIR/apps/web" ]; then
  mapfile -t WEB_TOMLS < <(find "$ROOT_DIR/apps/web" -name Cargo.toml -not -path "*/target/*")
  check_forbidden "web" "apps/(server|desktop|win)" "${WEB_TOMLS[@]}"
fi

# 3. apps/desktop must not reference apps/server or apps/web
if [ -d "$ROOT_DIR/apps/desktop" ]; then
  mapfile -t DESKTOP_TOMLS < <(find "$ROOT_DIR/apps/desktop" -name Cargo.toml -not -path "*/target/*")
  check_forbidden "desktop" "apps/(server|web)" "${DESKTOP_TOMLS[@]}"
fi

# 4. crates/ must not reference any app; protocol & quickadd must stay lightweight
if [ -d "$ROOT_DIR/crates" ]; then
  mapfile -t CRATE_TOMLS < <(find "$ROOT_DIR/crates" -name Cargo.toml -not -path "*/target/*")
  check_forbidden "crates" "apps/(server|web|desktop|win)" "${CRATE_TOMLS[@]}"

  check_forbidden "crates-lightweight" "\b(regex|tokio|sqlx)\b" \
    "$ROOT_DIR/crates/protocol/Cargo.toml" \
    "$ROOT_DIR/crates/quickadd/Cargo.toml" \
    "$ROOT_DIR/crates/client-core/Cargo.toml"

  check_forbidden "client-core-pure" "\b(leptos|tauri|web-sys|web_sys|reqwest|rusqlite|keyring|gloo-net|gloo_net)\b" \
    "$ROOT_DIR/crates/client-core/Cargo.toml"
fi

# 5. Architectural layer boundary checks (no contract penetration)
if [ -d "$ROOT_DIR/apps/web/app/src/pages" ]; then
  mapfile -t WEB_PAGES < <(find "$ROOT_DIR/apps/web/app/src/pages" -name "*.rs")
  check_forbidden "web-pages-boundary" "(^|[^a-zA-Z0-9_])(use client\b|client::)|\.client\(|HttpBackend|web_sys::TouchEvent|scroll_top|jiff::|save_snapshot|local_storage|session_storage|<svg" "${WEB_PAGES[@]}"
  for f in "${WEB_PAGES[@]}"; do
    lines=$(wc -l < "$f")
    if [ "$lines" -gt 250 ]; then
      echo "ERROR [web-pages-size]: $f has $lines lines (limit 250)"
      FAILED=1
    fi
  done
fi

if [ -f "$ROOT_DIR/apps/web/app/src/backend.rs" ]; then
  check_forbidden "web-backend-boundary" "pub(\(crate\))? fn client\(" "$ROOT_DIR/apps/web/app/src/backend.rs"
fi

if [ -d "$ROOT_DIR/apps/web/app/src/services" ]; then
  mapfile -t WEB_SERVICES < <(find "$ROOT_DIR/apps/web/app/src/services" -name "*.rs")
  check_forbidden "web-services-boundary" "(^|[^a-zA-Z0-9_])(use client\b|client::)|ClientError" "${WEB_SERVICES[@]}"
fi

if [ -d "$ROOT_DIR/apps/server/src/store" ]; then
  mapfile -t SERVER_STORE < <(find "$ROOT_DIR/apps/server/src/store" -name "*.rs")
  check_forbidden "server-store-boundary" "SecretBox|redact_secret|build_notification_text|next_allowed_delivery_time|validate_" "${SERVER_STORE[@]}"
fi

if [ -d "$ROOT_DIR/apps/server/src/api" ]; then
  mapfile -t SERVER_API < <(find "$ROOT_DIR/apps/server/src/api" -name "*.rs")
  check_forbidden "server-api-boundary" "hub\.publish|scheduler_wake|list_all_items|filter_view|SqliteStore" "${SERVER_API[@]}"
fi

for dir in service scheduler notify; do
  if [ -d "$ROOT_DIR/apps/server/src/$dir" ]; then
    mapfile -t SRV_FILES < <(find "$ROOT_DIR/apps/server/src/$dir" -name "*.rs")
    check_forbidden "server-${dir}-boundary" "SqliteStore" "${SRV_FILES[@]}"
  fi
done

# 6. apps/desktop layer boundary checks
if [ -f "$ROOT_DIR/apps/desktop/ipc-types/Cargo.toml" ]; then
  check_forbidden "desktop-ipc-types-pure" "crates/client([\"']|$)|^[[:space:]]*client[[:space:]]*=|\b(tauri|windows|windows-sys|gtk|notify-rust|notify_rust|libc|reqwest|rusqlite|keyring|leptos|web-sys|web_sys)\b" \
    "$ROOT_DIR/apps/desktop/ipc-types/Cargo.toml"
fi

if [ -f "$ROOT_DIR/apps/desktop/ui/Cargo.toml" ]; then
  check_forbidden "desktop-ui-deps" "crates/client([\"']|$)|^[[:space:]]*client[[:space:]]*=|\b(reqwest|rusqlite|keyring|tauri|gtk|notify-rust|notify_rust)\b" \
    "$ROOT_DIR/apps/desktop/ui/Cargo.toml"
fi

check_forbidden "desktop-pure-logic" "tauri::|windows::|winapi::|gtk::|notify_rust::|libc::|reqwest::|rusqlite::|keyring::" \
  "$ROOT_DIR/apps/desktop/src-tauri/src/island/state_machine.rs" \
  "$ROOT_DIR/apps/desktop/src-tauri/src/island/geometry.rs" \
  "$ROOT_DIR/crates/client-core/src/history.rs" \
  "$ROOT_DIR/apps/desktop/ui/src/keymap.rs"

if [ -d "$ROOT_DIR/apps/desktop/ui/src/views" ]; then
  mapfile -t DESKTOP_VIEWS < <(find "$ROOT_DIR/apps/desktop/ui/src/views" -name "*.rs")
  check_forbidden "desktop-views-boundary" "(^|[^a-zA-Z0-9_])(use client\b|client::)|reqwest::|local_storage|session_storage|<svg" "${DESKTOP_VIEWS[@]}"
  for f in "${DESKTOP_VIEWS[@]}"; do
    lines=$(wc -l < "$f")
    if [ "$lines" -gt 250 ]; then
      echo "ERROR [desktop-views-size]: $f has $lines lines (limit 250)"
      FAILED=1
    fi
  done
fi

if [ -d "$ROOT_DIR/apps/desktop/src-tauri/src/core" ]; then
  mapfile -t DESKTOP_CORE < <(find "$ROOT_DIR/apps/desktop/src-tauri/src/core" -name "*.rs")
  check_forbidden "desktop-core-boundary" "tauri::|tauri_plugin_|windows_sys::|gtk::|notify_rust::" "${DESKTOP_CORE[@]}"
fi

if [ -d "$ROOT_DIR/apps/desktop/src-tauri/src/commands" ]; then
  mapfile -t DESKTOP_CMDS < <(find "$ROOT_DIR/apps/desktop/src-tauri/src/commands" -name "*.rs")
  check_forbidden "desktop-commands-boundary" "rusqlite::|keyring::|reqwest::|(^|[^a-zA-Z0-9_])(use client\b|client::)" "${DESKTOP_CMDS[@]}"
fi

if [ "$FAILED" -ne 0 ]; then
  echo "Decoupling check FAILED."
  exit 1
fi

echo "Decoupling check PASSED."
