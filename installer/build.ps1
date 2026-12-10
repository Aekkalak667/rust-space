[CmdletBinding()]
param([switch]$UseHostTarget)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$platform = 'x86_64-pc-windows-msvc'
$wixVersion = '6.0.2'
$wixHash = '13CAED0AA86898C9952EB8BA82C6AC6B43D1575BB731AC848E5EDF5490A10428'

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
    if (!(Test-Path -LiteralPath $wix)) {
        $packageName = "wix.$wixVersion.nupkg"
        $package = Join-Path $directory $packageName
        $packageUrl = "https://api.nuget.org/v3-flatcontainer/wix/$wixVersion/$packageName"
        Invoke-WebRequest -UseBasicParsing -Uri $packageUrl -OutFile $package
        if ((Get-FileHash -Algorithm SHA256 -LiteralPath $package).Hash -ne $wixHash) {
            throw 'WiX toolset checksum does not match.'
        }
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        [IO.Compression.ZipFile]::ExtractToDirectory($package, $wixFolder)
    }

    # A Windows icon can store the existing square PNG in an ICO container.
    $logo = [IO.File]::ReadAllBytes((Join-Path $repo 'ui/assets/rust-space.png'))
    $iconPath = Join-Path $directory 'rust-space.ico'
    $icon = [IO.BinaryWriter]::new([IO.File]::Create($iconPath))
    try {
        $icon.Write([uint16]0)
        $icon.Write([uint16]1)
        $icon.Write([uint16]1)
        $icon.Write([byte]$logo[19])
        $icon.Write([byte]$logo[23])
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

    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $msi).Hash.ToLowerInvariant()
    Set-Content -LiteralPath "$msi.sha256" -Value "$hash  RustSpace-x64.msi" -Encoding ascii
    Get-Item -LiteralPath $msi
} finally {
    Pop-Location
}
