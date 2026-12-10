[CmdletBinding()]
param(
    [switch]$UseHostTarget,
    [string]$CertThumbprint,
    [string]$PfxPath,
    [SecureString]$PfxPassword,
    [string]$TimestampUrl = 'http://timestamp.digicert.com'
)

$ErrorActionPreference = 'Stop'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

function Find-SignTool {
    $cmd = Get-Command 'signtool.exe' -ErrorAction SilentlyContinue
    if ($cmd) {
        return $cmd.Source
    }
    $kitRoots = @(
        ${env:ProgramFiles(x86)},
        $env:ProgramFiles
    ) | Where-Object { $_ } | Select-Object -Unique
    $candidates = foreach ($root in $kitRoots) {
        $binRoot = Join-Path $root 'Windows Kits\10\bin'
        if (Test-Path -LiteralPath $binRoot) {
            Get-ChildItem -LiteralPath $binRoot -Directory -ErrorAction SilentlyContinue |
                Where-Object { $_.Name -match '^\d+\.\d+\.\d+\.\d+$' } |
                Sort-Object { [version]$_.Name } -Descending |
                ForEach-Object {
                    $exe = Join-Path $_.FullName 'x64\signtool.exe'
                    if (Test-Path -LiteralPath $exe -PathType Leaf) { $exe }
                }
            $fallback = Join-Path $binRoot 'x64\signtool.exe'
            if (Test-Path -LiteralPath $fallback -PathType Leaf) { $fallback }
        }
    }
    return ($candidates | Select-Object -First 1)
}

