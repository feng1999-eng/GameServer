- 2026-12-27 14:14:52 CST | root | 认领 | AGENTS.md、docs、protocols、config、deploy、Cargo.*、src/main.rs、src/gateway.rs、tests。云端由 root 独占。
- 2026-12-27 14:15:29 CST | rooms-agent | 认领 | src/rooms.rs、src/wire.rs 及内部单元测试。
- 2026-12-27 14:16:05 CST | rooms-agent | 扩展认领 | docs/rooms.md。
- 2026-12-27 14:17:03 CST | root | 扩展 | sdk/Unity/RelayClient.cs、src/saves.rs
- 2026-12-27 14:19:17 CST | rooms-agent | 扩展认领 | 接 root 交接的 src/saves.rs、docs/saves.md 与存档内部测试。
- 2026-12-27 14:19:46 CST | sim-agent | 接 root 交接认领 | tests/smoke.mjs，仅编写、运行 Node 26 联机冒烟测试。
- 2026-12-27 14:22:07 CST | sim-agent | 完成并释放 | tests/smoke.mjs。Node 26.7.0 语法校验通过。早期网关客户端主动断开返回 1006，已反馈 root 修正。GS_URL=ws://127.0.0.1:17891/ws node tests/smoke.mjs --saves 最终脚本两轮 6 组全部通过，覆盖两房和两游戏隔离、错误入房、输入/广播/私发、断线保座/恢复/替换、房主离线与显退、存档幂等及隔离。额外两项负向检查按预期退出 1，未回显凭据。默认不带 --saves 时不写档。公网由 root 负责，未自行连接云端或改动其他代码。
- 2026-12-27 14:22:42 CST | rooms-agent | 完成并释放 | src/{rooms,wire,saves}.rs、docs/{rooms,saves}.md。cargo fmt --check、cargo clippy --locked --all-targets -- -D warnings、cargo test --locked 16/16。独立回环随机端口+临时数据库，node tests/smoke.mjs --saves 重启前后均通过，存档修订号2。只读复核 SDK 和网关，建议已交接 root。未操作云端、未测真机切网。
- 2026-12-27 14:26:20 CST | rooms-agent | 认领 | 接 root 交接的 sdk/Unity/SaveClient.cs、tests/SaveSmoke.cs、tests/save-mono.sh、docs/save-sdk.md，测试仅本机回环临时存档。
- 2026-12-27 14:26:59 CST | root | 扩展认领 | README.md、deploy/ 下部署、备份与回退，云端 /opt/game-relay、/etc/game-relay、/var/lib/game-{tls,relay}、/var/backups/game-relay、对应 systemd 单元。仅本会话操作云机。
- 2026-12-27 14:31:03 CST | rooms-agent | 完成并释放 | sdk/Unity/SaveClient.cs、tests/SaveSmoke.cs、tests/save-mono.sh、docs/save-sdk.md。Unity 6.3 所附 Roslyn 按 C# 7.3 编译，Mono 与临时回环 Rust 服务及隔离 SQLite 联测 5 组通过，含凭据隔离、版本冲突、丢回执重试、禁止重定向、取消、256 KiB 边界。cargo fmt、clippy、test 16/16 通过。无云端连接、真实存档写入或游戏改动，未测移动端及 IL2CPP。
- 2026-12-27 14:33:18 CST | root | 扩展认领 | src/{rooms,wire}.rs、docs/rooms.md 已接收，新增保座状态通知，SDK 主线程消息上限及云端回归。
- 2026-12-27 14:36:37 CST | root | 扩展认领 | tools/复制好友邀请.command、.gitignore、docs/上线验收.md，整理私用邀请和部署说明。
- 2026-12-27 14:37:53 CST | root | 完成并释放 | GameServer 全部文件与云端部署。版本 20261227T063401Z，Rust 17/17、C# 存档 5 组、四人房、双人 30 Hz、60.7 秒保座、两次 Unity 双进程公网测试通过，云端证书链、备份、服务开机启动、程序回退再升级和构建哈希验证通过。配置和邀请本机受限，未发送或发布任何游戏。已停止本地开发中继，公网服务常驻。客户端移动实机、5G 切换、整局、游戏内进度云端恢复和首轮证书自动续签未验。详情见 docs/上线验收.md。
- 2026-12-27 15:39:12 CST | Codex/pad5g | 认领 | 临时 443 触控测试入口，仅 /run 下 game-tls 覆盖与定时清理，原发布目录不变。
- 2026-12-27 15:41:54 CST | Codex/pad5g | 完成并释放 | iPhone 5G 遥控与安卓模拟器双人实测通过。释放临时入口配置，定时回收尚未到期，无常驻版本改动。
2026-12-27 认领 config/games.toml、deploy/Caddyfile、protocols/v1.md、docs/rules/operations.md、docs/worklog.md，增加私人麻将入口。
2026-12-27 释放上述文件。已上线 20261227T115751Z，原版本 20261227T063401Z。fmt、clippy、17 项测试通过，公网 HTTPS、四浏览器同桌结算/续局/刷新/解散及 AI 补位通过。微信真机、异网和回滚演练未测。运行说明见微信小游戏/web/README.md。

