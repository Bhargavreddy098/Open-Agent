<#
.SYNOPSIS
  Non-destructive Windows-first release packaging script for Open-Agent.

.DESCRIPTION
  Builds (unless -SkipBuild) openagent-desktop in release mode, stages
  openagent.exe into <OutDir>/openagent-windows-x64/, optionally signs it with
  Authenticode + RFC3161 timestamp when both -SignCertThumbprint and signtool.exe
  are available, generates a deterministic CycloneDX 1.5 JSON SBOM (sbom.cdx.json)
  from `cargo metadata --format-version 1 --locked`, creates the portable archive
  <OutDir>/openagent-windows-x64.zip, and writes deterministic SHA-256 checksums
  to <OutDir>/SHA256SUMS.txt.

  This script never modifies source files, never logs secret values, never fakes
  a code signature, and never publishes or uploads artifacts.

.PARAMETER OutDir
  Output directory for staged artifacts, ZIP archive, and SHA256SUMS.txt.
  Relative paths resolve from the repository root. Default: target/release-dist

.PARAMETER SkipBuild
  Skip `cargo build -j 1 --release -p openagent-desktop` and package the
  existing target/release/openagent.exe binary.

.PARAMETER SignCertThumbprint
  Optional SHA-1 certificate thumbprint for Authenticode signing. Signing runs
  only when this value is non-empty AND signtool.exe is available on PATH.

.PARAMETER TimestampUrl
  RFC3161 timestamp server URL passed to signtool.exe when signing.
  Default: http://timestamp.digicert.com

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts/release/package-windows.ps1

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File scripts/release/package-windows.ps1 -SkipBuild -OutDir target/release-dist

.NOTES
  Strictly compatible with Windows PowerShell 5.1.
  Exit codes: 0 = success (signing may still report UNVERIFIED-EXTERNAL), 1 = failure.
#>
[CmdletBinding()]
param(
    [string]$OutDir = 'target/release-dist',
    [switch]$SkipBuild,
    [string]$SignCertThumbprint = '',
    [string]$TimestampUrl = 'http://timestamp.digicert.com'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)

function Resolve-FromRoot {
    param([Parameter(Mandatory = $true)][string]$Path)
    if ([System.IO.Path]::IsPathRooted($Path)) {
        return [System.IO.Path]::GetFullPath($Path)
    }
    return [System.IO.Path]::GetFullPath((Join-Path $root $Path))
}

function Write-Utf8NoBom {
    param(
        [Parameter(Mandatory = $true)][string]$Path,
        [Parameter(Mandatory = $true)][string]$Content
    )
    $utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($Path, $Content, $utf8NoBom)
}

function Get-DictValue {
    param(
        [Parameter(Mandatory = $true)]$Dict,
        [Parameter(Mandatory = $true)][string]$Key,
        $Default = $null
    )
    if ($null -eq $Dict) {
        return $Default
    }
    if ($Dict -is [System.Collections.Generic.IDictionary[string, object]]) {
        if ($Dict.ContainsKey($Key)) {
            $val = $Dict[$Key]
            if ($null -ne $val) {
                return $val
            }
        }
        return $Default
    }
    if ($Dict -is [System.Collections.IDictionary] -and $Dict.Contains($Key)) {
        $val = $Dict[$Key]
        if ($null -ne $val) {
            return $val
        }
    }
    return $Default
}

