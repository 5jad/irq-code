# Installs irq.exe from a GitHub release, after checking its SHA-256 against the
# release's SHA256SUMS:
#
#   irm https://raw.githubusercontent.com/5jad/irq-code/main/install.ps1 | iex
#
# $env:IRQ_VERSION      a release tag (default: the latest final release)
# $env:IRQ_INSTALL_DIR  where irq.exe goes (default: %USERPROFILE%\.irq\bin)
# $env:IRQ_BASE_URL     where the release files are (for mirrors and tests)
$ErrorActionPreference = 'Stop'

$repo = '5jad/irq-code'
$version = if ($env:IRQ_VERSION) { $env:IRQ_VERSION } else { 'latest' }
$dir = if ($env:IRQ_INSTALL_DIR) { $env:IRQ_INSTALL_DIR } else { Join-Path $HOME '.irq\bin' }
if ($env:IRQ_BASE_URL) {
    $base = $env:IRQ_BASE_URL
} elseif ($version -eq 'latest') {
    $base = "https://github.com/$repo/releases/latest/download"
} else {
    $base = "https://github.com/$repo/releases/download/$version"
}
if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
    throw "irq install: no release binary for $($env:PROCESSOR_ARCHITECTURE); build from source: cargo install --path crates/irq-cli"
}
$name = 'irq-windows-x86_64.exe'

$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("irq-install-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    Write-Host "irq install: downloading $name ($version)"
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    $exe = Join-Path $tmp 'irq.exe'
    $sums = Join-Path $tmp 'SHA256SUMS'
    Invoke-WebRequest -UseBasicParsing -Uri "$base/$name" -OutFile $exe
    Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA256SUMS" -OutFile $sums

    $expected = $null
    foreach ($line in Get-Content $sums) {
        $parts = $line -split '\s+', 2
        if ($parts.Count -eq 2 -and $parts[1].TrimStart('*') -eq $name) { $expected = $parts[0].ToLower() }
    }
    if (-not $expected) { throw "irq install: SHA256SUMS has no line for $name" }
    $actual = (Get-FileHash -Algorithm SHA256 $exe).Hash.ToLower()
    if ($actual -ne $expected) {
        throw "irq install: checksum mismatch for ${name}: expected $expected, got $actual; nothing was installed"
    }
    & $exe --version | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'irq install: the downloaded irq.exe does not run on this machine' }

    New-Item -ItemType Directory -Force -Path $dir | Out-Null
    Move-Item -Force $exe (Join-Path $dir 'irq.exe')
    $installed = & (Join-Path $dir 'irq.exe') --version
    Write-Host "irq install: $installed is in $dir"
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (-not ($userPath -split ';' | Where-Object { $_ -eq $dir })) {
        [Environment]::SetEnvironmentVariable('Path', "$dir;$userPath", 'User')
        Write-Host "irq install: added $dir to your PATH (open a new terminal)"
    }
} finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
