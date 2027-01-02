# All suites run in a disposable Compose project, never in the dev database.
[CmdletBinding()]
param([switch]$Bootstrap, [switch]$M1, [switch]$M2, [switch]$M3, [switch]$M4, [switch]$M5,
    [ValidatePattern('^sha256:[a-f0-9]{64}$')][string]$GoImage,
    [ValidatePattern('^sha256:[a-f0-9]{64}$')][string]$RustImage,
    [ValidateSet('lost','stop','refused','slow','limited','tool')][string]$CodexFault, [switch]$CodexOffline, [switch]$CodexExperiment, [switch]$CodexHandoff, [switch]$AgentLoop, [switch]$AgentHandoff, [switch]$AgentStops, [switch]$LiveAdmission, [switch]$CladeCheckout, [switch]$Offline,
    [switch]$ContextIndex, [switch]$Handoff, [switch]$PeerDocker, [switch]$NativeHandoff, [switch]$PermitRecovery, [switch]$TrustedDelivery, [ValidateSet('conflict','exhausted','revoked')][string]$DeliveryFault, [ValidateSet('go','typescript','csv-current_page','csv-all_filtered')][string]$DeliverySample, [switch]$ServiceContracts,
    [ValidatePattern('^sha256:[a-f0-9]{64}$')][string]$PeerImage,
    [ValidatePattern('^sha256:[a-f0-9]{64}$')][string]$EditorImage,
    [ValidatePattern('^sha256:[a-f0-9]{64}$')][string]$ProcessorEditorImage,
    [ValidatePattern('^sha256:[a-f0-9]{64}$')][string]$ProcessorRustImage,
    [ValidatePattern('^[A-Za-z0-9][A-Za-z0-9_.-]{0,62}$')][string]$Peer)
