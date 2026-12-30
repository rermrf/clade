# M3 · 流程与审批

[运行入口](../../README.md) · [受限定义](review.yaml) · [候选](propose.json) · [启动](start.json) · [验收](../../docs/changes/clade/plan.md)

## 使用本机预览

运行根目录的 M3 预览命令后，脚本创建独立 Compose 项目、随机端口和专用 PostgreSQL 账号，在 `preview` 工作区建立 IDEA-12、DES-35、PLAN-9、流程 v1 和一张评审卡。默认 Web 端口 7310，有冲突时启动命令加 `-Port 7311`。使用脚本输出的 **localhost** 地址，不使用 IP 或反向代理。

在同一 Windows 账号下使用 `powershell -NoProfile -File fixtures\m3\preview.ps1 -Invite safety`，按需把最后一个参数改成下表其他角色。一次性邀请只交给对应人员，勿粘贴到聊天、日志或仓库。每个角色在自己的浏览器配置中首次注册，后续用通行密钥登录。预览脚本仅供本机体验，操作员能建立所有角色，不代表组织层面的身份核验。

| 账号 / 职责 | 操作 |
|---|---|
| `safety` 安全与并发 | 添加发现，例如在设计引证“第一页”，填写问题、影响并勾选阻断 |
| `simplicity` 简化设计 | 独立核对当前页与全部结果的实施成本 |
| `source` 源码核对 | 核对候选的原文依据，提交发现或确认无发现 |
| `approver` 审批人 | 看齐三份报告，填写理由裁定、重评或拒绝。裁定后必须再次验证才能批准 |

Windows 预览脚本在 `%LOCALAPPDATA%\clade-m3-preview.clixml` 暂存进程标识、项目名和当前用户 DPAPI 保护的临时连接凭据。结束时执行 `powershell -NoProfile -File fixtures\m3\preview.ps1 -Stop`。脚本检查目录、Docker 端点、进程路径和启动时间后停止预览，**删除这个随机项目的临时卷和状态文件**；不会回收手动启动的开发库。浏览器或系统的通行密钥由本人管理。

## 手动操作专用开发库

另开一个项目和空数据库，按根目录 README 的方法在当前进程设置四个 `CLADE_PG_*` 变量，端口不得与 M1 模拟库冲突。不要对既有生产库运行。`production` 在本阶段表示关闭模拟器，并非可直接部署到公网。

```powershell
$env:CLADE_PROFILE = 'production'
$env:CLADE_WORKSPACE = 'review-demo'
$env:CLADE_WEB_PORT = '7311'
$OutputEncoding = [Text.UTF8Encoding]::new($false)
docker compose -p clade-review up --wait --wait-timeout 60 postgres
cargo build --locked
$cli = '.\target\debug\clade.exe'
& $cli migrate
& $cli apply fixtures/m1/idea.json
& $cli apply fixtures/m1/design.json
& $cli apply fixtures/m1/plan.json
$yaml = [IO.File]::ReadAllText((Resolve-Path fixtures/m3/review.yaml).Path)
@{request_id='flow-1';command=@{op='workflow';base_rev=0;yaml=$yaml}} | ConvertTo-Json -Compress | & $cli apply -
& $cli apply fixtures/m3/propose.json
& $cli invite alice safety
& $cli invite bob simplicity
& $cli invite carol source
& $cli invite dan approver
& $cli serve
```

审批后 Ctrl+C 停止服务，或在相同配置的另一个终端核对并启动：

```powershell
'{"op":"review","plan":"PLAN-9"}' | & $cli query -
& $cli apply fixtures/m3/start.json
'{"op":"inspect","run":"reviewed"}' | & $cli query -
docker compose -p clade-review down
```

没有 CLI 批准命令。正式启动仅记录受批准的 `ready` 运行和执行意图，不实际执行代码、合并或部署。`work` 仍只对模拟安装开放。CLI/数据库角色是受信管理员，不能把其凭据授予网页用户或执行器。`clade revoke alice` 撤销对应人员、会话和在途挑战，已参与的卡不再具有授权效力；已撤销账号不复用。未注册、未撤销且邀请已过期时，同一账号和角色可重发。需要换设备或重建身份时先撤销旧身份，再经管理员核验后另邀新账号，不做自动恢复。

