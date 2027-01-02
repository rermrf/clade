# M5.5.7 隔离交付

从仓库根目录运行。只使用独立可销毁的数据库、临时 bare Git 仓库、虚拟 WebAuthn 和两个隔离目标。依赖同 [M3 浏览器测试](../README.md)，另需可用的本地 Docker 上下文、Git、Node 及已缓存的 PostgreSQL 和 `node:22-bookworm-slim`。本轮使用 Kiri，所有测试串行，禁止给执行容器挂载 Docker 控制套接字。测试不需要任何真实令牌。

```powershell
$env:DOCKER_CONTEXT = 'kiri'
powershell -NoProfile -File tests/postgres/check.ps1 -Offline -M3 -TrustedDelivery
foreach ($fault in 'conflict','exhausted','revoked') {
    powershell -NoProfile -File tests/postgres/check.ps1 -Offline -M3 -TrustedDelivery -DeliveryFault $fault
    if ($LASTEXITCODE) { throw $fault }
}
```

第一条测试从两个独立工作单版本重新构建候选，删除设备目录后核对 H、双亲 M、安装字节、提升、回退和丢失响应。控制时钟推进 25 小时，由登记的只读复验授权和三审重新确认后续资格。故障组分别检查冲突冻结和后续补录、三次失败后第四次拒绝、已批准回退在前驱显式撤权后零发送。

