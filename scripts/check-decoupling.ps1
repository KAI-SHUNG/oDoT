$ErrorActionPreference = "Stop"

$RootDir = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
$script:Failed = $false

function Test-Forbidden {
    param(
        [string]$Label,
        [string]$Pattern,
        [string[]]$Files
    )
    foreach ($f in $Files) {
        if (-not (Test-Path -LiteralPath $f -PathType Leaf)) { continue }
        $hits = Select-String -LiteralPath $f -Pattern $Pattern
        if ($hits) {
            Write-Host "ERROR [$Label]: forbidden match found in $f"
            foreach ($h in $hits) {
                Write-Host "  L$($h.LineNumber): $($h.Line.Trim())"
            }
            $script:Failed = $true
        }
    }
}

function Get-NonTargetFiles {
    param([string]$BaseDir, [string]$Filter)
    if (-not (Test-Path $BaseDir)) { return @() }
    Get-ChildItem $BaseDir -Recurse -Filter $Filter |
        Where-Object { $_.FullName -notmatch '\\target\\' -and $_.FullName -notmatch '\\dist\\' } |
        ForEach-Object FullName
}

# 1. apps/server must not reference web, win, crates/client, crates/client-core, or crates/ui
$serverTomls = Get-NonTargetFiles (Join-Path $RootDir "apps\server") "Cargo.toml"
Test-Forbidden "server" "apps/(web|win)|crates/(client|client-core|ui)|^\s*(client|client-core|ui)\s*=" $serverTomls

# 2. apps/web must not reference apps/server or apps/win
$webTomls = Get-NonTargetFiles (Join-Path $RootDir "apps\web") "Cargo.toml"
Test-Forbidden "web" "apps/(server|win)" $webTomls

# 3. apps/win must not reference apps/server or apps/web
$winTomls = Get-NonTargetFiles (Join-Path $RootDir "apps\win") "Cargo.toml"
Test-Forbidden "win" "apps/(server|web)" $winTomls

# 4. crates/ must not reference any app; protocol & quickadd must stay lightweight
$crateTomls = Get-NonTargetFiles (Join-Path $RootDir "crates") "Cargo.toml"
Test-Forbidden "crates" "apps/(server|web|win)" $crateTomls
Test-Forbidden "crates-lightweight" "\b(regex|tokio|sqlx)\b" @(
    (Join-Path $RootDir "crates\protocol\Cargo.toml"),
    (Join-Path $RootDir "crates\quickadd\Cargo.toml"),
    (Join-Path $RootDir "crates\client-core\Cargo.toml")
)
Test-Forbidden "client-core-pure" "\b(leptos|tauri|web-sys|web_sys|reqwest|rusqlite|keyring|gloo-net|gloo_net)\b" @(
    (Join-Path $RootDir "crates\client-core\Cargo.toml")
)

# 5. Architectural layer boundary checks
$webPagesDir = Join-Path $RootDir "apps\web\app\src\pages"
if (Test-Path $webPagesDir) {
    $pages = Get-ChildItem $webPagesDir -Recurse -Filter "*.rs" | ForEach-Object FullName
    Test-Forbidden "web-pages-boundary" "(^|[^a-zA-Z0-9_])(use client\b|client::)|\.client\(|HttpBackend|web_sys::TouchEvent|scroll_top|jiff::|save_snapshot|local_storage|session_storage|<svg" $pages
    foreach ($p in $pages) {
        $lineCount = (Get-Content -LiteralPath $p).Count
        if ($lineCount -gt 250) {
            Write-Host "ERROR [web-pages-size]: $p has $lineCount lines (limit 250)"
            $script:Failed = $true
        }
    }
}

$webBackend = Join-Path $RootDir "apps\web\app\src\backend.rs"
if (Test-Path $webBackend) {
    Test-Forbidden "web-backend-boundary" "pub(\(crate\))? fn client\(" @($webBackend)
}

$webServicesDir = Join-Path $RootDir "apps\web\app\src\services"
if (Test-Path $webServicesDir) {
    $svcs = Get-ChildItem $webServicesDir -Recurse -Filter "*.rs" | ForEach-Object FullName
    Test-Forbidden "web-services-boundary" "(^|[^a-zA-Z0-9_])(use client\b|client::)|ClientError" $svcs
}

