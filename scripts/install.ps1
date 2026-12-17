#requires -Version 5.1
param(
    [string]$Version,
    [string]$InstallDir,
    [switch]$NonInteractive
)

$ErrorActionPreference = 'Stop'
$releases = 'https://github.com/parkerholladay/butter-stacks/releases'
$versionPattern = '[0-9]+\.[0-9]+\.[0-9]+'
$target = 'x86_64-pc-windows-msvc'

function Confirm-Change([string]$Question) {
    if ($NonInteractive -or $Host.Name -ne 'ConsoleHost' -or
        -not [Environment]::UserInteractive -or [Console]::IsInputRedirected -or
        [Console]::IsOutputRedirected) {
        return $false
    }
    try {
        return (Read-Host "$Question [y/N]") -match '\A(y|yes)\z'
    } catch {
        return $false
    }
}

function Test-RegularFile([string]$Path) {
    try {
        $attributes = [IO.File]::GetAttributes($Path)
    } catch [IO.FileNotFoundException], [IO.DirectoryNotFoundException] {
        return $false
    }
    if ($attributes -band [IO.FileAttributes]'Directory, ReparsePoint, Device') {
        throw "Refusing to replace a link or special file at $Path. Choose another -InstallDir."
    }
    return $true
}

function Get-Digest([string]$Path) {
    $sha256 = [Security.Cryptography.SHA256]::Create()
    try {
        $stream = [IO.File]::OpenRead($Path)
        try {
            return [BitConverter]::ToString($sha256.ComputeHash($stream)).Replace('-', '').ToLowerInvariant()
        } finally {
            $stream.Dispose()
        }
    } finally {
        $sha256.Dispose()
    }
}

function Confirm-Destination {
    $hasBinary = Test-RegularFile $binary
    if (Test-RegularFile $receipt) {
        $record = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($receipt))
        if (-not $hasBinary -or $record -cnotmatch "\Abs $versionPattern ([a-f0-9]{64})(?:\r?\n)?\z") {
            throw "Unrelated or invalid receipt at $receipt. Choose another -InstallDir."
        }
        if ($Matches[1] -ceq (Get-Digest $binary)) {
            return
        }
    }
    if ($hasBinary -and -not (Confirm-Change "Replace unmanaged or modified file '$binary'?")) {
        throw "Kept $binary. Choose another -InstallDir or confirm replacement interactively."
    }
}

