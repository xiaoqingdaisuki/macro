# Run with PowerShell 7 on Windows x64. Each variant has its own Cargo tree.
[CmdletBinding()]
param(
    [ValidateSet('hid', 'no-driver', 'both')]
    [string]$Variant = 'both',
    [string]$OutputDir = (Join-Path $PSScriptRoot '..\dist')
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Push-Location $root
try {
    $dist = [IO.Directory]::CreateDirectory($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDir)).FullName
    $build = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    foreach ($name in 'no-driver', 'hid') {
        if ($Variant -ne 'both' -and $Variant -ne $name) { continue }
        $target = Join-Path $build "package-$name"
        $options = @('--locked', '--no-default-features', '--target-dir', $target)
        if ($name -eq 'hid') { $options += @('--features', 'hid') }
        cargo test @options
        if ($LASTEXITCODE) { throw "Tests failed for $name" }
        cargo build @options --release
        if ($LASTEXITCODE) { throw "Build failed for $name" }

        $exe = if ($name -eq 'hid') { '老情按键.exe' } else { '老情按键·无驱动版.exe' }
        $file = Join-Path $dist $exe
        Copy-Item -LiteralPath (Join-Path $target 'release\老情按键.exe') -Destination $file -Force
        $archive = [IO.Path]::ChangeExtension($file, ".zip")
        $stream = [IO.File]::Create($archive)
        try {
            $zip = [IO.Compression.ZipArchive]::new($stream, [IO.Compression.ZipArchiveMode]::Create)
            try {
                $null = [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $file, $exe)
            } finally {
                $zip.Dispose()
            }
        } finally {
            $stream.Dispose()
        }
        Get-FileHash -Algorithm SHA256 -LiteralPath $file, $archive
    }
} finally {
    Pop-Location
}
