# M1 · CSV 首条路径

这是持久化的单机模拟，不是部署指南。CLI 与本机 PostgreSQL 通过回环连接，每次调用均可换进程。文档、运行和发件箱只在 PostgreSQL 中写入；无离线双写。**使用专用空数据库和专用角色**，不要使用生产数据库。未实现远程 TLS、用户登录或多角色授权；工作区以 PostgreSQL 当前角色为所有者，持有该角色凭据即属于本机信任边界。测试账号及模拟结论不能用于真实放行。

## 环境与隔离

先按[根目录 README](../../README.md) 用 Docker Compose 启动开发库，在同一个 PowerShell 窗口继续。CLI 读取 `CLADE_PG_USER`、`CLADE_PG_PASSWORD`、`CLADE_PG_DATABASE`、`CLADE_PG_PORT`，地址固定 `127.0.0.1`。勿把凭据放在命令行、请求、日志或仓库里。首次 `migrate` 需要在该库建 schema 的权限。`CLADE_WORKSPACE` 是本次工作区 ID，选择新工作区后重新 `migrate` 可注册。

| 构建 | `CLADE_PROFILE` | 数据库首次安装 | 行为 |
|---|---|---|---|
| 默认 | 未设置或 `production` | 正式 | 可保存需求和草稿；评审任务等待，不签发模拟批准 |
| 默认 | `simulation` | 任意 | `simulation_disabled` |
| `--features simulation` | `production` 或未设置 | 正式 | `work` 拒绝，不能启用模拟器 |
| `--features simulation` | `simulation` | 模拟 | 仅此组合可以运行模拟任务 |

其他配置名拒绝。安装标志在 [迁移](../../crates/store/migrations/001.sql) 时固定；不同配置重连或重复迁移报 `profile_mismatch`，不自动转换库。正式安装不创建[假远端](../../crates/store/migrations/simulation.sql)。迁移有事务保护；本阶段从无业务 schema 的 M0 升级，不改 M0 文件。回退先停用在线命令、保留数据库及备份，再使用原 M0 二进制离线重放，不删除 schema 或把模拟审批导入正式库。

## 从空工作区运行

以下命令在项目根目录执行，假设上述四个数据库变量已就绪。简短样例使用 r1→r2；[集成测试](../../tests/postgres_m1.rs) 在空库逐次追加草稿至 r7，再走 RFC 的 r7→r8，不允许跳过修订号。代次在批准后的修订开始时增加，与草稿编号无关。

```powershell
$env:CLADE_PROFILE = 'simulation'
$env:CLADE_WORKSPACE = 'csv-demo'
cargo build --locked --features simulation
$cli = '.\target\debug\clade.exe'
& $cli migrate
& $cli apply fixtures/m1/idea.json
& $cli apply fixtures/m1/design.json
& $cli apply fixtures/m1/plan.json
& $cli work review-page
& $cli apply fixtures/m1/start.json
& $cli work claim-a
& $cli apply fixtures/m1/amend.json
& $cli work late-a
# 预期 stderr: stale_binding，退出 2；旧交工只记审计。
& $cli query fixtures/m1/inspect.json
& $cli apply fixtures/m1/plan-all.json
& $cli work review-all
& $cli apply fixtures/m1/start-all.json
& $cli work claim-b
& $cli work submit-b
& $cli work verify-b
& $cli query fixtures/m1/inspect-all.json
& $cli work dispatch-b
& $cli work lost-b
& $cli query fixtures/m1/inspect-all.json
& $cli work check-b
& $cli query fixtures/m1/inspect-all.json
```

第一个运行保持 `stopped`。第二个运行在验证后能看到 `can_dispatch=true`，超时后 `report.pending` 带仓库、PR、head 和动作 ID，最后 `report.state.status=succeeded`、`seq=5`。模拟提交名按任务编号生成，不应硬编码。`result.run.log` 可单独保存为 UTF-8 JSON，交给 `clade replay` 对照有效状态转移；拒绝、审批和检查等更多信息通过 `audit` 查询。

## CLI 边界

