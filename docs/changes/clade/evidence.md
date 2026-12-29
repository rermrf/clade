# 调研证据目录 · E1–E28

[总览](research.md) · [知识](knowledge.md) · [工作流](workflow.md) · [执行](execution.md)

核对日期：2026-12-29。**源码**指阅读实际发布包或上游固定版本文件；**上游测试**指阅读断言或用例，不代表在本机运行通过；**本机**仅指列出的观测。作者经验不是 Clade Rust 的实测。专题里的候选方案与反例推演均为本次分析。

Rust 源码以对应版本的 crates.io 发布包为准，路径相对该包根目录；可由包内 `.cargo_vcs_info.json` 追溯提交和工作区子目录。GitHub 链接使用固定提交或版本标签，网页手册依查阅日期。仅总结思路，未把外部代码、发布包、生成的 schema 或测试材料加入工程。

## 项目事实和原作者描述

| 编号 | 来源 | 观察和边界 |
|---|---|---|
| E1 | [RFC 001](../../Clade-Rust-RFC.md) §§1–8、[README](../../../README.md)、[Cargo.toml](../../../Cargo.toml)、[Cargo.lock](../../../Cargo.lock)、[main.rs](../../../src/main.rs) | 本机：Rust 2024、单包、无第三方依赖；T01–T18 是未来反例，不是现有用例。目录没有 Git 元数据，RFC 文件 SHA-256 为 `e6cdafdf7eb70fa107d494352ec5b85e1c1b15e9558130e83e517b7c94f7d5cc` |
| E2 | 陈天，[Clade：活体知识库](https://qiaopang.com/posts/2026-11-22-clade-agent-knowledge-workflow/)，2026-11-22，重点为第二至四节 | 作者描述：章节身份、改写保护、混合召回、角色评审、纯函数推进。两个 0.6、1,200 token 与字段权重是经验参数，没有取得评分函数、私有实现和标注集 |
| E3 | 陈天，[Axon：驾驭本地智能体](https://qiaopang.com/posts/2026-11-18-axon-agent-control-plane/)，2026-11-18；[Tensa AGENTS.md，d8d447d](https://github.com/tyrchen/tensa/blob/d8d447d1be29db6692752ebda8531195e343f925/AGENTS.md#L61-L93) | 作者描述了旧关闭定时器误伤新进程；Tensa 明列单一文档后端、按节读写、`--base-rev` 和 Web 审批。只作使用约定，不能据此假定服务 API 或 Axon 兼容 |

## 解析、版本、混合查询

| 编号 | 可复查版本与入口 | 源码观察、失败分支和测试 |
|---|---|---|
| E4 | [CommonMark 0.31.2](https://spec.commonmark.org/0.31.2/) §§4.2–4.5；[comrak 1.5.0](https://docs.rs/comrak/1.5.0/comrak/) · [解析](https://github.com/kivikakk/comrak/blob/7ca2e7fd98b5055c6a06314de9ff7e880d35d963/src/parser/mod.rs) · [节点](https://github.com/kivikakk/comrak/blob/7ca2e7fd98b5055c6a06314de9ff7e880d35d963/src/nodes.rs#L1557-L1622) | `parse_document → handle_atx_heading / handle_setext_heading`；`NodeHeading`、`Sourcepos`、`LineColumn`；`src/html/anchorizer.rs::anchorize` 解决渲染锚点冲突。`src/tests/sourcepos_chars.rs::sourcepos_chars_three_byte` 对“好”断言默认结束列 3、字符模式 1；`src/tests/pathological.rs` 有 lazy Setext 用例 |
| E5 | [similar 3.3.0 · patience.rs](https://github.com/mitsuhiko/similar/blob/71c0b061cccdc113912f92744110888464f5f596/src/algorithms/patience.rs) | `diff → diff_deadline_impl`、唯一项与 Myers 间隙处理；`test_uniqueness_includes_common_edges`、`test_patience_out_of_bounds_bug`。提供差异思路，不提供跨修订身份 |
| E6 | PostgreSQL 17 [事务隔离](https://www.postgresql.org/docs/17/transaction-iso.html) §13.2、[锁与死锁](https://www.postgresql.org/docs/17/explicit-locking.html)；17.6 [nodeModifyTable.c](https://github.com/postgres/postgres/blob/REL_17_6/src/backend/executor/nodeModifyTable.c#L2408-L2452) | `ExecUpdate` 的 `TM_Updated` 分支：事务快照分支可报序列化失败，否则定位新行，`EvalPlanQual` 不再匹配则退出。`src/test/isolation/specs/eval-plan-qual.spec` 的并发 UPDATE/DELETE/RETURNING 可作会话交错参考 |
| E7 | [cqrs-es 0.5.0 · event_store.rs](https://github.com/serverlesstechnology/cqrs/blob/b099f99fd2904ccfc428bd8f7f39f5b9f182227b/src/persist/event_store.rs#L260-L294)；[postgres-es 0.5.0 · event_repository.rs](https://github.com/serverlesstechnology/cqrs/blob/9ff335592fb5aed1ee11bd7980fdeac195bc1909/persistence/postgres-es/src/event_repository.rs#L247-L274) | `commit → wrap_events → persist`。对照 `db/init.sql` 复合主键、`src/sql_query.rs` 的旧快照条件、`src/error.rs` 的 `23505`、`update` 检查受影响行数的顺序。`tests/lib.rs::commit_and_load_events_snapshot_store` 是读写路径，不是 Clade 并发正确性证明 |
| E8 | SQLx 0.8.6 [核心事务](https://github.com/launchbadge/sqlx/blob/bab1b022bd56a64f9a08b46b36b97c5cff19d77e/sqlx-core/src/transaction.rs) · [PostgreSQL 实现](https://github.com/launchbadge/sqlx/blob/bab1b022bd56a64f9a08b46b36b97c5cff19d77e/sqlx-postgres/src/transaction.rs) · [SQLx 发布索引](https://index.crates.io/sq/lx/sqlx) | `Transaction::commit/rollback/Drop → PgTransactionManager::start_rollback`。对照索引 0.9.1 的 `rust_version=1.94.0`；没用 0.8 源码推断 0.9 的完整 API |
| E9 | [LanceDB Rust 0.40.0](https://docs.rs/lancedb/0.40.0/lancedb/) · [0.40.0 清单](https://docs.rs/crate/lancedb/0.40.0/source/Cargo.toml) · [0.42.1 清单](https://docs.rs/crate/lancedb/0.42.1/source/Cargo.toml) · [向量手册](https://docs.lancedb.com/search/vector-search) | 两版发布清单声明的 Rust 分别为 1.91.0、1.95.0；前者 `lance =13.0.0`、`arrow-array 58.0.0`，`lance-index` 启用 Jieba/Lindera。`src/query.rs` 有 `bypass_vector_index/nprobes/refine_factor`。不代表本机已成功构建 |
| E10 | [混合检索手册](https://docs.lancedb.com/search/hybrid-search)；0.40.0 [query.rs](https://github.com/lancedb/lancedb/blob/b1b080b97c3edd2fd9f2aae8a3b71ff19487b1f8/rust/lancedb/src/query.rs#L1412-L1516) · [rrf.rs](https://github.com/lancedb/lancedb/blob/b1b080b97c3edd2fd9f2aae8a3b71ff19487b1f8/rust/lancedb/src/rerankers/rrf.rs) | `run_hybrid` 两路收集并拼接，`RRFReranker::rerank_hybrid` 按行 ID、零基名次及默认 k=60 累加；缺少行 ID 可报错。`test_hybrid_search`、`test_hybrid_search_empty_table`、`test_rrf_reranker`。滚动手册仅作概念参照 |
| E11 | Lance `lance-index 13.0.0` [倒排实现](https://github.com/lance-format/lance/tree/0923349baa19fd9af776b7d4626dc758dc610c80/rust/lance-index/src/scalar/inverted) · [Jieba](https://github.com/lance-format/lance/blob/0923349baa19fd9af776b7d4626dc758dc610c80/rust/lance-index/src/scalar/inverted/tokenizer/jieba.rs) | `scorer.rs::bm25_doc_weight_with_norm`、`wand.rs` 分数上界；`JiebaBuilder::build` 读主词典及用户词典，默认主文件为 `dict.txt`；`query.rs::test_collect_query_tokens_normalizes_unordered_jieba_positions`。非中文质量评测 |

## 工作流与外部动作

| 编号 | 可复查版本与入口 | 源码观察、失败分支和测试 |
|---|---|---|
| E12 | [statig 0.4.1 手册](https://docs.rs/statig/0.4.1/statig/) · [blocking/inner.rs](https://github.com/mdeloof/statig/blob/bc144430a1b4db0c410d562059bd59a927e3aae3/statig/src/blocking/inner.rs#L27-L60) | `state_machine.rs::handle_with_context → inner.rs::transition` 按层退出、交换状态、进入；`tests/transition.rs::test_transition_path`。不是持久化工作流协议 |
| E13 | [serde-saphyr 3.2.0 · de/options.rs](https://github.com/bourumir-wyngs/serde-saphyr/blob/357b1fc32d927e2e93fa84a9f76f6d2b619dbfdd/src/de/options.rs) | `src/de/api.rs::from_str_with_options`；`DuplicateKeyPolicy`、`MergeKeyPolicy`、`AliasLimits`、`budget`；`tests/duplicate_key_pass_through.rs` 比较接收器行为，`tests/recursive_merge_protection.rs` 覆盖递归合并 |
| E14 | petgraph 0.8.3 [tarjan_scc.rs](https://github.com/petgraph/petgraph/blob/162903562ce5b00cdba390a0d9c1bb80f1c75bf5/src/algo/scc/tarjan_scc.rs) · [dominators.rs](https://github.com/petgraph/petgraph/blob/162903562ce5b00cdba390a0d9c1bb80f1c75bf5/src/algo/dominators.rs) | `TarjanScc::run/visit`、`simple_fast`、`test_iter_dominators`。图算法只回答结构问题，审批成功边、可用预算和输入版本是应用语义 |
| E15 | AWS Prescriptive Guidance，[Transactional outbox pattern](https://docs.aws.amazon.com/prescriptive-guidance/latest/cloud-design-patterns/transactional-outbox.html) | 官方模式文档：双写失败、同事务落意图、重复、顺序和回滚。既不要求选用 AWS，也不承诺外部 API 恰好执行一次 |
| E16 | PostgreSQL 17 [SELECT](https://www.postgresql.org/docs/17/sql-select.html)、[NOTIFY](https://www.postgresql.org/docs/17/sql-notify.html)、[时间函数](https://www.postgresql.org/docs/17/functions-datetime.html)；17.6 [nodeLockRows.c](https://github.com/postgres/postgres/blob/REL_17_6/src/backend/executor/nodeLockRows.c#L187-L223) · [skip-locked.spec](https://github.com/postgres/postgres/blob/REL_17_6/src/test/isolation/specs/skip-locked.spec) | `ExecLockRows → TM_WouldBlock` 与两会话队列用例；跳锁只跳行，不保证全序。通知随提交生效，不能替代持久化队列；`clock_timestamp` 与事务起点不同 |
| E17 | apalis-postgres 1.3.0 [get_jobs](https://github.com/apalis-dev/apalis-postgres/blob/189b02e5e3949ebcb128286d66aaf421ab975d9f/migrations/20260902075949_remove_pl_in_get_jobs.sql) · [孤儿回收](https://github.com/apalis-dev/apalis-postgres/blob/189b02e5e3949ebcb128286d66aaf421ab975d9f/queries/backend/reenqueue_orphaned.sql) | `src/queries/fetch_next.rs → queries/task/fetch_next.sql → apalis.get_jobs`，另按 worker 心跳重新排队；`Cargo.toml` 依赖 SQLx 0.9。该队列不是针对 Clade 外部动作的事务保证 |
| E18 | GitHub [Webhook 最佳实践](https://docs.github.com/en/webhooks/using-webhooks/best-practices-for-using-webhooks) · [Pull requests REST](https://docs.github.com/en/rest/pulls/pulls) 中 Merge / Check if merged | 官方接口：`X-GitHub-Delivery` 用于识别投递，条件合并的 `sha` 指 PR head。实际组织的保护规则、检查权限、合并队列与部署查询接口未实测 |

## 执行、认证与协作

| 编号 | 可复查版本与入口 | 观察、失败分支和限制 |
|---|---|---|
| E19 | OpenAI [Codex App Server 手册](https://developers.openai.com/codex/app-server/)；`rust-v0.180.0` [common.rs](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/app-server-protocol/src/protocol/common.rs) · [message_processor.rs](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/app-server/src/message_processor.rs) | 初始化与请求分发：`Initialize`、`Initialized`、`finish_json_initialize`、`dispatch_initialized_client_request`；`tests/suite/v2/initialize.rs::initialize_rejects_invalid_client_name`。协议细节优先参照固定版本的 README 和 schema |
| E20 | 同一提交的 [README](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/app-server/README.md#L438-L462) · [review.rs](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/app-server-protocol/src/protocol/v2/review.rs) · [turn_processor.rs](https://github.com/openai/codex/blob/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/app-server/src/request_processors/turn_processor.rs) · [v2 测试](https://github.com/openai/codex/tree/cc8ab2ea5654c15673ca3095fee461c88429a0c3/codex-rs/app-server/tests/suite/v2) | `ReviewDelivery::Inline`、`review_start`、`turn_interrupt_inner`。测试 `review.rs` 断言返回同一线程；`turn_interrupt.rs` 覆盖已完成轮次与挂起审批；`thread_resume.rs` 覆盖旧政策恢复及命令、文件审批回放 |
| E21 | **本机** Windows，`codex --version` → `codex-cli 0.180.0`；在工程外空配置生成默认 schema，步骤见[最小验证](research.md) | 查 `v2/ReviewStartParams.json`、`ThreadStartParams.json`、`ThreadResumeParams.json`、`TurnStartParams.json`、`TurnInterruptParams.json`、`TurnCompletedNotification.json` 及根目录 `ServerRequest.json`。只确认字段与枚举，不代表执行成功 |
| E22 | [Git worktree 手册](https://git-scm.com/docs/git-worktree)；Git v2.55.0 [builtin/worktree.c](https://github.com/git/git/blob/v2.55.0/builtin/worktree.c) · [worktree.c](https://github.com/git/git/blob/v2.55.0/worktree.c) | `add_worktree/show_worktree_porcelain/check_clean_worktree/remove_worktree`。`t/t2400-worktree-add.sh` 覆盖 orphan；`t/t2402-worktree-list.sh` 覆盖 `-z`；`t/t2403-worktree-move.sh` 覆盖锁与脏文件。上游标签不等于 Windows 发行包的全部补丁 |
| E23 | **本机** `git version 2.55.0.windows.3`，工程外用空模板初始化临时仓库，新增未出生分支，命令及结果见[最小验证](research.md) | `--git-dir` 分别为 `.git` 与 `.git/worktrees/probe-space`，`--git-common-dir` 相同。列表保留 `probe space` 和 `locked test`；未创建提交，未对用户目录执行回收 |
| E24 | Tokio 1.55.1 [process/mod.rs](https://github.com/tokio-rs/tokio/blob/72d242f2e21b021a3a2abeac0d60b11acc009e1d/tokio/src/process/mod.rs)；Microsoft [Job Objects](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects) | `Child::start_kill/kill/wait`、`no_kill_on_drop_by_default`；`tests/process_kill_after_wait.rs` 和 `process_raw_handle.rs`。Windows 作业对象可管理关联进程；未做平台强杀、嵌套作业和崩溃实测 |
| E25 | W3C [Web Authentication Level 3](https://www.w3.org/TR/webauthn-3/) §§6.1、7.1、7.2、13 | 规范：创建和断言验证、来源、RP、UP/UV、备份与计数器。不能推导 RP 自定义的生产审批语义或特定浏览器兼容性 |
| E26 | [webauthn-rs 0.6.3 手册](https://docs.rs/webauthn-rs/0.6.3/webauthn_rs/) · [lib.rs](https://github.com/kanidm/webauthn-rs/blob/39b46e4a632bccd29b45b12e3aaa28cecbd85c01/webauthn-rs/src/lib.rs) · [interface.rs](https://github.com/kanidm/webauthn-rs/blob/39b46e4a632bccd29b45b12e3aaa28cecbd85c01/webauthn-rs/src/interface.rs) · [core.rs](https://github.com/kanidm/webauthn-rs/blob/39b46e4a632bccd29b45b12e3aaa28cecbd85c01/webauthn-rs-core/src/core.rs) | `start/finish_passkey_authentication → authenticate_credential → verify_credential_internal`，`Passkey::update_credential`；`MismatchedChallenge`、`InvalidRPOrigin`、`UserNotVerified` 等失败路径。核心测试 `test_authentication/test_uv_consistency/test_subdomain_origin`，不覆盖 Clade 的挑战消费事务 |
| E27 | OpenAI Agents Python v0.30.0 [编排文档](https://github.com/openai/openai-agents-python/blob/46167fb392dda864984e2097f4157a9cef588588/docs/multi_agent.md) · [agent.py](https://github.com/openai/openai-agents-python/blob/46167fb392dda864984e2097f4157a9cef588588/src/agents/agent.py) · [run.py](https://github.com/openai/openai-agents-python/blob/46167fb392dda864984e2097f4157a9cef588588/src/agents/run.py) | 区分代码编排、管理者调用 `Agent.as_tool`、交接；`Runner.run` 与 `max_turns`。仅借鉴控制流，不是 Rust 依赖，不证明独立性 |
| E28 | 同版本 [parallelization.py](https://github.com/openai/openai-agents-python/blob/46167fb392dda864984e2097f4157a9cef588588/examples/agent_patterns/parallelization.py) · [llm_as_a_judge.py](https://github.com/openai/openai-agents-python/blob/46167fb392dda864984e2097f4157a9cef588588/examples/agent_patterns/llm_as_a_judge.py) · [轮次测试](https://github.com/openai/openai-agents-python/blob/46167fb392dda864984e2097f4157a9cef588588/tests/test_max_turns.py) | 并行三份输出再交选择器、结构化评判到限退出；`test_non_streamed_max_turns`、`tests/test_agent_as_tool_output_guardrails.py::test_guarded_empty_agent_tool_output_after_approval_resume`。示例任务并非代码审查质量实验 |

## 许可、版本与使用边界

核对来源为各发布包的 `Cargo.toml`（`license` 或 `license-file`）、项目根目录 `LICENSE` / `COPYING` / `COPYRIGHT`。数字为本次查阅版本声明的最低 Rust 版本，未声明处不作承诺。

| 参考实现 | 许可与兼容记录 | 使用限制或维护影响 |
|---|---|---|
| comrak 1.5.0；similar 3.3.0 | BSD-2-Clause / 1.89；Apache-2.0 / 1.85 | 固定解析选项与匹配版本；渲染、语法高亮等非必要功能另评 |
| cqrs-es、postgres-es 0.5.0；SQLx 0.8.6 | 前两者 Apache-2.0，`cqrs-es` 声明 1.79；SQLx MIT 或 Apache-2.0 | 不假设外部事务能够跨库共享；事件升级与错误分类仍须自负 |
| LanceDB 0.40.0、0.42.1；lance-index 13.0.0 | Apache-2.0；依次 1.91、1.95、1.91 | Arrow 版本、平台构建、词典和模型权利单独核查 |
| statig 0.4.1；petgraph 0.8.3；serde-saphyr 3.2.0 | MIT / 1.66；后两者 MIT 或 Apache-2.0 / 1.64、1.89 | 固定图和 YAML 语义，不能把解析库当策略解释器 |
| PostgreSQL 17.6；apalis-postgres 1.3.0 | PostgreSQL License；MIT（包内 `LICENSE`） | 17.6 仅作源码定位，不是生产补丁版本推荐；队列迁移与依赖须单独核验 |
| Codex 0.180.0；OpenAI Agents Python 0.30.0 | Apache-2.0；MIT | 开源实现许可不等于服务、模型和数据外发授权 |
| Git v2.55.0；Tokio 1.55.1 | Git 主体 GPL-2.0，个别文件另有声明；Tokio MIT / 1.85 | 优先调用受控 Git 可执行程序；若随产品再分发应另核许可和通知义务 |
| webauthn-rs / webauthn-rs-core 0.6.3 | MPL-2.0 / 1.89 | 优先使用高层接口；分发时核对受覆盖文件、修改及源码提供义务 |

这是选型前的直接项目核对，不是传递依赖、模型、词典、服务条款或最终发行物的完整许可审查。没有运行上游安装脚本或向模型提交工程内容。
