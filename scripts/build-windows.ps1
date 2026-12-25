<#
.SYNOPSIS
    Portable native Windows build script for ModTrak.

.DESCRIPTION
    Builds or checks ModTrak natively on Windows (compatible with Windows PowerShell 5.1
    and PowerShell 7+). Automatically discovers Rust/Cargo, verifies MSVC C++ build tools,
    statically links libopenmpt and the MSVC CRT into a single portable modtrak.exe by
    default (or uses an external/dynamic libopenmpt when requested via -OpenMptDir,
    LIBOPENMPT_LIB_DIR, or LIBOPENMPT_DYNAMIC=1), and optionally stages a bundle folder.
#>
[CmdletBinding()]
param(
    [ValidateSet('release', 'debug')]
    [string]$Profile = 'release',

    [Alias('DebugBuild')]
    [switch]$Dev,

    [switch]$Release,

    [switch]$Check,

    [switch]$WithoutOpenMpt,

    [string]$OpenMptDir,

    [string]$OpenMptVersion = '0.8.10',

    [switch]$Offline,

    [string]$Target,

    [string]$OutDir,

    [switch]$SmokeTest,

    [string[]]$CargoArgs = @()
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if ($env:OS -ne 'Windows_NT') {
    throw 'scripts/build-windows.ps1 must be run on Windows.'
}

$repoRoot = Split-Path -Parent $PSScriptRoot

function Get-OpenMptArch {
    param(
        [string]$TargetTriple
    )

    if (-not [string]::IsNullOrWhiteSpace($TargetTriple)) {
        if ($TargetTriple -like 'x86_64*') { return 'amd64' }
        if ($TargetTriple -like 'aarch64*') { return 'arm64' }
        if ($TargetTriple -like 'i686*') { return 'x86' }
        throw "Unsupported Windows target architecture in triple '$TargetTriple'. Expected x86_64, aarch64, or i686."
    }

    $procArch = $env:PROCESSOR_ARCHITECTURE
    if ($procArch -eq 'AMD64') { return 'amd64' }
    if ($procArch -eq 'ARM64') { return 'arm64' }
    if ($procArch -eq 'x86') { return 'x86' }
    throw "Unsupported host processor architecture '$procArch'."
}

function Ensure-CargoInPath {
    if (Get-Command cargo -ErrorAction SilentlyContinue) {
        return
    }

    $candidates = New-Object System.Collections.Generic.List[string]
    if (-not [string]::IsNullOrWhiteSpace($env:CARGO_HOME)) {
        $candidates.Add((Join-Path $env:CARGO_HOME 'bin'))
    }
    if (-not [string]::IsNullOrWhiteSpace($env:USERPROFILE)) {
        $userCargoBin = [System.IO.Path]::Combine($env:USERPROFILE, '.cargo', 'bin')
        if (-not $candidates.Contains($userCargoBin)) {
            $candidates.Add($userCargoBin)
        }
    }

    foreach ($binDir in $candidates) {
        $cargoExe = Join-Path $binDir 'cargo.exe'
        if (Test-Path -LiteralPath $cargoExe) {
            $env:PATH = "$binDir;$env:PATH"
            return
        }
    }

    throw "Cargo was not found on PATH or in standard Cargo locations. Install Rust (matching rust-toolchain.toml) from https://win.rustup.rs/ and reopen your terminal."
}

function Assert-TargetInstalled {
    param(
        [string]$TargetTriple
    )

    if ([string]::IsNullOrWhiteSpace($TargetTriple)) {
        return
    }

    $rustupCmd = Get-Command rustup -ErrorAction SilentlyContinue
    if (-not $rustupCmd) {
        return
    }

    $installed = @(& rustup target list --installed)
    if ($LASTEXITCODE -ne 0) {
        throw 'Failed to query installed Rust targets via rustup.'
    }
    if ($installed -notcontains $TargetTriple) {
        throw "Rust target '$TargetTriple' is not installed. Run: rustup target add $TargetTriple"
    }
}

function Assert-MsvcToolsAvailable {
    param(
        [string]$Arch
    )

    $linkCmd = Get-Command link.exe -ErrorAction SilentlyContinue |
        Where-Object { $_.Source -match 'VC\\Tools\\MSVC' } |
        Select-Object -First 1
    if ($linkCmd) {
        return
    }

    $programFilesX86 = ${env:ProgramFiles(x86)}
    if (-not [string]::IsNullOrWhiteSpace($programFilesX86)) {
        $vswhere = [System.IO.Path]::Combine($programFilesX86, 'Microsoft Visual Studio', 'Installer', 'vswhere.exe')
        if (Test-Path -LiteralPath $vswhere) {
            $vcComponent = 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64'
            if ($Arch -eq 'arm64') {
                $vcComponent = 'Microsoft.VisualStudio.Component.VC.Tools.ARM64'
            }
            $vsPath = & $vswhere -latest -products * -requires $vcComponent -property installationPath
            if ($LASTEXITCODE -eq 0 -and -not [string]::IsNullOrWhiteSpace(($vsPath | Out-String))) {
                return
            }
        }
    }

    throw "MSVC C++ build tools were not detected. Install Visual Studio Build Tools with the 'Desktop development with C++' workload (for example: winget install Microsoft.VisualStudio.2022.BuildTools)."
}

function Find-OpenMptInPath {
    param(
        [string]$BasePath,
        [string]$Arch
    )

    if ([string]::IsNullOrWhiteSpace($BasePath) -or -not (Test-Path -LiteralPath $BasePath)) {
        return $null
    }

    $resolvedBase = (Resolve-Path -LiteralPath $BasePath).Path
    $libCandidates = @(
        $resolvedBase,
        [System.IO.Path]::Combine($resolvedBase, 'lib', $Arch),
        (Join-Path $resolvedBase $Arch)
    )

    $foundLibDir = $null
    $foundLibName = $null
    foreach ($candidate in $libCandidates) {
        if (-not (Test-Path -LiteralPath $candidate)) {
            continue
        }
        if (Test-Path -LiteralPath (Join-Path $candidate 'libopenmpt.lib')) {
            $foundLibDir = $candidate
            $foundLibName = 'libopenmpt'
            break
        }
        if (Test-Path -LiteralPath (Join-Path $candidate 'openmpt.lib')) {
            $foundLibDir = $candidate
            $foundLibName = 'openmpt'
            break
        }
    }

    if (-not $foundLibDir) {
        return $null
    }

    $binCandidates = New-Object System.Collections.Generic.List[string]
    $binCandidates.Add([System.IO.Path]::Combine($resolvedBase, 'bin', $Arch))
    $libParent = Split-Path -Parent $foundLibDir
    if (-not [string]::IsNullOrWhiteSpace($libParent)) {
        $libGrandParent = Split-Path -Parent $libParent
        if (-not [string]::IsNullOrWhiteSpace($libGrandParent)) {
            $binCandidates.Add([System.IO.Path]::Combine($libGrandParent, 'bin', $Arch))
        }
        $binCandidates.Add([System.IO.Path]::Combine($libParent, 'bin', $Arch))
    }
    $binCandidates.Add($foundLibDir)

    $dllPaths = @()
    $foundBinDir = $null
    foreach ($binDir in $binCandidates) {
        if (-not (Test-Path -LiteralPath $binDir)) {
            continue
        }
        $matched = @(Get-ChildItem -LiteralPath $binDir -Filter '*.dll' -File -ErrorAction SilentlyContinue |
            Where-Object { $_.Name -eq 'libopenmpt.dll' -or $_.Name -like 'openmpt-*.dll' })
        if ($matched.Count -gt 0) {
            $foundBinDir = $binDir
            $dllPaths = @($matched | ForEach-Object { $_.FullName })
            break
        }
    }

    return [PSCustomObject]@{
        LibDir   = $foundLibDir
        LibName  = $foundLibName
        BinDir   = $foundBinDir
        DllPaths = $dllPaths
    }
}

function Resolve-OpenMpt {
    param(
        [string]$Arch,
        [string]$ExplicitDir,
        [string]$Version,
        [bool]$VersionExplicit,
        [bool]$IsOffline
    )

    if (-not [string]::IsNullOrWhiteSpace($ExplicitDir)) {
        $explicit = Find-OpenMptInPath -BasePath $ExplicitDir -Arch $Arch
        if (-not $explicit) {
            throw "Could not find libopenmpt.lib or openmpt.lib for '$Arch' under -OpenMptDir '$ExplicitDir'."
        }
        return $explicit
    }

    if (-not [string]::IsNullOrWhiteSpace($env:LIBOPENMPT_LIB_DIR)) {
        $fromEnv = Find-OpenMptInPath -BasePath $env:LIBOPENMPT_LIB_DIR -Arch $Arch
        if ($fromEnv) {
            if (-not [string]::IsNullOrWhiteSpace($env:LIBOPENMPT_LIB_NAME)) {
                $fromEnv.LibName = $env:LIBOPENMPT_LIB_NAME.Trim()
            }
            return $fromEnv
        }
    }

    $cacheBase = $null
    if (-not [string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
        $cacheBase = Join-Path $env:LOCALAPPDATA 'libopenmpt'
    } elseif (-not [string]::IsNullOrWhiteSpace($env:USERPROFILE)) {
        $cacheBase = [System.IO.Path]::Combine($env:USERPROFILE, 'AppData', 'Local', 'libopenmpt')
    }

    $cacheRoot = if ($cacheBase) { Join-Path $cacheBase $Version } else { $null }
    if ($cacheRoot) {
        $cached = Find-OpenMptInPath -BasePath $cacheRoot -Arch $Arch
        if ($cached) {
            return $cached
        }
    }

    if ($cacheBase -and -not $VersionExplicit -and $IsOffline) {
        $legacyCached = Find-OpenMptInPath -BasePath $cacheBase -Arch $Arch
        if ($legacyCached) {
            return $legacyCached
        }
    }

    if ($IsOffline) {
        throw "libopenmpt '$Version' was not found for '$Arch' and -Offline prevents downloading. Supply -OpenMptDir, set LIBOPENMPT_LIB_DIR, or pass -WithoutOpenMpt."
    }

    if (-not $cacheRoot) {
        throw 'Cannot determine a cache directory for libopenmpt (LOCALAPPDATA and USERPROFILE are unset). Supply -OpenMptDir or -WithoutOpenMpt.'
    }

    $zipName = "libopenmpt-$Version+release.dev.windows.vs2022.zip"
    $downloadUrl = "https://lib.openmpt.org/files/libopenmpt/dev/$zipName"
    $tempZip = Join-Path ([System.IO.Path]::GetTempPath()) ("modtrak-" + [System.Guid]::NewGuid().ToString('N') + ".zip")

    Write-Host "Downloading libopenmpt $Version for Windows ($Arch) from $downloadUrl ..."
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    try {
        Invoke-WebRequest -Uri $downloadUrl -OutFile $tempZip -UseBasicParsing
        if (-not (Test-Path -LiteralPath $cacheRoot)) {
            New-Item -ItemType Directory -Path $cacheRoot -Force | Out-Null
        }
        Expand-Archive -LiteralPath $tempZip -DestinationPath $cacheRoot -Force
    } finally {
        if (Test-Path -LiteralPath $tempZip) {
            Remove-Item -LiteralPath $tempZip -Force -ErrorAction SilentlyContinue
        }
    }

    $installed = Find-OpenMptInPath -BasePath $cacheRoot -Arch $Arch
    if (-not $installed) {
        throw "Downloaded $zipName to '$cacheRoot', but could not locate libopenmpt.lib for '$Arch'. Try -OpenMptDir or -WithoutOpenMpt."
    }
    return $installed
}

$origPath = $env:PATH
$origLibDir = $env:LIBOPENMPT_LIB_DIR
$origLibName = $env:LIBOPENMPT_LIB_NAME
$origRustflags = $env:RUSTFLAGS
$pushedLocation = $false

try {
    if ($Dev -and $Release) {
        throw 'Cannot specify both -Dev/-DebugBuild and -Release.'
    }
    if ($Dev) {
        if ($PSBoundParameters.ContainsKey('Profile') -and $Profile -ne 'debug') {
            throw 'Cannot combine -Dev/-DebugBuild with -Profile release.'
        }
        $effectiveProfile = 'debug'
    } elseif ($Release) {
        if ($PSBoundParameters.ContainsKey('Profile') -and $Profile -ne 'release') {
            throw 'Cannot combine -Release with -Profile debug.'
        }
        $effectiveProfile = 'release'
    } else {
        $effectiveProfile = $Profile
    }

    $arch = Get-OpenMptArch -TargetTriple $Target
    Ensure-CargoInPath
    Assert-TargetInstalled -TargetTriple $Target
    Assert-MsvcToolsAvailable -Arch $arch

    $openMptInfo = $null
    $useDynamicOpenMpt = (-not $WithoutOpenMpt) -and (
        $PSBoundParameters.ContainsKey('OpenMptDir') -or
        -not [string]::IsNullOrWhiteSpace($env:LIBOPENMPT_LIB_DIR) -or
        $env:LIBOPENMPT_DYNAMIC -eq '1'
    )
    if ($useDynamicOpenMpt) {
        $versionExplicit = $PSBoundParameters.ContainsKey('OpenMptVersion')
        $openMptInfo = Resolve-OpenMpt -Arch $arch -ExplicitDir $OpenMptDir -Version $OpenMptVersion -VersionExplicit $versionExplicit -IsOffline ([bool]$Offline)
        $env:LIBOPENMPT_LIB_DIR = $openMptInfo.LibDir
        $env:LIBOPENMPT_LIB_NAME = $openMptInfo.LibName
        Write-Host "Using external libopenmpt: $($openMptInfo.LibDir) ($($openMptInfo.LibName).lib)"
    }

    if ([string]::IsNullOrWhiteSpace($env:RUSTFLAGS)) {
        $env:RUSTFLAGS = '-C target-feature=+crt-static'
    } elseif ($env:RUSTFLAGS -notmatch 'crt-static') {
        $env:RUSTFLAGS = "$($env:RUSTFLAGS) -C target-feature=+crt-static"
    }

    $cargoCmdArgs = New-Object System.Collections.Generic.List[string]
    if ($Check) {
        $cargoCmdArgs.Add('check')
    } else {
        $cargoCmdArgs.Add('build')
    }
    $cargoCmdArgs.Add('--locked')
    $cargoCmdArgs.Add('--bin')
    $cargoCmdArgs.Add('modtrak')

    if ($effectiveProfile -eq 'release') {
        $cargoCmdArgs.Add('--release')
    }
    if ($Offline) {
        $cargoCmdArgs.Add('--offline')
    }
    if (-not [string]::IsNullOrWhiteSpace($Target)) {
        $cargoCmdArgs.Add('--target')
        $cargoCmdArgs.Add($Target)
    }
    if ($WithoutOpenMpt) {
        $cargoCmdArgs.Add('--no-default-features')
        $cargoCmdArgs.Add('--features')
        $cargoCmdArgs.Add('backend-xmp,backend-replayers,backend-soundfont,backend-ymfmidi')
    }
    if (@($CargoArgs).Count -gt 0) {
        foreach ($extra in $CargoArgs) {
            $cargoCmdArgs.Add($extra)
        }
    }

    Push-Location -LiteralPath $repoRoot
    $pushedLocation = $true

    Write-Host "Running: cargo $($cargoCmdArgs -join ' ')"
    & cargo @($cargoCmdArgs.ToArray())
    if ($LASTEXITCODE -ne 0) {
        throw "cargo $($cargoCmdArgs[0]) failed with exit code $LASTEXITCODE."
    }

    if ($Check) {
        Write-Host 'Check succeeded.'
        return
    }

    $cargoTargetBase = if (-not [string]::IsNullOrWhiteSpace($env:CARGO_TARGET_DIR)) {
        $env:CARGO_TARGET_DIR
    } else {
        Join-Path $repoRoot 'target'
    }

    $buildDir = if (-not [string]::IsNullOrWhiteSpace($Target)) {
        [System.IO.Path]::Combine($cargoTargetBase, $Target, $effectiveProfile)
    } else {
        Join-Path $cargoTargetBase $effectiveProfile
    }

    $builtExe = Join-Path $buildDir 'modtrak.exe'
    if (-not (Test-Path -LiteralPath $builtExe)) {
        throw "Expected built executable not found at '$builtExe'."
    }

    if ($openMptInfo -and @($openMptInfo.DllPaths).Count -gt 0) {
        foreach ($dllPath in $openMptInfo.DllPaths) {
            $destDll = Join-Path $buildDir (Split-Path -Leaf $dllPath)
            $shouldCopy = $true
            if (Test-Path -LiteralPath $destDll) {
                $srcHash = (Get-FileHash -LiteralPath $dllPath -Algorithm SHA256).Hash
                $dstHash = (Get-FileHash -LiteralPath $destDll -Algorithm SHA256).Hash
                if ($srcHash -eq $dstHash) {
                    $shouldCopy = $false
                }
            }
            if ($shouldCopy) {
                Copy-Item -LiteralPath $dllPath -Destination $destDll -Force
            }
        }
        Write-Host "Staged $(@($openMptInfo.DllPaths).Count) libopenmpt DLL(s) into $buildDir"
    } elseif ($useDynamicOpenMpt) {
        Write-Warning "libopenmpt DLLs were not found alongside '$($openMptInfo.LibDir)'; ensure libopenmpt.dll is on PATH or copied next to modtrak.exe at runtime."
    }

    $finalExe = $builtExe
    if (-not [string]::IsNullOrWhiteSpace($OutDir)) {
        if (-not (Test-Path -LiteralPath $OutDir)) {
            New-Item -ItemType Directory -Path $OutDir | Out-Null
        }
        $resolvedOutDir = (Resolve-Path -LiteralPath $OutDir).Path
        Copy-Item -LiteralPath $builtExe -Destination $resolvedOutDir -Force
        if ($openMptInfo -and @($openMptInfo.DllPaths).Count -gt 0) {
            foreach ($dllPath in $openMptInfo.DllPaths) {
                Copy-Item -LiteralPath $dllPath -Destination $resolvedOutDir -Force
            }
        }
        foreach ($docFile in @('README.md', 'LICENSE', 'THIRD_PARTY_NOTICES.md')) {
            $docPath = Join-Path $repoRoot $docFile
            if (Test-Path -LiteralPath $docPath) {
                Copy-Item -LiteralPath $docPath -Destination $resolvedOutDir -Force
            }
        }
        $finalExe = Join-Path $resolvedOutDir 'modtrak.exe'
        Write-Host "Staged portable bundle at $resolvedOutDir"
    }

    if ($SmokeTest) {
        Write-Host "Running smoke tests on $finalExe ..."
        & $finalExe --help | Out-Null
        if ($LASTEXITCODE -ne 0) {
            throw "Smoke test '$finalExe --help' failed with exit code $LASTEXITCODE."
        }
        & $finalExe devices | Out-Null
        if ($LASTEXITCODE -ne 0) {
            throw "Smoke test '$finalExe devices' failed with exit code $LASTEXITCODE."
        }
        Write-Host "Smoke tests passed (--help, devices)."
    }

    Write-Host "Built $finalExe"
} finally {
    if ($pushedLocation) {
        Pop-Location
    }
    $env:PATH = $origPath
    $env:LIBOPENMPT_LIB_DIR = $origLibDir
    $env:LIBOPENMPT_LIB_NAME = $origLibName
    $env:RUSTFLAGS = $origRustflags
}
