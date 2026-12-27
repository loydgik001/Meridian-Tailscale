$ErrorActionPreference = 'Stop'
Push-Location $PSScriptRoot
$previous = @{}
try {
    $scratch = (New-Item -ItemType Directory -Force .temp).FullName
    $settings = @{
        TEMP = $scratch
        TMP = $scratch
        GOPROXY = 'https://proxy.golang.org'
        GONOPROXY = 'none'
        CGO_ENABLED = '0'
    }
    foreach ($key in $settings.Keys) {
        $previous[$key] = [Environment]::GetEnvironmentVariable($key)
        [Environment]::SetEnvironmentVariable($key, $settings[$key])
    }
    cargo build --locked --release --target-dir target
    if ($LASTEXITCODE) { throw 'Rust plugin build failed' }
    $sdk = (Resolve-Path -LiteralPath '../Meridian/crates/sdk').Path
    cargo build --locked --release --target-dir (Join-Path $PSScriptRoot 'target') --manifest-path (Join-Path $sdk 'Cargo.toml') --features lan --bin lan_adapter
    if ($LASTEXITCODE) { throw 'Virtual LAN adapter build failed' }
    go build -mod=readonly -tags 'ts_omit_logtail,ts_omit_dns' -trimpath -ldflags '-s -w' -o target/release/meridian_tsnet.exe .
    if ($LASTEXITCODE) { throw 'Embedded tsnet build failed' }
    $module = go list -m -f '{{.Dir}}' tailscale.com
    if ($LASTEXITCODE) { throw 'Cannot locate the Tailscale license' }
    $destination = 'dist/tailscale'
    New-Item -ItemType Directory -Force "$destination/lang" | Out-Null
    Copy-Item -LiteralPath 'LICENSE' -Destination "$destination/LICENSE-Meridian.txt" -Force
    Copy-Item -LiteralPath 'THIRD-PARTY.txt', 'THIRD-PARTY-Rust.txt', 'THIRD-PARTY-Go.txt' -Destination $destination -Force
    Copy-Item -LiteralPath 'plugin.toml', 'icon.png', 'target/release/meridian_tailscale.exe', 'target/release/meridian_tsnet.exe' -Destination $destination -Force
    Copy-Item -LiteralPath 'target/release/lan_adapter.exe', (Join-Path $sdk 'wintun/wintun.dll'), (Join-Path $sdk 'wintun/LICENSE.txt') -Destination $destination -Force
    Copy-Item -LiteralPath 'lang/en.toml', 'lang/zh.toml' -Destination "$destination/lang" -Force
    Copy-Item -LiteralPath (Join-Path $module 'LICENSE') -Destination "$destination/LICENSE-Tailscale.txt" -Force
    $archivePath = 'dist/Meridian-Tailscale-windows-x64.zip'
    Compress-Archive -LiteralPath $destination -DestinationPath $archivePath -Force
    Write-Host (Resolve-Path $archivePath)
} finally {
    foreach ($key in $previous.Keys) {
        [Environment]::SetEnvironmentVariable($key, $previous[$key])
    }
    Pop-Location
}