if (@($M1,$M2,$M3,$M4,$M5 | Where-Object { $_.IsPresent }).Count -gt 1) { throw 'Select one milestone' }
if ($Bootstrap -and (!$Offline -or !$M3 -or $PSBoundParameters.Count -ne 3)) {throw 'Bootstrap requires only -M3 -Offline'}
if ($CodexExperiment -and (!$CodexOffline -or $CodexFault)) {throw 'Experiment mock requires standalone CodexOffline'}
if ($CodexFault -and !$CodexOffline) {throw 'CodexFault requires CodexOffline'}
if ($CodexHandoff -and (!$Offline -or !$AgentHandoff -or $CodexOffline -or $ServiceContracts -or ($PeerDocker -and $ProcessorEditorImage -cne 'sha256:ea3a10ef176087c7d1edb1527d2ef5e0096f5e6b0716aba30648d7b4aacbef44'))) {throw 'CodexHandoff requires an isolated AgentHandoff with pinned executor'}
if ($CodexOffline -and (!$Offline -or !$M3 -or !$AgentHandoff -or !$RustImage -or $PeerDocker -or $ServiceContracts)) { throw 'CodexOffline needs standalone offline local AgentHandoff with RustImage' }
if ($ServiceContracts -and (!$Offline -or !$M3 -or !$AgentHandoff -or !$RustImage -or $PeerDocker)) {throw 'ServiceContracts requires offline local M3 AgentHandoff and RustImage'}
if ($DeliveryFault -and (!$TrustedDelivery -or $DeliverySample)){throw 'DeliveryFault requires a standalone TrustedDelivery test'}
if ($DeliverySample -and !$TrustedDelivery){throw 'DeliverySample needs TrustedDelivery'}
if ($TrustedDelivery -and (!$Offline -or !$M3 -or $PeerDocker -or $PermitRecovery -or $NativeHandoff -or $GoImage -or $RustImage -or $ContextIndex)) {throw 'TrustedDelivery requires standalone offline M3'}
if ($PermitRecovery -and (!$Offline -or !$M3 -or $NativeHandoff -or $GoImage -or $RustImage -or $AgentLoop -or $AgentHandoff -or $ContextIndex)) { throw 'PermitRecovery requires standalone offline M3' }
if ($EditorImage -and !$PeerDocker) { throw 'EditorImage requires -PeerDocker' }
if ($PeerImage -and !$PeerDocker) { throw 'PeerImage requires -PeerDocker' }
if (($ProcessorEditorImage -or $ProcessorRustImage) -and (!$PeerDocker -or !$ProcessorEditorImage -or !$ProcessorRustImage)) {
    throw 'Both processor IDs and -M4 -Handoff -PeerDocker are required'
}
if($AgentStops -and (!$AgentLoop -or !$GoImage -or $LiveAdmission)){throw 'AgentStops requires only AgentLoop with GoImage'}
if($AgentHandoff -and (!$Offline -or $AgentLoop -or $CladeCheckout -or !(($M3 -and $RustImage) -or ($PeerDocker -and $ProcessorRustImage)))){throw 'AgentHandoff needs offline Rust workspace on M3 or dedicated M4 peer'}
if ($LiveAdmission -and !$AgentLoop){throw 'LiveAdmission requires AgentLoop'}
if ($AgentLoop -and (!$Offline -or !$M3 -or !($CladeCheckout -or $GoImage))){throw 'AgentLoop requires -Offline -M3 with GoImage or CladeCheckout'}
if ($GoImage -and $RustImage) { throw 'Select one processor image' }
if ($CladeCheckout -and (!$M3 -or !$RustImage)) {throw 'CladeCheckout requires standalone -M3 -RustImage'}
$processorImage = if ($RustImage) { $RustImage } else { $GoImage }
if ($processorImage -and (!$M3 -or $ContextIndex -or $NativeHandoff)) {throw 'Processor image requires standalone -M3'}
if ($NativeHandoff -and (!$M3 -or $ContextIndex)) { throw 'NativeHandoff requires -M3 without -ContextIndex' }
if ($ContextIndex -and !$M3) { throw 'ContextIndex requires -M3' }
if ($Handoff -and !$M4) { throw 'Handoff requires -M4' }
if ($PeerDocker -and (!$Handoff -or $PSBoundParameters.ContainsKey('Peer'))) { throw 'PeerDocker requires -M4 -Handoff without -Peer' }
if ($PSBoundParameters.ContainsKey('Peer') -and (!$Handoff -or !$Peer)) { throw 'Peer requires -M4 -Handoff and a trusted SSH alias' }
$ErrorActionPreference = 'Stop'
$name = 'clade-pg-' + [guid]::NewGuid().ToString('N')
$context = docker context show
if ($LASTEXITCODE) { throw 'Cannot determine local Docker context' }
$endpoint = docker context inspect $context --format '{{.Endpoints.docker.Host}}'
if ($LASTEXITCODE -or $endpoint -notmatch '^(npipe:////\./pipe/|unix:///)') { throw 'Select a local Docker context' }
$compose = @('--host', $endpoint, 'compose', '-f', 'compose.yaml', '-p', $name)
if ($PeerDocker) { $compose += @('-f', 'infra/peer/compose.yaml') }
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
if ($Offline) { $settings.CARGO_NET_OFFLINE = 'true' }
if ($M1 -or $M2 -or $M3 -or $M4 -or $M5) {
    $settings.CLADE_M1_TEST_PORT = $port
    $settings.CLADE_M1_TEST_PASSWORD = $password
    $settings.CLADE_M1_TEST_DATA = "/var/lib/postgresql/data/$name"
}
if ($M5) {
    $compose += @('-f','fixtures/m5/compose.yaml')
    foreach ($purpose in 'GITHUB','GATEWAY','CONTROL','HOOK') {
        $settings["CLADE_LAB_$purpose"] = [guid]::NewGuid().ToString('N')
    }
    $settings.CLADE_LAB_PORT = ''
}
if ($M4) {
    $compose += @('--profile','execution-test')
    $settings.CLADE_DOCKER_ENDPOINT=$endpoint
    $settings.CLADE_MODEL_NETWORK=''
    # Never infer remote execution from a caller's environment or Docker context.
    $settings.CLADE_M4_HANDOFF = if ($Handoff) { 'yes' } else { '' }
}
if ($M3) {
    $settings.CLADE_SHIPMENT_PAIR=if($TrustedDelivery -and !$DeliverySample){'yes'}else{''}
    $settings.CLADE_SHIPMENT_SAMPLE=$DeliverySample
    $settings.CLADE_DELIVERY_FAULT=$DeliveryFault
    $settings.CLADE_G5_CONTRACT = if($ServiceContracts){'yes'}else{''}
    $settings.CLADE_AGENT_LAB = if($CodexFault){"codex-$CodexFault"} elseif($CodexHandoff){'codex-pair'} elseif($CodexExperiment){'codex-experiment'} elseif($CodexOffline){'codex'} elseif($AgentHandoff){'handoff'} elseif($AgentStops){'stops'} elseif ($LiveAdmission){'admission'} elseif($AgentLoop){'loop'} else {''}
    $settings.CLADE_G2_PROCESSORS = if ($CladeCheckout) {'clade'} elseif ($GoImage) { 'go' } elseif ($RustImage) { 'rust' } else { '' }
    $settings.CLADE_RUST_POOL_IMAGE = if ($CladeCheckout) {$RustImage.Substring(7)} else {''}
    $settings.CLADE_M4_HANDOFF = if ($NativeHandoff) { 'yes' } else { '' }
    $settings.CLADE_DOCKER_ENDPOINT=$endpoint
    $settings.CLADE_MODEL_IMAGE=''
    $settings.CLADE_TEST_IMAGE=''
}
if ($PeerDocker) {
    $processorIds = @()
    $settings.CLADE_G2_PROCESSORS=''
    $settings.CLADE_AGENT_LAB=''
    if ($ProcessorRustImage) {
        $processorIds = @($ProcessorEditorImage,$ProcessorRustImage)
        foreach ($key in $processorIds) {
            $found=docker --host $endpoint image inspect --format '{{.Id}}' $key
            if ($LASTEXITCODE -or $found -cne $key) {throw 'Missing exact G2 peer image'}
        }
    }
    $editorSource=if ($EditorImage) { $EditorImage } else { 'clade-editor:offline' }
    $editorId=docker --host $endpoint image inspect --format '{{.Id}}' $editorSource
    if ($LASTEXITCODE -or $editorId -cnotmatch '^sha256:[a-f0-9]{64}$') { throw 'Missing trusted editor fixture' }
    $testId=docker --host $endpoint image inspect --format '{{.Id}}' node:22-bookworm-slim
    if ($LASTEXITCODE -or $testId -cnotmatch '^sha256:[a-f0-9]{64}$') { throw 'Missing local test image' }
    $settings.CLADE_MODEL_IMAGE=$editorId.Substring(7)
    $settings.CLADE_TEST_IMAGE=$testId.Substring(7)
    $settings.CARGO_NET_OFFLINE = 'true'
    $settings.CLADE_LANCE_CONTAINER = ''
}
if ($M3) { $settings.CLADE_LANCE_CONTAINER = '' }
if ($M2 -or $ContextIndex) {
    $compose += @('--profile', 'knowledge')
    $settings.CLADE_DOCKER_ENDPOINT = $endpoint
    $settings.CLADE_LANCE_CONTAINER = ''
    $settings.CLADE_EMBEDDINGS = 'local'
}
$previous = @{}
$builtEditor = $false
$builtPeer = $false
$builtDelivery = $false
function Invoke-LegacyPeer([string]$Case, [string]$Marker) {
    $result = @("docker:$peerId" | cargo test --locked --target-dir target/m1-integration -p clade --test postgres_m3 -- $Case --exact --ignored --nocapture --test-threads=1)
    $status = $LASTEXITCODE
    Write-Output $result
    if ($status -or !($result -cmatch '^test result: ok\. 1 passed; 0 failed;') -or !($result -cmatch $Marker)) {
        throw "Legacy peer did not verify $Case"
    }
}
function Invoke-NativeHandoff([string]$Selection) {
    $case = 'work::native::native_proofs_and_recovery'
    $mode = if ($PeerDocker) { 'docker-peer' } else { 'local-rehearsal' }
    $seen = @()
    $Selection | cargo test --locked --target-dir target/m1-integration -p clade --test postgres_m3 -- $case --exact --ignored --nocapture --test-threads=1 |
        ForEach-Object {
            Write-Output $_
            if ($_ -cmatch '^PASS: G1 verified (docker-peer|local-rehearsal) (sha1|sha256)$') {
                $seen += "$($Matches[1]):$($Matches[2])"
            }
        }
    # Cargo also returns zero for a stale --exact filter. Require both verified runs.
    if ($LASTEXITCODE -or ($seen -join ',') -cne "$($mode):sha1,$($mode):sha256") { throw 'G1 native candidate handoff failed' }
}
function Build-PeerBinary([string[]]$CargoArgs) {
    $artifacts = @(cargo @CargoArgs --locked --target-dir target/m1-integration --target x86_64-unknown-linux-musl -p clade-runner --message-format json-render-diagnostics |
        ForEach-Object {
            $record = $_ | ConvertFrom-Json
            if ($record.reason -eq 'compiler-artifact' -and $record.executable) { $record.executable }
        })
    if ($LASTEXITCODE -or $artifacts.Count -ne 1) { throw 'Expected one musl artifact; check the x86_64-unknown-linux-musl target' }
    return $artifacts[0]
}

