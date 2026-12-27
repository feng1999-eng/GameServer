# GameServer · 私人游戏联机

入口为 `wss://139.159.240.92/ws`。这台广州主机提供房间、转发、短时重连和个人存档接口。联机与存档需要通行码，根路径返回 404。游戏内容留在客户端。[健康检查](https://139.159.240.92/healthz) 正常时返回 `ok`。

## 现在怎样玩

1. 双方使用同一个版本的 NinjaReel Mac 客户端。标题或选人画面右上角点「双人联机」。这台 Mac 已配置，地址和通行码留空即可。
2. 双击 [复制好友邀请.command](tools/复制好友邀请.command)，确认后在私聊粘贴给朋友。脚本只复制游戏地址、部署通行码与操作说明，绝不自动发送。朋友在「连接设置」里填这两项，手动输入只对这次连接生效。通行码允许访问本部署上所有游戏，限可信朋友使用。
3. 房主点「创建房间」，把 6 位房间码给对方。朋友输入房间码并点「加入房间」。房主选角色，点「开始双人游戏」。两个角色独立行走、攻击、放技能，生命、奖励与升级共享。短暂断线时保留游戏窗口，超过保留期需重新进房开局。
4. 同机两进程测试通过。异地真机还需实测。首版没有触屏操作和手机版安装包，战斗中的游戏状态不会自动写入云端。

## 开发入口

| 任务 | 入口 |
|---|---|
| 协作、改动范围和验收 | [AGENTS.md](AGENTS.md) · [模块规范](docs/rules/modules.md) · [运维规范](docs/rules/operations.md) · [工作日志](docs/worklog.md) |
| 新游戏 | [游戏名单](config/games.toml) · [房间机制](docs/rooms.md) · [协议](protocols/v1.md) · [Protobuf](protocols/control.proto) |
| Unity 原生客户端 | [RelayClient](sdk/Unity/RelayClient.cs) · [SaveClient](sdk/Unity/SaveClient.cs) · [存档示例](docs/save-sdk.md) |
| 服务器 | [启动](src/main.rs) · [连接](src/gateway.rs) · [房间](src/rooms.rs) · [转发头](src/wire.rs) · [存档](src/saves.rs) |
| 部署、回退和检查 | [运维手册](docs/运维手册.md) · [上线验收](docs/上线验收.md) · [存档约定](docs/saves.md) |

[初始设计](Design/多游戏联机架构-v0.2.md) 记录了备选。实际使用 Caddy 处理公网 IP 证书，Rust 单进程处理网络和房间，SQLite WAL 在专用线程处理存档。每个游戏独立开发输入、模拟、存档格式和冲突处理。默认不运行云端战斗模拟、排行榜、账户系统、静态网站、Redis 或 MongoDB。

新增游戏时在 games.toml 的 games 表内增加独立 ID 和 2 至 4 人容量。应用标识用 1 至 32 个小写英文字母、数字或连字符。原生客户端以该 ID 构造 RelayClient，调用 Connect，在现有主循环中 Pump，离房时 Dispose。该文件沿用首款宿主的 NinjaReel.App 命名空间，复制到别的项目时按宿主调整。每个游戏须自行定义兼容版本、开局消息、重连恢复与退出行为。同一游戏两个不兼容的版本应拒绝互联。网页端还需要浏览器 WebSocket 适配和单独的发布配置。

### 在本机复验

在独立服务目录下执行。第一组命令启动只监听回环地址的临时服务。本机开发端口已被其他进程使用时，改用空闲的 GS_PORT 并在第二个终端同步调整 GS_URL。

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
GS_DB="$(mktemp -d)/saves.db" cargo run --locked
```

第二个终端使用 Node 26 与 Unity 6.3 自带的 Mono。存档测试使用隔离的合成数据。

```bash
export GS_URL=ws://127.0.0.1:17890/ws
node tests/smoke.mjs --reservations --saves
node tests/smoke.mjs --reservations --expiry
node tests/smoke.mjs --sustained
bash tests/mono.sh
bash tests/save-mono.sh
```

## 多人维护入口

第一次接手先看 [AGENTS](AGENTS.md) 和 [协作流程与交接模板](docs/多人协作.md)。[模块地图](docs/modules/README.md) 按代码职责分工，[架构决策](docs/decisions/README.md) 解释历史选择。[编码规范](docs/rules/coding.md) 适用于 Rust、C#、脚本和测试。

- 接入另一款游戏按[新游戏接入](docs/新游戏接入.md)操作。麻将网页入口由独立适配器处理，详见[部署边界](docs/modules/deploy.md)。
- 排查在线人数、转发流量、慢端和存档错误见[运行监控](docs/运行监控.md)。监控为本地源码可选功能，默认关闭。
- 在根目录运行下面的隔离验收。需要 Rust、Python 3、Node 26、Unity Mono。无需手工启动服务。无 Unity 时只运行到 cargo build，再执行 `node tests/metrics.mjs`，可跳过 Mono 和长测。

```bash
python3 tools/check-docs.py
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked
node tests/metrics.mjs --full
python3 tests/onboarding.py
bash tests/save-mono.sh
```

[上线验收](docs/上线验收.md) 是指定版本的历史记录。定位当前版本要对照服务实际软链接、[工作日志](docs/worklog.md) 和本次验证结果。
