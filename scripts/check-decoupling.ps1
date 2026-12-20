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

# 1. DoToDo-server must not reference web, win, dotodo-client, or dotodo-ui
$serverDir = Join-Path $RootDir "DoToDo-server"
if (Test-Path $serverDir) {
    $tomls = Get-ChildItem $serverDir -Recurse -Filter "Cargo.toml" | ForEach-Object FullName
    Test-Forbidden "server" "DoToDo-web|DoToDo-win|dotodo-client|dotodo-ui" $tomls
}

# 2. DoToDo-web must not reference server or win
$webDir = Join-Path $RootDir "DoToDo-web"
if (Test-Path $webDir) {
    $tomls = Get-ChildItem $webDir -Recurse -Filter "Cargo.toml" | ForEach-Object FullName
    Test-Forbidden "web" "DoToDo-server|DoToDo-win" $tomls
}

# 3. DoToDo-win must not reference server or web
$winDir = Join-Path $RootDir "DoToDo-win"
if (Test-Path $winDir) {
    $tomls = Get-ChildItem $winDir -Recurse -Filter "Cargo.toml" | ForEach-Object FullName
    Test-Forbidden "win" "DoToDo-server|DoToDo-web" $tomls
}

# 4. DoToDo-shared must not reference any app crate; protocol & quickadd must stay lightweight
$sharedDir = Join-Path $RootDir "DoToDo-shared"
if (Test-Path $sharedDir) {
    $tomls = Get-ChildItem $sharedDir -Recurse -Filter "Cargo.toml" | ForEach-Object FullName
    Test-Forbidden "shared" "DoToDo-server|DoToDo-web|DoToDo-win" $tomls
    Test-Forbidden "shared-lightweight" "\b(regex|tokio|sqlx)\b" @(
        (Join-Path $sharedDir "crates\dotodo-protocol\Cargo.toml"),
        (Join-Path $sharedDir "crates\dotodo-quickadd\Cargo.toml")
    )
}

# 5. Architectural layer boundary checks
$webPagesDir = Join-Path $RootDir "DoToDo-web\app\src\pages"
if (Test-Path $webPagesDir) {
    $pages = Get-ChildItem $webPagesDir -Recurse -Filter "*.rs" | ForEach-Object FullName
    Test-Forbidden "web-pages-boundary" "dotodo_client|\.client\(|HttpBackend|web_sys::TouchEvent|scroll_top|jiff::|save_snapshot|local_storage|session_storage|<svg" $pages
    foreach ($p in $pages) {
        $lineCount = (Get-Content -LiteralPath $p).Count
        if ($lineCount -gt 250) {
            Write-Host "ERROR [web-pages-size]: $p has $lineCount lines (limit 250)"
            $script:Failed = $true
        }
    }
}

$webBackend = Join-Path $RootDir "DoToDo-web\app\src\backend.rs"
if (Test-Path $webBackend) {
    Test-Forbidden "web-backend-boundary" "pub(\(crate\))? fn client\(" @($webBackend)
}

$webServicesDir = Join-Path $RootDir "DoToDo-web\app\src\services"
if (Test-Path $webServicesDir) {
    $svcs = Get-ChildItem $webServicesDir -Recurse -Filter "*.rs" | ForEach-Object FullName
    Test-Forbidden "web-services-boundary" "dotodo_client|ClientError" $svcs
}

$serverStoreDir = Join-Path $RootDir "DoToDo-server\src\store"
if (Test-Path $serverStoreDir) {
    $storeFiles = Get-ChildItem $serverStoreDir -Recurse -Filter "*.rs" | ForEach-Object FullName
    Test-Forbidden "server-store-boundary" "SecretBox|redact_secret|build_notification_text|next_allowed_delivery_time|validate_" $storeFiles
}

$serverApiDir = Join-Path $RootDir "DoToDo-server\src\api"
if (Test-Path $serverApiDir) {
    $apiFiles = Get-ChildItem $serverApiDir -Recurse -Filter "*.rs" | ForEach-Object FullName
    Test-Forbidden "server-api-boundary" "hub\.publish|scheduler_wake|list_all_items|filter_view|SqliteStore" $apiFiles
}

foreach ($sub in @("service", "scheduler", "notify")) {
    $dir = Join-Path $RootDir "DoToDo-server\src\$sub"
    if (Test-Path $dir) {
        $files = Get-ChildItem $dir -Recurse -Filter "*.rs" | ForEach-Object FullName
        Test-Forbidden "server-$sub-boundary" "SqliteStore" $files
    }
}

# 6. DoToDo-win layer boundary checks
$winUiToml = Join-Path $RootDir "DoToDo-win\ui\Cargo.toml"
if (Test-Path $winUiToml) {
    Test-Forbidden "win-ui-deps" "\b(dotodo-client|reqwest|rusqlite|keyring|tauri)\b" @($winUiToml)
}

$winPureFiles = @(
    (Join-Path $RootDir "DoToDo-win\src-tauri\src\island\state_machine.rs"),
    (Join-Path $RootDir "DoToDo-win\src-tauri\src\island\geometry.rs"),
    (Join-Path $RootDir "DoToDo-win\src-tauri\src\core\history.rs"),
    (Join-Path $RootDir "DoToDo-win\ui\src\keymap.rs")
)
Test-Forbidden "win-pure-logic" "tauri::|windows::|winapi::|reqwest::|rusqlite::|keyring::" $winPureFiles

$winViewsDir = Join-Path $RootDir "DoToDo-win\ui\src\views"
if (Test-Path $winViewsDir) {
    $views = Get-ChildItem $winViewsDir -Recurse -Filter "*.rs" | ForEach-Object FullName
    Test-Forbidden "win-views-boundary" "dotodo_client|reqwest::|local_storage|session_storage|<svg" $views
    foreach ($v in $views) {
        $lineCount = (Get-Content -LiteralPath $v).Count
        if ($lineCount -gt 250) {
            Write-Host "ERROR [win-views-size]: $v has $lineCount lines (limit 250)"
            $script:Failed = $true
        }
    }
}

$winCoreDir = Join-Path $RootDir "DoToDo-win\src-tauri\src\core"
if (Test-Path $winCoreDir) {
    $coreFiles = Get-ChildItem $winCoreDir -Recurse -Filter "*.rs" | ForEach-Object FullName
    Test-Forbidden "win-core-boundary" "tauri::|tauri_plugin_" $coreFiles
}

$winCommandsDir = Join-Path $RootDir "DoToDo-win\src-tauri\src\commands"
if (Test-Path $winCommandsDir) {
    $cmdFiles = Get-ChildItem $winCommandsDir -Recurse -Filter "*.rs" | ForEach-Object FullName
    Test-Forbidden "win-commands-boundary" "rusqlite::|keyring::|reqwest::|dotodo_client::" $cmdFiles
}

if ($script:Failed) {
    Write-Host "Decoupling check FAILED."
    exit 1
}

Write-Host "Decoupling check PASSED."
