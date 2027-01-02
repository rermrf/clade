# M5.5.8 自举准入与独立观察

[阶段与实测](../../../docs/changes/clade-m5-5/plan.md#s8-record) · [D1–D5](../../../docs/changes/clade-m5-5/spec.md#doctor) · [交付协议](../delivery/README.md)

## 无费复现 A1

从 Clade 仓根执行。使用专用本机 Linux/amd64 Docker、Node 24、Git 和已缓存 Cargo 依赖。先核对 [task.json](task.json) 指定的不可变 B、Rust 与 PostgreSQL 镜像 ID。不得将用户工作树、模型服务、个人配置或远端安装用作测试输入。Compose 命令逐条串行运行。

```powershell
$env:DOCKER_CONTEXT = 'kiri'
$env:CARGO_NET_OFFLINE = 'true'
git rev-parse '2c56980^{tree}'
node --test tests/browser/bootstrap.test.cjs
powershell -NoProfile -File tests/postgres/check.ps1 -Offline -M3 -Bootstrap
node fixtures/m5-5/bootstrap/observe.cjs fixture
node fixtures/m5-5/bootstrap/observe.cjs baseline
```

任一非零退出立即停止。基线命令最后输出 `level=baseline`，12 次调用必须都是原 CLI 的 usage/2，D5 复跑原版 CLI 10 项。独立检查器成功仅证明检测到了预期的旧行为。保留最后一行 JSON 的脱敏观测与包摘要。覆盖原日志及 CSV 的命令见实施计划。没有可复用的已审批工作单。

- [登记驱动](../../../tests/bootstrap.rs)从本地提交建立专用裸副本，核对象和锁，重算完整分页清单，冻结首轮 Profile、六阶段 AcceptanceSpec，登记需求、共用设计、指南与首轮计划。注册和工作单只写入专用临时库，重复提案仍只有一个未审批对象，测试结束销毁。第二轮只检验配置形状，不创建工作单。
- [容量预演](../../../tests/support/bootstrap/capacity.rs)不生成代码或回执。查看 `guarded`、`turns` 和 `inspection reserve`。当前样本会报告 `A2 BLOCKED`，这是 A1 的预期负例。不得把预演输出改成正式许可。
- 检查包为 `SHA256(hex(SHA256(task.json)) || hex(SHA256(observe.cjs)))`，两个 UTF-8 文件先将 CRLF 变为 LF，小写十六进制无分隔。控制器、镜像和登记包分别冻结。更新 B 或检测逻辑须重新准备，禁止候选替换或覆盖控制器。
- [独立控制器](observe.cjs)不下载镜像，容器非特权、只读根、无宿主挂载、无外网。编译与 D5 分离，候选测试无法改写冻结的测试程序。测试配方为原 RustCliPool。另登记仅 Build 可用的 RustCliArtifact，同镜像、同池和 Cargo 固定参数，增加 `CARGO_PROFILE_DEV_DEBUG=0` 与 `CARGO_PROFILE_DEV_STRIP=symbols`。独立检查器按此配方冷构建并核验不超过 64 MiB 的 ELF。构建观测不签发正式 K。
- 专用 PostgreSQL 仅含合成元数据与只读探针身份，TCP 限容器共享的隔离回环。观察器核连接数、指定端口、角色、事务、锁等待、表快照与写计数、只读目录、临时目录、输出和日志。拒连端口接受一次后立即关闭。延迟用例先延迟认证 4 秒，再阻塞元数据查询，合计不得超过 10 秒。扩展查询在 Parse 等待时由锁持有者记录 PID。独立审查仍需检查实现与日志，不能以净变化为零证明任意程序无瞬时副作用。

## 取得真实资格后的接口

以下为后续操作约束。**A6 挂起，当前无真实推理、签署、托管或部署许可。** 新身份先按 [A6 清单](../../../docs/changes/clade-m5-5/a6-readiness.md)独立通过微仓实验。再为真实试验域重新核定 B、包、正式 B1/B2、完整披露和可达预算。用独立 `trial_id`，按 `iteration/order/intent` 留存。首轮只授 task 中第一组，次轮限第一轮已验收 P 对应的 M，复核尚无第二轮改进。注册样本、审批、推理记录及微仓 H 不跨域复用。

1. 先用真实开发轨迹得到唯一候选。沿 .7 的本地物化和只读评审流程取得受保护裸仓与原始 review 请求。独立验证者从仓外受保护版本运行如下命令。变量均由验证者核定，保存 stdout 原字节，禁止与 stderr 混流或经 PowerShell 重编码后沿用旧摘要。

   ```powershell
   node fixtures/m5-5/bootstrap/observe.cjs candidate $iteration $bareRepo $reviewRequest
   ```

2. 逐文件评审和黑盒各留原始依据。独立核对日志和已有页面，生成受保护 JSON，字段为 `schema=clade.inspection.redaction.v1`、`observations`（上一步原始报告 SHA-256）、`logs`、`pages`（各自归档摘要）、`verdict`。仅通过时在 [checker](../../../infra/a6/checker.cjs) 的独立 delivery 配置补入 `inspection_file`、`inspection_sha256`、`redaction_file`、`redaction_sha256`，路径在候选、缓存、账本和 spool 之外。验证服务重新载入。控制端在登记一次性 verify 之前只读检查 `GET /v1/local/live/ready/{reference}`，核对包、轮次、H/T/D 和原引用。验证仍需另跑原独立 G2 冷验。
3. 查询只读。受保护队列的 `.queued.json` 在原授权有效且尚未启动时可接续。已有 `.started.json` 仅在同一摘要有明确 `.started-failure.json` 的 `not_started`，经管理员核实、排除运行实例且授权未过期时，可用 `resume_unstarted` 指定原 request 摘要恢复一次。保留 `.restart.json`。其他异常、超时、失联或结果未知均冻结并查证，禁止清空标记、重新派发或生成新意图绕过。
4. PR 及安装各需独立取证。预发布、提升、回退分别取目标实际读回的 ELF 及受信 JSON（含 `operation`、`readback`），不能拿构建缓存代替目标实物。回退使用首轮编号和套件。

   ```powershell
   node fixtures/m5-5/bootstrap/observe.cjs observe $iteration $installedElf $sha256 $installation
   ```

   输出只具 `observations-only` 资格。服务按原签名域在证明内携带 `inspection`，字段为 `schema=clade.inspection.v1`、`stage`、`iteration`、`package`、`reference`、`head`、`tree`、`diff`、`artifact`、`observations`、`redaction`、`verdict`。安装另含 `target`、`readback={intent,delivery,sha256}`，以实际安装来源为准。每次独立归档、脱敏并重算摘要。安装 smoke 只接受退出 0、固定日志 `ok` 和对应 SHA-256，业务结果必须退出 0 且日志引用为摘要。失败保留安装事实。
5. 预发布后独立读取真实附录。申请提升或回退卡后，验证者分别核对脱敏页面与附录，在控制端仓外受限绝对目录 `CLADE_INSPECTION_ROOT` 提供 `<卡摘要>.json`。精确字段为 `schema=clade.inspection.display.v1`、`card`、`package`、`action`、`intent`、`appendix`、`artifact`、`page`、`readback`、`verdict=pass`、`signature`。page 和 readback 分指独立原件摘要。签名按 .7 的 `delivery_verification` 域对去除 signature 的对象用独立验证者 Ed25519 签署。文件按键排序、紧凑 UTF-8、无换行、至多 8192 字节。签前及发送前复验。提升 A 还需按原 K 实读 P。不可取回、错链、撤权或证据不全即停止。保留全部历史，已发只查证。

最后按 [A4](../../../docs/changes/clade-m5-5/plan.md#s8) 从实物反查两轮及两路径知识，独立检查删证和替换实验件的副本。未完成任一项均不能声明 L2。
