# M5 · 可信交付

[根目录运行指南](../../README.md) · [M3 身份](../m3/README.md) · [M4 候选](../m4/README.md) · [测试](../../tests/browser/delivery.cjs) · [存储迁移](../../crates/store/migrations/005.sql)

## 先在隔离环境复验

在根目录准备好 README 列出的浏览器依赖，执行 `powershell -NoProfile -File tests\postgres\check.ps1 -M5`。每次运行创建新的 Compose 项目、回环端口、临时密钥、PostgreSQL 卷和带随机标签的镜像。构建只从工具镜像复制 Git 和运行库，不启动 Docker daemon，不需要特权、宿主套接字或个人账号。测试后移除本次项目、卷和镜像标签，保留共享构建缓存。

- [测试端](provider.cjs) 模拟 GitHub App 和部署网关的 HTTP 协议。它在非 root 容器的临时目录内创建 Git 历史，用 `--no-ff` 真合并，延迟写响应 4 秒，令 2 秒的测试端请求真实超时。新 CLI 进程只读核对；分别统计远端写请求和数据库回执。测试用故障开关不属于 Clade 接口。
- 候选是单文件声明式 CSV 配置；[固定验证程序](verify.cjs) 从该版本实际导出合成数据，以独立进程退出码验证 A1 范围、A2 列和隐私，不执行仓库脚本。构建读取合并提交，归档字节和候选字节有不同摘要。`preview` 和 `production` 是独立文件，部署后从安装位置复算 SHA-256 并执行检查。预演删除是注入的计划，不执行真实删除；冒烟故意缺少就绪标志。测试控制端按日志号保留脱敏的步骤、范围、退出码与诊断，测试会读回失败日志。容器销毁时随之清空。虚拟认证器由真实 Chrome 驱动。
- `delivery-lab` 只为显式 `lab_port` 开放回环 HTTP，要求测试数据目录匹配，使用独立 `CLADE_LAB_*` 凭据。不得在正式环境使用此构建或运行测试服务。验收不证明真实 GitHub 组织保护规则、部署平台、物理密钥、外网或移动客户端可用。

## 受控接口与边界

默认不启用任何外发。以下说明接入契约，不是运行真实合并或发布的授权。专用库按 `production` 安装，沿用 [M3](../m3/README.md) 的本机信任域。`simulation` 不能分发。一个工作区绑定一个仓库，库内同一 GitHub 仓库 ID 不能重复绑定；首次通过验签的投递固定无密钥策略，改变目标或策略拒绝继续。示例 `CLADE_DELIVERY_POLICY`（各 ID 为示意，`gateway` 仅主机名）：

```json
{"workspace":"shipping","owner":"example","repository":"tasks","repository_id":17,"installation":19,"reviewer":51,"check_app":52,"merge_bot":53,"gateway":"delivery.example.invalid"}
```

`serve` 只接收本机请求。若要接入托管方，应由受控入口仅转发 `POST /github`，保持原始 JSON 字节和签名头，不公开 `/api`、`/device` 或浏览器站点。只接收 `X-GitHub-Event: pull_request`、UUID `X-GitHub-Delivery`、`X-Hub-Signature-256: sha256=…`；正文上限 128 KiB，`Content-Type: application/json`，不带 Origin 和 Cookie。服务端从 `CLADE_GITHUB_WEBHOOK_SECRET` 取至少 32 字节的随机密钥。收件只保留工作区内的投递号、摘要、PR 和 head；相同 ID 异载荷拒绝。通知不是批准。

