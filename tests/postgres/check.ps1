# Run in a fresh PowerShell process. Never use an existing server or database.
param([Parameter(Mandatory)][string]$PgRoot, [switch]$M1)
$ErrorActionPreference = 'Stop'
if (Test-Path Env:PGPASSWORD) { throw 'Run in a fresh process without PGPASSWORD' }
$bin = Join-Path (Resolve-Path -LiteralPath $PgRoot).Path 'bin'
$tester = Join-Path $PgRoot 'lib\pgxs\src\test\isolation\isolationtester.exe'
$tools = @("$bin\initdb.exe", "$bin\pg_ctl.exe")
if (!$M1) { $tools += $tester }
foreach ($tool in $tools) {
    if (!(Test-Path -LiteralPath $tool -PathType Leaf)) { throw "Missing: $tool" }
}
$tmp = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
$name = 'clade-pg-' + [guid]::NewGuid().ToString('N')
$dir = (New-Item -ItemType Directory -Path (Join-Path $tmp $name)).FullName
$data = Join-Path $dir 'data'
$log = Join-Path $dir 'server.log'
$oldPath = $env:PATH
$env:PATH = "$bin;$oldPath"
try {
    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    try {
        $listener.Start()
        $port = $listener.LocalEndpoint.Port
    } finally { $listener.Stop() }

    $password = [guid]::NewGuid().ToString('N')
    $pwfile = Join-Path $dir 'pw'
    [IO.File]::WriteAllText($pwfile, $password, [Text.Encoding]::ASCII)
    & "$bin\initdb.exe" -D $data -U clade_m0 -A scram-sha-256 "--pwfile=$pwfile" --no-locale -E UTF8 --no-sync
    if ($LASTEXITCODE) { throw 'initdb failed' }
    Remove-Item -LiteralPath $pwfile
    & "$bin\pg_ctl.exe" -D $data -l $log -o "-h 127.0.0.1 -p $port -c statement_timeout=15000" -w -t 30 start
    if ($LASTEXITCODE) { throw "pg_ctl start failed: $log" }

    if ($M1) {
        # Only this temporary cluster can be selected by the integration tests.
        $env:CLADE_M1_TEST_PORT = $port
        $env:CLADE_M1_TEST_PASSWORD = $password
        $env:CLADE_M1_TEST_DATA = $data
        # Cargo puts different feature builds at the same CARGO_BIN_EXE_clade
        # path. Keep the simulated executable separate from a default build.
        cargo test --locked --features simulation --target-dir target/m1-integration --test postgres_m1 -- --ignored --test-threads=1
        if ($LASTEXITCODE) { throw 'M1 integration failed' }
        return
    }

    $connection = "host=127.0.0.1 hostaddr=127.0.0.1 port=$port user=clade_m0 dbname=postgres connect_timeout=5"
    # Strip inherited libpq settings only from the test client's environment.
    $start = [Diagnostics.ProcessStartInfo]::new($tester, "`"$connection`"")
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardInput = $true
    $start.RedirectStandardOutput = $true
    foreach ($key in @($start.EnvironmentVariables.Keys)) {
        if ($key -like 'PG*') { $start.EnvironmentVariables.Remove($key) }
    }
    $start.EnvironmentVariables['PGPASSWORD'] = $password
    $spec = Get-Content -Raw -LiteralPath "$PSScriptRoot\advance.spec"
    $client = [Diagnostics.Process]::Start($start)
    try {
        $trace = $client.StandardOutput.ReadToEndAsync()
        $client.StandardInput.WriteLine($spec)
        $client.StandardInput.Close()
        if (!$client.WaitForExit(60000)) { throw 'isolationtester timed out' }
        if ($client.ExitCode) { throw 'isolationtester failed' }
        $actual = ($trace.Result -split "`n" | ForEach-Object { $_.TrimEnd() }) -join "`n"
    } finally {
        if (!$client.HasExited) { $client.Kill() }
        $client.Dispose()
    }
    $expected = (Get-Content -LiteralPath "$PSScriptRoot\advance.out") -join "`n"
    if ($actual.TrimEnd() -cne $expected.TrimEnd()) {
        Write-Output $actual
        throw 'Unexpected isolation trace'
    }
    Write-Output 'PASS: A wins, B wins, rollback hands off to B.'
} finally {
    if ($M1) {
        $env:CLADE_M1_TEST_PASSWORD = $null
        $env:CLADE_M1_TEST_PORT = $null
        $env:CLADE_M1_TEST_DATA = $null
    }
    $env:PATH = $oldPath
    if (Test-Path -LiteralPath "$data\postmaster.pid") {
        & "$bin\pg_ctl.exe" -D $data -m fast -w -t 30 stop
        if ($LASTEXITCODE) { throw "Stop failed; inspect $dir" }
    }
    $resolved = (Resolve-Path -LiteralPath $dir).Path
    if ($resolved -ne (Join-Path $tmp $name)) { throw "Unexpected directory: $resolved" }
    Remove-Item -LiteralPath $resolved -Recurse -Force
}