- 2026-12-27 21:58:04 CST | Codex/维护 | 认领 | AGENTS.md、README.md、.gitignore、本地 Git 初始化、docs/{modules,rules,decisions,多人协作,新游戏接入,运行监控,运维手册}、src/{main,gateway,rooms,metrics}.rs、tests/metrics.mjs、tools/check-docs.py。仅本地建设与验收。
- 2026-12-27 21:58:32 CST | Codex/维护 | 扩展认领 | Cargo.toml、Cargo.lock、tests/save-mono.sh，复用已锁定 libc 获取进程资源，隔离测试环境。
- 2026-12-27 22:04:53 CST | Codex/维护 | 扩展认领 | tests/onboarding.py、tests/mono.sh，复用 Mono 编译入口持续验证文档示例。
- 2026-12-27 22:05:13 CST | Codex/维护 | 验收并释放 | 上述全部认领文件、本地临时端口与测试进程。Mac 本地 Git main 已初始化，无提交、无推送。cargo fmt --check、严格 Clippy、cargo test --locked 19/19、cargo build --locked、node tests/metrics.mjs --full（端口隔离、四人房、存档、30 Hz 1800 帧、C# 50 次、保座 60.4 秒）、bash tests/save-mono.sh 5 组、python3 tests/onboarding.py 9 组拒绝和示例往返、python3 tools/check-docs.py 31 页 138 个本地链接通过。调整 Mono 脚本后默认双端与文档样例分别复验通过。bash deploy/build-linux.sh 生成静态 ELF，链接器有默认库路径及旧优化选项警告。未部署、未在 Linux 运行、未验公网或移动端。后续由发布负责人按运维手册在授权窗口验证。
- 2026-12-28 00:00:58 CST | Codex/guest28 | 认领 | src/saves.rs、deploy/Caddyfile、docs/{saves,modules/saves,rules/modules,decisions/README,decisions/0005}.md、tests/players.py，本地游客注册改名与隔离验收。
- 2026-12-28 00:09:14 CST | Codex/guest28 | 扩展认领 | docs/运行监控.md，标明游客资料计入存储指标。
- 2026-12-28 00:10:01 CST | Codex/guest28 | 扩展认领 | 新决策编号更正为 docs/decisions/0006.md，按原生成记录恢复 0005 监控正文。
- 2026-12-28 00:11:06 CST | Codex/guest28 | 验收并释放 | src/saves.rs、deploy/Caddyfile、docs/{saves,运行监控,modules/saves,rules/modules,decisions/README,decisions/0005,decisions/0006}.md、tests/players.py。0005 已从原生成指令恢复。cargo fmt --check、cargo build --locked、cargo test --locked 19/19、cargo clippy --all-targets -- -D warnings、python3 tests/players.py（并发建号、同名隔离、改名保档、重启）、node tests/metrics.mjs、bash tests/save-mono.sh、python3 tools/check-docs.py 通过。bash deploy/build-linux.sh 生成静态 ELF，旧优化选项和库目录警告。Unity Boot 两次同 UID，同档。回环端口已释放，未部署，发布负责人待验证 Linux、代理和真机。

- 2026-12-28 00:49:09 CST | Codex/git | 认领 | docs/worklog.md、本地 Git 配置与索引；按用户要求建立远程基线并推送。
- 2026-12-28 00:49:14 CST | Codex/git | 验收并释放 | 本地项目基线、origin 与索引。待上传项目文件已检查，私有配置与构建目录继续忽略；python3 tools/check-docs.py 通过。用户指定 GitHub 仓库为空且为公开仓库。后续由仓库维护者管理发布，云端未操作。
