# One-way retirement of an exposed legacy configuration. No live reader.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$step = 'source'
try {
    Add-Type -AssemblyName System.Security
    $root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
    $file = Join-Path $root 'docs\apikey.md'
    foreach ($item in @((Join-Path $root 'docs'), $file)) {
        if ((Get-Item -LiteralPath $item).Attributes -band [IO.FileAttributes]::ReparsePoint) {throw 'link'}
    }
    if ((Get-Item -LiteralPath $file).Length -gt 8192) {throw 'size'}
    git -C $root check-ignore -q -- docs/apikey.md
    if ($LASTEXITCODE -ne 0) {throw 'not ignored'}
    $src = [IO.File]::Open($file,'Open','Read','None')
    try {
        $data = [byte[]]::new($src.Length)
        if ($src.Read($data,0,$data.Length) -ne $data.Length) {throw 'read'}
        $parts = [Text.Encoding]::UTF8.GetString($data).Trim() -split '\r?\n'
        if ($parts.Count -ne 3 -or $parts[0] -notmatch '^base[_ -]?url\s*:\s*https?://\S+$' -or
            $parts[1] -notmatch '^(?:api[_ -]?)?(?:key|token|authorization|secret)\s*:\s*\S{12,}$' -or
            $parts[2] -notmatch '^model(?:[_ -]?name)?\s*:\s*\S+$') {throw 'format'}
        $step = 'restricted-directory'
        $parent = [Environment]::GetFolderPath('LocalApplicationData')
        if (!$parent -or $parent.StartsWith($root,[StringComparison]::OrdinalIgnoreCase)) {throw 'workspace'}
        $dir = Join-Path $parent ('Clade-Retired-' + [Guid]::NewGuid().ToString('N'))
        $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User
        $acl = [Security.AccessControl.DirectorySecurity]::new()
        $acl.SetAccessRuleProtection($true,$false)
        $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new($sid,'FullControl','ContainerInherit,ObjectInherit','None','Allow'))
        [void][IO.Directory]::CreateDirectory($dir,$acl)
        $step = 'protected-copy'
        $dest = Join-Path $dir 'retired.dpapi'
        $encrypted = [Security.Cryptography.ProtectedData]::Protect($data,$null,'CurrentUser')
        $out = [IO.File]::Open($dest,'CreateNew','Write','None')
        try { $out.Write($encrypted,0,$encrypted.Length); $out.Flush($true) } finally { $out.Dispose() }
        $step = 'verify'
        $rights = (Get-Acl -LiteralPath $dest).GetAccessRules($true,$true,[Security.Principal.SecurityIdentifier])
        if ($rights.Count -ne 1 -or $rights[0].IdentityReference -ne $sid) { throw 'acl' }
        $copy = [Security.Cryptography.ProtectedData]::Unprotect([IO.File]::ReadAllBytes($dest),$null,'CurrentUser')
        if (![Linq.Enumerable]::SequenceEqual($copy,$data)) {throw 'copy'}
    } finally { $src.Dispose() }
    $step = 'retire'
    if (![Linq.Enumerable]::SequenceEqual([IO.File]::ReadAllBytes($file),$copy)) {throw 'changed'}
    Remove-Item -LiteralPath $file -ErrorAction Stop
    if (Test-Path -LiteralPath $file) {throw 'still_present'}
    Write-Output ('Retired, verified, disabled: %LOCALAPPDATA%\' + [IO.Path]::GetFileName($dir))
} catch {
    Write-Output ('Stopped at ' + $step)
    exit 1
}
