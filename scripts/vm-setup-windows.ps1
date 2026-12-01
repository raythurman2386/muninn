<#
.SYNOPSIS
Install the tools needed to build and pack Muninn MSIX on a clean Windows VM.

.DESCRIPTION
Run in an ELEVATED PowerShell (right-click Start > Terminal (Admin)). Nothing
here touches a remote service; it only installs local tooling with winget.

After it finishes, reboot if prompted, then copy the working tree (including
the untracked packaging/windows and .huginn directories) to the VM.
#>

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$principal = New-Object Security.Principal.WindowsPrincipal(
    [Security.Principal.WindowsIdentity]::GetCurrent())
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Run this script from an elevated PowerShell / Terminal (Admin).'
}

function Install-WingetTool {
    param([string]$Id, [string[]]$Extra = @())
    Write-Host "Installing $Id ..."
    $args = @('install', '--id', $Id, '--exact', '--source', 'winget',
        '--accept-source-agreements', '--accept-package-agreements') + $Extra
    & winget @args
    if ($LASTEXITCODE -ne 0) { throw "winget failed for $Id (exit $LASTEXITCODE)." }
}

# Git is needed because Rune is a pinned git dependency.
Install-WingetTool -Id 'Git.Git'
# rustup will install the pinned 1.99.1 toolchain automatically when cargo is
# first run inside the repository (rust-toolchain.toml).
Install-WingetTool -Id 'Rustlang.Rustup'
# MSVC linker + Windows SDK (rc.exe for the embedded icon/version resources).
# VCTools with recommended components includes the Windows SDK.
Install-WingetTool -Id 'Microsoft.VisualStudio.2022.BuildTools' -Extra @(
    '--override',
    '--passive --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended'
)
# Microsoft WinApp CLI, used by scripts/build-msix.ps1 to create the .msix.
Install-WingetTool -Id 'Microsoft.winappcli' -Extra @('--source', 'winget')

Write-Host ''
Write-Host 'Setup complete. Reboot if the Visual Studio installer asked for it.'
Write-Host 'Reopen the terminal so PATH picks up rustup/winget/winapp, then verify:'
Write-Host '  winget --version'
Write-Host '  git --version'
Write-Host '  winapp --version'
Write-Host '  rustc --version    (run inside the repo; should print 1.99.1)'