Push-Location (Join-Path $PSScriptRoot '..\..')
try {
    foreach ($key in $settings.Keys) {
        $previous[$key] = [Environment]::GetEnvironmentVariable($key)
        [Environment]::SetEnvironmentVariable($key, $settings[$key])
    }
    $services = @('postgres')
    if ($M5) {
        docker --context $context build --network=none --pull=false --load -t "clade-m5:$name" ./fixtures/m5
        if ($LASTEXITCODE) { throw 'Delivery lab build failed' }
        $builtDelivery = $true
        $services += 'delivery'
    }
    if ($PeerDocker) {
        # Only the opt-in overlay runs a privileged daemon. It has a private
        # cgroup namespace, no network, and only a disposable data volume.
        $previous.CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER = $env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER
        $env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER = 'rust-lld'
        $linuxAgent = Build-PeerBinary @('build','--bin','clade-agentd')
        $linuxCheck = Build-PeerBinary @('test','--no-run','--lib')
        # Privileged runs never build or pull. Resolve the separately prepared,
        # trusted local peer by immutable ID before giving it a per-run tag.
        $sourceImage=if ($PeerImage) { $PeerImage } else { 'clade-m4-peer:offline' }
        $imageId = docker --host $endpoint image inspect --format '{{.Id}}' $sourceImage
        if ($LASTEXITCODE -or $imageId -cnotmatch '^sha256:[a-f0-9]{64}$') { throw 'Missing offline peer image' }
        $sourceTags = docker --host $endpoint image inspect --format '{{json .RepoTags}}' $imageId | ConvertFrom-Json
        if ($LASTEXITCODE -or !($sourceTags | Where-Object { $_ -and $_ -notmatch '^<none>|^clade-m4-peer:clade-pg-' })) { throw 'Offline peer needs its own retained source tag' }
        $peerConfig = docker --host $endpoint image inspect --format '{{json .Config}}' $imageId | ConvertFrom-Json
        $unexpectedVolume = $peerConfig.Volumes -and ($peerConfig.Volumes.PSObject.Properties.Name | Where-Object { $_ -cne '/var/lib/docker' })
        if ($LASTEXITCODE -or ($peerConfig.Entrypoint -join ' ') -cne '/usr/local/bin/dind dockerd --host=unix:///var/run/docker.sock --bridge=none --iptables=false --ip6tables=false --ip-forward=false --ip-masq=false' -or $peerConfig.Cmd -or $unexpectedVolume) { throw 'Invalid offline peer image' }
        docker --host $endpoint image tag $imageId "clade-m4-peer:$name"
        if ($LASTEXITCODE) { throw 'Cannot tag offline peer' }
        $builtPeer = $true
        $services += 'peer'
    }
    if ($M4) {
        if ($PeerDocker -or $Offline) {
            # Never fetch tools or replace the shared tag during a privileged rehearsal.
            docker --host $endpoint image inspect clade-executor:0.180.0 --format '{{.Id}}'
        } else {
            docker --context $context build --load -t clade-executor:0.180.0 ./infra/runner
        }
        if ($LASTEXITCODE) { throw 'Executor build failed' }
        $services += 'model'
    }
    if ($M2 -or $ContextIndex) {
        if ($Offline) {
            docker --host $endpoint image inspect clade-lance:0.40.0-v1 --format '{{.Id}}'
        } else {
            docker --context $context build --load -t clade-lance:0.40.0-v1 ./infra/lance
        }
        if ($LASTEXITCODE) { throw 'Cannot build Lance SDK' }
        $services += 'lance'
    }
    $pull = @()
    if ($PeerDocker -or $Offline) { $pull = @('--pull','never') }
    docker @compose up @pull --no-build --wait --wait-timeout 60 @services
    if ($LASTEXITCODE) { throw 'Compose services failed to start' }

    if ($M4) {
        if ($PeerDocker) {
            $peerId = docker @compose ps -q peer
            if ($LASTEXITCODE -or $peerId -cnotmatch '^[a-f0-9]{64}$') { throw 'Missing peer ID' }
            $previous.CLADE_M4_EXECUTOR_ID = $env:CLADE_M4_EXECUTOR_ID
            $env:CLADE_M4_EXECUTOR_ID = docker --host $endpoint image inspect clade-executor:0.180.0 --format '{{.Id}}'
            if ($LASTEXITCODE -or $env:CLADE_M4_EXECUTOR_ID -cnotmatch '^sha256:[a-f0-9]{64}$') { throw 'Missing executor image ID' }
            node tests/browser/docker-peer.cjs $name $peerId $linuxAgent $linuxCheck @processorIds
            if ($LASTEXITCODE) { throw 'Peer setup or isolation check failed' }
        }
        $env:CLADE_MODEL_NETWORK=docker --host $endpoint network inspect --format '{{.Id}}' "${name}_execution"
        if ($LASTEXITCODE -or $env:CLADE_MODEL_NETWORK -notmatch '^[a-f0-9]{64}$') { throw 'Missing isolated test network' }
        cargo build --locked --target-dir target/m1-integration -p clade-runner
        if ($LASTEXITCODE) { throw 'Runner build failed' }
        if ($PeerDocker -and $ProcessorRustImage) {
            $env:CLADE_G2_PROCESSORS='peer'
            if ($AgentHandoff) { $env:CLADE_AGENT_LAB=if($CodexHandoff){'codex-pair'}else{'handoff'} }
            $env:CLADE_MODEL_IMAGE=$ProcessorEditorImage.Substring(7)
            $env:CLADE_TEST_IMAGE=$ProcessorRustImage.Substring(7)
            $out=@("docker:$peerId" | cargo test --locked --offline --target-dir target/m1-integration -p clade --test postgres_m3 -- work::processors::registered_processing --exact --ignored --nocapture --test-threads=1)
            $status=$LASTEXITCODE
            Write-Output $out
            if ($AgentHandoff) { $env:CLADE_AGENT_LAB='' }
            $expected=if($CodexHandoff){'PASS: G5.5 handoff docker-peer'}elseif($AgentHandoff){'PASS: G3 agent handoff docker-peer'}else{'PASS: G2 processor handoff '}
            if ($status -or !($out -cmatch $expected) -or !($out -cmatch 'PASS independent H=') -or !($out -cmatch '^test result: ok\. 1 passed; 0 failed;')) {throw 'G2 handoff evidence missing'}
            $env:CLADE_G2_PROCESSORS=''
            $env:CLADE_MODEL_IMAGE=$settings.CLADE_MODEL_IMAGE
            $env:CLADE_TEST_IMAGE=$settings.CLADE_TEST_IMAGE
        }
        cargo test --locked --target-dir target/m1-integration -p clade-runner --lib -- --ignored --nocapture --test-threads=1
        if ($LASTEXITCODE) { throw 'Executor isolation failed' }
        # Only this invocation's explicit argument can opt in to SSH. An
        # inherited environment variable is never a remote selector.
        $selection = if ($PeerDocker) { "docker:$peerId" } elseif ($Peer) { "peer:$Peer" } else { 'local' }
        $selection | cargo test --locked --target-dir target/m1-integration -p clade --test postgres_m4 -- --ignored --nocapture --test-threads=1
        if ($LASTEXITCODE) { throw 'M4 integration failed' }
        if ($PeerDocker) {
            # Like the M4 selector, never infer Docker access from inherited settings.
            Invoke-LegacyPeer 'work::context::leased_sections_and_recorded_turns' 'PASS: clade\.device\.v2 distinct engines'
            Invoke-LegacyPeer 'work::candidate::editor_seals_one_reconstructible_tree' 'PASS: offline verification after both peer roots removed'
            Invoke-NativeHandoff "docker:$peerId"
        }
        if ($Handoff) {
            node --test tests/browser/handoff.test.cjs
            if ($LASTEXITCODE) { throw 'Handoff evidence checks failed' }
        }
        return
    }

    if ($M5) {
        $address = docker @compose port delivery 8080
        if ($LASTEXITCODE -or $address -notmatch '^127\.0\.0\.1:(\d+)$') { throw 'Missing delivery lab port' }
        $env:CLADE_LAB_PORT = $Matches[1]
        cargo test --locked --features delivery-lab --target-dir target/m1-integration --test postgres_m5 -- --ignored --nocapture --test-threads=1
        if ($LASTEXITCODE) { throw 'M5 integration failed' }
        return
    }
    if ($M2 -or $ContextIndex) {
        $env:CLADE_LANCE_CONTAINER = docker @compose ps -q lance
        if ($LASTEXITCODE -or $env:CLADE_LANCE_CONTAINER -notmatch '^[a-f0-9]{64}$') { throw 'Missing Lance container' }
    }
    if ($Bootstrap) {
        cargo test --offline --locked --target-dir target/m1-integration -p clade --test bootstrap -- --ignored --nocapture --test-threads=1
        if ($LASTEXITCODE) { throw 'Bootstrap registration failed' }
        return
    }
    if ($M3) {
        $testImage=docker --host $endpoint image inspect node:22-bookworm-slim --format '{{.Id}}'
        if ($LASTEXITCODE -or $testImage -cnotmatch '^sha256:[a-f0-9]{64}$') { throw 'Missing local Node test image' }
        $editorPath = if ($TrustedDelivery){'./fixtures/m5-5/delivery/editor'} elseif ($AgentLoop -or $AgentHandoff){'./fixtures/m5-5/agent'} elseif ($processorImage) {'./fixtures/m5-5/processors'} else {'./fixtures/m5-5/editor'}
        if ($processorImage) {
            $testImage=docker --host $endpoint image inspect $processorImage --format '{{.Id}}'
            if ($LASTEXITCODE -or $testImage -cne $processorImage) { throw 'Missing exact offline processor' }
        }
        if ($CodexOffline -or $CodexHandoff) {
            $pinned='sha256:ea3a10ef176087c7d1edb1527d2ef5e0096f5e6b0716aba30648d7b4aacbef44'
            $modelImage=docker --host $endpoint image inspect $pinned --format '{{.Id}}'
            if ($LASTEXITCODE -or $modelImage -cne $pinned) {throw 'Missing pinned Codex 0.180.0'}
        } else {
        $sampleArg=if($DeliverySample){@('--build-arg',"SAMPLE=$DeliverySample")}else{@()}
        docker --context $context build --network=none --pull=false --load -t "clade-editor:$name" @sampleArg $editorPath
        if ($LASTEXITCODE) { throw 'Editor build failed' }
        $builtEditor=$true
        $modelImage=docker --host $endpoint image inspect "clade-editor:$name" --format '{{.Id}}'
        if ($LASTEXITCODE -or $modelImage -cnotmatch '^sha256:[a-f0-9]{64}$') { throw 'Missing editor image' }
        }
        $env:CLADE_MODEL_IMAGE=$modelImage.Substring(7)
        $env:CLADE_TEST_IMAGE=$testImage.Substring(7)
        $integrationTarget = if ($CodexOffline -or $CodexHandoff) { 'target/codex-integration' } else { 'target/m1-integration' }
        cargo build --locked --target-dir $integrationTarget -p clade-runner
        if ($LASTEXITCODE) { throw 'Reader build failed' }
        if ($processorImage) {
            $out=@(cargo test --locked --target-dir $integrationTarget --test postgres_m3 -- work::processors::registered_processing --exact --ignored --nocapture --test-threads=1)
            $status=$LASTEXITCODE
            Write-Output $out
            $language = if ($CladeCheckout) { 'Clade' } elseif ($RustImage) { 'Rust' } else { 'Go' }
            if ($AgentLoop -or $AgentHandoff) {
                if ($ServiceContracts -and !($out -cmatch 'PASS: G5 signed Local continuation')) {throw 'Missing service evidence'}
                $expected=if($CodexFault){"PASS: G5.5 fault codex-$CodexFault"}elseif ($CodexHandoff){'PASS: G5.5 handoff local-rehearsal'}elseif ($CodexOffline){'PASS: G5.5 offline sealed'}elseif ($AgentHandoff){'PASS: G3 agent handoff local-rehearsal'}elseif($AgentStops){'PASS: G3 budget stop'}elseif($LiveAdmission){'PASS: G3 live admission, no inference'}else{"PASS: G3 sealed $language "}
                if ($status -or !($out -cmatch $expected) -or (!$LiveAdmission -and !$AgentStops -and !$CodexFault -and !($out -cmatch 'PASS independent H=')) -or !($out -cmatch '^test result: ok\. 1 passed; 0 failed;')) {throw 'Agent evidence missing'}
                return
            }
            if ($status -or !($out -cmatch "PASS: G2 isolated $language ") -or !($out -cmatch 'PASS independent H=') -or !($out -cmatch '^test result: ok\. 1 passed; 0 failed;')) {throw 'Processor evidence missing'}
            return
        }
        if ($NativeHandoff) {
            Invoke-NativeHandoff 'local'
            return
        }
        if ($TrustedDelivery) {
            cargo test --locked --offline --target-dir target/m1-integration --test postgres_m3 -- work::publication::trusted_delivery --exact --ignored --nocapture --test-threads=1
            if ($LASTEXITCODE) {throw 'Delivery failed'}
            return
        }
        if ($PermitRecovery) {
            cargo test --locked --offline --features delivery-lab --target-dir target/m1-integration --test postgres_m3 -- permit_recovery --ignored --nocapture --test-threads=1
            if ($LASTEXITCODE) {throw 'Permit recovery failed'}
            return
        }
        cargo test --locked --target-dir target/m1-integration --test postgres_m3 -- --ignored --nocapture --test-threads=1
        if ($LASTEXITCODE) { throw 'M3 integration failed' }
        return
    }

    if ($M1 -or $M2) {
        $suite = 'postgres_m1'
        if ($M2) {
            $suite = 'postgres_m2'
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
        $cleanupFailures = @()
        try {
            docker @compose down --volumes --timeout 10
            if ($LASTEXITCODE) { throw "Compose exit $LASTEXITCODE" }
        } catch { $cleanupFailures += "project ${name}: $_" }
        if ($builtDelivery) {
            try {
                docker --host $endpoint image rm "clade-m5:$name"
                if ($LASTEXITCODE) { throw "Docker exit $LASTEXITCODE" }
            } catch { $cleanupFailures += "delivery image: $_" }
        }
        if ($builtEditor) {
            try {
                docker --host $endpoint image rm "clade-editor:$name"
                if ($LASTEXITCODE) { throw "Docker exit $LASTEXITCODE" }
            } catch { $cleanupFailures += "editor image: $_" }
        }
        if ($builtPeer) {
            try {
                docker --host $endpoint image rm "clade-m4-peer:$name"
                if ($LASTEXITCODE) { throw "Docker exit $LASTEXITCODE" }
            } catch { $cleanupFailures += "image clade-m4-peer:${name}: $_" }
        }
        if ($cleanupFailures.Count) { throw ("Cleanup failed: " + ($cleanupFailures -join ', ')) }
    } finally {
        foreach ($key in $previous.Keys) {
            [Environment]::SetEnvironmentVariable($key, $previous[$key])
        }
        Pop-Location
    }
}
