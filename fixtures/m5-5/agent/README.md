# 本地多轮开发与隔离预验收

下文的单帧进程与许可格式适用于 G3 的 `clade.agent.v1`。另见 [G5.5 离线实验](../README.md#codex-offline)。该分支显式选择 `CLADE_AGENT_ADAPTER=clade.agent.v2`，限 `fixture` 的 Rust 工作单。登记的 `offline` 包含固定 profile、回环端口和代理密钥指纹，许可摘要域改为 `digest_version("codex_permit", permit, 2)`。控制端另从许可目录读取 `proxy-<model_policy_ref>.key`，只与独立合成对端共享，和宿主见证、只读复核、独立验证分钥。不得交给设备或放入镜像。旧许可不提供新版能力。

A6 沿用 v2 空工具客户端，另选 `experiment` 和 `digest_version("codex_experiment", permit, 2)`，禁止与 `offline` 混用。合成联调只能在 fixture 回环，真实许可限独立 live 安装和 Local 微仓。只有受信出口持有独立 API 项目身份，不能用旧许可、镜像或个人登录态开通。真实推理的认证、披露、计量和独立授权条件见 [G5.5-A6 启动与对账](../../../docs/changes/clade-m5-5/a6-readiness.md)。这些设备参数只用于已批准的本地执行。不可注入个人账户、API 密钥或替换提供方 URL 开通 A6。

`clade.device.v3` 下的 `agent.poll` 和 `agent.step` 仅处理显式签署的多轮开发包。原始录制、单轮、Node 与 v2 继续使用原入口。这里的 [editor](editor) 是**合成协议对端**。它根据收到的知识、源码、净草稿、实际诊断分类和补丁页选择预设动作。它不调用 Codex，不生成真实推理资格。详见[规格](../../../docs/changes/clade-m5-5/spec.md#g3)和[验收结果](../../../docs/changes/clade-m5-5/plan.md#g3-record)。

## 登记和权限

1. 由受信管理员在仓外维护不可写给设备和候选的许可目录及独立密钥。按[原生登记](../README.md#native)保留完整基线，按[G2](../processors/README.md)冻结 Profile、AcceptanceSpec、处理器套件、编译输入、允许读写及动态上下文。Local 只需 Candidate 规则。要延续到托管动作，必须事先冻结对应逻辑阶段，真实服务仍受后续阶段门控。
2. 在 authority 中同时登记 [ModelPermit](../../../crates/store/src/project/work/scope.rs) 和 [local_services](../../../crates/store/src/project/work/publication/route.rs)。前者包括 workspace、repo_id、order、origin、model_image、processors、model、provider、data_class、adapter、region、destination、meter、retention、outbound、fee_micros、expires_ms、max_calls、receipt_key、admission_only。后者含独立回环服务端口、读/复核/验证和两种签发密钥的不同指纹，以及受保护断言文件的精确路径到预期 SHA-256 的映射 `assertions`。没有附加断言时用空对象。配置中只放指纹。完整构造见[隔离驱动](../../../tests/support/work/processors.rs)。
3. 管理员核准每张开发卡的实际披露内容后，在 `CLADE_MODEL_PERMITS/<model_policy_ref>.json` 放入 `{"permit":<原 model_permit 对象>,"scope_digest":<原范围摘要>,"development":<开发卡摘要>}`，尖括号均替换成对应 JSON 值。许可引用为 v2 的 `digest_version("model_permit", permit, 2)`。范围包括不可变 B、知识修订、读写规则、编译投影与额度。不得只校验工作单名称。按原流程完成三审、WebAuthn 和激活。移走许可文件可阻断新轮次与结果采纳。开发换卡需另核准，限定取证重签不恢复开发权限。
4. 受信宿主和控制端由隔离注入 `CLADE_MODEL_RECEIPT_KEY`，至少 32 字节，SHA-256 等于 receipt_key。独立密钥不得交给模型、受测程序、浏览器页面或写入 Git。设备继承 G2 的 `CLADE_DEVICE_PORT`、`CLADE_DEVICE_TOKEN`、`CLADE_DEVICE_REPO`、`CLADE_DEVICE_ROOT`、`CLADE_DOCKER_ENDPOINT`、`CLADE_MODEL_IMAGE`、`CLADE_TEST_IMAGE`、`CLADE_PROCESSORS_DIGEST`，另设 `CLADE_MODEL_PERMIT` 为获准的许可引用。池化 Rust 另验 `CLADE_RUST_POOL_IMAGE`。镜像环境值为不带前缀的 64 位摘要。所有设备使用各自独占的临时目录与令牌。
5. 运行 `clade-agentd agent-once fixtures/m5-5/processors/cap.json`。只接受登记的 Linux AMD64 固定入口。设备只向本机服务请求已授权动作。当前仅支持本地、无网络、无工具、零费用、无保留的单帧进程。live 还须双方显式固定 `CLADE_LIVE_MODEL_IMAGE` 并核对来源与镜像身份。实验镜像只允许 fixture 推理协议或 admission_only 初始化。真实离线模型须另行提供受核镜像、许可与处理能力，不能改标签替代核验。

## 结构化协议和恢复

[宿主](../../../crates/runner/src/candidate/agent.rs)以空工作树、清空环境的非特权容器运行固定 `/opt/clade/editor`，stdin 和 stdout 各一个 JSON 对象。首先发送 `initialize`，核对 thread 和[能力清单](../../../crates/engine/src/device/context/agent.rs)。仅预检时到此返回，操作者随即取消工作单。每次 `turn/start` 都是独立进程，thread 是逻辑会话，跨轮信息来自受控帧，无隐藏服务端记忆。预占记录与回复均绑定 call_id。每轮回复携带原 thread、call_id、draft、独立 turn 与一个 result。

| 动作 | 输入及后继 |
|---|---|
| read | 按 available 的 index、UTF-8 字节 offset、limit 请求 1–16 片，每片最多 4096 字节，后继帧带实际签发的片段 |
| apply | 按路径排序的 changes，每项有 path、before、text。修改给确切前像 SHA-256，新增用 null。test 只能选冻结的测试 ID，宿主立即从当前草稿执行 |
| diff | 通过自测后从 page 0 起逐页读取完整净差异。每页不超过 1024 字节，按 UTF-8 边界切分 |
| confirm | 只接受末页对应的 review，绑定草稿、T、D、补丁、Git 版本、测试、调用和前一消费。之后只允许一次性上传和封存 |
| stop | 中止，不能继续采纳编辑 |

签卡和接管预检会为最短三轮预留首帧、自测通过反馈和末页确认的空间，按一个授权文件、1 KiB 编辑内容和一页 Diff 估算。每帧都必须放入窗口。实际编辑更长、JSON 转义、额外取章或多页仍可能触发限额。每次发放完整帧都计入累计字节与保守输入计量，另外计已单发的资料。预占最大输出，不退还未知消耗。每次 apply 更新草稿代次，旧测试和 Diff 立即失效。模型仅接收分类、截断标记与调用引用。原始退出、资源测量和日志限受信端核验。只有编译及测试失败允许后续修复，环境故障、超时、取消和超额均停止。

断线先使用同一 ID 与载荷核对控制端。丢模型结果回执按原 Fence 和 call_id 查证，比较 turn 和响应摘要。输入回执丢失时不补发推理。未知结果禁止重发。实例已失效时，管理员须先从专用执行端独立证明原进程已终止且不再可能生效。然后才可在原许可目录写入 `closed-<wire_sha256>.json`，其中唯一字段 tag 由上述签名接口对原许可、原帧摘要、`{"terminated":<call_id>,"development":<原开发卡摘要>,"fence":<原 Fence>}`、0 计算。原许可的下一次 agent.poll 可追加核销，即使已取消也不会重开租约。不能以本地 kill、超时或断线代替证明。接管仅从 B 重开，沿用累计额度和总截止，重测、重看、重确认。

封存后由独立写端运行原 `publish` 的 materialize，复核端和验证端分别执行 review、verify。结果未知仅 check。服务端沿 `/v1/local/<origin>` 访问登记的回环地址，独立验证器从 H 复核父、树、差异摘要、编译清单及受保护文件后执行。向 `clade baseline -` 输入 `{"op":"verify_all"}` 核查存档和 H 缓存，缺失或损坏时按 G1 恢复流程处理，禁止重新造 H 或恢复写权。

## 可销毁环境复验

先按 G2 步骤核对本地镜像、Cargo.lock 离线依赖与 Kiri 环境。以下变量是带 `sha256:` 的完整镜像 ID。脚本仅在本机回环和既有离线镜像上运行。五项分别验证预检、逻辑接管与 Go 正向、额度中止、两设备同引擎演练和 Clade 完整副本。串行执行。

```powershell
powershell -NoProfile -File tests\postgres\check.ps1 -Offline -M3 -AgentLoop -LiveAdmission -GoImage $go
powershell -NoProfile -File tests\postgres\check.ps1 -Offline -M3 -AgentLoop -GoImage $go
powershell -NoProfile -File tests\postgres\check.ps1 -Offline -M3 -AgentLoop -AgentStops -GoImage $go
powershell -NoProfile -File tests\postgres\check.ps1 -Offline -M3 -AgentHandoff -RustImage $rust
powershell -NoProfile -File tests\postgres\check.ps1 -Offline -M3 -AgentLoop -RustImage $rust -CladeCheckout
```

成功路径在清理专用设备目录前，先由受信试验端在本轮 PostgreSQL 容器内执行 `pg_dump` 和 `pg_restore`，恢复到独立数据库 `work_restored`。两库都要通过 `verify_all` 且唯一封存引用一致，无活动租约、托管绑定和取证意图。失败时停止采纳，保留未核验的现场供操作者排查。临时恢复库只服务本次可销毁的演练，不代替长期备份。设备目录删除后再从受信库交给独立端物化、复核、验证。

正式双引擎 B0 需另行授权。沿用 [G2 的专用对端准备](../processors/README.md)，处理器编辑器改为本目录构建的 G3 对端，额外指定 `-AgentHandoff`。保持 G1 的旧编辑器和 M4 的固定离线对端。仅传合成目录样例与一次性测试身份，不给内层传 Clade 仓库、真实服务身份或宿主 Docker 控制套接字。核对不同引擎和平台、两次完整执行、旧实例失效、一次封存、设备目录清理及独立重建。只有 `docker-peer` 结果计 B0。