另跑[同源延续命令](../README.md#service-contracts)中的 `-ServiceContracts`。Rust 工作单在开发前冻结六个阶段，独立验证后才登记送审映射，错签发身份必须拒绝。数据库验证止于 WebAuthn 另签，隔离服务契约继续核对同一 H 与 Q。上面的双版本主链使用独立候选。仅可在隔离域使用。没有从 A6 实验转正式交付的命令。

## 多语言对照

使用固定 Go 1.26.1 和 TypeScript 6.0.3。将 `CLADE_MATRIX_TS` 指向本地已核准发行版的 `lib/typescript.js` 绝对路径，文件 SHA-256 必须为 `569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39`。执行来宾镜像 ID 固定在 [matrix.cjs](matrix.cjs)。

```powershell
$env:CLADE_MATRIX_ENDPOINT = docker context inspect kiri --format '{{.Endpoints.docker.Host}}'
cargo test -p clade-engine --locked --offline --test contracts -- installed_contrast_projects --exact --ignored --nocapture
foreach ($name in 'csv-current_page','csv-all_filtered','go','typescript') {
    powershell -NoProfile -File tests/postgres/check.ps1 -Offline -M3 -TrustedDelivery -DeliverySample $name
    if ($LASTEXITCODE) { throw $name }
}
powershell -NoProfile -File tests/postgres/check.ps1 -Offline -M5
```

第一条 Cargo 命令只对照实测值和冻结规则。四个独立数据库样本另走工作单、封存、托管替身、条件合并、构建、预发布、提升与附录。为复用旧编辑器，候选使用两个 CJS 文件分装声明式项目输入。检查器从 M 的两块原文读取 JSON，逐项与[受信常量](editor/sources.cjs)核对，禁止在宿主加载候选模块。仅这些固定公开输入可在受信测试主机编译，Go 禁代理与依赖下载，TypeScript 关闭自动类型加载。产物在无网络、只读根、非特权 Linux 来宾实装，按项目核对 CSV 范围、HTTP 响应或站点资源。提取器不用于处理任意用户源码。候选自测和 PR 复核仍用既有节点夹具。原 CSV 生产审批和回退另由 M5 验证。

## 登记与使用

先停写、备份并核清原版未决，运行 `clade migrate` 到 [v14](../../../crates/store/migrations/014.sql)。只给新登记的物理仓库配置独立目标，不能重写 v5、旧版绑定或许可。登记样例见 [publication.cjs](../../../tests/browser/publication.cjs)。必须冻结含六个阶段的 Profile、规则、构建策略和目标映射。控制器核对登记的 SHA-256 指纹，数据库只存指纹。新增 `delivery.version=2`、`release=isolated-release`、`merge_actor` 与相应凭据绑定。保留既有 `CLADE_PUBLICATION_` 各角色，增加同前缀的 `HOOK`、`MERGE`、`MERGE_PROOF`、`POST_MERGE`、`BUILD`、`STAGE`、`PROMOTE`、`ROLLBACK` 及后四者各自的 `_PROOF`。验证结果另核独立 `VERIFY_PROOF`。服务端按职责分配，禁止给来宾传递。测试入口只生成临时身份。不要把测试端部署到真实环境。

沿用 `clade publish -`。每次从标准输入读一个 JSON 对象，始终传 `order` 和 `reference`，后者为封存候选的精确摘要。下表列出其余字段。签署通过已有审批页面，命令不能替签。

| op | 额外输入 | 结果或边界 |
|---|---|---|
| merge | approval 为合并卡摘要，previous 为已签发许可摘要 | 主动复读 Q 及 B/H，在事务内标记唯一发送权，要求网关执行原子条件写 |
| post_merge / plan_post_merge | previous 为管理员单独登记的 invocation | 仅限已合并且自然过期，先独立复核原 M、已存在的 K/A，再另提三审卡。管理员在 clade.post_merge_grants 登记工作区、唯一 64 位十六进制 invocation、原合并卡摘要、冻结 issuer 和数据库时间起至多 900 秒的截止。两步均不签发合并许可 |
| build | 无 | 精确 M 和树、策略、平台、工具、锁输入与验收生成 K，按 K 流式核验 1 B 至 64 MiB 的制品 |
| stage | 首次无，重验时 previous 为上次失败意图 | 同制品重新预演，最多三次且服从更小的已批预算。成功和首份附录同事务入库 |
| plan_promote / plan_rollback | 无 | 返回独立发布或回退审批摘要，分别确认目标、实物、审批前态、原套件和风险 |
| promote / rollback | approval 为对应新卡摘要 | 只允许已登记隔离目标，回退只取当前版本的直接前驱及其原始契约 |
| history | 无 | 本候选各次意图、时间、操作、状态、附录摘要 |
| reconcile | previous 为未决意图 ID | 只按原身份和请求查证。有冲突保留观察，禁止自动重发 |

例如，在已设置工作区和受控读身份的终端查询。下例中的变量由操作者从工作单、封存结果和待核对列表取得。

```powershell
@{op='history';order=$order;reference=$reference} | ConvertTo-Json -Compress | clade publish -
'{"op":"pending"}' | clade query -
@{op='reconcile';order=$order;reference=$reference;previous=$intent} | ConvertTo-Json -Compress | clade publish -
'{"op":"context","repository":"catalog","path":"src/catalog/search.cjs"}' | clade query -
```

## 失败和恢复

- 读回由 `READ` 配合原签发身份的验证材料完成。超时、丢回执、404 和本地结果事务失败都先查 pending，按原 intent 查证。查证不需要任何写凭据。收到已认证冲突时停止新写，保留冲突及后续观察。不能用新键绕过冻结。
- 预发布失败不产生成功附录。明确安装失败与未知结果分开，实际已安装而验收失败仍记录指针。已确认的原制品不能重新构建。卡到期不能靠延长时钟恢复权限。
- 回退需先有两份实际验收的发布记录。只有直接换到 M、设计与权限仍一致才可用前驱。显式 `work.withdraw` 传原 action、order、digest 与原 serial 作为 base_rev，撤销已被后代替换的前驱，不停掉当前卡。修订或权限变更后，以权威查询结果为准，原始附录不更新。
- 回退程序版本前先冻结写入、核清外部指针和所有未决、保留整个 v14 库与对象存储。旧二进制不得写新库。只能在隔离副本演练还原和对账，不靠删除流水或还原旧库重新获得发送资格。

## 正式资格与隔离复验

在 Windows 工作区运行下列无费检查。只用测试进程生成的短期身份和本地向量。最后一项在未启用 simulation 和 delivery-lab 的 Rust 构建中核对独立签名、角色及原消费链。它既不启动推理服务，也不连接外部安装。

```powershell
cargo build --workspace --locked --offline
if ($LASTEXITCODE) { throw 'build' }
node --test tests/browser/a6.test.cjs tests/browser/handoff.test.cjs
if ($LASTEXITCODE) { throw 'protocol' }
$env:CLADE_DELIVERY_VECTOR = 'yes'
try {
    node --test --test-name-pattern='formal Local' tests/browser/a6.test.cjs
    if ($LASTEXITCODE) { throw 'interop' }
} finally { Remove-Item Env:CLADE_DELIVERY_VECTOR }
```

以下为有真实授权时的部署契约。本轮未授权正式推理、托管写入或生产操作。隔离服务的密钥、安装、材料和签名均不具备真实资格。

1. 在独立的正式工作区登记非模拟安装、原生基线、六阶段处理器和同一仓库授权。先签 Local 开发范围，保留 `data_policy.outbound=false`，只对获批模型输入签 `inference_outbound`。首版正式许可只接受固定官方 Responses 模型。保留 8 次调用、每次输入 25600、输出 4096 的硬上界，实际预算还须通过单独的价格、时间和数据范围核验。无法满足的工作单必须先拆分重签。
2. 沿用[配置文件格式和 template、plan、challenge、init、check 入口](../../../docs/changes/clade-m5-5/a6-readiness.md)，创建全新的项目、账本和受限许可目录。配置根与 account 均为 `purpose=delivery`，不设 compatible。meta 新增 task 和 authority，后者含 b1、b2、attestor、verifier 四个小写十六进制 Ed25519 公钥。与 reviewer、公钥 ci 必须全不同。suite 取本单的 processors 摘要。模板生成独占的 model_permit.delivery，许可域为 codex_delivery/v2。B1、B2 按 challenge 的原字节独立签署，控制器和网关读取 `active-<许可摘要>.json`，其中 policy、generation、suite 取本单。保留前驱原授权的核验材料，撤销时移除对应启用记录、撤回工作单并停新写。更换 B 不能授予旧单新的模型调用权。
3. 正式启用开关 `CLADE_DELIVERY_MODEL_ENABLE` 必须精确等于该许可摘要。只有网关进程可读取 `CLADE_DELIVERY_PROJECT_KEY_FILE` 指定的仓外专用身份。网关使用原计量账本和 MAC，不能出具自己的独立对账证书。控制器通过 `CLADE_MODEL_PERMITS` 读取许可及消息认证材料，另从下述只读目录核验独立查证证书。发生中断先用原账本 status 和 recover 核对。无法取得可靠记录时冻结，禁止补发和估算退款。
4. 对账席位单独取得可核实的提供方记录，核实项目、模型、输入和回复摘要、请求与响应 ID、usage、价格及费用。受限记录文件含 evidence_sha256（原始证据的 SHA-256）和 observation（[见证工具](../../../infra/a6/witness.cjs)列出的同名实测字段）。在独立席位执行 `node infra/a6/witness.cjs <许可摘要> <原回执文件> <独立记录文件>`。不允许从代理回执复制一份充当独立记录。核对后用 attestor 对 challenge_base64 解码出的原字节签署，在控制器只读目录 `CLADE_DELIVERY_RECONCILIATIONS` 提供 `<许可摘要>-<body_sha256>.json`，仅含 provider_record 和小写十六进制 signature。逐笔留存原始材料，签名覆盖原许可、完整事实与独立记录摘要。已标记但确认未发送的请求另需核实网关原账本的零发送终态。缺证、冲突或仍在途均不能送审。
5. 逐文件只读复核使用 checker 的 `delivery-challenge`。验证端配置 `purpose=delivery` 和独立的 `verifier_key_file`，指向仓外 Ed25519 PKCS#8 DER，预建隔离目录并限制 ACL。checker 仅给 `clade-agentd delivery-verify` 授予单次验证所需的分派密钥、受控 Docker 端点和必要环境。Rust 大池还须预登记与 verify.image_digest 相同的 `CLADE_RUST_POOL_IMAGE`。首版本地只支持由注册处理器产生一个候选检查结果，多个 Candidate 准则在标记发送前拒绝。构建、预发布和提升的多准则验收各自按冻结套件逐项核验。
6. 原 Local 取证完成后才可追加 `publication_bindings`。在同源 source_ref 和 v2 服务之上，登记 `live={project,identity,authority,reviewer,ci}`，前四项与正式许可一致。固定 HTTPS 主机和 checks 子域，两个本机端口均为 0。正式新写还要独立设置 `CLADE_PUBLICATION_LIVE_BINDING` 为 publication_binding 规范摘要，另签 submit_pr。关闭写开关后按原绑定只读查证。独立冷验、CI 分别在 delivery_verification/v1、delivery_ci/v1 域对未加 signature 的证明体签名，再加原服务 MAC。构建和安装的独立检查也须 CI 签名。非合并服务只有签名 `outcome=completed` 才可进入终态验证，仍要核实逐项结果。installed 只证明实装，pending、冲突、缺终态和其他异常保持未决，not_applied 另验封闭终态。合并使用原四态协议。
