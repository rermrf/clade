# All suites run in a disposable Compose project, never in the dev database.
[CmdletBinding()]
param([switch]$M1, [switch]$M2, [switch]$M3, [switch]$M4)
if (@($M1,$M2,$M3,$M4 | Where-Object { $_.IsPresent }).Count -gt 1) { throw 'Select one milestone' }
$ErrorActionPreference = 'Stop'
$name = 'clade-pg-' + [guid]::NewGuid().ToString('N')
$context = docker context show
if ($LASTEXITCODE) { throw 'Cannot determine local Docker context' }
$endpoint = docker context inspect $context --format '{{.Endpoints.docker.Host}}'
if ($LASTEXITCODE -or $endpoint -notmatch '^(npipe:////\./pipe/|unix:///)') { throw 'Select a local Docker context' }
$compose = @('--host', $endpoint, 'compose', '-f', 'compose.yaml', '-p', $name)
$listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
try {
    $listener.Start()
    $port = $listener.LocalEndpoint.Port
} finally { $listener.Stop() }

$password = [guid]::NewGuid().ToString('N')
$settings = @{
    CLADE_PG_USER = 'clade_m0'
    CLADE_PG_DATABASE = 'postgres'
    CLADE_PG_PASSWORD = $password
    CLADE_PG_PORT = $port
}
if ($M1 -or $M2 -or $M3 -or $M4) {
    $settings.CLADE_M1_TEST_PORT = $port
    $settings.CLADE_M1_TEST_PASSWORD = $password
    $settings.CLADE_M1_TEST_DATA = "/var/lib/postgresql/data/$name"
}
if ($M4) {
    $compose += @('--profile','execution-test')
    $settings.CLADE_DOCKER_ENDPOINT=$endpoint
    $settings.CLADE_MODEL_NETWORK=''
}
if ($M2) {
    $compose += @('--profile', 'knowledge')
    $settings.CLADE_DOCKER_ENDPOINT = $endpoint
    $settings.CLADE_LANCE_CONTAINER = ''
    $settings.CLADE_EMBEDDINGS = 'local'
}
$previous = @{}
Push-Location (Join-Path $PSScriptRoot '..\..')
try {
    foreach ($key in $settings.Keys) {
        $previous[$key] = [Environment]::GetEnvironmentVariable($key)
        [Environment]::SetEnvironmentVariable($key, $settings[$key])
    }
    $services = @('postgres')
    if ($M4) {
        docker --context $context build --load -t clade-executor:0.180.0 ./infra/runner
        if ($LASTEXITCODE) { throw 'Executor build failed' }
        $services += 'model'
    }
    if ($M2) {
        docker --context $context build --load -t clade-lance:0.40.0-v1 ./infra/lance
        if ($LASTEXITCODE) { throw 'Cannot build Lance SDK' }
        $services += 'lance'
    }
    docker @compose up --no-build --wait --wait-timeout 60 @services
    if ($LASTEXITCODE) { throw 'PostgreSQL container failed to start' }

    if ($M4) {
        $env:CLADE_MODEL_NETWORK=docker --host $endpoint network inspect --format '{{.Id}}' "${name}_execution"
        if ($LASTEXITCODE -or $env:CLADE_MODEL_NETWORK -notmatch '^[a-f0-9]{64}$') { throw 'Missing isolated test network' }
        cargo build --locked --target-dir target/m1-integration -p clade-runner
        if ($LASTEXITCODE) { throw 'Runner build failed' }
        cargo test --locked --target-dir target/m1-integration -p clade-runner --lib -- --ignored --nocapture --test-threads=1
        if ($LASTEXITCODE) { throw 'Executor isolation failed' }
        cargo test --locked --target-dir target/m1-integration -p clade --test postgres_m4 -- --ignored --nocapture --test-threads=1
        if ($LASTEXITCODE) { throw 'M4 integration failed' }
        return
    }

    if ($M3) {
        cargo test --locked --target-dir target/m1-integration --test postgres_m3 -- --ignored --nocapture --test-threads=1
        if ($LASTEXITCODE) { throw 'M3 integration failed' }
        return
    }

    if ($M1 -or $M2) {
        $suite = 'postgres_m1'
        if ($M2) {
            $suite = 'postgres_m2'
            $env:CLADE_LANCE_CONTAINER = docker @compose ps -q lance
            if ($LASTEXITCODE -or $env:CLADE_LANCE_CONTAINER -notmatch '^[a-f0-9]{64}$') { throw 'Missing Lance container' }
        }
        # Keep CARGO_BIN_EXE_clade separate from concurrent default builds.
        cargo test --locked --features simulation --target-dir target/m1-integration --test $suite -- --ignored --nocapture --test-threads=1
        if ($LASTEXITCODE) { throw "$suite integration failed" }
        return
    }

    # The Debian image ships isolationtester. Connect over the container's
    # Unix socket without inheriting the host's libpq settings.
    $tester = '/usr/lib/postgresql/17/lib/pgxs/src/test/isolation/isolationtester'
    $OutputEncoding = [Text.UTF8Encoding]::new($false)
    $spec = (Get-Content -Raw -LiteralPath "$PSScriptRoot\advance.spec").Replace("`r", '')
    $trace = $spec | docker @compose exec -T -e 'PGOPTIONS=-c statement_timeout=15000' postgres timeout 60 $tester 'user=clade_m0 dbname=postgres connect_timeout=5'
    if ($LASTEXITCODE) { throw 'isolationtester failed or timed out' }
    $actual = ($trace | ForEach-Object { $_.TrimEnd() }) -join "`n"
    $expected = (Get-Content -LiteralPath "$PSScriptRoot\advance.out") -join "`n"
    if ($actual.TrimEnd() -cne $expected.TrimEnd()) {
        Write-Output $actual
        throw 'Unexpected isolation trace'
    }
    Write-Output 'PASS: A wins, B wins, rollback hands off to B.'
} finally {
    try {
        # Only remove the volume of this run's random project, never clade-dev.
        docker @compose down --volumes --timeout 10
        if ($LASTEXITCODE) { throw "Could not clean up test project $name" }
    } finally {
        foreach ($key in $previous.Keys) {
            [Environment]::SetEnvironmentVariable($key, $previous[$key])
        }
        Pop-Location
    }
}
