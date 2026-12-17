# Sign a separate release copy with a trusted CurrentUser code-signing certificate.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{40}$')][string]$Thumbprint,
    [Parameter(Mandatory)][uri]$TimestampUrl
)
$ErrorActionPreference = 'Stop'
if ($TimestampUrl.Scheme -ne 'https') { throw 'Use an HTTPS RFC 3161 timestamp service.' }
$cert = Get-ChildItem Cert:\CurrentUser\My -CodeSigningCert |
    Where-Object { $_.Thumbprint -eq $Thumbprint -and $_.HasPrivateKey }
if (!$cert -or !$cert.Verify() -or $cert.Subject -eq $cert.Issuer) {
    throw 'A trusted, valid code-signing certificate and its private key are required.'
}
$tool = (Get-Command signtool.exe -CommandType Application).Source
$dist = Join-Path $PSScriptRoot '..\dist'
$source = Join-Path $dist '老情按键.exe'
$output = Join-Path $dist 'LaoQingAnJian-signed.exe'
if (Test-Path -LiteralPath $output) { throw 'Signed output already exists.' }
$temp = Join-Path $dist ("sign-" + [guid]::NewGuid() + ".exe")
try {
    Copy-Item -LiteralPath $source -Destination $temp
    & $tool sign /sha1 $Thumbprint /fd SHA256 /tr $TimestampUrl.AbsoluteUri /td SHA256 $temp
    if ($LASTEXITCODE) { throw 'Signing failed.' }
    & $tool verify /pa /all /tw $temp
    if ($LASTEXITCODE) { throw 'Signature or timestamp verification failed.' }
    $signature = Get-AuthenticodeSignature -LiteralPath $temp
    if ($signature.Status -ne 'Valid' -or !$signature.TimeStamperCertificate -or
        $signature.SignerCertificate.Thumbprint -ne $Thumbprint) {
        throw 'Unexpected publisher or missing timestamp.'
    }
    Move-Item -LiteralPath $temp -Destination $output
    Get-FileHash -LiteralPath $output -Algorithm SHA256
} finally {
    if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp }
}
