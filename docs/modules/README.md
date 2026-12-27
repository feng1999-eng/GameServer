# 模块地图与任务分派

[设计稿](../../Design/多游戏联机架构-v0.2.md) 描述候选方案。下表对应目前真实文件。registry 在 main，session 分布在 gateway 与 rooms，relay 分布在 rooms 与 wire。只有存档线程访问运行中的业务数据库。

| 维护任务 | 首先阅读 | 一起核对 |
|---|---|---|
| 改启动参数、登记游戏、合并路由 | [启动与配置](main.md) | config、部署环境、名单测试 |
| 握手、心跳、断开、队列 | [连接网关](gateway.md) | rooms、Unity 超时 |
| 座位、重连、转发、限流 | [房间与会话](rooms.md) | wire、网关、指标 |
| 调整字段、控制码、包头 | [协议编解码](wire.md) | 协议、Rust、C#、Node 四处 |
| HTTP 存档、事务、容量 | [存档](saves.md) | SaveClient、备份恢复 |
| 流量、进程资源、告警 | [监控](metrics.md) | 采样来源、部署端口 |
| 原生客户端、主线程交互 | [Unity SDK](sdk.md) | 游戏宿主、冒烟测试 |
| TLS、路由、发布、回退 | [部署](deploy.md) | 运行手册、独占窗口 |

## 一次请求经过哪里

```text
main ── 校验配置、绑定端口、组装路由
  ├─ gateway ── WS 会话 ── rooms::Hub ── wire::recipients
  │                         └─ try_send → 对方会话 → WS
  ├─ saves ── HTTP 校验 → 有界队列 → SQLite 线程 → 回执
  └─ metrics ── 汇总快照 → 缓存 → 独立回环端口
```

图中的箭头表示数据流。代码依赖见[模块规则](../rules/modules.md)。客户端 SDK 通过协议与服务互通，服务不引用游戏工程。开始任务前按[多人协作](../多人协作.md)登记，修改模块时同步对应页面与回归用例。