`apply FILE` 和 `query FILE` 也可指定 `-` 使用 stdin。输入是单个 UTF-8 JSON 对象，最多 1 MiB；字段、类型及 ID 严格校验。禁止空正文和 NUL，正文上限 64 KiB。退出 0 为 stdout 单行 `{"schema":"clade.m1.v1","result":...}`，退出 2 为 stderr 单行 `{"schema":"clade.m1.v1","error":"..."}`，流写失败退出 1。M0 的 `replay` 格式不变。

- 业务写入统一为 `{"request_id":"唯一ID","command":{...}}`。`work REQUEST_ID` 在同一工作区共享请求 ID 空间；每次新轮询必须用新 ID。重复同一请求返回原结果（包括业务拒绝或空队列），不同载荷报 `request_id_conflict`。数据库错误请使用原 ID 核对结果，不要换 ID 盲重发。
- `idea` 保存来源、独立需求理由及已核对候选的精确引用；`design` 引用需求，`draft` 含 `body/paths/scope`。`patch` 与 [amend](amend.json) 使用相同字段，前者只能替换当前草稿，后者只能从冻结头开启新草稿。`base_rev` 冲突报 `revision_conflict`，已存在的基线与新头之间的字段变化见 `changed_fields`，读取新头再人工重提。`plan` 首次以 `base_rev:0` 建立，之后必须引用当前计划头和设计；提交后自动排入精确版本评审。设计正文中的“已批准”没有授权效力。
- `start` 选定计划版本、单个工作路径、PR、基线与模拟设备，固定版本清单。模拟审批器只在 `work` 消费评审任务时核对候选；假执行器产生双页样本，独立检查函数验证范围和列约束。模拟 `review_ok`、A1、A2 与目标提交、基线、路径及版本清单绑定，并非真实 CI 证据。
- 租约按数据库时钟计时五分钟。交工过期将记录 `lease_expired`，用 `{"request_id":"retry-1","command":{"op":"reclaim","run":"csv-all"}}` 显式排入一次新认领。仍有效的租约报 `lease_busy`。重新认领前复核资格，旧交工保留原设备、版本和代次，不能借新租约交工。
- `{"request_id":"recheck-1","command":{"op":"reconcile","run":"csv-all"}}` 仅重新排入待核对查询。远端无记录报 `outcome_unknown`；已知目标冲突报 `target_mismatch`，附预期及观察到的目标。两种情况均暂停，不自动重派合并。

`query` 无需请求 ID。例如：

```json
{"op":"ideas","term":"CSV"}
```

```json
{"op":"show","document":{"id":"DES-35","revision":1}}
```

```json
{"op":"context","repository":"tasks","path":"src/tasks/export.rs"}
```

```json
{"op":"audit","after":0}
```

`ideas` 在工作区按正文子串返回最多 20 条候选，由人决定是否独立。`show` 返回精确历史正文、父版本和当前头信息。`context` 按 Git 树中的相对路径、大小写和斜杠精确匹配，支持文件名和 `目录/**`，不读取文件系统或跟随符号链接。`suspended=true` 仅表示最后生效的历史规则，不能放行。多份设计同时匹配时，单设计流程拒绝推进。`audit` 每次按递增序号返回最多 50 条，续读使用最后的 `seq`。`inspect` 示例见 [inspect-all.json](inspect-all.json)。

## 事务与恢复范围

事务显式使用 `READ COMMITTED`，在获得工作区行锁后的新语句中读取权威版本。锁覆盖版本比较、全量路径复核、推进、历史、请求结果和发件箱提交，防止新规则插入检查窗口。代价是同工作区写串行、规则扫描和受影响运行扫描，适合当前单机小样本。短任务在同一事务中完成；技术失败回滚，业务拒绝保留处理结果与审计。`work` 每次最多消费一项，无后台轮询或无界重试。

调用假远端前先提交动作标记和后续核对任务，模拟远端在独立事务生效且故意丢响应。调用前后中断都只核对，不由未收到响应推断失败。设计修订、计划换版或新增重叠规则都会停止受影响的旧运行；已发出的动作只能补记 `observed_commit`，不能恢复旧运行。查询与提交共享 PostgreSQL 服务是模拟限制，未验证真实网络分区、服务灾备或跨机器执行。
