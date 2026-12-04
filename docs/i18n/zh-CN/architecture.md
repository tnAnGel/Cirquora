> 本文翻译自英文原文;如有出入,以英文版本为准。

# 架构

状态:pre-alpha。代理池已在 macOS 上验证(无界面部分也在 Linux 容器中验证);整机模式(whole-system mode)是实验性的,仅在 Linux 容器实验环境中验证过([system-mode.md](system-mode.md#状态哪些已验证哪些没有))。已实现并测试:核心、引擎抽象、Arti 后端(已实机验证)、C Tor 后端(已用 Tor 0.4.9.17 实机验证一次)、代理监听器、健康检查与指标、SQLite 存储、manager 与守护进程、IPC(Unix 套接字;Windows 管道未测试)、CLI、带轮换的出口唯一代理池、可选的 HTTP API(cargo 特性 `http-api`,部分实现)、系统密钥库机密信息解析器,以及桌面 UI 与 Tauri 外壳(包括一个在配置签名密钥之前处于未启用状态的签名更新器)、使用统计,以及整机模式(通道(lane)、带用户态 TCP 栈的 TUN、经由 Tor 的 DNS、特权 helper 和终止开关(kill switch))。参见 [roadmap.md](../../roadmap.md)、后端说明([Arti](../../arti-backend-notes.md)、[C Tor](../../ctor-backend-notes.md))以及[设计说明](../../design-notes.md)。

## 目录

- [组件](#组件)
- [术语](#术语)
- [数据流](#数据流)
- [整机模式](#整机模式)
- [统计](#统计)
- [健康状态机](#健康状态机)
- [进程模型](#进程模型)
- [威胁模型与安全边界](#威胁模型与安全边界)

## 组件

<p align="center">
  <img src="../../assets/components.svg" alt="Cirquora 组件：客户端通过 IPC 连接守护进程，或由桌面应用内嵌 Manager；Manager 控制代理监听器、健康监控和指标，并使用 SQLite 存储、本地 GeoIP 数据库和 cirquora-core；监听器调用 TorEngine trait（Arti、C Tor 或仅用于测试的 mock）接入 Tor 网络" width="100%">
</p>

crate 的边界与合并(例如池位于 manager 内部、地理数据来自引擎)见 [design-notes.md](../../design-notes.md#workspace-layout)。

### Crate

| Crate | 职责 |
|---|---|
| `cirquora-core` | 领域模型、设置、校验、错误码、健康状态和引擎状态枚举 |
| `cirquora-engine` | `TorEngine` trait、隔离与地理策略的流选项、mock 引擎(仅用于开发) |
| `cirquora-engine-arti` | Arti 后端 |
| `cirquora-engine-ctor` | C Tor 后端(一个 `tor` 子进程,控制端口连接器) |
| `cirquora-proxy` | SOCKS5 和 HTTP CONNECT 监听器、转发、连接限制 |
| `cirquora-health` | 每个端点的健康状态机与监督器 |
| `cirquora-metrics` | 聚合指标和限速的状态批次 |
| `cirquora-storage` | SQLite 存储、迁移、配置文件导入与导出 |
| `cirquora-geo` | 本地 GeoIP:可热替换的 GeoLite2 读取器(`maxminddb`)、带校验的原子更新器、自运行的更新服务([design-notes.md](../../design-notes.md#geoip-database)) |
| `cirquora-ipc` | 带版本的以换行分隔的 JSON 协议、Unix 套接字 / 命名管道传输、客户端和服务器 |
| `cirquora-lanes` | 整机模式:由 8 至 22 个通道(带探测的持久 Tor 身份、带退避的替换、重复出口标记)组成的池,以及调度器(sticky 或 round robin) |
| `cirquora-tunstack` | 整机模式:位于 TUN 设备之上的用户态 TCP/IP 栈;每个 TCP 流交给一个流处理器(通道加引擎),53 端口的 DNS 交给 DNS 处理器,其余一律按策略处理(UDP 和 IPv6 被阻断) |
| `cirquora-dns` | 整机模式:通过 Tor 引擎(`TorEngine::resolve`)解析原始 DNS 消息并作答,绝不使用系统解析器;支持 UDP 和 TCP |
| `cirquora-netd` | 特权 helper `cirquora-netd`、独立的 `cirquora-restore`、强制执行顺序的计划引擎、线路协议、客户端,以及 Linux(nftables、策略路由)、macOS(pf、utun)和 Windows(WFP、Wintun)后端 |
| `cirquora-system` | 整机模式编排器(`SystemController`):状态机、连接顺序、Tor 不可用时的处理、中继允许列表循环、漂移修复、统计钩子 |
| `cirquora-stats` | 批量的、保护隐私的统计记录(按小时和按天的聚合)以及有界的报告查询 |
| `cirquora-daemon` | manager 库和无界面的 `cirquora-daemon` 二进制;可选的仅限环回的 HTTP API(特性 `http-api`:Bearer 令牌、`Host` 检查,[api.md](../../api.md));引擎工厂(`arti`、`ctor`,按特性提供 `mock`);密钥库 / 环境变量机密信息解析器;出口唯一与轮换逻辑;GeoIP 服务的接线;承载系统控制器和统计记录器 |
| `cirquora-cli` | `cirquora` 命令 |
| `apps/desktop` | Tauri 2 外壳(`src-tauri`:内嵌或后台守护进程后端、托盘、关闭到托盘、密钥库写入器、签名更新器(在密钥存在之前未启用)、helper 安装命令、托盘)和 React UI(`ui`:九个界面和一套 SVG 图表库) |

### GeoIP 数据库

manager 持有一个 `GeoDb`(无锁、可热替换)和一个 `GeoService`。交给每个使用方的引擎都经过包装,使每个被探测的出口都在本地得到补充:国家(仅当引擎未报告时)、城市和 ASN。该服务通过 Tor 客户端(隔离键 `sys:geoip`)下载并更新 GeoLite2 文件,或者在显式选择启用时直接下载;版本检查、校验、原子替换和许可证说明见 [design-notes.md](../../design-notes.md#geoip-database)。

## 术语

这些术语在代码、UI 或文档中不可互换。

| 术语 | 在 Cirquora 中的含义 | 归属 |
|---|---|---|
| **代理端点(Proxy endpoint)** | 一个接受 SOCKS5 或 HTTP CONNECT 客户端的本地监听器(`ProxyConfig`:IP、端口、协议)。即“逻辑端点”。 | `cirquora-proxy` / manager |
| **Tor 客户端(Tor client)** | 一个引擎实例(`TorEngine`):负责引导、保存目录/守卫状态、构建线路。由所有端点共用。 | 引擎后端 |
| **线路(Circuit)** | 由客户端构建的、穿过 Tor 中继的路径。属于引擎内部;不按端点暴露。 | 引擎后端 |
| **流(Stream)** | 在一条线路上承载的一条被代理的 TCP 连接。通过 `TorEngine::connect` 打开。 | 引擎后端 |
| **隔离标识(Isolation key)** | 每个端点各自的值;带有不同标识的流不得共用一条线路。 | manager / 引擎 |
| **出口中继(Exit relay)** | 线路的最后一个中继,由它连接到目标站点。 | Tor 网络 |
| **出口 IP(Exit IP)** | 目标站点看到的地址。来自 `probe_exit` 的观察结果;Tor 从不承诺它唯一或稳定。Cirquora 在代理池内以尽力而为的方式强制保证唯一性(见下文),而不是假定它成立。 | `ExitInfo` |

1000 个逻辑端点并不等于 1000 条独立线路或 1000 个唯一 IP。

### 出口唯一与轮换(尽力而为)

Tor 按带宽加权选择出口,并不会避免让两个隔离标识得到相同的出口,因此冲突会随代理池规模(生日效应)以及严格的地理策略而增加。因此 manager 维护一份有界的登记表 `出口 IP -> 端点`,其中只包含*提供服务*的端点,并且只由测得的探测结果填充(探测使用与端点流量相同的隔离标识)。当一个启用了 `unique_exit` 的端点变为就绪、更换了出口,或者是共用同一出口的两个端点中较新的一个时,manager 会调用 `TorEngine::rotate_isolation(key)`(仅为该端点生成新的隔离令牌;其他端点保持各自的线路),再次探测,并在全局并发上限(4)内、带少量抖动延迟地最多重复 8 次。如果无法收敛,该端点会被保持为 `Degraded` 并带有明确的 `last_error`;`ProxyStatus` 中的 `exit_unique` 始终是测得的状态。粘性(sticky)端点绝不让步,也绝不会被自动轮换;定时器会轮换设置了 `rotation.interval_secs`(最小 30 秒)的端点。

## 数据流

<p align="center">
  <img src="../../assets/data-flow.svg" alt="七步数据流：应用、代理监听器、TorEngine connect、Tor 电路与流（双向复制字节），然后更新健康、指标和存储；没有直连回退" width="100%">
</p>

1. 应用程序连接到 `127.0.0.1:<port>`,并使用 SOCKS5 或 HTTP CONNECT 协议。
2. 代理监听器检查限制(每端点和全局的连接上限),然后解析请求。域名保持未解析状态。
3. 它调用 `engine.connect(target, StreamOptions { isolation, geo })`。引擎选择或构建一条与隔离标识和地理策略一致的线路,否则失败。
4. 成功时,字节被双向复制;字节数和连接数计数器供给指标聚合器。失败时,客户端会收到与协议相符的错误。不存在回退到直连的路径。
5. 被动的错误计数和低频的主动探测(`probe_exit`)供给健康状态机,由其更新端点状态。
6. 指标聚合器发布限速的快照;UI/CLI/API 只接收聚合数据和状态变化,绝不接收按连接的事件。
7. 存储接收配置变更、有界的活动日志条目和聚合统计。

## 整机模式

同一个 `TorEngine` 的第二种前端。操作系统的流量不再进入每个端点各自的本地监听器,而是进入一个 TUN 设备;`cirquora-tunstack` 中的协议栈终结每个 TCP 流并把它交给一个通道(lane);DNS 由 `cirquora-dns` 经由 Tor 作答;UDP 和 IPv6 被阻断。守护进程无需管理员权限即可运行:唯一的特权进程是 helper `cirquora-netd`,它先安装终止开关,再安装 TUN 设备、路由和解析器,并通过本地套接字把 TUN 描述符交给守护进程。“先阻断,后建隧道”的顺序由 helper 的计划引擎强制保证,而不是靠约定。

<p align="center">
  <img src="../../assets/system-mode-path.svg" alt="整机模式路径：应用、TUN 设备、用户态 TCP 栈、通道、共用的 TorEngine、Tor 网络；特权 helper cirquora-netd 创建 TUN 设备和防火墙终止开关；cirquora-restore 在没有守护进程的情况下移除所有内容" width="100%">
</p>

详情:[system-mode-architecture.md](../../system-mode-architecture.md)(状态机、连接顺序、中继允许列表循环、漂移修复、不变式)、[system-mode-sequence.svg](../../assets/system-mode-sequence.svg) 和 [system-mode-states.svg](../../assets/system-mode-states.svg)、决策 [design-notes.md](../../design-notes.md#whole-system-mode) 以及泄漏清单 [system-mode-threat-model.md](../../system-mode-threat-model.md)。代理池和整机模式可以在 **Home** 上选择;它们是同一个引擎之上相互独立的模式(`system.mode`)。验证情况:仅在 Linux 容器实验环境中;macOS 和 Windows 后端从未在真实系统上运行过。

## 统计

守护进程持有一个记录器(`Manager::stats_recorder()`);来源是端点 id,以及在整机模式下的 `lane:N`。事件(见到出口、身份变更、探测结果、流量计数器)在不触及流量路径的情况下,被批量写入 SQLite 中按小时和按天的聚合,并设有保留期和硬性的行数上限。目标地址和客户端地址既没有对应的列,也没有 API。报告是有界查询(`stats_report`、`stats_overview`、`stats_exit_ips`),供 Statistics 界面、`cirquora stats` 和两个只读 HTTP 路由使用。参见 [statistics.md](statistics.md)。

## 健康状态机

九种状态(`cirquora-core` 中的 `HealthState`)。实现位于 `cirquora-health`(`machine.rs`);该图展示的是那里已实现的转换,而不是早期的设计草图:`Recovering` 在恢复计时器到期时回到 `Starting`(尝试次数耗尽时转到 `Failed`),`Failed` 只能通过手动 `start` 离开,引擎故障会把端点转为 `Recovering`,致命错误转为 `Failed`,并且 `stop` 在每个运行中的状态下都被接受。

<p align="center">
  <img src="../../assets/health-states.svg" alt="端点健康状态机，共九个状态：Stopped、Starting、Bootstrapping、Ready、Healthy、Degraded、Recovering、Failed、Stopping，以及它们之间的转换" width="100%">
</p>

规范要求的特性:有界重试、带抖动的指数退避、防止重启循环的熔断器、并发探测数上限,以及隔离性(一个失败的端点不得影响其他端点)。`is_serving()` 涵盖 Ready、Healthy 和 Degraded;`is_problem()` 涵盖 Degraded、Recovering 和 Failed。

注意:引擎状态(`EngineState`:stopped、bootstrapping、ready、failed、stopping)与每个端点的 `HealthState` 是分开的。

## 进程模型

| 模式 | Manager 的运行位置 | GUI 关闭时 |
|---|---|---|
| Desktop | 内嵌在 Tauri 进程中 | 端点停止 |
| Background | `cirquora-daemon` | 端点继续运行 |
| Headless / CLI | `cirquora-daemon`,由 CLI 控制 | 不适用 |

控制通道:Unix 域套接字(已在 macOS 上验证)或 Windows 命名管道(已实现,从未在 Windows 上运行过),仅属主可访问,请求/响应为以换行分隔的 JSON([design-notes.md](../../design-notes.md#ipc-and-daemon-model))。`shutdown` 命令会优雅地停止守护进程(`cirquora daemon stop`,以及桌面端的“Stop background service”)。

监听器密码存放在系统密钥库中(服务名 `dev.cirquora.app`,账户 = 端点的 `secret_ref`)。桌面外壳负责写入;内嵌的 manager 和 `cirquora-daemon` 负责读取(守护进程:先密钥库,再 `CIRQUORA_SECRET_<REF>` 环境变量)。运行模式设置在下次应用启动时生效;不会实时切换。

## 威胁模型与安全边界

资产:用户的真实 IP(对目标站点而言)、端点配置、监听器凭据、本地控制通道。

| 威胁 | 缓解措施 | 残余风险 |
|---|---|---|
| 其他机器访问本地端点 | 默认绑定环回;外部绑定需要显式启用、认证并给出警告 | 启用后防火墙配置错误 |
| 其他本地用户控制守护进程 | 仅属主可访问的套接字/管道 | 同一账户下的恶意软件不在范围内 |
| 恶意网页与本地代理或 API 通信 | API 默认关闭、仅限环回、令牌认证;代理要求显式的协议握手;不允许 CORS | 基于浏览器对环回服务的攻击是已知的一类;参见 [security.md](security.md) |
| 格式错误的配置/IPC 输入(注入、路径遍历) | 在每个边界上做带类型的校验 | 程序缺陷;由安全回归测试覆盖(计划中) |
| 机密泄漏 | 密钥库、日志脱敏、导出中不含机密 | 密钥库的可用性因平台而异 |
| 静默直连 | `TorEngine::connect` 契约:失败即关闭 | 绕过代理的应用程序不受 Cirquora 管理 |
| 资源耗尽 | 对端点、连接、并行启动/探测的限制;有界队列 | 真实容量未测量 |
| 有漏洞的依赖项 | CI 中的 cargo-deny、cargo-audit、npm audit | 零日漏洞 |

在代理池模式下不在范围内(参见 [design-notes.md](../../design-notes.md#security-boundaries);整机模式对自身部分取代了第 1、2、7 项,参见 [design-notes.md](../../design-notes.md#whole-system-mode) 及其[威胁模型](../../system-mode-threat-model.md)):系统级泄漏防护、忽略代理的应用、应用程序指纹、UDP、有保证的唯一出口(唯一性仅以尽力而为的方式强制)、防止出口中继观察未加密流量。
