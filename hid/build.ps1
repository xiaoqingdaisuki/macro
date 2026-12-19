$ErrorActionPreference = 'Stop'
$out = $env:OUT_DIR
if (-not $out) { throw 'Run this build through Cargo.' }
if (-not (Get-Command dotnet -ErrorAction SilentlyContinue)) {
    throw 'Building the self-contained HIDMaestro bridge requires the .NET 10 SDK. End users do not need .NET.'
}
$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'
$env:DOTNET_NOLOGO = '1'
Add-Type -AssemblyName System.IO.Compression.FileSystem

# Build-time only. The application never downloads or executes a remote installer.
$release = 'HIDMaestro-v2.4.2.zip'
$archive = $env:HIDMAESTRO_ARCHIVE
if (-not $archive) {
    $archive = Join-Path $out $release
    if (-not (Test-Path -LiteralPath $archive)) {
        $url = "https://github.com/hifihedgehog/HIDMaestro/releases/download/v2.4.2/$release"
        curl.exe --fail --location --silent --show-error --retry 3 --remove-on-error $url -o $archive
        if ($LASTEXITCODE -ne 0) { throw "Cannot download $release" }
    }
}
$digest = '3ad70c8e93a8984eb340faab3cbc72549432971cb8677b9c5eae5faa51a15f36'
$stream = [IO.File]::OpenRead($archive)
try {
    $hash = [Security.Cryptography.SHA256]::Create()
    $actual = [BitConverter]::ToString($hash.ComputeHash($stream)).Replace('-', '')
    $hash.Dispose()
    if ($actual -ne $digest) { throw "SHA-256 mismatch for $release" }
    $stream.Position = 0
    Add-Type -AssemblyName System.IO.Compression
    $zip = [IO.Compression.ZipArchive]::new($stream)
    try {
        foreach ($entry in 'HIDMaestro.Core.dll', 'LICENSE', 'THIRD-PARTY-NOTICES.txt') {
            [IO.Compression.ZipFileExtensions]::ExtractToFile($zip.GetEntry($entry), (Join-Path $out $entry), $true)
        }
    } finally {
        $zip.Dispose()
    }
} finally {
    $stream.Dispose()
}

# Build only custom keyboard/mouse descriptors. Keep the entire x64 UMDF
# deployment set and its notices, never the unrelated device catalog.
$sdk = [Reflection.Assembly]::ReflectionOnlyLoadFrom("$out\HIDMaestro.Core.dll")
$remove = foreach ($name in $sdk.GetManifestResourceNames()) {
    if ($name -match '^HIDMaestro\.(Profiles|Usbip|Native\.arm64|VR)\.') {
        '<resource name="' + [Security.SecurityElement]::Escape($name) + '" action="remove" />'
    }
}
@('<linker><assembly fullname="HIDMaestro.Core">', $remove, '</assembly></linker>') |
    Set-Content -LiteralPath "$out\resources.xml" -Encoding UTF8
dotnet publish "$PSScriptRoot\Macro.Hid.csproj" -c Release --artifacts-path "$out\artifacts" -p:MaestroDir="$out" -o "$out\publish" --nologo
if ($LASTEXITCODE -ne 0) { throw 'Publishing Macro.Hid failed. Install the .NET 10 SDK on the build machine.' }
