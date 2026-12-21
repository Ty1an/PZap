# Build a portable release without embedding this machine's Windows profile path.
$ErrorActionPreference = 'Stop'
$priorFlags = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location $PSScriptRoot
try {
    $profilePath = [Environment]::GetFolderPath('UserProfile')
    if (!$profilePath) { throw 'Could not locate the Windows profile.' }
    $flags = @("--remap-path-prefix=$PSScriptRoot=/source", "--remap-path-prefix=$profilePath=/build")
    if ($priorFlags) { $flags = @($priorFlags) + $flags }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    cargo build --release --locked
    if ($LASTEXITCODE) { throw 'Release build failed.' }

    $file = Get-Item -LiteralPath '.\target\release\pzap.exe'
    $bytes = [IO.File]::ReadAllBytes($file.FullName)
    foreach ($text in @(
        [Text.Encoding]::UTF8.GetString($bytes)
        [Text.Encoding]::Unicode.GetString($bytes)
        [Text.Encoding]::Unicode.GetString($bytes, 1, $bytes.Length - 1)
    )) {
        if ($text -match '(?i)[a-z]:[\\/]Users[\\/]' -or
            $text.IndexOf($profilePath, [StringComparison]::OrdinalIgnoreCase) -ge 0 -or
            $text.IndexOf($PSScriptRoot, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
            throw 'Local path found in the executable. Do not publish this build.'
        }
    }
    Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $priorFlags
    Pop-Location
}