$serverStoreDir = Join-Path $RootDir "apps\server\src\store"
if (Test-Path $serverStoreDir) {
    $storeFiles = Get-ChildItem $serverStoreDir -Recurse -Filter "*.rs" | ForEach-Object FullName
    Test-Forbidden "server-store-boundary" "SecretBox|redact_secret|build_notification_text|next_allowed_delivery_time|validate_" $storeFiles
}

$serverApiDir = Join-Path $RootDir "apps\server\src\api"
if (Test-Path $serverApiDir) {
    $apiFiles = Get-ChildItem $serverApiDir -Recurse -Filter "*.rs" | ForEach-Object FullName
    Test-Forbidden "server-api-boundary" "hub\.publish|scheduler_wake|list_all_items|filter_view|SqliteStore" $apiFiles
}

foreach ($sub in @("service", "scheduler", "notify")) {
    $dir = Join-Path $RootDir "apps\server\src\$sub"
    if (Test-Path $dir) {
        $files = Get-ChildItem $dir -Recurse -Filter "*.rs" | ForEach-Object FullName
        Test-Forbidden "server-$sub-boundary" "SqliteStore" $files
    }
}

# 6. apps/win layer boundary checks
$winIpcTypesToml = Join-Path $RootDir "apps\win\ipc-types\Cargo.toml"
if (Test-Path $winIpcTypesToml) {
    Test-Forbidden "win-ipc-types-pure" "crates/client([`"']|$)|^\s*client\s*=|\b(tauri|windows|windows-sys|reqwest|rusqlite|keyring|leptos|web-sys|web_sys)\b" @($winIpcTypesToml)
}

$winUiToml = Join-Path $RootDir "apps\win\ui\Cargo.toml"
if (Test-Path $winUiToml) {
    Test-Forbidden "win-ui-deps" "crates/client([`"']|$)|^\s*client\s*=|\b(reqwest|rusqlite|keyring|tauri)\b" @($winUiToml)
}

$winPureFiles = @(
    (Join-Path $RootDir "apps\win\src-tauri\src\island\state_machine.rs"),
    (Join-Path $RootDir "apps\win\src-tauri\src\island\geometry.rs"),
    (Join-Path $RootDir "crates\client-core\src\history.rs"),
    (Join-Path $RootDir "apps\win\ui\src\keymap.rs")
)
Test-Forbidden "win-pure-logic" "tauri::|windows::|winapi::|reqwest::|rusqlite::|keyring::" $winPureFiles

$winViewsDir = Join-Path $RootDir "apps\win\ui\src\views"
if (Test-Path $winViewsDir) {
    $views = Get-ChildItem $winViewsDir -Recurse -Filter "*.rs" | ForEach-Object FullName
    Test-Forbidden "win-views-boundary" "(^|[^a-zA-Z0-9_])(use client\b|client::)|reqwest::|local_storage|session_storage|<svg" $views
    foreach ($v in $views) {
        $lineCount = (Get-Content -LiteralPath $v).Count
        if ($lineCount -gt 250) {
            Write-Host "ERROR [win-views-size]: $v has $lineCount lines (limit 250)"
            $script:Failed = $true
        }
    }
}

$winCoreDir = Join-Path $RootDir "apps\win\src-tauri\src\core"
if (Test-Path $winCoreDir) {
    $coreFiles = Get-ChildItem $winCoreDir -Recurse -Filter "*.rs" | ForEach-Object FullName
    Test-Forbidden "win-core-boundary" "tauri::|tauri_plugin_" $coreFiles
}

$winCommandsDir = Join-Path $RootDir "apps\win\src-tauri\src\commands"
if (Test-Path $winCommandsDir) {
    $cmdFiles = Get-ChildItem $winCommandsDir -Recurse -Filter "*.rs" | ForEach-Object FullName
    Test-Forbidden "win-commands-boundary" "rusqlite::|keyring::|reqwest::|(^|[^a-zA-Z0-9_])(use client\b|client::)" $cmdFiles
}

if ($script:Failed) {
    Write-Host "Decoupling check FAILED."
    exit 1
}

Write-Host "Decoupling check PASSED."