function Get-Release([string]$Stage) {
    $route = 'latest/download'
    if ($Version) {
        $route = "download/v$Version"
    }
    $sums = Join-Path $Stage 'SHA256SUMS'
    $archive = Join-Path $Stage 'release.zip'
    $client = New-Object Net.WebClient
    $protocol = [Net.ServicePointManager]::SecurityProtocol
    try {
        if ($PSVersionTable.PSEdition -eq 'Desktop') {
            [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
        }
        $client.DownloadFile("$releases/$route/SHA256SUMS", $sums)
        $pattern = "\A([0-9a-fA-F]{64})  butter-v($versionPattern)-$target\.zip\z"
        $rows = @([IO.File]::ReadAllLines($sums) -cmatch $pattern)
        if ($rows.Count -ne 1 -or $rows[0] -cnotmatch $pattern) {
            throw "Expected exactly one $target archive in SHA256SUMS."
        }
        $digest = $Matches[1]
        $resolved = $Matches[2]
        if ($Version -and $Version -cne $resolved) {
            throw "Expected version $Version in SHA256SUMS, found $resolved."
        }
        $name = "butter-v$resolved-$target.zip"
        $client.DownloadFile("$releases/download/v$resolved/$name", $archive)
    } finally {
        $client.Dispose()
        if ($PSVersionTable.PSEdition -eq 'Desktop') {
            [Net.ServicePointManager]::SecurityProtocol = $protocol
        }
    }
    if ((Get-Digest $archive) -ne $digest) {
        throw "SHA256 mismatch for $name."
    }
    return $resolved
}

function Expand-Binary([string]$Stage, [string]$Resolved) {
    $expected = "butter-v$Resolved-$target/bs.exe"
    $zip = [IO.Compression.ZipFile]::OpenRead((Join-Path $Stage 'release.zip'))
    try {
        $entries = @($zip.Entries | Where-Object { $_.FullName.Replace('\', '/').Equals($expected) })
        if ($entries.Count -ne 1) {
            throw "Expected exactly one $expected in the archive."
        }
        $attributes = $entries[0].ExternalAttributes
        $unixType = ($attributes -shr 16) -band 0xf000
        if ($null -eq $attributes -or $unixType -notin 0, 0x8000 -or
            ($attributes -band [IO.FileAttributes]'Directory, ReparsePoint, Device')) {
            throw "Expected a regular file at $expected."
        }
        [IO.Compression.ZipFileExtensions]::ExtractToFile($entries[0], (Join-Path $Stage 'bs.exe'))
    } finally {
        $zip.Dispose()
    }
}

function Set-InstallFile([string]$Source, [string]$Destination, [string]$Backup) {
    if (Test-RegularFile $Destination) {
        try {
            [IO.File]::Replace($Source, $Destination, $Backup)
        } catch {
            if ([IO.File]::Exists($Backup) -and -not [IO.File]::Exists($Destination)) {
                [IO.File]::Move($Backup, $Destination)
            }
            throw
        }
    } else {
        [IO.File]::Move($Source, $Destination)
    }
}

function Install-Release([string]$Stage) {
    $resolved = Get-Release $Stage
    Expand-Binary $Stage $resolved
    $candidate = Join-Path $Stage 'bs.exe'
    $actual = (& $candidate --version) -join "`n"
    if ($LASTEXITCODE -ne 0 -or $actual -cne "bs $resolved") {
        throw "Expected bs $resolved from the downloaded executable."
    }

    $newReceipt = Join-Path $Stage '.bs-install'
    $previous = Join-Path $Stage 'previous-receipt'
    $oldBinary = Join-Path $Stage 'previous.exe'
    [IO.File]::WriteAllText($newReceipt, "bs $resolved $(Get-Digest $candidate)", [Text.Encoding]::ASCII)
    Set-InstallFile $newReceipt $receipt $previous
    try {
        Set-InstallFile $candidate $binary $oldBinary
    } catch {
        if ([IO.File]::Exists($previous)) {
            [IO.File]::Replace($previous, $receipt, $newReceipt)
        } else {
            [IO.File]::Delete($receipt)
        }
        throw
    }
    Write-Host "Installed bs $resolved at $binary"
}

function Test-PathEntry([string]$Value) {
    foreach ($entry in $Value.Split(';')) {
        $expanded = [Environment]::ExpandEnvironmentVariables($entry.Trim('"'))
        if ($expanded.Replace('/', '\').TrimEnd('\') -eq $InstallDir.TrimEnd('\')) {
            return $true
        }
    }
    return $false
}

function Update-UserPath {
    if (Test-PathEntry $env:Path) {
        return
    }
    Write-Host "To use bs by name, add '$InstallDir' to your user PATH and sign out and back in."
    if ($InstallDir -match '[;%]') {
        Write-Warning 'Choose a directory without ; or % for automatic PATH setup.'
        return
    }
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $false)
    try {
        $value = $key.GetValue('Path', $null, 'DoNotExpandEnvironmentNames')
        $kind = 'ExpandString'
        if ($null -ne $value) {
            $kind = $key.GetValueKind('Path')
            if ($kind -notin 'String', 'ExpandString') {
                throw 'Unexpected user PATH registry type.'
            }
            if (Test-PathEntry $value) {
                Write-Host 'Already present in user PATH.'
                return
            }
        }
    } finally {
        if ($key) { $key.Dispose() }
    }
    if (Confirm-Change "Append '$InstallDir' to your user PATH?") {
        $newPath = $InstallDir
        if ($value) {
            $newPath = "$value;$InstallDir"
        }
        $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
        try {
            if ($key.GetValue('Path', $null, 'DoNotExpandEnvironmentNames') -cne $value) {
                throw 'User PATH changed during setup. No update made.'
            }
            $key.SetValue('Path', $newPath, $kind)
        } finally {
            if ($key) { $key.Dispose() }
        }
        Write-Host 'Updated user PATH. Sign out and back in to apply it.'
    }
}

function Show-NextSteps {
    Write-Host "Run now: & '$($binary.Replace("'", "''"))' help"
    try {
        foreach ($command in (Get-Command bs -All -ErrorAction SilentlyContinue)) {
            if ($command.Path -ne $binary) {
                Write-Warning "Another bs exists: $($command.Definition). Check PATH order before using bs."
            }
        }
        Update-UserPath
    } catch {
        Write-Warning "Check your user PATH manually for '$InstallDir': $_"
    }
    try {
        $git = Get-Command git.exe -CommandType Application
        $info = & $git.Source --version
        if ($LASTEXITCODE -eq 0 -and $info -match '^git version ([0-9]+\.[0-9]+)' -and
            [version]$Matches[1] -ge [version]'2.39') {
            Write-Host 'Next: bs help'
            return
        }
    } catch {
        Write-Warning "Could not check Git: $_"
    }
    Write-Warning 'Install Git 2.39 or newer, then run bs help.'
}

if ([Environment]::OSVersion.Platform -ne 'Win32NT' -or
    [Environment]::GetEnvironmentVariable('PROCESSOR_ARCHITECTURE', 'Machine') -ne 'AMD64') {
    throw 'This Butter Stacks installer supports x86-64 Windows only.'
}
try {
    Add-Type -AssemblyName System.IO.Compression, System.IO.Compression.FileSystem
    $attributesProperty = [IO.Compression.ZipArchiveEntry].GetProperty('ExternalAttributes')
} catch {
    throw "Cannot load ZIP support. Use PowerShell 7 or Windows PowerShell 5.1 with .NET Framework 4.7.2 or newer. $_"
}
if (-not $attributesProperty -or -not $attributesProperty.CanRead) {
    throw 'ZIP entry validation requires PowerShell 7 or Windows PowerShell 5.1 with .NET Framework 4.7.2 or newer.'
}
if ($PSBoundParameters.ContainsKey('Version')) {
    if ($Version -cnotmatch "\Av?($versionPattern)\z") {
        throw 'Use -Version X.Y.Z or -Version vX.Y.Z.'
    }
    $Version = $Matches[1]
}
if (-not $PSBoundParameters.ContainsKey('InstallDir')) {
    $InstallDir = Join-Path $env:LOCALAPPDATA 'Butter Stacks\bin'
}
if ([string]::IsNullOrWhiteSpace($InstallDir)) {
    throw 'Specify a nonempty -InstallDir.'
}
$InstallDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($InstallDir)
$binary = Join-Path $InstallDir 'bs.exe'
$receipt = Join-Path $InstallDir '.bs-install'
Confirm-Destination

[void][IO.Directory]::CreateDirectory($InstallDir)
if ([IO.File]::GetAttributes($InstallDir) -band [IO.FileAttributes]::ReparsePoint) {
    throw "Refusing to install into a link at $InstallDir. Choose another -InstallDir."
}
$stage = Join-Path $InstallDir ('.bs-' + [Guid]::NewGuid().ToString('N'))
$acl = New-Object Security.AccessControl.DirectorySecurity
$user = [Security.Principal.WindowsIdentity]::GetCurrent().User
$acl.SetAccessRuleProtection($true, $false)
$acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
    $user, 'FullControl', 'ContainerInherit, ObjectInherit', 'None', 'Allow'))
if ($PSVersionTable.PSEdition -eq 'Desktop') {
    [void][IO.Directory]::CreateDirectory($stage, $acl)
} else {
    [IO.FileSystemAclExtensions]::Create([IO.DirectoryInfo]::new($stage), $acl)
}
$isInstalled = $false
try {
    Install-Release $stage
    $isInstalled = $true
} finally {
    try {
        if (-not $isInstalled -and [IO.Directory]::GetFiles($stage, 'previous*').Length -gt 0) {
            Write-Warning "Restore failed. Recover the previous installation from '$stage'."
        } else {
            [IO.Directory]::Delete($stage, $true)
        }
    } catch {
        Write-Warning "Could not remove temporary directory '$stage': $_"
    }
}
Show-NextSteps