function Get-CargoMetadataText {
    param([Parameter(Mandatory = $true)][string]$ManifestPath)

    $cargoCmd = Get-Command -Name 'cargo' -ErrorAction SilentlyContinue
    if ($null -eq $cargoCmd -or -not $cargoCmd.Source) {
        throw 'cargo was not found on PATH.'
    }

    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $cargoCmd.Source
    $psi.Arguments = "metadata --format-version 1 --locked --manifest-path `"$ManifestPath`""
    $psi.WorkingDirectory = $root
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.StandardOutputEncoding = [System.Text.Encoding]::UTF8
    $psi.StandardErrorEncoding = [System.Text.Encoding]::UTF8
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true

    $proc = New-Object System.Diagnostics.Process
    $proc.StartInfo = $psi
    try {
        [void]$proc.Start()
        $stdoutTask = $proc.StandardOutput.ReadToEndAsync()
        $stderrTask = $proc.StandardError.ReadToEndAsync()
        $proc.WaitForExit()
        $stdout = $stdoutTask.GetAwaiter().GetResult()
        $stderr = $stderrTask.GetAwaiter().GetResult()
        if ($proc.ExitCode -ne 0) {
            $errMsg = $stderr.Trim()
            if ($errMsg.Length -gt 500) {
                $errMsg = $errMsg.Substring(0, 500)
            }
            throw "cargo metadata failed (exit $($proc.ExitCode)): $errMsg"
        }
        return $stdout
    } finally {
        $proc.Dispose()
    }
}

function ConvertFrom-LargeJson {
    param([Parameter(Mandatory = $true)][string]$JsonText)

    # PowerShell 5.1's ConvertFrom-Json caps MaxJsonLength at ~2 MB, which is
    # smaller than this workspace's `cargo metadata` output.
    Add-Type -AssemblyName System.Web.Extensions
    $serializer = New-Object System.Web.Script.Serialization.JavaScriptSerializer
    $serializer.MaxJsonLength = [int]::MaxValue
    $serializer.RecursionLimit = 1024
    return $serializer.DeserializeObject($JsonText)
}

function Get-ShortSha256Hex {
    param([Parameter(Mandatory = $true)][string]$Text)
    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        $bytes = [System.Text.Encoding]::UTF8.GetBytes($Text)
        $hash = $sha.ComputeHash($bytes)
        $sb = New-Object System.Text.StringBuilder 16
        for ($i = 0; $i -lt 8; $i++) {
            [void]$sb.Append($hash[$i].ToString('x2'))
        }
        return $sb.ToString()
    } finally {
        $sha.Dispose()
    }
}

function New-CycloneDxSbom {
    param([Parameter(Mandatory = $true)]$Metadata)

    $packages = Get-DictValue -Dict $Metadata -Key 'packages' -Default @()
    $workspaceMembersRaw = Get-DictValue -Dict $Metadata -Key 'workspace_members' -Default @()
    $resolveObj = Get-DictValue -Dict $Metadata -Key 'resolve' -Default $null

    $workspaceSet = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::Ordinal)
    foreach ($memberId in $workspaceMembersRaw) {
        if ($null -ne $memberId) {
            [void]$workspaceSet.Add([string]$memberId)
        }
    }

    $resolvedSet = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::Ordinal)
    if ($null -ne $resolveObj) {
        $nodes = Get-DictValue -Dict $resolveObj -Key 'nodes' -Default @()
        foreach ($node in $nodes) {
            $nodeId = Get-DictValue -Dict $node -Key 'id' -Default ''
            if ($nodeId) {
                [void]$resolvedSet.Add([string]$nodeId)
            }
        }
    }

    $cratesIoSource = 'registry+https://github.com/rust-lang/crates.io-index'
    $selected = New-Object System.Collections.ArrayList
    $appVersion = '0.0.0'

    foreach ($pkg in $packages) {
        $pkgId = [string](Get-DictValue -Dict $pkg -Key 'id' -Default '')
        if (-not $pkgId) { continue }

        $isWorkspace = $workspaceSet.Contains($pkgId)
        if ($resolvedSet.Count -gt 0 -and -not $resolvedSet.Contains($pkgId) -and -not $isWorkspace) {
            continue
        }

        $name = [string](Get-DictValue -Dict $pkg -Key 'name' -Default '')
        $version = [string](Get-DictValue -Dict $pkg -Key 'version' -Default '')
        if (-not $name -or -not $version) { continue }

        if ($name -eq 'openagent-desktop') {
            $appVersion = $version
        }

        $sourceRaw = [string](Get-DictValue -Dict $pkg -Key 'source' -Default '')
        $licenseRaw = [string](Get-DictValue -Dict $pkg -Key 'license' -Default '')
        $sourceLabel = if ([string]::IsNullOrWhiteSpace($sourceRaw)) { 'workspace' } else { $sourceRaw }
        $scopeLabel = if ($isWorkspace) { 'workspace' } else { 'dependency' }

        [void]$selected.Add([pscustomobject]@{
            Name        = $name
            Version     = $version
            SourceLabel = $sourceLabel
            ScopeLabel  = $scopeLabel
            License     = $licenseRaw.Trim()
            IsWorkspace = $isWorkspace
            IsCratesIo  = ($sourceRaw -eq $cratesIoSource)
            SortKey     = "$name`t$version`t$sourceLabel"
        })
    }

    $sorted = @($selected | Sort-Object -Property SortKey)
    $usedRefs = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::Ordinal)
    $components = New-Object System.Collections.ArrayList

    foreach ($item in $sorted) {
        $baseRef = if ($item.IsCratesIo) {
            "pkg:cargo/$($item.Name)@$($item.Version)"
        } elseif ($item.IsWorkspace) {
            "workspace:$($item.Name)@$($item.Version)"
        } else {
            "$($item.Name)@$($item.Version)#$(Get-ShortSha256Hex -Text $item.SourceLabel)"
        }

        $bomRef = $baseRef
        $suffix = 2
        while (-not $usedRefs.Add($bomRef)) {
            $bomRef = "$baseRef-$suffix"
            $suffix++
        }

        $comp = [ordered]@{
            type       = if ($item.Name -eq 'openagent-desktop') { 'application' } else { 'library' }
            'bom-ref'  = $bomRef
            name       = $item.Name
            version    = $item.Version
            properties = @(
                [ordered]@{ name = 'openagent:scope'; value = $item.ScopeLabel },
                [ordered]@{ name = 'openagent:source'; value = $item.SourceLabel }
            )
        }

        if ($item.IsCratesIo) {
            $comp['purl'] = "pkg:cargo/$($item.Name)@$($item.Version)"
        }

        if ($item.License.Length -gt 0) {
            $comp['licenses'] = @(
                [ordered]@{ expression = $item.License }
            )
        }

        [void]$components.Add($comp)
    }

    return [ordered]@{
        bomFormat   = 'CycloneDX'
        specVersion = '1.5'
        version     = 1
        metadata    = [ordered]@{
            component = [ordered]@{
                type      = 'application'
                'bom-ref' = "workspace:openagent-desktop@$appVersion"
                name      = 'openagent-desktop'
                version   = $appVersion
            }
        }
        components  = @($components.ToArray())
    }
}

function Invoke-AuthenticodeSigning {
    param(
        [Parameter(Mandatory = $true)][string]$FilePath,
        [string]$Thumbprint,
        [Parameter(Mandatory = $true)][string]$TimestampServerUrl
    )

    $cleanThumbprint = ''
    if ($null -ne $Thumbprint) {
        $cleanThumbprint = ($Thumbprint -replace '\s+', '')
    }

    $signTool = Get-Command -Name 'signtool.exe' -ErrorAction SilentlyContinue
    if ([string]::IsNullOrWhiteSpace($cleanThumbprint) -or $null -eq $signTool -or -not $signTool.Source) {
        Write-Host 'UNVERIFIED-EXTERNAL: Authenticode signing skipped (no certificate thumbprint or signtool.exe).'
        return $false
    }

    Write-Host "package-windows: signing $(Split-Path -Leaf $FilePath) with Authenticode..."
    & $signTool.Source sign /fd SHA256 /sha1 $cleanThumbprint /tr $TimestampServerUrl /td SHA256 $FilePath
    if ($LASTEXITCODE -ne 0) {
        throw "signtool.exe failed with exit code $LASTEXITCODE."
    }
    return $true
}

function Format-Sha256Line {
    param(
        [Parameter(Mandatory = $true)][string]$FilePath,
        [Parameter(Mandatory = $true)][string]$RelativeLabel
    )
    $hashObj = Get-FileHash -LiteralPath $FilePath -Algorithm SHA256
    return "$($hashObj.Hash.ToLowerInvariant())  $($RelativeLabel.Replace('\', '/'))"
}

$manifestPath = Join-Path $root 'Cargo.toml'
$targetBase = if ($env:CARGO_TARGET_DIR) {
    if ([System.IO.Path]::IsPathRooted($env:CARGO_TARGET_DIR)) {
        [System.IO.Path]::GetFullPath($env:CARGO_TARGET_DIR)
    } else {
        [System.IO.Path]::GetFullPath((Join-Path $root $env:CARGO_TARGET_DIR))
    }
} else {
    Join-Path $root 'target'
}
$exeSource = Join-Path $targetBase 'release\openagent.exe'
$outFull = if (-not $PSBoundParameters.ContainsKey('OutDir') -and $env:CARGO_TARGET_DIR) {
    Join-Path $targetBase 'release-dist'
} else {
    Resolve-FromRoot -Path $OutDir
}
$stageName = 'openagent-windows-x64'
$stageDir = Join-Path $outFull $stageName
$zipName = "$stageName.zip"
$zipPath = Join-Path $outFull $zipName
$checksumsPath = Join-Path $outFull 'SHA256SUMS.txt'

Push-Location $root
try {
    # 1. Build release binary unless -SkipBuild is set.
    if (-not $SkipBuild) {
        Write-Host 'package-windows: building openagent-desktop (cargo build -j 1 --release -p openagent-desktop)...'
        & cargo build -j 1 --release -p openagent-desktop --manifest-path $manifestPath
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed with exit code $LASTEXITCODE."
        }
    } else {
        Write-Host 'package-windows: skipping build (-SkipBuild).'
    }

    # 2. Verify openagent.exe exists and stage into <OutDir>/openagent-windows-x64/.
    if (-not (Test-Path -LiteralPath $exeSource -PathType Leaf)) {
        throw "Release binary not found: $exeSource (run without -SkipBuild first)."
    }

    New-Item -ItemType Directory -Force -Path $outFull | Out-Null
    if (Test-Path -LiteralPath $stageDir) {
        Remove-Item -LiteralPath $stageDir -Recurse -Force
    }
    New-Item -ItemType Directory -Force -Path $stageDir | Out-Null

    $stagedExe = Join-Path $stageDir 'openagent.exe'
    Copy-Item -LiteralPath $exeSource -Destination $stagedExe -Force

    # 3. Signing hook runs BEFORE hashing and archiving so SHA256SUMS.txt and the
    #    ZIP archive cover the exact final executable bytes.
    $signed = Invoke-AuthenticodeSigning -FilePath $stagedExe -Thumbprint $SignCertThumbprint -TimestampServerUrl $TimestampUrl

    # 4. Generate deterministic CycloneDX 1.5 JSON SBOM from locked cargo metadata.
    Write-Host 'package-windows: generating CycloneDX 1.5 SBOM from cargo metadata --format-version 1 --locked...'
    $metadataText = Get-CargoMetadataText -ManifestPath $manifestPath
    $metadata = ConvertFrom-LargeJson -JsonText $metadataText
    $sbom = New-CycloneDxSbom -Metadata $metadata
    $sbomJson = (ConvertTo-Json -InputObject $sbom -Depth 10) -replace "`r`n", "`n"
    $stagedSbom = Join-Path $stageDir 'sbom.cdx.json'
    Write-Utf8NoBom -Path $stagedSbom -Content ($sbomJson + "`n")

    # 5. Create portable ZIP archive from staged directory contents.
    Write-Host "package-windows: creating archive $zipPath..."
    if (Test-Path -LiteralPath $zipPath) {
        Remove-Item -LiteralPath $zipPath -Force
    }
    $stageGlob = Join-Path $stageDir '*'
    Compress-Archive -Path $stageGlob -DestinationPath $zipPath -Force

    # 6. Generate deterministic SHA-256 checksums for all staged artifacts and the ZIP.
    $stagePrefix = $stageDir.TrimEnd('\', '/') + [System.IO.Path]::DirectorySeparatorChar
    $stagedFiles = @(
        Get-ChildItem -LiteralPath $stageDir -Recurse -File |
            Sort-Object -Property @{ Expression = { $_.FullName.Substring($stagePrefix.Length).Replace('\', '/') } }
    )

    $checksumLines = New-Object System.Collections.ArrayList
    foreach ($file in $stagedFiles) {
        $rel = $file.FullName.Substring($stagePrefix.Length).Replace('\', '/')
        $label = "$stageName/$rel"
        [void]$checksumLines.Add((Format-Sha256Line -FilePath $file.FullName -RelativeLabel $label))
    }
    [void]$checksumLines.Add((Format-Sha256Line -FilePath $zipPath -RelativeLabel $zipName))

    $sortedLines = @($checksumLines | Sort-Object)
    Write-Utf8NoBom -Path $checksumsPath -Content (($sortedLines -join "`n") + "`n")

    $componentCount = @($sbom['components']).Count
    $signStatus = if ($signed) { 'SIGNED (Authenticode + RFC3161)' } else { 'UNVERIFIED-EXTERNAL (unsigned)' }
    Write-Host "package-windows: complete."
    Write-Host "  Staged dir : $stageDir"
    Write-Host "  Archive    : $zipPath"
    Write-Host "  SBOM       : $stagedSbom ($componentCount components)"
    Write-Host "  Checksums  : $checksumsPath ($($sortedLines.Count) entries)"
    Write-Host "  Signature  : $signStatus"
    exit 0
} catch {
    Write-Error "package-windows: $($_.Exception.Message)" -ErrorAction Continue
    exit 1
} finally {
    Pop-Location
}