function Invoke-CodeSign {
    param(
        [Parameter(Mandatory)]
        [string]$FilePath,
        [string]$Description,
        [string]$CertThumbprint,
        [string]$PfxPath,
        [SecureString]$PfxPassword,
        [string]$TimestampUrl
    )

    if (!(Test-Path -LiteralPath $FilePath -PathType Leaf)) {
        throw "File to sign was not found: $FilePath"
    }

    $signTool = Find-SignTool
    if ($signTool) {
        $signArgs = [Collections.Generic.List[string]]::new()
        $signArgs.Add('sign')
        $signArgs.Add('/fd')
        $signArgs.Add('SHA256')
        if ($Description) {
            $signArgs.Add('/d')
            $signArgs.Add($Description)
        }
        if ($TimestampUrl) {
            $signArgs.Add('/tr')
            $signArgs.Add($TimestampUrl)
            $signArgs.Add('/td')
            $signArgs.Add('SHA256')
        }

        $bstr = [IntPtr]::Zero
        $plainPassword = $null
        try {
            if ($PfxPath) {
                $signArgs.Add('/f')
                $signArgs.Add($PfxPath)
                if ($PfxPassword -and $PfxPassword.Length -gt 0) {
                    $bstr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($PfxPassword)
                    $plainPassword = [Runtime.InteropServices.Marshal]::PtrToStringBSTR($bstr)
                    $signArgs.Add('/p')
                    $signArgs.Add($plainPassword)
                }
            } else {
                $signArgs.Add('/sha1')
                $signArgs.Add($CertThumbprint)
            }
            $signArgs.Add($FilePath)

            $argArray = $signArgs.ToArray()
            & $signTool @argArray
            if ($LASTEXITCODE) {
                throw "signtool.exe failed to sign '$FilePath' (exit code $LASTEXITCODE)."
            }
        } finally {
            $plainPassword = $null
            if ($bstr -ne [IntPtr]::Zero) {
                [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($bstr)
            }
        }
        return
    }

    $cert = $null
    $disposeCert = $false
    try {
        if ($PfxPath) {
            if ($PfxPassword) {
                $cert = [Security.Cryptography.X509Certificates.X509Certificate2]::new($PfxPath, $PfxPassword)
            } else {
                $cert = [Security.Cryptography.X509Certificates.X509Certificate2]::new($PfxPath)
            }
            $disposeCert = $true
        } else {
            foreach ($store in @('Cert:\CurrentUser\My', 'Cert:\LocalMachine\My')) {
                $cert = if ($CertThumbprint.Length -eq 40) {
                    Get-Item -LiteralPath "$store\$CertThumbprint" -ErrorAction SilentlyContinue
                } else {
                    Get-ChildItem -LiteralPath $store -ErrorAction SilentlyContinue |
                        Where-Object {
                            $_.GetCertHashString([Security.Cryptography.HashAlgorithmName]::SHA256) -ieq $CertThumbprint
                        } |
                        Select-Object -First 1
                }
                if ($cert) {
                    break
                }
            }
            if (!$cert) {
                throw "Certificate with thumbprint '$CertThumbprint' was not found in CurrentUser\My or LocalMachine\My."
            }
        }

        $authParams = @{
            FilePath      = $FilePath
            Certificate   = $cert
            HashAlgorithm = 'SHA256'
        }
        if ($TimestampUrl) {
            $authParams['TimestampServer'] = $TimestampUrl
        }
        $signature = Set-AuthenticodeSignature @authParams
        if ($signature.Status -ne 'Valid') {
            throw "Set-AuthenticodeSignature failed for '$FilePath': $($signature.Status) ($($signature.StatusMessage))"
        }
    } finally {
        if ($disposeCert -and $cert) {
            $cert.Dispose()
        }
    }
}

if ($CertThumbprint -and $PfxPath) {
    throw 'Specify either -CertThumbprint or -PfxPath, not both.'
}
if ($CertThumbprint) {
    $CertThumbprint = ($CertThumbprint -replace '[\s:]', '').ToUpperInvariant()
    if ($CertThumbprint -notmatch '^[0-9A-F]{40}([0-9A-F]{24})?$') {
        throw 'CertThumbprint must be a valid 40-character (SHA-1) or 64-character (SHA-256) hexadecimal thumbprint.'
    }
}
if ($PfxPath) {
    if (!(Test-Path -LiteralPath $PfxPath -PathType Leaf)) {
        throw "Signing certificate file not found: $PfxPath"
    }
    $PfxPath = (Resolve-Path -LiteralPath $PfxPath).Path
}
$shouldSign = [bool]($CertThumbprint -or $PfxPath)

$repo = Split-Path -Parent $PSScriptRoot
$platform = 'x86_64-pc-windows-msvc'
$wixVersion = '6.0.2'
$wixHash = '13CAED0AA86898C9952EB8BA82C6AC6B43D1575BB731AC848E5EDF5490A10428'
$wixDllHash = '94D6C7AE4683AF2F7218EA5F4175637B789DE9FC348270640B780F0170C18979'

Push-Location -LiteralPath $repo
try {
    $metadata = cargo metadata --format-version 1 --filter-platform $platform --locked
    if ($LASTEXITCODE) { throw 'Could not read Cargo metadata.' }
    $workspace = $metadata | ConvertFrom-Json
    $product = $workspace.packages | Where-Object name -eq 'rust-space'
    $slint = $workspace.packages | Where-Object name -eq 'slint'
    $target = $workspace.target_directory

    $rustHost = rustc --version --verbose | Where-Object { $_ -like 'host: *' }
    if ($LASTEXITCODE -or $rustHost -ne "host: $platform") {
        throw 'Use the x64 Windows MSVC Rust toolchain to build the MSI.'
    }
    $buildTarget = @()
    $releaseDirectory = 'release'
    if (!$UseHostTarget) {
        $buildTarget = @('--target', $platform)
        $releaseDirectory = "$platform/release"
    }
    cargo rustc --release --locked --jobs 4 @buildTarget -- -C target-feature=+crt-static
    if ($LASTEXITCODE) { throw 'Rust Space release build failed.' }

    $directory = (New-Item -ItemType Directory -Force -Path (Join-Path $target 'installer')).FullName
    $wixFolder = Join-Path $directory "wix-$wixVersion"
    $wix = Join-Path $wixFolder 'tools/net6.0/any/wix.dll'
    if (!(Test-Path -LiteralPath $wix -PathType Leaf)) {
        $packageName = "wix.$wixVersion.nupkg"
        $package = Join-Path $directory $packageName
        $packageUrl = "https://api.nuget.org/v3-flatcontainer/wix/$wixVersion/$packageName"
        Invoke-WebRequest -UseBasicParsing -Uri $packageUrl -OutFile $package
        if ((Get-FileHash -Algorithm SHA256 -LiteralPath $package).Hash -ne $wixHash) {
            Remove-Item -LiteralPath $package -Force -ErrorAction SilentlyContinue
            throw 'WiX toolset checksum does not match.'
        }
        if (Test-Path -LiteralPath $wixFolder) {
            Remove-Item -LiteralPath $wixFolder -Recurse -Force
        }
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [IO.Compression.ZipFile]::ExtractToDirectory($package, $wixFolder)
    }
    if (!(Test-Path -LiteralPath $wix -PathType Leaf) -or
        (Get-FileHash -Algorithm SHA256 -LiteralPath $wix).Hash -ne $wixDllHash) {
        throw "Cached WiX toolset binary checksum does not match: $wix"
    }

    # A Windows icon can store the existing square PNG in an ICO container.
    $logoPath = Join-Path $repo 'ui/assets/rust-space.png'
    $logo = [IO.File]::ReadAllBytes($logoPath)
    $pngSignature = [byte[]]@(0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A)
    $ihdrType = [byte[]]@(0x49, 0x48, 0x44, 0x52)
    if ($logo.Length -lt 24) {
        throw "Logo PNG is truncated or invalid: $logoPath"
    }
    for ($i = 0; $i -lt 8; $i++) {
        if ($logo[$i] -ne $pngSignature[$i]) {
            throw "Logo file does not have a valid PNG signature: $logoPath"
        }
    }
    for ($i = 0; $i -lt 4; $i++) {
        if ($logo[12 + $i] -ne $ihdrType[$i]) {
            throw "Logo PNG does not start with an IHDR chunk: $logoPath"
        }
    }
    [uint32]$logoWidth = ([uint32]$logo[16] -shl 24) -bor ([uint32]$logo[17] -shl 16) -bor ([uint32]$logo[18] -shl 8) -bor [uint32]$logo[19]
    [uint32]$logoHeight = ([uint32]$logo[20] -shl 24) -bor ([uint32]$logo[21] -shl 16) -bor ([uint32]$logo[22] -shl 8) -bor [uint32]$logo[23]
    if ($logoWidth -lt 1 -or $logoWidth -gt 256 -or $logoHeight -lt 1 -or $logoHeight -gt 256) {
        throw "Logo PNG dimensions (${logoWidth}x${logoHeight}) must be between 1x1 and 256x256 for ICO embedding."
    }
    [byte]$icoWidth = if ($logoWidth -eq 256) { 0 } else { [byte]$logoWidth }
    [byte]$icoHeight = if ($logoHeight -eq 256) { 0 } else { [byte]$logoHeight }

    $iconPath = Join-Path $directory 'rust-space.ico'
    $icon = [IO.BinaryWriter]::new([IO.File]::Create($iconPath))
    try {
        $icon.Write([uint16]0)
        $icon.Write([uint16]1)
        $icon.Write([uint16]1)
        $icon.Write($icoWidth)
        $icon.Write($icoHeight)
        $icon.Write([uint16]0)
        $icon.Write([uint16]1)
        $icon.Write([uint16]32)
        $icon.Write([uint32]$logo.Length)
        $icon.Write([uint32]22)
        $icon.Write($logo)
    } finally {
        $icon.Dispose()
    }

    $app = Join-Path $target "$releaseDirectory/rust-space.exe"
    if ($shouldSign) {
        Invoke-CodeSign -FilePath $app -Description 'Rust Space' `
            -CertThumbprint $CertThumbprint -PfxPath $PfxPath -PfxPassword $PfxPassword -TimestampUrl $TimestampUrl
    }

    $fontLicense = Join-Path $repo 'ui/fonts/OFL-Anuphan.txt'
    $slintLicense = Join-Path (Split-Path -Parent $slint.manifest_path) 'LICENSES/LicenseRef-Slint-Royalty-free-2.0.md'
    $msi = Join-Path $directory 'RustSpace-x64.msi'
    $arguments = @(
        $wix, 'build', (Join-Path $PSScriptRoot 'RustSpace.wxs'),
        '-arch', 'x64', '-o', $msi,
        '-d', "ProductVersion=$($product.version)", '-d', "AppExe=$app",
        '-d', "AppIcon=$iconPath", '-d', "FontLicense=$fontLicense", '-d', "SlintLicense=$slintLicense"
    )
    dotnet @arguments
    if ($LASTEXITCODE) { throw 'WiX could not build the MSI.' }

    if ($shouldSign) {
        Invoke-CodeSign -FilePath $msi -Description 'Rust Space Installer' `
            -CertThumbprint $CertThumbprint -PfxPath $PfxPath -PfxPassword $PfxPassword -TimestampUrl $TimestampUrl
    } else {
        Write-Warning 'No Authenticode signing certificate specified (-CertThumbprint or -PfxPath); rust-space.exe and RustSpace-x64.msi are unsigned.'
    }

    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $msi).Hash.ToLowerInvariant()
    Set-Content -LiteralPath "$msi.sha256" -Value "$hash  RustSpace-x64.msi" -Encoding ascii
    Get-Item -LiteralPath $msi
} finally {
    Pop-Location
}