受控分发进程使用单独的 `CLADE_GITHUB_INSTALLATION_TOKEN` 和 `CLADE_DEPLOY_TOKEN`；由管理员在进程外按最小权限供应、刷新，绝不传给设备或浏览器。前者仅限指定仓库，需要读取 PR、评审、检查、分支和保护状态以及条件合并权限；禁止绕过分支保护。后者只对策略中的 HTTPS 网关有效。禁止代理和重定向，单次请求 GitHub 15 秒、网关 20 秒，响应上限 2 MiB。无自动重发。`hmac` 复用 RustCrypto 验签而非自行比较；`ureq` 复用设备端同步客户端并启用 rustls，避免引入第二套 HTTP 栈，增加 TLS 根证书和原生构建依赖，升级后需复测锁文件和适配器。

### 从候选到合并

1. 由受控人员核对 Git 对象和仓库，已有 PR 必须限定为一个改动或新增的普通文件、目标 `main`，使用普通双亲 merge，不支持 squash、rebase、合并队列或多页结果。按 M3 以完整 OID、路径、PR、`preview` 签署并启动；按 M4 交工。`candidate-…` 表示尚未提交的编辑，必须在项目外按授权形成新提交和新卡，不能把设备自述当成已验证的 head。
2. `reviewer` 是独立于 PR 作者的 GitHub 用户数字 ID，最新有效批准须指向该 head，正文为 `Clade-Base: <完整基线 OID>`。按时间归并每个评审人的最终决定，普通评论不覆盖投票，存在未消除的改动请求时保守阻断。`check_app` 是受信的专用 App 数字 ID，不能由 PR 改写配置。它必须从受控输入获取审批卡摘要，核验基线到 head 的完整差异、路径和文件摘要并按固定版本独立检查，成功才签发 `clade/verify-v1`。`external_id` 约定为 `clade-v1:<卡摘要>:<base>:<文件 SHA-256>`。保存 review ID 和 check run ID 供追溯。`main` 必须严格要求该 App 的检查，并在托管端强制复核和阻止过时提交；`sha` 只约束 head，不能替代基线保护。无法保证时不要启用出站。
3. 每行是一次独立的 `clade deliver -` 输入；示例中的投递号、意图号分别替换为签收和查询结果。每条命令只推进指定动作。**仅在结果不明时用 `check`，不能直接重试写请求。**

```jsonl
{"op":"merge","run":"first","delivery":"00000000-0000-4000-8000-000000000001"}
{"op":"check","intent":"00000000-0000-4000-8000-000000000002"}
{"op":"stage","run":"first"}
```

出站前按工作区锁重新核对资格并提交发送标记，网络调用期间不持锁。合并使用 `sha` 条件、`merge_method: merge` 和 `Clade-Intent: <意图号>` 尾行。核对必须有相符 PR、`merged_by.id` 对应 `merge_bot`、合并提交、按序的 base/head 双亲及该尾行。`inspect` 的 v2 `succeeded` 表示已核实合并，不代表已上线；M4 的候选 `can_dispatch` 不是 M5 出站授权。

### 构建、预演与生产

部署网关是受信外部依赖，契约见 [Rust 类型](../../crates/engine/src/delivery.rs)，以 `/v1/<repository_id>` 为前缀。要求 HTTP 200 和 JSON：

- `GET /builds/<实际合并 OID>` 返回 `Preview`，绑定该提交、文件 SHA-256、不可变制品 SHA-256、范围、`csv-v1` 套件、构建退出码、预演操作和日志 ID。只允许 `create`、`update`、`no-op`；删除、替换、权限变化或未知操作不得自动执行。构建与预发布前核实主干，不按可变标签选取制品。
- `PUT /operations/<意图号>` 发送 `Operation`；网关必须核实本仓库、动作、环境、有效期、证据及实际制品，按意图幂等，在切换时原子比较 `previous`（首次为 null），持久保存完整 `Receipt` 供 `GET` 同一路径核对。返回原操作、可信切换时刻 `applied_ms`（Unix 毫秒，须与数据库时钟同步，在发送标记至截止前，不能晚于核对时刻）、安装后复算摘要、套件、真实冒烟/A1/A2 退出码和日志 ID。若无法提供条件执行、不可变归档和按意图查证，不得接入。`preview` 全部通过后才追加独立实施附录，不修改批准原文。
- 管理员用 `clade invite <账号> release` 单独邀请生产审批人。把下列各行分别送给 `clade apply -`，按需二选一；`ttl_seconds` 为 1–900 秒，从申请计时。回退指定**上一份已成功部署制品所属运行**，同样需要有效绑定、新意图、新签署。回退依据不可变历史合并、验收和生产回执，不要求旧开发卡仍在 24 小时内或仍是最新卡；原设计版本、约束代次、路径、访问代次与新申请授权必须有效。回退不重启旧执行。审批页展示原生产与目标摘要、比较命令及风险。

