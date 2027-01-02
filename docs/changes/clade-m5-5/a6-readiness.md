# M5.5.G5.5-A6 · 独立 Rust 盲样启动与对账

2027-01-02 · [唯一实施计划及记录](plan.md#g55-live) · [spec/3 §12](spec.md#autonomy) · [实验 X1–X6](../clade-codex-autonomy/research.md)

**真实出站关闭。** 本轮用户仅限专属服务上的 A6 微仓实验授权，单次全实验最高 0.50 USD，累计最高 2.00 USD，包含探测，单并发。原凭据有暴露风险，已停用并隔离。没有向远端发请求。 已实现固定 OpenAI Responses 出口、真实形状的无费预检、工作单接入、独立审查及冷验接口。本机验证的是合成推理、真实 Codex App Server 和真实隔离 Rust。没有试发或核价探测。A6 仍待验证。禁止直接运行下面标为需授权的部分。工程复验的[快照和边界](plan.md#g55-live)涵盖离线工作单、真实请求选项及独立服务回环签名否决。尚未跑通真实身份下的端到端调用、审批、人工签发和核账。B0 已用毕，实验不需要 GitHub、外部 CI、部署、DinD 或个人模型账户。

## 专属兼容服务的附加条件

[兼容适配器](../../../infra/a6/compatible.cjs)要求带可验证服务证书的 HTTPS 域名，固定 `/v1` 和一个端点。原非回环 HTTP 地址不可用，不能据模型名判断真实厂商、协议或费用。原文件未进入本地 Git，因 ACL 允许其他用户读取而使用 [隔离脚本](../../../infra/a6/quarantine.ps1)将原配置封存为仓库外仅限当前 Windows 用户的 DPAPI 密文，验证后移除明文。此密文无启用入口。必须先由管理者撤销旧密钥。替换凭据由独立服务账户在仓库、工作树、权限材料、备份和账本目录外创建，仅给网关身份读权限，勿再写入仓库或聊天。

沿用下文 `gateway.json`，第三方服务额外配置如下，值均为无效示例。删除可选字段才使用原官方流程，不能通过失败回退切换身份。配置、报价及 B1/B2 要按专属服务重新冻结。

```json
{
  "compatible":{"id":"dedicated","base_url":"https://provider.invalid/v1","protocol":"responses"},
  "model":"approved-model",
  "credential_file":"C:/RestrictedGateway/project.key"
}
```

- `account` 使用独立 `proj_` 逻辑项目 ID，增加 `provider`、`protocol`、`endpoint`、`model`，分别与 id、协议、完整 URL、模型精确相等。只能使用一个共享账本与外置水位。limit 不超过 2000000，许可 total 不超过 500000，均以微美元计。若八次逐请求最大预占之和超过上限直接停止。不得换账本或另开探测绕过累计限额。
- `terms.json` 还要绑定相同 compatible 和经独立核验的 protocol_evidence 摘要。必须确认专属服务的项目归属、精确模型、真实费率、用量细项、服务层、完整输入封装上界、存储政策和请求查证。下文官方示例价格不能套用。只向已签 URL 发送授权头，无额外官方项目头。
- `responses` 使用 `/responses`。仅当核准 Chat Completions 时签 `chat`，使用 `/chat/completions`，非流式、无工具、单选择、严格 JSON Schema、max_completion_tokens、明确用量和原生请求/响应 ID。choice_0 只标识本地选择索引，无原生 Responses item 资格。两者都保留 Codex 空工具线程。拒绝重定向、模型变化、未知计费和隐式重试。
- 最小连通性实验仅可在完成替换、独立签署和核价后，在 compatible 中另签 `probe=true`，使用独立工单。网关账本只允许一个实际出站请求，第二轮会被拒绝并停止。资金预检仍按完整八轮保守预占，计入同一总额。证据限网络、身份、结构及计量。没有自主修改、独立冷验与签署的结果不得计为正式 A6。当前真实请求数、用量与费用为零，未生成真实 Diff。

## 1. 无费复验与身份分隔

在受信专机使用 Node 24.10.0（内置 node:sqlite，实验性 API）、Git、已锁 Rust 工具链、离线镜像及已准备的 [G2 环境](../../../fixtures/m5-5/processors/README.md)。以下命令从仓库根目录启动，使用不带个人账户、代理、Node 预加载或额外证书的干净环境。不要通过管道或日志打印密钥。PowerShell 例子用绝对路径。遇非零退出立即停止。

```powershell
cargo build --workspace --locked --offline
node --test tests/browser/a6.test.cjs
$env:DOCKER_CONTEXT = 'kiri'
$env:CLADE_TEST_IMAGE = '786c9d8bfc0186b868cb621a650ee9066803ecf7a138dc294a5d8d127bfe6e2a'
$rust = 'sha256:' + $env:CLADE_TEST_IMAGE
docker image inspect --format '{{.Id}}' clade-executor:0.180.0 $rust
powershell -NoProfile -File tests/postgres/check.ps1 -Offline -M3 -AgentHandoff -CodexOffline -CodexExperiment -RustImage $rust
```

上面最后一条命令只启动一次性 PostgreSQL、虚拟 WebAuthn、无上游模拟 HTTP、真实 0.180.0 和 G2 非特权容器。模拟对端在 [tests/browser](../../../tests/browser/a6-provider.cjs)，无真实密钥、无出站资格。其轮次、错误和用量都是测试向量。独立冷验运行实际 [experiment-verify](../../../crates/runner/src/experiment.rs)，评审为源码策略。核对 [A5 历史复验](../../../fixtures/m5-5/README.md#codex-offline)时去掉 -CodexExperiment。任何真实实验环境不得加载 tests 下的脚本或生成的答案。

| 身份 | 配置及边界 |
|---|---|
| 专用管理员和控制端 | 独立非模拟 PostgreSQL、无 simulation / delivery-lab 的默认构建、WebAuthn、可信时钟、仓外授权根和完整原生 Git 基线。数据库设置 CLADE_PG_USER、CLADE_PG_DATABASE、CLADE_PG_PORT、CLADE_PG_PASSWORD、CLADE_WORKSPACE。CLADE_WEB_PORT 默认 7310。使用机密注入。不给浏览器或项目数据库所有者以外的进程数据库凭据 |
| 推理网关 | 仅网关服务账号可读 CLADE_A6_PROJECT_KEY_FILE 指向的绝对路径。独立 OpenAI API 项目专用服务身份，最小 Responses 创建权限，项目没有其他计费使用者。仅接受 sk-proj- 前缀的独立项目密钥。原始 ASCII 项目密钥指纹须与已签 identity 一致，其他前缀或认证协议直接拒绝。网关只发一次 TLS POST 到 https://api.openai.com/v1/responses ，固定主机、系统信任边界、项目头、模型、服务层，无代理、跳转、自动重试和切换。主机另做目的地出站隔离。禁止读取个人 CODEX_HOME、环境 API Key 或登录态。官方浏览器、设备码、ChatGPT 登录和个人订阅在此路径均未接入 |
| 受信设备宿主 | 只给本机设备令牌、G2 登记镜像、设备私有根、Docker 端点、宿主见证密钥和许可引用。Codex 使用空临时线程与本地 clade-local 桥。模型、编译和测试进程均无宿主套接字、项目密钥、签发权或外网。模型无仓库挂载，所有编辑和测试由 Clade 控制 |
| 独立人工评审和验证者 | 核对 H 的评审席位另持 Ed25519 私钥，与 B1、B2 分人分钥。验证者用只读 H、独立 scratch、持久 verifier ledger、受保护测试、外置隐藏包和固定 runner。签发进程与受测作业隔离。新工作单只接受 Local，实验件不授予交付权 |

## 2. 准备独立盲样与配置

以下操作只在受信仓外目录创建实验材料，不产生推理费用。示例 C:\CladeA6 为新建的受限实验根。先准备 permits、books 等空目录，W:\A6 为**另一个故障域**中只准追加的独立见证根。目录和服务程序不可由设备或项目修改。示例均需替换为该次实验材料。文件 UTF-8 无 BOM，签名原文无尾换行。文件名与 SHA-256 使用小写。用独立进程分发不同角色的环境，不要在同一个继承所有变量的终端启动所有服务。

```powershell
$root = 'C:\CladeA6'
$env:CLADE_TEST_IMAGE = '786c9d8bfc0186b868cb621a650ee9066803ecf7a138dc294a5d8d127bfe6e2a'
$gw = "$root\gateway.json"
$agent = (Resolve-Path .\target\debug\clade-agentd.exe).Path
$utf8 = [Text.UTF8Encoding]::new($false)
[IO.File]::WriteAllText("$root\contract.json", (& $agent experiment-contract), $utf8)
[IO.File]::WriteAllText("$root\processors.json", (& $agent experiment-processors), $utf8)
node infra/a6/cli.cjs prepare "$root\blind"
```

[prepare](../../../infra/a6/blind.cjs) 仅接受全新仓外绝对目录。生成两个不含解法的独立 SHA-1 小仓，类型或下划线规则不同，随机选定一个，留下 selected.json。取选中分支目录内 repository 的 B、section.md 和仓外 black-box.rs。由独立人员复核抽样及验收包，禁止给模型另一样本、黑盒、脚本、固定补丁或操作顺序。B 内 tests/protected.rs 为不可写的独立 Cargo 集成测试，不受 lib.rs 是否声明测试模块影响。仅冷验在核 H/T/D 后加入 tests/a6_hidden.rs。两个检查均须实际执行且通过。

**gateway.json** 示例。先留 policy 为空，plan 后填入摘要。account 是 Clade 分配给专属项目的余额和速率，不信赖提供方的项目软预算。不能为既有项目重建新账本。真实见证目录由 init 首次创建，其父级必须存在且不得位于数据库备份树。根目录 ACL、恢复隔离和防回滚由管理员核实，换路径或可同时回滚的快照均不合规。

```json
{
  "directory":"C:/CladeA6/permits",
  "contract":"C:/CladeA6/contract.json",
  "ledger":"C:/CladeA6/books/project.db",
  "policy":"",
  "account":{
    "witness":"W:/A6/project-history",
    "project":"proj_REPLACE","source":"real","currency":"USD",
    "input":204800,"output":32768,"limit":134352,"rpm":8,"tpm":300000
  }
}
```

**meta.json** 模板。所有尖括号和时间零值均为故意无法通过的占位。金额仅演示历史算例，按下节核定，保持与 gateway.json 一致。processors 取 experiment-processors 导出的 fingerprint，不能从测试审批复制。reviewer 为独立评审者原始 32 字节公钥的小写十六进制。identity、proxy_key 和 receipt_key 为三个不同凭据的 SHA-256，取实际字节，提供方文件去掉首尾空白。分别由托管人员交付指纹。

```json
{
  "workspace":"library","repo_id":"shelves","order":"experiment-1",
  "base":{"algorithm":"sha1","value":"〈B〉"},"suite":"〈黑盒摘要〉",
  "processors":"〈处理器摘要〉","data_class":"〈登记值〉",
  "generation":1,"port":18082,
  "identity":"〈项目身份指纹〉","proxy_key":"〈网关证明指纹〉",
  "receipt_key":"〈宿主见证指纹〉","reviewer":"〈评审公钥〉",
  "terms":"〈terms.json 原始文件摘要〉",
  "region":"〈经核准地区〉","retention":"〈留存规则版本〉","destruction":"〈销毁规则版本〉",
  "expires_ms":0,"single":16794,"total":134352,
  "price":{"currency":"USD","version":"〈报价版本〉","until":0,
           "input":400000,"cached":100000,"output":1600000,"fixed":0}
}
```

**permits/terms.json** 由责任人审阅真实服务资料后封存。字段 model、tier、identity、project、price、endpoint 与最终许可完全相同，until 为覆盖许可期限的 UTC 毫秒。另含 max_output_tokens=4096、envelope_bytes=24576、tokens_per_byte=1、extra_tokens（1–1024）、usage="responses-usage/v1"。token_evidence、price_evidence、reconciliation、retention_evidence 分别填独立核验资料的 SHA-256。必须能核查原件、服务实际身份、模型可用性、分词与包装上界、费用与争议处理、地区和留存。程序验证绑定关系，无法凭摘要判断外部材料真实性。**当前缺经核验的真实包装上界与当期费率，不能把示例值当作已证事实。** 未能获得可靠上界时保持禁发，需重做预算方案或更换经批准的计量方法。

```powershell
[IO.File]::WriteAllText("$root\permit.json", (node infra/a6/cli.cjs template $gw "$root\meta.json"), $utf8)
node infra/a6/cli.cjs plan $gw "$root\permit.json"
node infra/a6/cli.cjs init $gw
```

template 和 plan 不接触项目密钥。init 仅用于首次建立全新专属账户，任何失败先核实文件和见证水位，禁止覆盖、删除或重复初始化来恢复额度。

## 3. 登记工作单和双授权

1. 按[工作单](../../../fixtures/m5-5/README.md#work)、[G1 原生登记](../../../fixtures/m5-5/README.md#native)与[G3 角色安装](../../../fixtures/m5-5/agent/README.md)完成 migrate、管理员登记、知识与计划、Profile、AcceptanceSpec、M3 审批图、设备席位。使用独立 live 安装，工作区、仓库、单号均与本次许可相同。仅登记无私人资料的最小任务、必要文档、规则和验收合同。仅一项必需候选检查，对应 Rust 自测组件，期望 exit 0。核对签前全部强制输入的可披露性。独立 section.md 登记为按需读取的唯一规范章节，禁止把其答案或 types.rs 放入必需材料。
2. 用 CLADE_BASELINE_REPO 指向选中仓库，执行 baseline stage、verify、pin。授权 schema 2，完整 B，锁文件和 Cargo.toml 索引，Local 服务，model_permit 使用生成的 permit.json。按导出 processors 设置工具链和编译投影，required_code 为空。读取只含 src/lib.rs、src/normalize.rs、src/types.rs。仅可修改 lib.rs 和新增 normalize.rs。reader 设 turns=8、reads=48、tokens=524288、context_bytes=262144（后三项在 authority 顶层），两个尝试，实验样本预算 360 秒、单步 20 秒。local_services 的 assertions 使用空对象，受保护文件由 B 及独立黑盒摘要绑定。把[设备能力模板](../../../fixtures/m5-5/processors/cap.json)复制到仓外，按登记仓库、池和 Linux AMD64 核实 cap.json。三审与非作者签批必须经 WebAuthn。不得加载测试安装或直接写审批记录。
3. 以 clade.project.v2 提交 work.propose。通过 work.get 取得原开发卡、digest、bundle.scope_digest 和 bundle.scope。核验动态索引及前像规则。原 scope 保存为 permits/scope.json。把 plan 返回的 id 填入 gateway.json 的 policy。以实际内容准备 draft.json，形状为 {"permit":原许可对象,"development":"开发卡摘要","scope_digest":"范围摘要"}。用下面的只读导出示例产生 scope.json 和 draft.json，先核验内容，再在授权前运行 challenge。
4. B1 确认安装、独立副本及 B、任务、角色、读写和编译范围、审批与物化、隐藏验收包、时限和清理权。B2 独立确认真实项目、路由、模型、价格、请求/Token/费用上界、逐轮披露、用量查证、撤权及停机权。两人各在独立签署端对 challenge 返回的本人字符串按 UTF-8 原文签 Ed25519，签名写成 128 位小写十六进制的 B1、B2 字段。签名分别含角色域、许可摘要、开发卡及范围摘要。私钥不交给 Clade。challenge 只生成待核签原文。
5. 受限许可目录内放 B1.pub 和 B2.pub（不同的原始 32 字节公钥）、〈policy〉.json（draft 加两签）、proxy-〈policy〉.key（32–128 原始字节，仅网关与控制端共享）、black-box.rs、scope.json、terms.json。启用记录 active.json 精确为 {"policy":"许可摘要","generation":1,"suite":"黑盒摘要"}，以实际代次替换。预检核签、核原范围及冻结套件，核快速连续八次的最坏余量，不访问项目密钥、不调用 API。预检不代替授权。

```powershell
# 在受信控制端导出，要求已完成提案，目标文件尚不存在
@'
const fs=require('node:fs'),path=require('node:path'),{execFileSync}=require('node:child_process');
const root=process.argv[2],permit=JSON.parse(fs.readFileSync(path.join(root,'permit.json')));
const {workspace,order}=permit;
const query={schema:'clade.project.v2',workspace,op:'work.get',payload:{order}};
const {result}=JSON.parse(execFileSync('target/debug/clade.exe',['query','-'],{input:JSON.stringify(query),windowsHide:true}));
const {digest:development,bundle:{scope_digest,scope}}=result;
require('node:assert/strict').deepEqual(scope.model_permit,permit);
const put=(p,o)=>fs.writeFileSync(path.join(root,p),JSON.stringify(o),{flag:'wx'});
put('permits/scope.json',scope);
put('draft.json',{permit,development,scope_digest});
'@ | node - $root
if ($LASTEXITCODE) { throw 'A6 export failed' }
node infra/a6/cli.cjs challenge "$root\draft.json"
# 下面两条只在两份独立签署和 active.json 已安装、policy 已填入时执行
node infra/a6/cli.cjs check $gw
node infra/a6/cli.cjs status $gw
```

## 4. 预算评估与证据

[官方 OpenAI SDK 7.83.0](https://registry.npmjs.org/openai/7.83.0) 的 src/resources/responses/responses.ts 定义 max_output_tokens 包括可见输出和推理 token。cached_tokens 和 reasoning_tokens 分别是输入和输出的子项。对照 [Responses 创建接口](https://developers.openai.com/api/reference/resources/responses/methods/create)。本轮在线参考站不可达，直接核对了官方 SDK 包及完整性，未请求模型。输出约束实际由服务强制执行的情况须另验。4096 token 与 Clade 严格动作 4096 **字节**并存，较长回复可以已计费但不能采纳。输入没有等价的逐请求硬限制参数。

建议先评估代码唯一支持的固定快照 gpt-4.1-mini-2025-04-14、default。若项目不可用或不兼容，停止并另审，绝不自动换模型。[官方发布资料中的历史价格](https://openai.com/index/gpt-4-1/)为每百万输入、缓存、输出分别 0.40、0.10、1.60 美元。**仅为可核算历史示例**。给出新的当前合同价格、有效期、附加项和权限后才能判断是否实际可用。价格单位为每百万 token 的微美元。每请求预占 ceil((I×U+O×V)/1000000)+F，实结按 ceil(((i−k)×U+k×K+o×V)/1000000)+F。U、K、V 分别为上述三档，k 为实际缓存数，F 是固定微美元附加费。限 K≤U。按每请求向上取整再相加，阶梯、附加费用不明或不符合该公式时拒签。

| 方案 | 每次输入 / 输出 | 单次 / 整单上界 | 判断 |
|---|---|---|---|
| 用户评估草案 | 8192 / 4096 | 9831 / 117972 微美元 | 12 次、4 自测、1 冷验。设备 v3 的 reader 及计划上限仍为 8 和 3，不能用改配置开启。8192 未经分词上界证明 |
| 本版待审批上界 | 25600 / 4096 | 16794 / 134352 微美元 | 8 次、3 自测、1 冷验，整单最多 204800 输入和 32768 输出。独占项目、1 在途、RPM 至少 8、TPM 至少 237568。实际批准前可用额度为零 |

真实试验建议目标 5–6 次，上限沿用 8。可达下界为取片次数 + 编辑自测次数 + 1 + Diff 页数。1 次读取、2 次编辑和 1 页为 5 次。合成试验用了 3 读、3 改、1 页共 8 次，无额外读取和修复余量。三轮编辑后两页即可能需第九次。20 秒单步，八次调用、三次自测、一次冷验和清理共预留 250 秒，样本总限 360 秒，独立人工复核与排队也会消耗时限。250 秒是八次请求的人工排期值，程序按当前可行路径动态核算。签前 profile 的 1 读、3 改、1 页仅为六次调用的可达路径，未保证完整八轮及人工评审必能完成。超时需按原限定取证制度处理。额外分页、必需重读、重复失败、余额或时间不足时停止，不自动增加额度。

本机样本每次最终请求 9834–12020 **字节**。一次请求按完整 UTF-8 最多 24576 字节和最多 1024 额外包装 token 计算。该方法无法在 8192 限制下证明样本可发送，也不能反推真实 token 数。25600 是待核签的保守工程方案。已签核验资料必须适用于完整转义、固定指令、JSON Schema、消息边界和服务端包装。任何一项不明均禁止试发。价目、模型或输入策略改变后重新冻结、核价、离线复验和双签。

## 5. 另获真实身份、披露和费用授权后才可启动

以下顺序使用不同服务账号。这里的路径变量在各账号分别设置。依据同版离线证据先核快照、隔离、恢复、余额和权限。此次没有启动真实服务或作出授权。

**控制端**。用原有专用数据库与网页身份配置运行。CLADE_MODEL_RECEIPT_KEY 从宿主见证托管注入，两端一致，至少 32 字节。不得把项目密钥传给该进程。首次提案和浏览审批可先用未激活配置。完成授权后核对绑定再启动。激活时即开始整单计时。

```powershell
$policy = (Get-Content -Raw $gw | ConvertFrom-Json).policy
$env:CLADE_A6_ENABLE = $policy
$env:CLADE_MODEL_PERMITS = "$root\permits"
$env:CLADE_LIVE_MODEL_IMAGE = (Get-Content -Raw "$root\contract.json" | ConvertFrom-Json).image
.\target\debug\clade.exe serve
```

**受信出口**。只能在专用网关进程设置密钥文件引用，服务监听 127.0.0.1。启动命令、环境变量和许可必须三者相同。通过同一回环连接先认证再传正文，复核工作区与活租约，短期放行后只发一次。不要使用 NODE_OPTIONS、转发代理或额外 CA。

```powershell
$policy = (Get-Content -Raw $gw | ConvertFrom-Json).policy
$env:CLADE_A6_ENABLE = $policy
$env:CLADE_A6_PROJECT_KEY_FILE = 'X:\A6-identity\project.key'
node infra/a6/cli.cjs serve $gw $policy
```

**设备宿主**。在受信设备管理侧通过原 device-add 注册并安全注入 CLADE_DEVICE_TOKEN 和 CLADE_MODEL_RECEIPT_KEY。仓库为抽选的隔离副本，scratch 为独占目录，CLADE_DOCKER_ENDPOINT 使用专机实际本地端点。不要给该进程 CLADE_MODEL_PERMITS、代理密钥、数据库凭据或 API 项目凭据。核对三审、签批及激活后执行一次。

```powershell
$env:CLADE_AGENT_ADAPTER = 'clade.agent.v2'
$env:CLADE_MODEL_PERMIT = (Get-Content -Raw $gw | ConvertFrom-Json).policy
$env:CLADE_DEVICE_PORT = '7310'
$variant = (Get-Content -Raw "$root\blind\selected.json" | ConvertFrom-Json).variant
$env:CLADE_DEVICE_REPO = "$root\blind\$variant\repository"
$env:CLADE_DEVICE_ROOT = 'D:\A6-device\scratch'
$env:CLADE_MODEL_IMAGE = (Get-Content -Raw "$root\contract.json" | ConvertFrom-Json).image
$env:CLADE_LIVE_MODEL_IMAGE = $env:CLADE_MODEL_IMAGE
$env:CLADE_TEST_IMAGE = (Get-Content -Raw "$root\processors.json" | ConvertFrom-Json).image_digest
$env:CLADE_PROCESSORS_DIGEST = (Get-Content -Raw "$root\processors.json" | ConvertFrom-Json).fingerprint
& $agent agent-once "$root\cap.json"
```

**独立审查与验证服务**。使用受限 checker.json。registry、profile、acceptance 均为独立读取的原始 Record 文件，scope 来自原卡，cache 指向 CLADE_PUBLICATION_ROOT 的只读视图，spool 与 ledger 持久保留且不能和 scratch、模型目录、仓库重叠。active 文件内只有本次有效开发授权摘要 64 字节，由独立管理员随撤权停用。重新取证先核现行授权并另配，不重新调用模型。reviewer 为原始公钥文件。runner_sha256 对应已核受信可执行文件字节。配置文件与工作树分开。

```json
{
  "scope":"C:/CladeA6/permits/scope.json","registry":"C:/CladeA6/registry.json",
  "profile":"C:/CladeA6/profile.json","acceptance":"C:/CladeA6/acceptance.json",
  "cache":"D:/A6-cache","scratch":"D:/A6-check/work","ledger":"D:/A6-check/ledger",
  "spool":"D:/A6-check/spool","active":"D:/A6-check/active","development":"〈开发卡摘要〉",
  "reviewer":"C:/CladeA6/reviewer.pub","suite":"C:/CladeA6/permits/black-box.rs",
  "runner":"D:/A6-tools/clade-agentd.exe","runner_sha256":"〈已核验文件摘要〉"
}
```

在检查服务及原 publish 受信调用侧分别注入 CLADE_PUBLICATION_READ、CLADE_PUBLICATION_REVIEW、CLADE_PUBLICATION_VERIFY、CLADE_PUBLICATION_REVIEW_PROOF、CLADE_PUBLICATION_VERIFY_PROOF。五项独立、至少 32 字节，SHA-256 对应 scope.local_services 中的指纹。服务还需 CLADE_DOCKER_ENDPOINT，审核者私钥只在独立签署端，检查进程不给模型身份。只允许 127.0.0.1 的 /v1/local/live 路由，角色分钥。对照 H 实物、保护用例、签名和审批主体，检查进程不能自行批准源码。

```powershell
node infra/a6/checker.cjs serve "$root\checker.json"
```

先确认唯一 ChangeSet、备份可恢复、设备无在途，按原流程离线设备。受信物化端对同一已确认 reference 逐一执行，命令不要编成自动重试循环。

```powershell
$env:CLADE_PUBLICATION_ROOT = 'D:\A6-cache'
$order = 'experiment-1'
$reference = '〈封存返回的实际摘要〉'
function Invoke-A6Publication([string]$Action) {
  @{op=$Action;order=$order;reference=$reference} | ConvertTo-Json -Compress | .\target\debug\clade.exe publish -
}
Invoke-A6Publication materialize
Invoke-A6Publication review
```

review 的首次返回可为 outcome_unknown。独立评审者从只读 H 核对 〈intent〉.request.json、〈intent〉.inspection.json 以及实际父、原文、位置、验收规则和安全性，形成 report 对象，含 request_digest、session、principal、head、files。files 按路径排序，每项只含 path、sha256、offset、decision（clear 或 blocked）、note（非空且最多 4096 字节）。用 node infra/a6/checker.cjs challenge report.json 返回的原始字节签名，勿使用会转码的文本重定向。把 {"report":完整对象,"signature":"128 位十六进制签名"} 以 〈intent〉.report.json 原子交给受信 spool。服务与控制端分别验签。若有阻断发现，停止。仅用 check 取回已签事实。通过后才允许 verify 一次，运行独立工作进程冷验，首次查不到仍只 check，不能重发。

```powershell
# 仅当 review 未决时取回原回执，核对无阻断再继续
Invoke-A6Publication check
# 确认本地评审已经通过后，单独执行下一行
Invoke-A6Publication verify
# 仅当 verify 的结果仍未决时，待观察已产生再查
Invoke-A6Publication check
```

原开发卡自然到期，尚有未完成本地取证时，用原 order、reference 和当前开发卡序号按 [work.renew](../../../fixtures/m5-5/README.md#native) 重新三审签批。核对新卡的 restricted.original、remaining 和 check_only。仅运行 remaining 中尚未发送的项，已发未决动作只能查原回执。新验证任务须按新卡更新 checker.json 的 development 和 active 文件，保留原审阅、验证与授权记录。不得借续签启动模型。

## 6. 停止、查证与实际判定

- 取消用 v2 work.control，载荷为 order、digest、epoch、action="cancel" 和当前开发卡序号 base_rev。撤权另用 work.withdraw 并由管理员停用 active.json、验证 active 及项目出站。Ctrl+C 停止网关。保留 B1/B2、只读查账权限、历史验证材料与水位，禁止清库重来。等待原实例清理并核对容器及目录。失租、撤权、迟到、断连均不授予补发权。
- 各调用以 call_id、X-Client-Request-Id、工作单、Fence、逻辑与物理 thread/turn、最终输入摘要查原账。取得时另记 x-request-id、response_id、item、usage 与费用。请求 ID 仅供关联。没有实现按请求 ID 自动向 OpenAI 取回响应、退款、取消已发同步生成或远端幂等。只读查证不能调用模型。原账文件、独立水位和 PostgreSQL 必须一致，存在冲突、恢复回退、不完整历史或已标记无终态时保留上界并冻结。
- 仅 reserved 且未标记的请求允许 close-unsent 永久封死发送权。not_sent 可重导未送证明。settled、discarded 只重导原签名事实，经原调用绑定核销。原设备失效后用原许可的 agent.poll 触发核对，不能借核对恢复旧稿。marked、unknown、没有代理行却已有控制端标记的情况，保留人工查证。对照独立提供方记录与项目用量，缺逐笔证据绝不按聚合账单、余额、429 或超时推断零费用。没有人工清零命令。不能证明时保持冻结，交管理员和提供方处理。

```powershell
node infra/a6/cli.cjs status $gw
$callId = '〈待核对原调用号〉'
node infra/a6/cli.cjs recover $gw $callId
# 仅管理员确证 reserved 且决定永久终止时
node infra/a6/cli.cjs close-unsent $gw $callId
# 封存后的审计，在独立受信查询端执行。续签后使用原开发卡序号
$serial = 1
@'
const fs=require('node:fs'),path=require('node:path'),{execFileSync}=require('node:child_process');
const root=process.argv[2],serial=Number(process.argv[3]);
const {workspace,order}=JSON.parse(fs.readFileSync(path.join(root,'permit.json')));
function get(op,payload){
  const msg={schema:'clade.project.v2',workspace,op,payload:{order,...payload}};
  return JSON.parse(execFileSync('target/debug/clade.exe',['query','-'],
    {input:JSON.stringify(msg),maxBuffer:4194304,windowsHide:true})).result;
}
const card=get('work.get',{serial});
const verified=get('candidate.verify',{reference:card.change_set.digest});
if(!verified.verified_bytes)throw Error('unverified');
const events=card.context.map(x=>x.event);
fs.writeFileSync(path.join(root,'audit.json'),JSON.stringify({events,change:verified.record}),{flag:'wx'});
'@ | node - $root $serial
if ($LASTEXITCODE) { throw 'A6 audit export failed' }
# 将只读导出交给独立核对端，不给该进程项目调用身份
node infra/a6/cli.cjs audit $gw "$root\audit.json"
```

audit.json 由独立只读导出生成。events 为 work.get 的 context 中按序提取的 event 数组，change 为同单 candidate.verify 返回的完整 record。仅使用已核验的数据库或只读接口原件。核对代理证明、实际授权素材读取、前像、请求消费和最后同稿测试及 Diff。记录 first_pass、passed_after_compile_failure 和 passed_after_test_failure。**失败后通过仅描述时间顺序。** X3 需人工复核原诊断进入了哪次模型请求、回复的原始摘要、对应位置和修改是否由该次回复产生。排除人工代改、脚本及录制重放，确认真实逐笔费用、唯一封存、单父 H/T/D、独立审查与冷验。首稿即过只记正向，缺自主编译失败修复不关闭 A6。不得人为注入错误，第二次盲样须重新授权。实验不计 L1/L2。
