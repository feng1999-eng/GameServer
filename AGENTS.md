# GameServer 协作入口
先读本文件、docs/rules/ 下所涉及的全部规则、protocols/v1.md 与 Design/多游戏联机架构-v0.2.md。设计稿是起点，已发布协议优先。
- 独立目录，禁止把原游戏的资源、工程、云密钥加入此仓库。先查变更，追加 docs/worklog.md 认领文件，保留他人修改，完成写验收与释放。无需提交或推送。
- 单一 Rust 进程，房主掌管模拟，服务仅管理连接、房间、转发和存档。新增游戏走名单和客户端适配器。配置必须校验。默认本地监听，云端走加密入口，按邀请开放。
- 模块依赖与性能见 docs/rules/modules.md，云端与验收见 docs/rules/operations.md。行为变化同步规则、契约和自动化。修改任何游戏工程时还须遵守该工程规则。

## 多 Agent 工作顺序

1. 接手先读 [协作流程](docs/多人协作.md)、[编码规则](docs/rules/coding.md)、[模块规则](docs/rules/modules.md)、[运维规则](docs/rules/operations.md)，按[模块索引](docs/modules/README.md)找到实现、测试与负责边界。操作存档再读 [HTTP 契约](docs/saves.md)，操作监控再读[指标契约](docs/运行监控.md)。
2. 查工作树与[日志](docs/worklog.md)，按文件认领。共享文件和跨模块签名指定一名整合者。没有首次提交时，未跟踪文件是已有工作。不可清理、覆盖或默认纳入提交。
3. 调整对外行为先写兼容方案、契约与测试。改变长期边界新增[决策记录](docs/decisions/README.md)。新游戏走[接入手册](docs/新游戏接入.md)。本地验收和云端发布分开。
4. 交付列明触及文件、复验命令、通过项、未验项、后续负责人，追加释放记录。每次文档改动执行 `python3 tools/check-docs.py`。不得把旧验收当作本次结果。
