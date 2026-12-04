> 本文翻译自英文原文;如有出入,以英文版本为准。

# 配置参考

所有可配置的内容:应用设置、端点与分组字段、配置文件(profile)、环境变量和守护进程参数。字段名称即配置文件、`cirquora config get|set` 以及 IPC 和 HTTP 接口中使用的 JSON/TOML 名称。

## 目录

- [配置的存放位置](#配置的存放位置)
- [应用设置](#应用设置)
- [整机模式设置](#整机模式设置)
- [统计设置](#统计设置)
- [GeoIP 数据库](#geoip-数据库)
- [资源限制](#资源限制)
- [端点字段](#端点字段)
- [分组默认值与继承](#分组默认值与继承)
- [地理策略与地理配置文件](#地理策略与地理配置文件)
- [轮换策略](#轮换策略)
- [恢复设置](#恢复设置)
- [配置文件(Profile)](#配置文件profile)
- [更新(桌面应用)](#更新桌面应用)
- [机密信息](#机密信息)
- [环境变量](#环境变量)
- [守护进程参数](#守护进程参数)
- [校验规则](#校验规则)

## 配置的存放位置

设置、端点、分组和地理配置文件保存在数据目录下的 SQLite 数据库 `cirquora.db` 中([位置](getting-started.md#数据存放位置))。不存在需要手工编辑的配置文件:请在 UI 中、通过 `cirquora config set` 或导入配置文件来更改。桌面外壳另外会在同一目录中保存仅属于外壳的偏好:`shell.json`(`{"close_to_tray": false}`;**Close to tray**,默认关闭)和 `update.json`(更新偏好,参见[更新](#更新桌面应用))。它们不属于下表中的设置,也不会随配置文件导出。

## 应用设置

`cirquora config get [key]` 用于打印设置;`config set <key> <value>` 用于修改其中一项(嵌套键用点号连接,例如 `limits.max_endpoints`)。默认值为全新安装时的默认值。

| 键 | 类型 | 默认值 | 含义 |
|---|---|---|---|
| `language` | `"en"` \| `"ru"` | `"en"` | 界面语言。 |
| `theme` | `"system"` \| `"light"` \| `"dark"` | `"system"` | 界面主题。 |
| `run_mode` | `"desktop"` \| `"background"` | `"desktop"` | desktop:由应用托管 manager,关闭应用会停止端点。background:应用启动并使用 `cirquora-daemon`;关闭窗口后端点继续运行。在下次启动应用时生效。 |
| `engine` | `"arti"` \| `"c_tor"` \| `"mock"` | `"arti"` | Tor 后端。`c_tor` 需要另外安装的 `tor`(>= 0.4.7)。`mock` 是用于开发的模拟引擎,仅在启用 `mock-engine` 特性编译的构建中可用。在引擎(重新)启动时生效。 |
| `default_exit_country` | ISO 3166-1 alpha-2 或 `null` | `null` | 当**新**端点既没有自己的地理策略、分组也没有地理默认值时,会把该国家设置为一个非严格的允许列表。 |
| `unique_exit_default` | bool | `true` | 新端点的 `unique_exit` 默认值。 |
| `auto_reconnect` | bool | `true` | 会被保存并显示在 Settings -> Health Monitoring 中。端点的恢复实际上由[恢复设置](#恢复设置)控制;在当前代码中该标志没有单独的效果。 |
| `dns_via_tor` | bool | `true` | 为了透明度而展示。代理端点始终在出口中继处解析名称;代码中不存在本地解析的路径。请不要关闭它。 |
| `health_interval_secs` | integer | `60` | 对每个端点进行主动出口探测的间隔秒数。有效范围 5-86400(UI 提供 5-3600)。 |
| `notifications` | bool | `true` | 引擎和端点故障的桌面通知。 |
| `start_minimized` | bool | `false` | 桌面应用启动时隐藏(托盘/任务栏)。 |
| `limits` | object | 见下文 | [资源限制](#资源限制)。 |
| `api_enabled` | bool | `false` | 启动可选的 [HTTP API](../../api.md)(仅限启用了 `http-api` 特性构建的守护进程)。 |
| `api_port` | integer | `17650` | HTTP API 的环回端口;至少为 1024。 |
| `telemetry` | bool | `false` | 始终为 false;`true` 会被拒绝。Cirquora 没有遥测。 |
| `geoip_auto_update` | bool | `true` | 自动保持 [GeoIP 数据库](#geoip-数据库)为最新(启动时检查,之后每天一次)。 |
| `geoip_update_via` | `"tor"` \| `"direct"` | `"tor"` | GeoIP 数据库的下载路径。`direct` 会向 GitHub 暴露你的 IP 地址;绝不会取自导入的配置文件。 |
| `geoip_asn` | bool | `true` | 同时保留 ASN 数据库(约 9 MB)。 |
| `geoip_city` | bool | `false` | 同时保留 City 数据库(约 50 MB)。 |
| `system` | object | 见下文 | [整机模式设置](#整机模式设置)(`system.mode`、`system.lanes` 等)。 |
| `stats` | object | 见下文 | [统计设置](#统计设置)(`stats.enabled`、`stats.retention_days`)。 |

当值可以解析为 JSON 时,`config set` 会按 JSON 保存,因此 `config set unique_exit_default false` 是布尔值,而 `config set engine c_tor` 是字符串。

## 整机模式设置

设置中的 `system` 块([指南](system-mode.md))。用 `cirquora config get system` 打印,用 `cirquora config set system.<field> <value>` 修改某一个字段,或使用 Settings -> Whole-system mode。导入的配置文件绝不会更改这些设置(导入器会忽略整个块)。UI、CLI、IPC 和桌面外壳对所有内容的校验完全相同;超出范围的值会以 `invalid_config` 被拒绝,且不会保存任何内容。

| 键 | 类型 | 默认值 | 有效范围 | 含义 |
|---|---|---|---|---|
| `system.mode` | `"proxy_pool"` \| `"whole_system"` | `"proxy_pool"` | | 你上一次连接的模式。Home 按钮、`auto_connect` 以及未指定模式的 `system_connect` 都会沿用它。`cirquora system connect` 会保存它。 |
| `system.ip_protection` | bool | `true` | | IP 暴露防护,即终止开关(kill switch)。请用 `cirquora system protection off`(需要确认)关闭它,而不是在连接状态下编辑该设置(会被拒绝)。关闭后,只要 Tor 不可用,你的真实 IP 就会暴露。 |
| `system.lanes` | integer | `12` | **8-22** | 通道(lane,即 Tor 身份)的数量。连接状态下实时生效(新的池无缝换入)。`connect --lanes N` 会保存它。 |
| `system.dispatch` | `"sticky"` \| `"round_robin"` | `"sticky"` | | 新的 TCP 连接如何选择通道(sticky:同一目标沿用同一通道)。实时生效。 |
| `system.lane_rotation_secs` | integer 或 `null` | `null` | 至少 60 | 每隔这么久替换每个通道的身份。实时生效。 |
| `system.lan_exempt` | bool | `true` | | 私有地址范围绕过 Tor 和阻断(打印机、NAS、路由器)。下次连接时生效。 |
| `system.ipv6` | `"block"` \| `"route"` | `"block"` | | IPv6 被阻断,或被路由进隧道。下次连接时生效。`route` 尚未在任何平台上实际运行过。 |
| `system.udp` | `"block"` | `"block"` | 仅 `block` | Tor 无法承载 UDP;UDP 会被丢弃并计数。 |
| `system.exit_countries` | ISO 代码列表 | `[]` | 最多 64 个 | 对每个通道生效的出口国家允许列表。下次连接时生效。 |
| `system.auto_connect` | bool | `false` | | 守护进程启动时,如果整机模式是上一次连接的模式,则重新连接。绝不会使用 `--accept-incomplete-relay-list`。 |

helper 的位置:环境变量 `CIRQUORA_NETD_SOCKET` 覆盖 helper 的默认套接字(Linux 上为 `/run/cirquora-netd/netd.sock`,macOS 上为 `/var/run/cirquora-netd/netd.sock`,Windows 上为 `\\.\pipe\cirquora-netd`);`CIRQUORA_NETD_STATE_DIR` 覆盖 helper 的状态目录(Linux,默认 `/var/lib/cirquora-netd`)。helper 读取它自己的、归 root 所有的文件 `netd.json`(由安装脚本写入:`reconcile_secs`、`engine_uids` 等);它不属于应用设置,也不会被导出([system-mode-install.md](../../system-mode-install.md))。

## 统计设置

`stats` 块([统计](statistics.md))。更改立即生效。

| 键 | 类型 | 默认值 | 有效范围 | 含义 |
|---|---|---|---|---|
| `stats.enabled` | bool | `true` | | 在本地记录统计数据。关闭后会立即停止记录;已有数据会保留,直到你清除它(`cirquora stats reset --yes`,或 Statistics 界面底部的设置区块)。 |
| `stats.retention_days` | integer | `365` | 7-3650 | 数据保留多久。更旧的行会在启动时、每天一次以及你缩短期限时立即被删除。 |

统计数据保存在同一个 `cirquora.db` 中。其中绝不包含目标地址、端口或客户端地址。

## GeoIP 数据库

出口 IP 通过 MaxMind GeoLite2 数据库在**本地**解析为国家、网络(ASN)和城市;不会联系任何查询服务。你无需管理它们:首次启动时下载,并自动更新([design-notes.md](../../design-notes.md#geoip-database))。

* 位置:`<data dir>/geoip/`,包含 `GeoLite2-Country.mmdb`、可选的 `GeoLite2-ASN.mmdb` 和 `GeoLite2-City.mmdb`,每个文件上一版本的 `.prev` 副本(作为回退),以及 `meta.json`(每个文件的 ETag、构建日期、上次检查、上次更新、来源)。删除该目录即可强制重新干净下载。
* 来源:`https://raw.githubusercontent.com/P3TERX/GeoLite.mmdb/download/<file>`(MaxMind GeoLite2 的镜像)。版本检查是条件请求(带已保存 ETag 的 `If-None-Match`);一次 `304` 只需几百字节。
* 计划:启动约 5 秒后首次检查(会等到 Tor 客户端就绪;除非你已停止它,否则客户端会按需启动),之后每 24 小时检查一次并带抖动;失败后带退避重试(5 分钟,最长 6 小时)。`cirquora geoip update` 或设置中的 **Check now** 会立即检查。
* 路径:默认通过 Tor 客户端(隔离键 `sys:geoip`)。`geoip_update_via: direct` 从这台电脑直接下载,并让 GitHub 看到你的 IP 地址。
* 安全性:每个文件都有大小限制,并经过校验(确为 mmdb、版本类型正确、构建日期合理、完整性遍历、不早于已安装的版本),然后原子替换;损坏的下载绝不会替换良好的数据库。
* 署名:本产品包含由 MaxMind 创建的 GeoLite2 数据,可从 <https://www.maxmind.com> 获取(GeoLite2 EULA,CC BY-SA 4.0)。数据库不随应用打包;它们在运行时下载。

## 资源限制

由 manager 和代理层强制执行。`cirquora config set limits.<name> <n>`。

| 键 | 默认值 | 有效范围 | 含义 |
|---|---|---|---|
| `max_endpoints` | 1000 | 1-10000 | 创建超出数量的端点会以 `limit_exceeded` 失败。 |
| `max_connections_total` | 8192 | >= 1 | 所有端点上的并发客户端连接总数;超出后新连接会被拒绝。 |
| `max_connections_per_endpoint` | 512 | >= 1 | 每个端点的并发连接数。 |
| `max_parallel_health_checks` | 4 | >= 1 | 并发的出口探测数。 |
| `max_parallel_starts` | 16 | >= 1 | 同时启动的端点数(`start --all`)。 |
| `event_queue_capacity` | 1024 | 16-1000000 | 有界事件队列;溢出时会以 lagged 事件的形式通知订阅者。 |
| `log_retention_rows` | 10000 | 100-1000000 | 数据库中保留的活动日志行数。 |

操作系统的打开文件数限制同样会约束代理池,参见[故障排查](troubleshooting.md#大型代理池出现-too-many-open-filesemfile)。

## 端点字段

配置文件中 `proxies` 的一个条目(`ProxyConfig`)。

| 字段 | 类型 | 默认值 | 含义 |
|---|---|---|---|
| `id` | string | (配置文件中必填) | 稳定的标识符;任意唯一字符串(UI 会生成 UUID)。CLI 命令接受 id、唯一的 id 前缀或名称。 |
| `name` | string | (必填) | 1-64 个可打印字符,不含控制字符。 |
| `group` | 分组 id 或 `null` | `null` | 端点所属的分组。 |
| `listen_ip` | IP 地址 | UI 中为 `127.0.0.1` | 监听地址。除非 `allow_external`,否则必须是环回地址。 |
| `listen_port` | integer | (必填) | 1024-65535。同一地址下必须唯一;通配地址会与该端口上的所有地址冲突。 |
| `protocol` | `"socks5"` \| `"http_connect"` | (必填) | SOCKS5(仅 CONNECT;不支持 UDP 和 BIND)或 HTTP CONNECT。 |
| `overrides` | object | `{}` | 按端点覆盖分组默认值:`geo`、`recovery`、`rotation`、`unique_exit`。参见[继承](#分组默认值与继承)。 |
| `allow_external` | bool | `false` | 对非环回 `listen_ip` 的显式启用。需要 `auth`。 |
| `auth` | `{username, secret_ref}` 或 `null` | `null` | 监听器的用户名/密码。只保存密码的**引用**,参见[机密信息](#机密信息)。 |
| `auto_start` | bool | `false` | 随引擎一起启动。 |
| `unique_exit` | bool | `true` | 为该端点尽力保证出口 IP 唯一。 |
| `rotation` | 轮换策略或 `null` | `null` | 自动或粘性轮换;`null` 表示继承分组默认值(否则仅按需)。 |

## 分组默认值与继承

分组(配置文件中的 `groups`)包含 `id`、`name`(1-64 个字符)和 `defaults`:`geo`、`recovery`、`rotation`、`unique_exit`。对某个端点而言,生效的值是:端点自己的值(若已设置),否则是分组的值,再否则是应用默认值(无地理限制、默认恢复设置、按需轮换)。分组上的 `unique_exit` 只是一项**建议**,用于在 UI 中预填新端点;真正起作用的是每个端点自己的那个标志。`cirquora inspect` 会显示解析后的值。

## 地理策略与地理配置文件

| 字段 | 含义 |
|---|---|
| `allow` | 允许的出口国家(ISO alpha-2,以大写保存)。为空 = 任意。 |
| `exclude` | 排除的出口国家。 |
| `strict` | `true`:没有符合条件的出口时失败(`no_exit_for_policy`);绝不放宽。`false`:引擎可以使用其他出口,并记录一条警告。 |

同一个国家不能同时出现在两个列表中。**地理配置文件(geo profile)**(配置文件中的 `geo_profiles`)是 `{id, name, policy}`:一条已保存的策略,UI 会把它复制到端点或分组上。各后端的支持程度不同(README 中的[对比](README.md#arti-与-c-tor-对比))。

## 轮换策略

| 字段 | 含义 |
|---|---|
| `interval_secs` | 每 N 秒自动 New IP;30-604800;`null` = 按需。 |
| `sticky` | 绝不自动轮换,在唯一性冲突中也绝不让步。不能与 `interval_secs` 同时使用。 |

## 恢复设置

| 字段 | 默认值 | 含义 |
|---|---|---|
| `enabled` | `true` | 对降级或失败的端点自动恢复。 |
| `max_attempts` | 5 | 端点保持 `failed`(熔断器)之前的连续尝试次数。UI:1-100。 |
| `base_backoff_ms` | 1000 | 初始指数退避(带抖动)。UI:至少 100。 |
| `max_backoff_ms` | 60000 | 退避上限;至少等于初始值。 |

## 配置文件(Profile)

配置文件是用于备份和批量创建的、可移植且带版本号的文档。格式:JSON 或 TOML。

```json
{
  "schema_version": 1,
  "settings": { "...": "optional; only the safe subset is applied on import" },
  "groups": [
    {"id": "g-de", "name": "germany", "defaults": {"geo": {"allow": ["DE"], "strict": true}}}
  ],
  "proxies": [
    {"id": "p1", "name": "pool-1", "listen_ip": "127.0.0.1", "listen_port": 10801,
     "protocol": "socks5", "auto_start": true, "group": "g-de"}
  ],
  "geo_profiles": [
    {"id": "gp1", "name": "EU", "policy": {"allow": ["DE", "NL", "SE"], "exclude": [], "strict": false}}
  ]
}
```

- `schema_version` 为必填;较旧的版本会在导入时迁移。
- 导出:`cirquora config export [--format json|toml] [-o file]`,或 Settings -> Advanced。导出内容**不含机密**。
- 导入:`cirquora config validate <file>`、`config import <file> [--dry-run] [--replace]`,或 Settings -> Advanced -> Import(UI 中限制为 8 MB)。校验涵盖每一个条目;只要有任何无效内容,就不会应用任何更改。合并时会报告 id 冲突;`--replace` 会替换所有端点、分组和地理配置文件。
- 导入文件中与安全相关的**设置**(`engine`、`api_enabled`、`api_port`、`run_mode`、`limits`、`dns_via_tor`、`telemetry`、`system`)永远不会被应用;导入器会列出它们。绑定到环回之外或自动启动的导入端点会产生警告。
- 示例中的 `settings` 只是占位符:请省略该键,或提供完整的设置对象(`cirquora config export` 可展示其结构)。示例所示结构的端点和分组已通过导入到运行中的守护进程得到验证。

## 更新(桌面应用)

桌面外壳包含一个带签名的更新器(Settings -> About -> Updates:当前版本、**Check now**、**Check for updates automatically**、**Update channel** Stable 或 Beta)。偏好保存在 `update.json` 中(`auto_check`,默认 `true`;`channel`,默认 `stable`)。它在启动 45 秒后检查,之后每 24 小时检查一次,只提供严格更新的版本(stable 通道从不提供预发布版本),用内置于应用的公钥验证 minisign 签名,并且只在你点击 **Install update** 后才安装(会先把数据库备份为 `cirquora.db.pre-update-<version>`)。**状态:**代码已在仓库中,但签名密钥和首个发布版本尚不存在,因此没有真实公钥的构建会提示“Updates are not available in this build”,且不会发出任何网络请求;在配置签名密钥之前它处于未启用状态,计划随首个发布版本一并启用([updater.md](../../updater.md))。守护进程和 CLI 从不检查更新。

## 机密信息

端点密码(用于 `auth`)绝不会写入数据库、配置文件、日志或诊断信息。`auth.secret_ref` 是用于查找密码的名称:

1. **系统密钥库(OS keychain)**,服务名 `dev.cirquora.app`,账户 = `secret_ref`(macOS 钥匙串、Windows 凭据管理器、Linux 上的 Secret Service)。当你保存带凭据的端点时,桌面应用会写入它。
2. 面向无界面守护进程的**环境变量** `CIRQUORA_SECRET_<REF>`:`<REF>` 是将 `secret_ref` 转为大写并把每个非字母数字字符替换为 `_` 的结果(`pool-1` 变为 `CIRQUORA_SECRET_POOL_1`)。守护进程先尝试密钥库,再尝试环境变量。

在没有 Secret Service 的 Linux 上(无界面服务器、精简桌面),密钥库不可用;请使用环境变量。参见[故障排查](troubleshooting.md#linux-上的密钥库错误)。

## 环境变量

| 变量 | 使用者 | 含义 |
|---|---|---|
| `CIRQUORA_DATA_DIR` | 守护进程、CLI、桌面 | 数据目录(各操作系统有默认值)。 |
| `CIRQUORA_SOCKET` | 守护进程、CLI、桌面(`--socket` 参数优先) | IPC 套接字路径或 Windows 管道名。该目录必须归你所有且权限为 0700;路径必须短于操作系统的套接字路径长度限制(macOS 上约 104 个字符,Linux 上 108 个)。 |
| `CIRQUORA_ENGINE` | 桌面外壳 | 开发用覆盖项:`arti`、`ctor` 或 `mock`(`mock` 需要带 `mock-engine` 特性的构建)。 |
| `CIRQUORA_TRAY` | 桌面外壳 | `1` 或 `0` 会强制设定 Linux 上 **Close to tray** 所用的“托盘图标可见”假设(否则根据 `XDG_CURRENT_DESKTOP` 猜测)。 |
| `CIRQUORA_DAEMON_BIN` | 桌面外壳 | 在 background 模式下要启动的 `cirquora-daemon` 二进制的路径。 |
| `CIRQUORA_TOR_BIN` | C Tor 后端 | `tor` 二进制的路径(否则使用 `PATH`)。必须是指向非全局可写可执行文件的绝对路径。 |
| `CIRQUORA_API_TOKEN` | 启用 `http-api` 的守护进程 | Bearer 令牌(至少 16 个字符),用于代替 `<data_dir>/api-token`。更短的值会被静默忽略,转而使用令牌文件。 |
| `CIRQUORA_UPDATE_ENDPOINT` | 桌面外壳 | 覆盖更新清单的 URL(仅限 https);参见[更新](#更新桌面应用)。 |
| `CIRQUORA_NETD_SOCKET` | 守护进程、CLI、桌面外壳 | 特权 helper `cirquora-netd` 的套接字(Windows:管道);参见[整机模式设置](#整机模式设置)。 |
| `CIRQUORA_NETD_STATE_DIR` | helper(Linux) | helper 的状态目录(计划、epoch、标记文件)。 |
| `CIRQUORA_SECRET_<REF>` | 守护进程 | 监听器密码,参见[机密信息](#机密信息)。 |
| `RUST_LOG` | 守护进程 | 日志过滤器(优先于 `--log`)。 |
| `NO_COLOR` | CLI | 禁用颜色。 |

## 守护进程参数

`cirquora-daemon [run] [--data-dir <dir>] [--engine <arti|ctor>] [--tor-bin <path>] [--socket <path>] [--log <filter>]`(`--log` 采用 RUST_LOG 语法,默认 `info`)。未指定 `--engine` 时,守护进程使用已保存设置中的引擎。注意拼写:参数值是 `ctor`,而保存的设置值是 `c_tor`。`--engine mock` 仅存在于启用 `mock-engine` 特性的构建中。`--tor-bin`(或 `CIRQUORA_TOR_BIN`,然后是 `PATH`)指定 C Tor 使用的 `tor` 二进制;它被有意设计为不作为已保存的设置。守护进程在前台运行;可用 `cirquora daemon stop`、SIGTERM 或 Ctrl-C 停止它。在 Unix 上,启动时它会把打开文件数的软限制提高到接近硬限制(上限为 65535),如果 `limits.max_endpoints` 放不下,则会拒绝启动并给出明确的提示。

## 校验规则

在每个边界(UI、CLI、IPC、导入、API)上都以相同方式应用:

- 名称:1-64 个可打印字符。
- 端口:1024-65535(特权端口会被拒绝),同一地址和端口上不能有两个端点。
- 非环回的 `listen_ip` 需要 `allow_external: true` 和 `auth`。
- 轮换间隔 30-604800 秒,不能与 `sticky` 同时使用。
- 国家代码为两个 ASCII 字母;同一个国家不能既被允许又被排除。
- 整机模式设置:通道数 8-22,轮换至少 60 秒,最多 64 个出口国家,`udp` 只能是 `block`。
- 统计:`stats.retention_days` 为 7-3650。
- 设置:`language` 为 `en` 或 `ru`;`health_interval_secs` 为 5-86400;`api_port` >= 1024;`telemetry` 必须为 false;限制须在上述范围内。
