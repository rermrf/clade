# Windows-only local preview. Use a fresh powershell.exe process for each call.
[CmdletBinding()]
param(
    [Parameter(ParameterSetName='Invite',Mandatory)]
    [ValidateSet('safety','simplicity','source','approver')][string]$Invite,
    [Parameter(ParameterSetName='Stop',Mandatory)][switch]$Stop,
    [Parameter(ParameterSetName='Start')][int]$Port=7310
)
$ErrorActionPreference='Stop'
Set-Location -LiteralPath (Join-Path $PSScriptRoot '..\..')
$state=Join-Path $env:LOCALAPPDATA 'clade-m3-preview.clixml'
$env:CLADE_PROFILE='production'
$env:CLADE_WORKSPACE='preview'
$env:CLADE_PG_USER='clade_preview'
$env:CLADE_PG_DATABASE='clade_preview'
$env:CLADE_PG_PORT='55432'
$OutputEncoding=[Text.UTF8Encoding]::new($false)
$endpoint=docker context inspect --format '{{.Endpoints.docker.Host}}'
if ($LASTEXITCODE -or $endpoint -notmatch '^npipe:////\./pipe/') { throw 'Select a local Windows Docker context' }
$cli=Join-Path $PWD 'target\m3-preview\debug\clade.exe'
if ($Stop -or $Invite) {
    $info=Import-Clixml -LiteralPath $state
    if ($info.Project -notmatch '^clade-preview-[a-f0-9]{32}$' -or $info.Root -ne $PWD.Path -or $info.Endpoint -ne $endpoint) { throw 'Not this preview' }
    $project=$info.Project
    $env:CLADE_PG_PASSWORD=$info.Login.GetNetworkCredential().Password
    $process=Get-Process -Id $info.Server -ErrorAction SilentlyContinue
    if ($process -and ($process.Path -ne $cli -or $process.StartTime.Ticks -ne $info.Started)) { throw 'Server process changed' }
    if ($Stop) {
        if ($process) { Stop-Process -InputObject $process }
        docker --host $endpoint compose -f compose.yaml -p $project down --volumes --timeout 10
        if ($LASTEXITCODE) { throw 'Preview cleanup failed' }
        Remove-Item -LiteralPath $state
        return
    }
    if (!$process) { throw 'Preview not running' }
    $env:CLADE_PG_PORT=$info.DbPort
    & $cli invite $Invite $Invite
    exit $LASTEXITCODE
}
if (Test-Path -LiteralPath $state) { throw 'Preview already exists; stop it first' }
cargo build --locked --target-dir target/m3-preview
if ($LASTEXITCODE) { throw 'Cannot build preview' }
$project='clade-preview-'+[guid]::NewGuid().ToString('N')
$env:CLADE_PG_PASSWORD=[guid]::NewGuid().ToString('N')
$env:CLADE_WEB_PORT=$Port
$listener=[Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0)
try {
    $listener.Start()
    $env:CLADE_PG_PORT=$listener.LocalEndpoint.Port
} finally { $listener.Stop() }
$compose=@('--host',$endpoint,'compose','-f','compose.yaml','-p',$project)
try {
    docker @compose up --no-build --wait --wait-timeout 60 postgres
    if ($LASTEXITCODE) { throw 'Database failed' }
    & $cli migrate
    if ($LASTEXITCODE) { throw 'Migration failed' }
    foreach ($file in 'idea','design','plan') {
        & $cli apply "fixtures/m1/$file.json"
        if ($LASTEXITCODE) { throw 'Document failed' }
    }
    $yaml=[IO.File]::ReadAllText((Join-Path $PSScriptRoot 'review.yaml'))
    @{request_id='flow-1';command=@{op='workflow';base_rev=0;yaml=$yaml}} | ConvertTo-Json -Compress | & $cli apply -
    if ($LASTEXITCODE) { throw 'Flow failed' }
    & $cli apply fixtures/m3/propose.json
    if ($LASTEXITCODE) { throw 'Proposal failed' }
    $server=Start-Process -FilePath $cli -ArgumentList 'serve' -WindowStyle Hidden -PassThru
    if ($server.WaitForExit(1200)) { throw 'Server failed; try another -Port' }
    # Export-Clixml protects the credential with the current Windows user's DPAPI key.
    $password=ConvertTo-SecureString $env:CLADE_PG_PASSWORD -AsPlainText -Force
    $login=[PSCredential]::new($env:CLADE_PG_USER,$password)
    [pscustomobject]@{Project=$project;Root=$PWD.Path;Endpoint=$endpoint;Login=$login;
        Server=$server.Id;Started=$server.StartTime.Ticks;DbPort=$env:CLADE_PG_PORT} |
        Export-Clixml -LiteralPath $state -NoClobber
    Write-Output "http://localhost:$Port/"
} catch {
    if ($server -and !$server.HasExited) { Stop-Process -InputObject $server }
    docker @compose down --volumes --timeout 10
    throw
}
