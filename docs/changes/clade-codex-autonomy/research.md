# 调研 · 真实 Codex 接入与 Agent 自主开发兼容性

2027-01-01 · 待定决策是如何让真实 Codex 根据受控反馈自主选择动作，并让 Clade 仍能证明每一次披露、执行和封存。本文仅是专项审计，不新增实施阶段，不改变[总计划](../clade/plan.md#L16)或[唯一专项计划](../clade-m5-5/plan.md#L18)。

## 结论

**当前不能将真实 Codex 直接接到 G3 做自主开发。主要差距在适配、推理授权与反馈证据，未发现必须先升级 Codex 的理由。** M4 能驱动真实 App Server 进程，但只针对单目标，验收上游是固定回复。G3 能执行受控多轮开发、冷编译、封存与本地取证，但运行的是另一种单帧协议，明确禁止出站和费用。查到的两条路径都没有可核实的真实模型开发记录（E1–E5、E9–E13）。

建议首个实验固定 **Codex 0.180.0 的隔离空工具线程 + 每次一个结构化动作 + Clade 受信执行**。让模型决定下一步读哪里、改什么、根据哪次诊断再修、何时检查差异或停止。由 Clade 独占文件、测试进程、许可、预算、租约和封存。第一版不向模型开放 Shell、原生写盘、任意 MCP 或 Docker。官方支持的隔离模式仍属实验能力，必须锁版本、验回显并核实际发往提供方的工具清单（E6–E8）。

**无需 GitHub、外部 CI 或部署就可以设计真实 Local 闭环。** 仍须有合格推理通道、可核对的调用记录、独立本地复核与验证身份。使用 OpenAI 托管模型时，Local 不等于数据不出域。若必须完全断网，可另验有合法本地权重的推理服务与 Codex 客户端，但不能据此声称调用了 OpenAI 托管模型（E11、E14–E16）。

### 基线和口径

- G1 `cc824f5`、G2 `252adb2fdd3b7da9977677212151f72b8c30c16c` 已提交。G3 是 34 个跟踪文件变更和 9 个新增文件的工作区实现。[G3 原记录](../clade-m5-5/plan.md#g3-record)中 A1、A3、A4、A5 和 A2 本机部分通过，双引擎 B0 尚未完成。本文采用该实现，保留原状态。
- 读前复算 200 项非 Markdown 快照 `828e8968f7be39d2861ff44f92a7d489f7b888cdce35143b87ffbd0886251b20`。源码行号指该工作区，不能只切换到 G2 的 HEAD 查找新增文件。前次预验收的开发输入 B 是 `62ca0ce`，与本次平台代码、未来 .8 的 B 分开。
- [RFC 执行器与换机约束](../../Clade-Rust-RFC.md#L184)、[原专项审计 E7–E10](../clade-m5-5-compatibility/research.md#L84)、[规格 §11.2–3](../clade-m5-5/spec.md#L402)、[G3 验收](../clade-m5-5/plan.md#L728)是判据。以下区分本轮实测、官方定义或上游测试、仓内静态跟踪、历史记录及建议。未重跑 G3 全套，未发起真实推理、登录、付费或外部写操作。

## 一、从入口到模型和取证

| 编号 | 可复查证据 | 观察与边界 |
|---|---|---|
| E1 | [M4 镜像](../../../infra/runner/Dockerfile#L1)、[设备分流](../../../crates/runner/src/lib.rs#L239)、[容器](../../../crates/runner/src/container.rs#L59)、[固定 Responses](../../../fixtures/m4/responses.cjs#L1) | 源码。Codex 分支启动真实 CLI，内部网络仅接约定的 `model:8080/v1`，固定 `clade` provider、Responses 格式、关闭两类重试，不要求 OpenAI 登录。挂载单个 `target.*`，审查只读，编辑可写。仓内对端忽略请求内容，输出固定报告。 |
| E2 | [App Server 客户端](../../../crates/runner/src/codex.rs#L16)、[输入构造](../../../crates/engine/src/device/context.rs#L227)、[恢复及负例](../../../crates/runner/src/codex.rs#L279) | 源码及历史 P4。单个线程发一次文本 `turn/start`，汇报 item 进度，返回最后一条 agentMessage。会拒绝审批或未知服务端请求，只在已知 turn 的结果流断线后尝试原实例核对。没有 G3 的草稿、自测、分页、确认或计费消费转换。 |
| E3 | [新入口](../../../crates/runner/src/main.rs#L27)、[认领](../../../crates/runner/src/candidate.rs#L270)、[G3 宿主](../../../crates/runner/src/candidate/agent.rs#L158)、[单次调用](../../../crates/runner/src/candidate.rs#L59)、[固定命令](../../../crates/engine/src/project/processor.rs#L85) | 源码。`agent-once` 经 v3 `agent.poll/agent.step`，按处理器启动 `/opt/clade/editor`。初始化及每轮都是新进程，写一个 JSON 后关闭 stdin，读取有界 stdout 到 EOF。模型容器无仓库，清环境且[禁止联网](../../../crates/runner/src/container.rs#L139)。不是长期双向 RPC。 |
| E4 | [协议](../../../crates/engine/src/device/context/agent.rs#L12)、[构帧](../../../crates/store/src/project/work/context/agent.rs#L279)、[请求与回复](../../../crates/store/src/project/work/context/agent.rs#L615)、[合成编辑器](../../../fixtures/m5-5/agent/editor#L12) | 源码。同名 `initialize`、`turn/start` 的载荷并不互通。G3 只收自定义 thread、probe 和每轮一个动作。脚本用 UUID、内置哈希函数、测试 ID、已知路径和失败分类选择预设修改。每次没有隐式会话记忆。 |
| E5 | [开发验收](../../../tests/browser/agent.cjs#L100)、[交接](../../../tests/browser/agent-peer.cjs#L34)、[实际回归记录](../clade-m5-5/plan.md#g3-record) | 历史实测。Clade 副本 7 轮、3 文件、E0308 → 断言失败 → 11 项通过，2 页 Diff、唯一封存、恢复与独立 H 冷验，整组 410.79 s。Go 及同引擎双设备通过。`-LiveAdmission` 只验初始化、拒绝首轮及取消。可证明受控执行链，不能证明模型理解了任何错误。 |

### 官方版本与协议实测

**E6 · 版本锚点。** 查询时 [GitHub 最新稳定发布](https://github.com/openai/codex/releases/tag/rust-v0.180.0) 为 0.180.0（2026-12-23 UTC），[npm latest](https://registry.npmjs.org/@openai/codex/latest) 和本机 `codex --version` 均为 0.180.0，[dist-tags](https://registry.npmjs.org/-/package/@openai%2fcodex/dist-tags) 的 alpha 为 0.181.0-alpha.34。锁定 [rust-v0.180.0 对应提交](https://github.com/openai/codex/commit/cc8ab2ea5654c15673ca3095fee461c88429a0c3)，上游 [Apache-2.0](https://github.com/openai/codex/blob/rust-v0.180.0/LICENSE)。本文未引入依赖或复制上游实现。以后分发二进制或修改版时核许可、声明与第三方清单，模型服务授权另计。

本轮在独立临时目录生成两套定义。仅生成文件，未使用个人配置进行登录。按文件原始字节计算 `codex_app_server_protocol.v2.schemas.json` 的 SHA-256。

| 命令 | 本机结果 |
|---|---|
| `codex app-server generate-json-schema --out stable` | `68b720a428fddd590266098214a1c7708ffdab8c9ca26e57c4af2e118e03ad57` |
| `codex app-server generate-json-schema --out exp --experimental` | `76a81ac2946adc6f39acb42473766bb0e76259750551fd9533421df49c7812ba` |

逐份解析并比对 [稳定版的 ThreadStartParams](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server-protocol/schema/json/v2/ThreadStartParams.json) 和 [TurnStartParams](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server-protocol/schema/json/v2/TurnStartParams.json)，均与本机默认导出相同。另比对本次 GitHub API 返回的 [main 快照 cfbdbdc](https://github.com/openai/codex/tree/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/app-server-protocol/schema/json) 的上述两项及 ThreadResumeParams、ThreadReadParams、DynamicToolCallParams，五项也相同。只说明所抽字段文件，未验证全部 main、alpha 或未来服务行为。

**E7 · 官方契约与旧客户端。** 以 [App Server 文档](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server/README.md#L438-L453)、[RPC 定义](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server-protocol/src/protocol/common.rs#L1198-L1220)和以下类型为准。M4 的核心子集与当前固定版本兼容，能力覆盖不足。

| 协议点 | 当前可用范围 | 接入差距 |
|---|---|---|
| [初始化](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server-protocol/src/protocol/v1.rs#L29-L84) | stdio 逐行 JSON，`initialize → initialized`，检查 `clade/0.180.0` 加空格前缀、`/state` | 新版本会被主动拒绝。旧客户端未声明 `capabilities.experimentalApi`。升级需重新生成、差分和回放，不能只删版本检查。 |
| [线程](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server-protocol/src/protocol/v2/thread.rs#L157-L171)与[回显](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server-protocol/src/protocol/v2/thread.rs#L208-L229) | 校验 cwd、模型、provider、approvalPolicy 和旧 sandbox 类型 | 普通 `read-only` 仍可能有工具。`isolatedDynamicTools`、`dynamicTools`、`environments` 只在实验导出出现。要求显式回显 true，验证生效配置、工具和附加输入，拒绝静默降级。 |
| [轮次](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server-protocol/src/protocol/v2/turn.rs#L187-L204)与[约束输出](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server-protocol/src/protocol/v2/turn.rs#L301-L304) | 旧文本 input 仍合法。按 threadId、turnId 对齐 item，再核 `turn/completed` 内 turn.id、status、error | `outputSchema` 只约束末条助手消息。旧代码取最后文本，未区分 [phase](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server-protocol/src/protocol/v2/item.rs#L342-L351) 的 commentary、partial_answer、final_answer 或缺失。新桥须验证唯一终态、动作结构和上下文，歧义停止。活跃轮次不得又 start 注入输入。 |
| [服务端请求](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server-protocol/src/protocol/common.rs#L2023-L2058)与[工具参数](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server-protocol/src/protocol/v2/item.rs#L1830-L1851) | 命令与文件审批 decline，权限请求返回空，其他请求 `-32601` | `item/tool/call` 在默认 ServerRequest 里也能看到，注册动态工具却另需实验能力。必须区分返回值与反向请求，绑定 RPC id、threadId、turnId、callId、tool、arguments。旧逻辑会拒绝该请求。 |
| [通知](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server-protocol/src/protocol/common.rs#L2169-L2244)与[恢复](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server-protocol/src/protocol/v2/thread.rs#L1887-L1894) | 已知轮次能在同实例重开、resume、read 并核最后一轮的确切 ID。单帧 512 KiB、累计 8 MiB、128 个 item 有界 | 旧 RPC 等待时丢弃多数通知，未做 usage、限额、重试、压缩及工具终态账本。完整历史对分页线程已弃用，须核 itemsView 和实际分页支持。旧逻辑只能保守拒绝无法核对的结果。 |

**E8 · 本轮可复查的离线对照。** 假设是普通只读线程不等同无工具，且 turn 与模型请求未必一一对应。使用既有 Kiri 本地镜像 `clade-executor:0.180.0`，ID `sha256:ea3a10ef176087c7d1edb1527d2ef5e0096f5e6b0716aba30648d7b4aacbef44`，每组非特权、`--pull=never --network=none --read-only --cap-drop=ALL`，无宿主挂载、无凭据，空 /work，/state 和 /tmp 为临时盘。仅在容器回环用内存 HTTP 对端，模型名 `clade-local`，合成 SSE 无上游。测试了真实 App Server 进程，**模型调用为零**。

复现时依 E1 固定自定义 provider，将地址改成容器内 `127.0.0.1:18081/v1`，仅接受 `POST /v1/responses`。按 E2 发初始化、线程与文本轮次。普通组使用旧参数。隔离组显式启用 experimentalApi，`ephemeral=true`、`isolatedDynamicTools=true`、`environments=[]`、明确 baseInstructions 和 developerInstructions，省略能力根，工具取空列表或仅一个无参 `read_slice` 函数。依据[上游隔离测试](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server/tests/suite/v2/dynamic_tools.rs#L102-L298)构造固定消息或先发 function_call 再发最终消息。只统计实际请求和结构，未执行文件或命令工具。

| 对照或反例 | 本轮观察 | 决策影响 |
|---|---|---|
| 普通 read-only、never，不开实验能力 | 初始化成功，1 次 POST，8 项工具，含 exec_command、write_stdin、view_image、web_search。没有执行这些工具 | 拒绝审批只能处理发来的请求。工具是否可见、沙箱是否允许、是否实际执行需分开核实 |
| 隔离组缺能力或缺 developerInstructions | 分别因 environments 要求 experimentalApi、缺显式指令返回 `-32600` | 输入正文进入前完成能力验证，禁用时停机 |
| 空工具，单步输出限定只允许 stop | 回显 true，POST 中工具 0、`text.format.type=json_schema`。对端故意返回非 JSON 文本仍收到 completed | 上游不遵循约束时客户端仍可能报告完成。Clade 必须自行解析拒绝。未证明真实上游会违约 |
| 单个动态读工具 | 1 个 turn 内出现 2 次 POST。第一次只声明 read_slice，反向请求用原 RPC id 返回合成文本，第二次含 function_call_output，最后同一 turn 完成 | 每次回送工具结果也可能触发新的披露和费用。模拟 usage 每次 27，累计 54，仅验证事件语义 |
| 同一隔离线程连续两个 turn | 第二个请求含首轮回复标记，input 项数 3 → 5。空工具单步请求里也出现 client_metadata、prompt_cache_key，未见 max_output_tokens | 临时线程仍有活跃历史。G3 的帧摘要和 stdout 字节限额不能证明实际输入与计费上界 |
| 恢复和取消 | 普通组读回 1 轮 full，turns/list 为 summary。隔离组 includeTurns 和 turns/list 均 `-32600`，items/list 返回 `-32601`，按 ID resume 无 rollout。挂起合成流再 interrupt，收到同轮 interrupted 和空 RPC 结果 | 官方也明确[禁止隔离线程 resume 与委派 review](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server/README.md#L448-L453)。本地中断和连接关闭不证明远端零执行、零计费或可安全重发 |

## 二、自主决策与执行控制

**E9 · 可执行动作及缺口（源码）。** 自主性应通过模型在不同反馈下实际选择的动作和结果来判断。Codex 客户端可以承载多轮及工具事件。某个模型能否读懂任务、推断修复并收束，仍需实验。当前各步具体如下。

| 动作 | 真实控制点 | 仍需补齐或保留的限制 |
|---|---|---|
| 读取 | [来源投影](../../../crates/store/src/project/work/context/sources.rs#L13)把 B、检出集、可读集 R、编译集 C、写集 W 分开。[签署](../../../crates/store/src/project/work/context/sources.rs#L75)加入必需知识、契约和规则。模型按 available 索引请求 1–16 片，每片至多 4096 字节。[服务端核片](../../../crates/store/src/project/work/context/agent.rs#L593)和[宿主发放](../../../crates/runner/src/candidate/agent.rs#L228)逐项绑定 | 能选已登记源码与章节，无自由路径、递归扫描或任意搜索。下一轮取片按本轮选择组装，不能假定更早选读仍在。对真实模型标明版本、范围、字节边界、是否截断及如何续读。保留不可省的需求、约束和验收。 |
| 编辑 | [动作定义](../../../crates/engine/src/device/context/agent.rs#L24)、[服务端 apply](../../../crates/store/src/project/work/context/agent.rs#L825)、[宿主 edit](../../../crates/runner/src/candidate/checkout.rs#L403) | 只支持按路径排序的新增和整文件替换，可多轮更新子集，不能自由删除、重命名或改锁。要求路径可读、可写、属于 C、op 合法、before 命中当前稿。[处理器注册](../../../crates/engine/src/project/processor.rs#L387)也要求 W 包含在 C 中。若说明文件应写但不应参与编译，当前约束需另作分离决策，不能为写权限扩大 C。 |
| 自测 | [宿主 apply 后自测](../../../crates/runner/src/candidate/agent.rs#L269)、[实际处理器](../../../crates/runner/src/candidate/processor.rs#L84)、[状态门](../../../crates/store/src/project/work/context/agent.rs#L502) | 模型可选择提交修改并触发已登记测试，不能自选 Cargo 参数、执行独立 test-only、在首改前要求跑基线或任意重测。最小实验保留自动自测。若要按需只测，新增受限动作，绑定未变草稿和签定套件，单独扣额。 |
| 诊断与修复 | [分类](../../../crates/engine/src/project/processor.rs#L705)、[入账](../../../crates/store/src/project/work/context/tests_run.rs#L195)、[下一帧](../../../crates/store/src/project/work/context/agent.rs#L691) | 设备有真实日志，但模型仅得到 reason、truncated、invocation。真实 Rust 编译和断言失败都可能是 101。当前反馈足以让脚本分支，不保证模型定位问题。仅 compile_failed、test_failed 可修，环境、预算、超时、未知和撤权应停。 |
| Diff 和封存 | [Git 预览](../../../crates/store/src/project/work/publication/git.rs#L179)、[分页和确认](../../../crates/store/src/project/work/context/agent.rs#L705)、[历史复验](../../../crates/store/src/project/work/context/agent.rs#L15)、[封存](../../../crates/store/src/project/work/context/candidate.rs#L306) | 通过后模型可逐页读净差异、继续修改或确认。确认必须指向末页和最新测试，改稿即失效。宿主上传、控制器唯一采纳。模型不可直接 Submit、改数据库、签发复核、生成有权威性的 H 或请求合并。 |

**E10 · 仅靠更换镜像仍会失败的假设（源码、测量与推断）。**

1. **身份与前像。** [合成脚本第 12–30 行](../../../fixtures/m5-5/agent/editor#L12)能生成 UUID、排序和计算 SHA-256。隔离空工具模型不能调用该哈希函数。初始 available 里有基线全文摘要，当前 [File](../../../crates/engine/src/project/candidate.rs#L25) 只有 path、text，后续 frames 的 files 没有逐文件当前哈希，draft 是整稿身份。模型不应猜前像或伪造 turn。建议由宿主随可编内容返回绑定 draft 的路径引用和前像摘要，模型引用确切版本，宿主比对后转成原 before。禁止收到回复后用“当下最新值”补齐过期前像。回执里的真实 thread/turn 取自 App Server。
2. **材料和反馈。** [脚本第 33–77 行](../../../fixtures/m5-5/agent/editor#L33)知道任务路径、答案、下个错误和固定测试。实际输入必须给已签的任务目标、成功条件、写路径、可调用动作及余量。建议诊断携带草稿/调用引用、受限错误码、R 内相对路径和范围、可披露测试名、经批准的短摘要及截断位。编译专用路径、绝对路径、环境值、命令、秘密和原始日志均不进入模型。测试输出是非可信数据，不能成为授权指令。独立验证失败不续写已封存候选。
3. **不能把测试文件答案当成模型能力。** [A5 驱动](../../../tests/support/work/processors.rs#L446)预计算特定测试文件的追加结果，并[逐稿比对](../../../tests/browser/agent.cjs#L169)。这是有效的防篡改对照，却不能证明模型自主写出了不同但正确的测试。新实验宜把回归测试放在受保护只读路径，独立黑盒在模型不可见处，成功按行为判定。
4. **帧和计量。** [实际构帧](../../../crates/store/src/project/work/context/agent.rs#L739)每轮携带所有净改动正文，按完整序列化长度同时累计 bytes 和保守 tokens，并预占最大输出。[上限](../../../crates/engine/src/project/processor.rs#L254)和[输入计算](../../../crates/engine/src/project/processor.rs#L493)约束的是 Clade 帧。[G3 池化配置](../../../tests/support/work/processors.rs#L384)为 65,536 − 24,576 − 1,024 = **39,936 字节**。模型步骤 18 s，通用校验只许 7–20 s。90 s 的 Rust 检查上限与推理截止不同。不能把 540 s 整单预算直接给单轮，不能把帧内 bytes/v1 当作真实用量。
5. **容量反例（本轮只读测量）。** 按[规格 §8](../clade-m5-5/spec.md#L259)仅统计既有四条路径，不创建目标文件。用 Node 对工作区原始字节计长，另用 `git show HEAD:<path>` 对照。对每份 UTF-8 文本再计 `Buffer.byteLength(JSON.stringify({path,text}))`。结果如下。

| 文件 | G2 HEAD 字节 | G3 原始字节 | G3 单个 File JSON 字节 |
|---|---:|---:|---:|
| src/main.rs | 3,951 | 3,951 | 4,163 |
| tests/cli.rs | 11,559 | 11,559 | 12,514 |
| README.md | 13,078 | 13,555 | 13,784 |
| crates/store/src/lib.rs | 18,765 | 18,765 | 19,517 |
| 合计 | 47,353 | 47,830 | 49,978 |

这不是必须同时读取四个文件的证明。若四个文件都产生与现有体积相当的净修改，光 files 已超过样例输入窗 10,042 字节，还没加新文件、必需项、诊断和补丁。按需读取解决了首轮强制全发，仍需在冻结未来基线时预演最坏的**改后**窗口。建议用草稿清单和受控按需片段代替全文重发，增加基于确切前像的分段替换，或在小任务中明示文件规模并签前拒绝超限。

[Reader](../../../crates/engine/src/device/context.rs#L58)和[宿主循环](../../../crates/runner/src/candidate/agent.rs#L216)最多 8 轮，Diff 每页至多 1024 字节。按现有动作，一次选读、三次修改并自测、请求第 0 页、消费 P 页并在末页确认，共需 `1 + 3 + 1 + P` 轮。历史两页刚好 7 轮。再读一次且有三页就需 9 轮，即使推理很快也无法完成。[三帧准入估算](../../../crates/store/src/project/work/context/agent.rs#L288)不保证任意任务可完成。先做可达性预检，超限要求重新签批，避免静默放大预算。

### 推理许可、证据和恢复

**E11 · 真实出站存在多重硬拒绝（源码）。** [ModelPermit 和范围](../../../crates/store/src/project/work/scope.rs#L530)要求 adapter 为 clade.agent.v1、region 为 local、destination 为 isolated-stdio、retention 为 none、meter 为 bytes/v1、outbound 为 false、fee_micros 为 0。另有 [Budget 校验](../../../crates/engine/src/project/processor.rs#L265)、[开发签前复验](../../../crates/store/src/project/work/review.rs#L483)、[控制端复验](../../../crates/store/src/project/work/context/agent.rs#L377)、[宿主复验](../../../crates/runner/src/candidate/agent.rs#L170)和[界面披露](../../../src/web/app.js#L337)。仅换 endpoint、镜像、标签或加 API key 无法合法接通。即使订阅内本次无增量账款，披露和配额也需要批准。

当前 [probe 和 MAC](../../../crates/engine/src/device/context/agent.rs#L78)能证明持钥宿主对本地帧、许可、结果和字节数的绑定，不能证明上游是谁、收到哪些指令、实际模型版本或费用。live 镜像钉扎和握手是准入条件。真实路径应使用新版本的许可、处理器、能力、计量及消费记录，保留旧摘要与旧重放规则，缺字段不得升级资格。

**E12 · 会话与记账建议（由 E7–E11 推导）。** 每个工作单保留一个逻辑开发会话，按 Fence 隔离尝试。首选每个获准调用新建一次隔离空工具线程，完成单个动作即销毁，避免把上一轮隐式历史再次外发。现有 G3 的 [Open 和请求匹配](../../../crates/store/src/project/work/context/agent.rs#L637)要求同一线程贯穿各轮，故需显式记录两级身份，不能把新线程冒充同一 thread。若以后保留同一活跃线程，须能重建其全部历史、工具反馈、压缩、系统指令与实际成本，并在每次发送前复验历史材料仍允许披露。

| 层次 | 必须关联和复核的事实 |
|---|---|
| 业务与设备 | workspace、order、开发卡/范围/ModelPermit 摘要、设备和 Fence、逻辑会话、上一消费、草稿序号及 B、R/W、C、必需与选读引用 |
| 授权调用 | 发前锁内预占、Clade call_id、输入和动作 Schema 版本、Clade 帧摘要、适配器与配置摘要、截止、单轮与整单余量。一个在途调用 |
| 协议 | 进程实例、RPC 请求 ID、真实 threadId 和 turn.id、item ID、工具 callId（如有）、事件次序和最终结构化响应摘要。服务端请求 ID 与模型工具 callId 分开。不得以设备 UUID、最新轮或模型自报替代 |
| 提供方 | 每次实际出站前登记子请求，记录授权目的地、最终模型和层级、完整获准出站内容的摘要与组成、提供方请求/响应引用、用量、价格版本、费用上界及结算、终态或未决。网关出具可独立核验的记录，不保存隐式推理或凭据。无可关联回执不得标真实完成 |
| 执行与取证 | 受信端复核结果后才追加消费、前像和净稿，绑定 invocation 与分类诊断、分页顺序、确认、唯一 ChangeSet 和独立 H/T/D。调用成功不能替代代码验收 |

建议在进入实验前用一次假回包对齐完整时序。控制端登记调用并预占 → 代理验证新线程隔离回显 → 代理把允许的输入转换为文本与动作 Schema → 实际出站前检查最终请求 → 收齐同轮消息、终态、用量及代理回执 → 控制端复核原卡、Fence、草稿和余量 → 原子记消费 → 宿主按获准动作执行。App Server 返回的 JSON-RPC 成功仅确认该方法调用，收到 turn.id 时还没有开发结果。[现有消费字段](../../../crates/store/src/project/work/context/agent.rs#L912)足以作为关联起点，新增提供方事实应单独留存后再引用。

**E13 · 故障矩阵。** 现有 [exchange](../../../crates/runner/src/context.rs#L18)、[调用恢复](../../../crates/runner/src/candidate/agent.rs#L34)、[未决核销](../../../crates/store/src/project/work/context/agent.rs#L414)、[Lookup](../../../crates/store/src/project/work/context/agent.rs#L663)、[租约](../../../crates/store/src/project/work/context/lease.rs#L46)及[交接反例](../../../tests/browser/agent-peer.cjs#L92)可复用。其查询对象是 Clade 自己的事实，不能直接回答远端推理是否执行。

| 场景 | 必须采取的处理 |
|---|---|
| 输入或结果 ACK 丢失 | 同 Fence 同 request_id 同载荷仅核原账。现有输入重放不重给正文，未启动进程可按原调用中止。结果已入账核 call_id、turn 与摘要，同调用新状态查询至多 4 次。封存已采纳只取原引用。禁止因超时再发一次推理 |
| 已发 start，未获 turn ID，或提供方结果不明 | 先查受信代理的原调用及发送记录。clientUserMessageId、请求 ID、HTTP 断开都不等于提供方幂等承诺。无可靠查证则保留预占、隔离未决、人工核对。禁止通过最新消息匹配或另起线程试探 |
| 已知 turn 同实例断线 | 普通持久线程才可按 E2 做 resume/read，核具体 ID、full 项和完成状态，[官方说明重放为尽力而为](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server/README.md#L61-L69)。隔离临时线程使用仍在运行的受信代理账本。进程丢失且无证据时停止 |
| 取消、超时、撤权、失租 | [30 s 租约、90 s 停滞](../../../crates/store/src/devices.rs#L16)，[约 6 s 心跳](../../../crates/runner/src/candidate.rs#L119)，[心跳不推进进度](../../../crates/store/src/project/work/context/lease.rs#L244)。先禁止新披露与采纳，再按确切 turn interrupt，关闭原进程和通道。中断请求成功、interrupted、远端停止和费用结算分别记账，迟到只查证 |
| 换设备或换代 | 旧机失权与未决核销分开。仅受信证明原调用已终止或不能继续生效后，才可按剩余总时间、尝试、额度换新 Fence。从 B 重建，无可靠检查点不续脏稿。重读、重测、重看和重确认。旧签署、测试、确认、上传资格均不得跨代复用 |
| 限流、无权限、依赖缺失、模型拒答、输出截断或异常 | 分别归因于服务、权限、环境或协议。禁止当编译错误自动修。禁用隐式回退、并行调用和 SDK 叠加重试。只有能证明未生效且仍在签定额度内才可按显式策略重新申请 |

**E14 · Local 可达边界（源码及历史记录）。** [route](../../../crates/store/src/project/work/publication/route.rs#L76) 在本地分支直接使用独立服务，不取 publication_bindings。[local_state](../../../crates/store/src/project/work/publication.rs#L323)、[回环调用](../../../crates/store/src/project/work/publication/provider.rs#L77)、[Git 物化](../../../crates/store/src/project/work/publication/git.rs#L262)、[验签](../../../crates/store/src/project/work/publication/proof.rs#L107)和[验证器](../../../crates/runner/src/candidate/processor.rs#L554)允许以唯一候选和 B 生成 H、从 H 核 T/D 并独立重测。没有安装 ID、PR、CI 或部署不阻止这些动作。

但是[现有 checker](../../../tests/browser/processor-checker.cjs#L17)只接受固定路径、2–3 文件和 40 位 H，读 blob 后按脚本生成 synthetic review 与 clear。真实验证进程确实运行过，真实独立审查和签发资格仍须另证。实验可止于封存及重建并标明未取得真实复核。要声称完整真实 Local，须有独立、能否决的逐文件复核、受保护验收与独立签发身份。另有 [live 延续限制](../../../crates/store/src/project/work/publication/route.rs#L87)，当前即使追加同源映射也明确要求 origin 不为 live。这不阻断本地 H，阻断的是后续真实托管延续，应由 G5 契约和 .7 的必要实现覆盖。

## 三、身份、成本和数据边界

**E15 · 官方身份（文档和协议，未登录）。** [account/login/start 类型](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server-protocol/src/protocol/v2/account.rs#L78-L128)、[CLI 登录实现](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/cli/src/login.rs#L326-L349)、[Codex 与 ChatGPT 方案](https://help.openai.com/en/articles/11369540-using-codex-with-your-chatgpt-plan)和[项目权限](https://help.openai.com/en/articles/9186755-managing-projects-in-the-api-platform)分别约束客户端和服务。

| 途径 | 对 Clade 的判断 |
|---|---|
| `chatgpt` 浏览器登录、`chatgptDeviceCode` 设备码 | 由获准用户在独立环境交互登录，受方案、组织策略、设备码可用性和配额约束。个人交互资格不当然覆盖共享无人值守代理，不能克隆个人 CODEX_HOME 或跨设备转发账号。难以逐调用证明费用上限和终态时不作首选 |
| `apiKey` 或经批准的专用 API 项目服务账号 | 对需独立核算的实验，优先由管理员配置项目级最小权限和专用额度。密钥只在受信服务边界使用，Codex 经独立限制目的地的提供方通道发送，实际模型和接口须有项目权限。自定义 provider 的 [Responses 与重试设置](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/model-provider-info/src/lib.rs#L537-L625)不自动赋予 OpenAI 身份 |
| 其他协议枚举 | `chatgptAuthTokens` 虽在生成物中可见，固定版源码明确标为内部专用。不得把导出个人令牌设计成接入路线。Bedrock 等受各自实验标记、凭据和模型可用性限制。自托管兼容接口需要单列提供方、模型及证据等级 |

建议将推理代理和受信调用台账置于模型、设备工作目录及被测代码之外。独立进程身份和仅允许的目的地，校验 TLS、模型、路由、请求类型和最终披露。禁止透传任意 URL、未经批准的工具定义、入站文件、重定向和多余身份头。候选、编译器、浏览器、模型上下文均不得持有提供方密钥、WebAuthn、设备 bearer、签发密钥或 Docker 控制通道。模型调用许可、代码托管出站、合并和部署分开，代理不能凭推理身份访问仓库。独立配置目录和临时状态也需核对受管 hooks、指令来源、遥测、缓存及销毁，隔离工具开关不能替代 OS 和网络隔离。

**E16 · 费用与限制（官方说明，数值仅作查询日示例）。**

- [ChatGPT 和 API 分账](https://help.openai.com/en/articles/9039756-managing-billing-for-chatgpt-and-the-api-platform)。[方案费率卡](https://help.openai.com/en/articles/12642688-chatgpt-rate-card-for-plus-pro-and-business)按方案、模型、速度和使用窗口变化。例如标准速度 GPT-5.3-Codex 每百万未缓存输入、缓存输入、输出分别为 43.75、4.375、350 credits。假定 10,000、2,000、1,000 个对应 token，合计 0.79625 credits。这是算例，不是 API 美元单价、实际账单或模型可用保证。额度可能共享，部分方案有 5 小时和周限制，不能假定活跃请求会在触限时立即停止。
- API 以选定项目、准确模型、服务层和生效价格为准。[用量核对](https://help.openai.com/en/articles/10478918-reviewing-api-usage-and-costs)和[限流说明](https://help.openai.com/en/articles/5955604-troubleshooting-api-rate-limits-and-429-errors)要求区分 RPM/TPM、余额、项目和组织限额。429 不一定适合重试。项目和密钥的强制限制也可能滞后。按[密钥安全建议](https://help.openai.com/en/articles/5112595-best-practices-for-api-key-safety)隔离、限制权限、轮换，先设独立的 Clade 硬上界。
- App Server 的 `thread/tokenUsage/updated` 提供 last、total 和上下文窗口，包含缓存输入、推理输出等分项。[account/rateLimits/read](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server-protocol/src/protocol/v2/account.rs#L373-L405)和更新事件只在实际可用时作为信号。不能累加多个 total，不能把推理子项和总输出重复收费，也不能按 G3 的 148,634 输入计量反推账单。逐请求预占最坏输入、输出及附加项，按提供方用量去重结算，保留未知费用，事后与项目账核对。无可执行输出上限、费率、模型身份或回查策略时拒绝真发。不能仅凭本地超时限制已经发出的费用。
- [数据使用说明](https://help.openai.com/en/articles/5722486-how-your-data-is-used-to-improve-model-performance)与[企业隐私和保留](https://openai.com/enterprise-privacy/)区分模型训练、滥用监测和存储。API 通常可能保留输入输出最长 30 天，存在端点、功能、合约及法律例外。符合条件的 ZDR 须另核。个人方案需核数据控制。实验看到 `store=false` 不能证明服务零保留，不能沿用本地 `retention=none`。目的地区域、处理主体、元数据、留存及销毁均须独立获批。

**来源边界。** 已读取 OpenAI 官方仓库的版本化文档、协议源码、生成定义、测试、发布说明及官方帮助中心。此次 [App Server 开发者页面](https://developers.openai.com/codex/app-server/)、[认证](https://developers.openai.com/codex/auth/)、[定价](https://developers.openai.com/codex/pricing/)和[API 价目](https://developers.openai.com/api/docs/pricing/)直连返回 403，[产品更新页](https://learn.chatgpt.com/docs/changelog)连接超时，未引用这些页面正文或填入未核定美元单价。稳定版判断以官方发布与 npm 交叉核实，使用前应重新检查可用版本、项目价格和组织政策。

## 四、比较与最小改动建议

以下选项都以同一空白工作单、两条写路径、受保护测试、一次真实失败修复、逐页确认和零托管写入为输入。比较能否限制工具、逐次计量、重建及故障停止。

| 路线 | 复用与可验证性 | 成本、失败条件和取舍 |
|---|---|---|
| 保持当前 M4 与 G3 并行 | 保留旧审查、协议、测试和本地重建证据 | 不新增权限，但一个只有单目标报告，一个没有真实提供方，无法取得模型自主证据 |
| 直接让普通 Codex 在 workspace-write 下开发 | 客户端天然能选工具，已有线程处理 | 内置工具、工作树可见性、命令、自动审批和隐式调用都可能绕过 G3 决策点。即使只读仍会声明额外工具。排除 |
| **隔离空工具 + 结构化动作** | 最贴近 G3，宿主受控解释一个动作，保留前像、测试与封存。每个调用一个物理线程，显式供给必需输入 | 需新适配版本、真实代理和双层关联。每轮重复供给、窗口与延迟有成本，实验 API 缺失即停止。首选 |
| 隔离动态工具 + 受控回调 | 可向同一 turn 提供即时诊断和连续工具调用，减少人工设计轮次 | 一轮多次付费、并行或迟到工具请求、断线恢复和隐式历史更难审计。仅在空工具方案实测因轮次或重供成本不足，且能逐请求控制和核证时再选 |
| 直接调用 Responses 产结构化动作 | 更容易钉住请求、用量和提示词，可单独验证模型能力 | 缺真实 Codex App Server 线程和工具行为。若需求改为供应方无关模型开发，可另评估。不能拿它替代本次 Codex 结论 |

**建议的最小边界。**

1. 保留 M4 固定客户端和 G3 v1 的历史解码。提取可复用的有界 stdio、初始化、精确事件关联与中断，另注册新适配器版本和模拟/真实来源。旧许可、MAC、固定工具链和已封存证据不迁成新资格。新入口关闭时停止认领和出站，未决只查，已封存仍可复验。
2. 首版只让模型输出动作内容。适配器提供明确 Schema，核未知字段、顺序、片段边界、相对路径、版本、当前草稿和测试 ID。模型能选 `read/apply/diff/confirm/stop`，不能自行编造已执行的工具结果。拒绝多动作、非终态、越权和无法归因的输出。管理员批准模型与数据，项目三审和 WebAuthn 批准工作，模型的 confirm 只收束编辑。
3. 若启用动态工具，只注册受控的读片、条件编辑、自测、诊断和差异查询。映射 `item/tool/call` 到 Clade 的授权状态转换，参数只含有界引用，不接受命令行。工具请求串行化，先校验调用、Fence、路径、草稿和额度再执行，同 ID 异载荷拒绝。按 [DynamicToolCallResult](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server-protocol/src/protocol/v2/item.rs#L1904-L1945)回传脱敏结果，返回前再次核披露。原生 commandExecution、fileChange、权限扩展、非预期用户交互与委派一律拒绝。工具回调不直接上传或封存。
4. 确认所有步骤仍能在撤权、租约过期和实际费用不可知时停止。代理对每个 POST 强制一次性发送许可。空工具首版每个已预占调用只准一次提供方推理请求，额外请求、压缩、重试或降级均应在出站前拦住，不能在事后才发现。

## 五、最小真实模型实验（建议，未执行）

**假设。** 只给目标、受控材料和经脱敏的运行反馈，真实模型可以自主选择取片、生成非预制多文件修改、根据实际 Rust 诊断修复、检查净差异并主动确认。实验将“模型行为”“程序正确”“独立取证”和“能否恢复”分别判定。

**输入。** 新建独立、无私有数据的微型 Rust 2024 库及锁文件，任务是给货架编号增加规范化与批量入口，保留已有合法编号行为。授权修改 `src/lib.rs`，新增 `src/normalize.rs`。另有只读 `src/types.rs`、一节规范和一个受保护测试包。初始帧不含类型文件正文或可选章节。准备两个语义相同、类型签名或边界规则不同的盲样，执行前只抽一个并冻结原生 B。无答案模板、预制补丁、固定 turn 或错误文本到编辑的脚本映射。测试与依赖不得由模型改写。任务与自举目标、正式仓库和外部业务完全无关。

**发前条件。** 另行获得实验、数据出域和费用授权。固定客户端和模型版本、独立服务身份、区域和保留策略、有效期、单次和累计金额、真实输入输出 token 上界、动作与资源账。建议小样起点为 1 个在途、最多 8 个模型动作和 8 个上游推理请求、3 次受控自测、1 次独立冷验、净差异目标不超过 2 页，另留故障余量。先按 E10 计算最坏帧、时间和成本，实测推理若无法满足已签步骤截止，先停，单独评审分离推理与编译时限。未填币种、有效单价、明确金额和强制单请求上限时不启动。先用本地固定回包验证拒绝路径，随后才允许实验身份调用模型，绝不授予 GitHub 写权限。建议将真实调用与实验用途分列记录。若现有来源类型不能同时表达两者，先解决资格分流，不冒用 fixture 发送真实数据，也不让真实响应把试验签发变成正式资格。

| 验证步骤 | 通过证据与反例 |
|---|---|
| X1 准入 | 从空单经授权、三审、激活、领租约到隔离握手。缺许可、过期、额外工具、错模型、保留不符、费用不足、伪回执均在发送前阻止或在采纳前拒绝。空远端表 |
| X2 自主读取 | 模型自行选择未预给的源码和章节。核授权引用 → 发放 → 实际出站请求 → 提供方响应 → 消费链，未授权文件、编译专用哨兵、凭据均不可见。仅进入 available 不算已读 |
| X3 自主修改和修复 | 观察模型实际产生新增和修改，G2 离线 Rust 处理器执行，记录至少一次真实 compile_failed 的 invocation、诊断摘要与下一轮输入。后续不同稿修正对应错误，至少一次测试通过。若编译成功但断言失败，单列 test_failed → 修复 → 通过证据。若首稿全过，只能判正向成功，缺失败修复证据。可另批带真实既存类型冲突的独立盲样，用受控处理器产生失败，仍要求模型收到失败后自主改稿。不得伪造诊断、事后改基线或人工插错 |
| X4 收束 | 末稿测试通过，模型逐页接收实际 Git Diff 并确认末页。重放旧测试、旧确认、错页、异载荷、超授权调用均拒绝。封存丢 ACK 只取得相同引用，精确两路径、单 ChangeSet、无其他写入 |
| X5 独立复验 | 备份恢复核对终态及无租约后清理专用设备目录。从原 B 与封存对象独立重建树 T、差异 D 和提交 H，核父、输入清单和冻结测试，从 H 干净冷验。按 E14 分列检查器来源、独立评审及签发资格。无远端、无 PR、无托管写 |
| X6 停机与对账 | 另用无费故障对端在发送前、发后未获 turn、工具结果已出、确认后丢 ACK 分别注入故障。覆盖取消、超时、重复失败、额度耗尽、换代迟到、环境缺依赖与 429。核后续发送数、费用预占和跨代余量。真实服务未验证的故障语义不得由对端结果替代 |

验收记录只保存脱敏的版本、输入和结果摘要、授权及事件关联、时间、资源、用量、费用、证据定位和清理清单。模型自述“已读”“已测试”不算通过。要归因于诊断，应能复核出错位置、诊断实际进入下次请求、对应修复及重测的因果顺序。若要声称能泛化，另批不同盲样重复验证。任何结果都不自动计入 G3 双引擎、L1 或 L2。

## 六、与现有阶段的关系

| 时间点 | 建议提前解决 | 可按原计划保持 |
|---|---|---|
| G3 交接、G4 前后 | 保留 [G3-A2 的 B0](../clade-m5-5/plan.md#g3-record) 待验。真实调用前先确定隔离策略、出站权限、实际费用和未知结果处置。不能用双引擎通过证明推理已接通 | [G4](../clade-m5-5/plan.md#g4) 依赖 .6，可独立处理合并许可。真实模型实验不是 G4 的前置，不借其审批身份或一次性许可授权推理 |
| G5 契约冻结前 | 区分模型、Local 复核、可信验证和托管服务。明确真实来源、调用回查、失败与签发接口，验证本地证据不能被试验身份替换。为 E14 中 live 延续拒绝准备正反例与同源披露要求 | [G5](../clade-m5-5/plan.md#g5) 仍依赖 G3、G4，负责服务契约和隔离验证，不要求先付费或先连真实 GitHub |
| .7 之前及期间 | 建议在承诺真实自举前完成空工具桥的离线契约验证、改后窗口测算、前像和诊断样例，尽早暴露协议不通。为通用验证器保留真实推理证据与交付事实的分界 | [.7](../clade-m5-5/plan.md#s7) 的硬前置和另行授权不变。按原范围实现必要组件、消费证明及交付回写。非目标真实模型小样是降风险建议，不新增 .7 付费门槛 |
| .8-A1、A2 之前 | 真实 A2 开始前必须打通 E9–E16 中的适配、真实许可、出站、硬预算、诊断、未知结果和独立 Local 审查。建议先通过 X1–X6 的适用项。按届时 B 重新核窗口、准确写集与冻结验收 | [.8](../clade-m5-5/plan.md#s8) A1 可先做无模型基线。A2 需 [B1/B2](../clade-m5-5/plan.md#L449)，可无 B3。GitHub、CI、制品、部署及回退由 A3/A4 分别按 B3–B6 实验。现有 L1/L2 判定不变 |

**阻止接入设计定稿的决策**是是否批准专用代理处理指定数据、由哪个可信主体证明逐次发送和用量、能否接受实验隔离能力及一逻辑会话对应多个物理线程、能否取得独立复核与验证身份。若无法证明实际披露、隔离、费用上界或未知结果停止，保持离线实验。

**可在实现中验证的假设**是目标模型是否稳定遵循动作 Schema，精简诊断能否支撑盲修，延迟与窗口能否覆盖多轮，以及特定环境的 hooks、历史和重试行为。若空工具重供开销不可接受且动态工具可证明逐次受控，再考虑切换路线。本文不修改阶段状态或实施顺序。