## 版本、规则与权限

- `apply` 与 `query` 沿用 M1 JSON 包络。流程按工作区追加版本，`base_rev` 为已发布版本号，首版为 0。新 `propose` 绑定当时最新的流程，`previous` 是该计划的上一张卡编号，首次为 0。变更目标时递增编号并重新提案，旧运行立即停止。换版不会自动迁移在途评审。查询会按原图逐事件重放，校验序号和状态。
- `clade/review-v1` 是 RFC 中**评审和人工门禁子图**的受限 YAML，而非任意流水线。单文档、最多 16 KiB、8 层、512 事件、32 个节点、1–3 轮；只接受简单标识符、整数和映射，不解析标签、锚点、别名、合并键或脚本。`debate` 必经三个不同角色；`disputed` 必到 `manual`，`clean` 可到 `manual` 或 `human`；只有 `human.approve` 可到 `approved`，所有拒绝边必须到 `rejected`。只有 `manual.retry` 可回环，扣减轮次且保留未裁定阻断。无外部执行处理器。
- 同轮报告可以并行提交，每角色每轮一次，最多 8 项；独立阶段不公开其他报告。引文按文档 ID、修订、UTF-8 字节位置和原文核对。换行规范化仅供选择，跨行提交原始切片；多处需指定位置，超过 100 处需延长引文。审批人按三条一组查看全部发现，有阻断必须明确裁定后再批准。每轮 2 小时，超时后刷新可签署缺席升级，只能重评或拒绝；不是后台定时器。整卡 24 小时有效。
- 每次决定都使用新挑战，由服务端绑定身份、会话、操作、卡摘要、轮次和事件位置。邀请有效 15 分钟，挑战 120 秒、每人最多 8 个待处理挑战，登录会话 30 分钟。失败断言也消耗挑战；数据库失败整笔回滚。响应不明先刷新或 `query review` 核对，不盲目重发。服务精确检查 `Host` 和 `Origin`，不接收外部来源，禁止嵌入；只适用于可信本机、单个 localhost 信任域。
- 正式 `start` 还需匹配 `approval.serial/head/environment`、仓库、基线、PR、路径、设计/计划版本、约束代次和当前角色资格。一次批准只能产生一次启动；相同请求 ID 返回原结果。`inspect` 按启动时的卡显示历史审批人和目标，以 `binding` 区分当前可用性。新重叠规则会永久撤回相关旧卡。M2 管理员仓库隔离期间暂停网页审阅；解除后受影响工作区的旧卡需重新提案。此处只核对登记的提交和环境，不连接代码托管平台。

## 维护与回退

先停在线写入和服务并备份，再按原安装配置 `migrate`。[003.sql](../../crates/store/migrations/003.sql) 与历史升级在同一事务执行；成功后 `storage_version:3`，保留 `version:1`、`knowledge_version:2` 兼容字段。失败回滚，旧客户端不能访问已升级库。成功后回退须另建隔离库恢复升级前备份、核对增量，不直接改小版本号。启用 M3 后不能把备份中的旧会话和挑战恢复为可用授权。

采用 `serde-saphyr` 严格解析，避免手写 YAML；`webauthn-rs` 校验 WebAuthn，不自行实现签名；`uuid` 提供随机用户句柄和令牌。开启库的服务端状态序列化选项，仅在受控数据库保存临时状态，不返回客户端。升级库时须先作废在途挑战，验证凭据兼容性。`axum` 与 `tokio` 负责 HTTP 和有界阻塞任务，复用 `postgres` 事务，不额外引入数据库池。浏览器测试使用本机 Chrome 和 `playwright-core`，运行服务无需 Node；Lucide 本地图标和许可可通过 `node tests/browser/icons.cjs` 从锁定包重生成。