```jsonl
{"request_id":"ship-1","command":{"op":"request_release","run":"first","action":"promote","ttl_seconds":600}}
{"request_id":"back-1","command":{"op":"request_release","run":"first","action":"rollback","ttl_seconds":600}}
```

生产审批人用浏览器核对动作、环境、当前部署、实际提交、制品与证据后用通行密钥批准或拒绝。生产结果未决期间，不再受理基于旧部署的申请和签署；已签署但未发送的申请仍需在期限内发出。已按时安装的制品在签署期限后核对时依据受信安装时间，不延长发出权限。无 CLI 批准命令。分发时把返回的 `operation.intent`、`operation.artifact` 和 `operation.environment` 原样交给 `clade deliver -`，例如 `{"op":"deploy","intent":"00000000-0000-4000-8000-000000000003","artifact":"<64 位小写摘要>","environment":"production"}`。错误对象不出站。生产提升沿用已验收的同一份字节，不重新构建。

### 查证、迁移与恢复

每行分别交给 `clade query -`。`delivery` 返回意图包、签署人、决定、待核对标志和回执；`context` 只在有匹配附录时增加 `as_built`，旧版可按运行查历史。诊断与预演拒绝见 `audit`。不得把历史批准或查询缓存当作当前授权。

```jsonl
{"op":"pending"}
{"op":"delivery","run":"first"}
{"op":"inspect","run":"first"}
{"op":"context","repository":"tasks","path":"src/tasks/sample.json"}
{"op":"audit","after":0}
```

`serve` 启动时只扫描并提示未决动作，不使用出站凭据。`outcome_unknown`、响应丢失或进程重启后先用 `pending` 查工作区（每页 100，`more:true` 时传最后一项的 `intent` 为 `after`），针对 `pending:true` 的意图逐个 `check`。结果冲突、远端不可查或标记后尚未发送即崩溃，都可能需要人工调查。不要删除标记、伪造回执或用新请求绕过。修订与出站竞争时记录实际结果但不恢复旧资格。失败的安装也可能已切换环境，应先核对远端状态、保留日志和证据，再决定新审批或人工恢复。

只有网关已持久封存意图、保证迟到的同一 PUT 也绝不执行，且认证 GET 返回精确的 `{"not_applied":<完整原 Operation>,"reason":"precondition_failed"}` 时，才能以 `not_applied` 终结旧部署，保持原环境指针。普通 409、404 或空记录均不够。生产须申请新意图并重新审批。预发布因冒烟、验收失败或确认未执行时，人工排障后可显式向 `deliver` 提交 `{"op":"stage","run":"first","retry_of":"<失败的预发布意图号>"}`，重新预演并匹配同一制品，每次失败只接受一个后继。同一运行含首次在内最多三次，超限后停在 `stage_budget_exhausted`，需人工排障。成功、未决及失效的资格均不能这样重发。

升级前停写、停分发并备份，按原安装类型执行 `clade migrate`。v1–v4 在同一事务升级到 v5；迁移失败查明冲突后重试。旧程序不能在线使用新库。回退程序需在隔离库恢复升级前备份，保留新版审计、在途意图与附录，离线核对实际合并、部署和授权后再决定切换；不得直接改小存储版本或从备份自动重发。此流程不替代灾备演练。
