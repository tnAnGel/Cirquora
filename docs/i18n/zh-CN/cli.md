> 本文翻译自英文原文;如有出入,以英文版本为准。

# CLI 参考

二进制文件:`cirquora`(`crates/cirquora-cli`)。状态:已实现,并在 Unix 上由针对守护进程库和二进制文件的集成测试覆盖(测试套件仅在 Unix 上运行;已在 macOS 上验证)。下面的每条命令也都针对一个用 mock 引擎构建的真实守护进程(伪造的出口 IP)手动运行过;后文的 `rotate` 示例来自真实 Tor。Windows 命名管道传输未经测试。在第一个发布版本之前,参数和输出仍可能变化。

CLI 是守护进程通过本地 IPC 提供的一个轻量客户端([design-notes.md](../../design-notes.md#ipc-and-daemon-model));桌面应用使用同样的命令。它**不会**启动守护进程:请先运行 `cirquora-daemon`(退出码 3 表示无法连接到任何守护进程)。

## 目录

- [全局参数](#全局参数)与[退出码](#退出码)
- [命令](#命令):status、list、start、stop、rotate、inspect、config、groups、logs、geoip、stats、system、daemon stop、version
- [示例](#示例)
- [安全行为](#安全行为)

创建或删除单个端点不是 CLI 命令:请在桌面 UI 中创建端点(逐个创建,或用 **New group of proxies...** 一次创建 N 个),或使用 `cirquora config import`(参见[配置](configuration.md#配置文件profile)和[创建代理池](user-guide.md#创建代理池))。

## 全局参数

| 参数 | 含义 |
|---|---|
| `--json` | 在 stdout 上输出机器可读的结果(每个命令输出一个 JSON 文档)。设置后,错误会以 JSON 形式输出到 stderr。 |
| `--socket <path>` | 覆盖守护进程套接字/管道的路径。默认:每用户独立的运行时位置。也可从 `CIRQUORA_SOCKET` 环境变量读取。 |
| `--timeout <secs>` | 请求超时(默认 10;`start` 为 240,`rotate` 为 120;`geoip update` 和 `daemon stop` 各有更长的默认值,见下文)。 |
| `--no-color` | 禁用 ANSI 颜色。同样遵循 `NO_COLOR`。 |
| `-q, --quiet` | 抑制非必要的输出。 |
| `-v, --verbose` | 提高客户端日志的详细程度(可重复使用)。 |

## 退出码

| 退出码 | 含义 |
|---|---|
| 0 | 成功 |
| 1 | 一般性失败 |
| 2 | 用法错误(参数无效) |
| 3 | 守护进程未运行 / 无法连接 |
| 4 | 未找到(代理、分组) |
| 5 | 配置无效 |
| 6 | 端口冲突 |
| 7 | 超出限制 |
| 8 | 地理策略下没有可用出口 |
| 9 | 超时 |
| 10 | 操作部分完成(批量命令;详情见输出) |
| 11 | `helper_missing`:特权网络 helper 未安装或无法连接(整机模式;没有更改任何内容) |
| 12 | `protection_unavailable`:helper 无法在这台机器上安装或验证终止开关(kill switch) |
| 13 | `wrong_state`:该命令与当前状态不符(已连接时再 connect、未连接时 refresh 等) |
| 14 | `unsupported`:该守护进程未编译进整机模式 |

退出码 4 到 9 对应 `CirquoraError::code()` 的值(`not_found`、`invalid_config`、`port_in_use`、`limit_exceeded`、`no_exit_for_policy`、`timeout`)。

## 命令

### `cirquora status`
显示守护进程和引擎的状态:引擎类型、引擎状态(引导进度百分比)、按健康状态统计的端点数量、活动连接数、聚合吞吐量。
只要守护进程应答就返回退出码 0(即使引擎失败);否则返回 3。文本视图把 C Tor 引擎称为 `c-tor`;JSON 和设置中使用 `c_tor`。`--json` 返回一个包含 `daemon_version`、`engine`(`kind`,以及作为对象的 `state`,例如 `{"state":"ready"}`)、`endpoints`(各健康状态的计数加 `total`)、`connections`、`traffic` 的对象。

### `cirquora list`
列出代理端点。
参数:`--group <name|id>`、`--state <state>`(九种健康状态之一;未知值以退出码 2 退出)、`--country <cc>`、`--sort <field>`(`id`、`name`(默认)、`status`、`group`、`port`、`country`、`latency`、`uptime`)、`--no-header`。
列:id、状态、名称、分组、本地端点、出口国家、出口 IP、UNIQUE、延迟、运行时长。未知的值显示为 `-`,绝不显示占位值。已停止的端点会一直显示它最后一次观察到的出口,直到再次被探测,其 UNIQUE 为 `-`。
`UNIQUE` 是**测得**的:当前没有其他提供服务的端点拥有相同出口 IP 时为 `unique`,至少有一个时为 `DUP`(终端中显示为红色),未知时为 `-`。stderr 上会有一条统计重复数量的提示。`--json` 输出为每个端点附带 `status.exit_unique` 和 `status.ip_changed_at`。

### `cirquora start <target...>`
按 id、唯一的 id 前缀或名称启动端点,或使用 `--group <g>` 或 `--all`;这些都没有时命令以退出码 2 退出。如果引擎已停止,会先启动它(无界面守护进程就是这样开始工作的)。除非指定 `--no-wait`,否则会等待端点离开 Starting/Bootstrapping 状态。每个端点输出一行(`ok    pool-1 (127.0.0.1:10801) -> ready`)。如果有部分失败,返回退出码 10。

### `cirquora stop <target...>`
停止端点(选择器相同)。默认优雅停止;`--force` 会立即关闭活动连接(无论如何,排空时间都由守护进程限定上限)。`--all` 会请求确认;没有终端时它需要 `-y/--yes`,否则以退出码 2 退出。

### `cirquora rotate <target...>`
新身份:为指定端点(id、名称、`--group <g>` 或 `--all`)获取新的出口 IP,同时其他所有端点保持各自的线路。每个端点会得到一个全新的隔离身份,并重新探测其出口;如果该端点启用了 `unique_exit`(默认)且另有提供服务的端点与新 IP 相同,则会再次轮换,最多尝试 8 次。新 IP 也会尽力做到与旧 IP 不同。已有连接保留其旧线路;新连接使用新线路。
使用 `--all` / `--group` 时,只有提供服务的端点会被轮换;指定一个已停止的端点会报错。参数:`--no-wait`(轮换在守护进程中继续进行;结果报告为 `pending`)。
输出:每个端点一行 `ok    <name>: <old ip> -> <new ip> (unique|DUP, N attempt(s))`(使用 `--no-wait` 时为 `..    <name>: rotating in the background`,失败时为 `FAIL  <name>: <error>`);`--json` 输出 `{"results":[{"id","name","ok","old_ip","new_ip","attempts","unique","pending","error"}]}`。如果有部分端点失败,返回退出码 10;单个端点失败时以退出码 1 退出并给出其错误,例如 `could not obtain a unique exit IP (pool larger than available exits for policy?)`。
唯一性由 Cirquora 以尽力而为的方式强制保证;Tor 不保证出口互不相同(参见 [arti-backend-notes.md](../../arti-backend-notes.md))。

### `cirquora inspect <target>`
详细显示一个端点:配置(按分组继承解析后的结果)、状态、最后一次错误、上次检查时间、连接数、流量、观察到的出口信息(标明为观察结果)、该出口在代理池中是否唯一、IP 上次变化的时间、生效的轮换策略、近期事件。
参数:`--events <n>`(默认 10)。

### `cirquora config`
子命令:
- `config get [key]` / `config set <key> <value>`:应用设置。键即[设置](configuration.md#应用设置)的名称,嵌套时用点号连接(`limits.max_endpoints`)。值在可能时按 JSON 解析,否则按字符串处理;引擎的取值为 `arti`、`c_tor`、`mock`。影响引擎和监听器的更改会在引擎或守护进程重启后生效。
- `config export [--format json|toml] [-o file]`:带版本号的配置文件导出(不含机密)。
- `config import <file> [--dry-run] [--replace]`:校验,并且除非指定 `--dry-run`,否则应用;会迁移较旧的 `schema_version`。默认合并(已有 id 的条目会被报告为冲突,不做任何更改,退出码为 5);`--replace` 会替换所有端点、分组和地理配置文件。导入文件中与安全相关的设置不会被应用,并会列在 stderr 上;对于非环回或自动启动的端点会打印警告。
- `config path`:打印数据和配置目录,以及 CLI 将使用的套接字路径。
- `config validate <file>`。
无效输入会以退出码 5 退出并打印校验错误。

### `cirquora groups`
- `groups list`(id、名称、端点数、提供服务数)
- `groups show <group>`
- `groups create <name>` / `groups delete <group> [--yes]`(删除分组会保留其端点,使其不再属于任何分组;没有终端时必须使用 `--yes`)
- `groups start <group>` / `groups stop <group>`(当分组中没有匹配的端点时,显示 `nothing to start` / `nothing to stop`)

### `cirquora logs`
显示有界的活动日志。
参数:`--level <error|warn|info|debug>`、`--component <name>`、`--since <duration|timestamp>`、`-n, --lines <n>`(默认 50)、`-f, --follow`、`--grep <text>`(不区分大小写)。`--since` 接受 `30s`、`10m`、`2h`、`1d`、Unix 秒数或 RFC 3339 UTC 时间戳。
日志绝不包含用户流量、目标地址或机密;`--follow` 会一直运行直到被中断。

### `cirquora geoip`
本地 GeoIP 数据库(参见[配置](configuration.md#geoip-数据库))。
- `geoip status`:状态(`missing`、`downloading`、`ready`、`updating`、`error`)、构建日期、上次检查和上次更新、来源(`tor` 或 `direct`)、已安装的版本类型(editions)、上次错误。`--json` 输出 `GeoipStatus` 对象。
- `geoip update [--no-wait]`:立即检查是否有更新的数据库并等待结果(受 `--timeout` 限制,默认 600 秒);`--no-wait` 仅触发检查。如果等待被 `--timeout` 截断,命令以退出码 1 退出(“timed out waiting for the GeoIP check”),而守护进程会继续运行。应用会自动执行此操作;可用它强制检查或用于脚本。mock 引擎没有网络,因此在那里状态始终为 `missing`。

### `cirquora stats`
本地使用统计(仅限测量数据,绝不包含目标地址或客户端;参见[统计](statistics.md))。
- `stats [--range day|week|month|year|all] [--json]`:所选范围(默认 `week`)的摘要:进出流量、连接数、见到的和当前存活的不同出口 IP、国家和网络、身份变更、探测成功率、唯一率、Tor 客户端会话数及就绪时间、Tor 网络信息(或“no data from the engine”)、按流量排序的前 10 个出口 IP 以及各国家。`--json` 输出完整的 `StatsReport`。
- `stats exits [--sort traffic|used|time|last] [--limit N] [--offset N] [--search TEXT] [--json]`:出口 IP 表(IP、国家、网络、使用次数、保持时长、入、出、最近出现)。`--limit` 为 1-1000(默认 20);`--search` 可匹配 IP 前缀、国家代码、ASN 或组织。`--json` 输出 `{"rows": [...], "total": n}`。
- `stats export [--format json|csv] [--out FILE]`:把出口 IP 表以 JSON 或 CSV 输出到 stdout,或写入 `FILE`(权限 0600)。守护进程拒绝超过 48 MiB 的导出(请使用 `stats exits --limit/--offset`)。
- `stats reset [--yes]`:删除所有统计数据。在终端上会请求确认;没有终端时必须使用 `--yes`(否则退出码 2)。如果收集处于启用状态,收集会继续。

收集与保留是设置项:`cirquora config set stats.enabled false`、`cirquora config set stats.retention_days 90`(7-3650);更改立即生效。

### `cirquora system`
整机模式:本机所有 TCP 流量都走 Tor,并带有 IP 暴露防护(终止开关,kill switch)。指南:[system-mode.md](system-mode.md)。除 `status`、`lanes` 和 `restore --dry-run` 外,其余全部需要特权 helper `cirquora-netd`;没有它时 `connect` 以退出码 11 退出,且不做任何更改。

- `system connect [--mode whole-system|proxy-pool] [--lanes N] [--no-protection] [--accept-incomplete-relay-list] [--no-wait] [--yes]`:连接该模式(默认 `whole-system`;所选模式会保存为 `system.mode`,桌面应用的那个按钮和 `auto_connect` 会沿用它)。`--lanes` 必须为 8-22(超出范围或不是数字时,在发出任何请求之前就以退出码 2 退出;守护进程会再次校验,退出码 5)。`--no-protection` 不带终止开关地连接:如果 Tor 失败,你的真实 IP 会暴露;它需要确认(`--yes`,非交互时退出码 2),并且会一直保存到执行 `system protection on`。`--lanes` 和 `--no-protection` 会存入设置。`--accept-incomplete-relay-list` 会削弱终止开关(与 `--no-protection` 一样需要确认):C Tor 引擎无法列出它将拨出的每个中继,所以默认情况下,使用它的受保护连接会被拒绝(`relay_list_incomplete`);该参数仅为这一次连接接受一个尽力而为的、针对 Tor 连接的防火墙放行(绝不保存)。对于 `whole-system`,命令会等待(最长 `--timeout`,默认 180 秒),直到状态为 `connected` 或 `degraded`,并在 stderr 上打印进度;`--no-wait` 在规则和 TUN 安装并测量完毕后就返回。退出码 0 表示 connected/degraded,9 表示超时时仍在连接(网络保持受保护),11/12/13 见上表,1 表示失败。`--mode proxy-pool` 会启动引擎和每个已配置的端点(不涉及 helper)。
- `system disconnect [--restore-network]`:阻断、拆除、撤防(按相反顺序)。`--restore-network` 还会运行无状态的应急恢复。代理端点不受影响(请使用 `stop --all`)。
- `system status [--json]`:模式、状态(`connected (12/12 lanes)`、`BLOCKED` 等)、保护(测得:`on (armed)`、`on (BLOCKING since ...)`、`OFF`、`UNAVAILABLE`)、存活的通道数、出口国家、延迟中位数、流数、流量、被阻断的 UDP 数据包、最近一次错误。`--json` 输出 `SystemStatus` 对象。只要守护进程应答就返回退出码 0。
- `system lanes [--json]`:每个通道(lane)一行(LANE、STATE、EXIT IP、CC、LATENCY、FLOWS、IN、OUT、IP AGE、DUP)。每个值都是测得的;未知时为 `-`;`DUP` 表示该出口 IP 与另一个存活通道共用。`--json` 输出通道对象的数组。未连接时为空(并附带一条提示)。
- `system refresh [<lane-id>...]`:为指定通道换新身份,未指定时为所有通道。未连接时退出码 13。
- `system restore [--dry-run] [--platform linux|macos|windows] [--yes]`:应急恢复,移除每一条规则、路由、TUN 设备和 DNS 覆盖;幂等。会请求确认(非交互且没有 `--yes`:退出码 2)。**无需守护进程即可工作**:如果守护进程没有运行(或无法连接到它的 helper),命令会直接运行与 `cirquora-restore` 二进制文件相同的代码,并在 stderr 上说明(需要管理员权限)。`--dry-run` 从不联系守护进程,也不做任何更改;它会打印将要执行的命令(`--platform` 显示另一个平台的命令;仅可与 `--dry-run` 一起使用)。
- `system protection on|off [--yes]`:在运行时切换终止开关。`off` 总是需要确认(`--yes`,非交互时退出码 2),并且当网络因 Tor 不健康而被阻断时会被拒绝(退出码 13;如果需要找回网络,请使用 `system restore`)。

### `cirquora daemon stop`
请求守护进程优雅停止(IPC 命令 `shutdown`):它会停止所有端点和引擎、释放端口并移除套接字。CLI 会等待直到该套接字不再接受连接(受 `--timeout` 限制,默认 30 秒)。如果没有守护进程在运行,返回退出码 3;如果守护进程接受了请求但仍在运行,返回 9。授权依据是该套接字仅属主可访问的权限,与其他所有命令一样。`--json` 输出 `{"stopped": true}`。

### `cirquora version`
打印客户端版本、守护进程版本(如果可连接)、引擎后端及版本、构建目标。支持 `--json`。无守护进程时也可使用(退出码 0;守护进程相关字段缺失)。

## 示例

下面 `rotate` 的输出是真实的,来自真实 Tor 网络上的一个代理池(Arti)。其他输出由使用 mock 引擎的守护进程生成(伪造的 `198.18.x.x` 出口),因此延迟为 `0ms`:

```console
$ cirquora status
Engine:       mock (ready)
Endpoints:    3 total, 3 serving, 0 with problems
              healthy 3
...
$ cirquora list --country DE
ID  STATUS   NAME    GROUP  LOCAL            EXIT  EXIT IP         UNIQUE  LATENCY  UPTIME
p1  healthy  pool-1  -      127.0.0.1:10801  DE    198.18.63.108   unique  0ms      7s
$ cirquora rotate pool-1
ok    pool-1: 204.8.96.81 -> 147.90.235.20 (unique, 1 attempt(s))
$ cirquora rotate --all --no-wait
..    pool-1: rotating in the background
$ cirquora inspect pool-1 --events 5
$ cirquora logs -f --level warn
$ cirquora --json list | jq '.[].status.exit'
{ "country": "DE", "ip": "198.18.96.38" }
$ cirquora config export --format toml -o backup.toml
exported to backup.toml
$ cirquora config set unique_exit_default false
unique_exit_default updated
$ cirquora config import pool.json --dry-run
would apply: 3 added, 0 updated, 0 removed
$ cirquora daemon stop
daemon stopped
```

整机模式(使用 mock 引擎和 mock helper 的守护进程,与测试中相同;伪造的 `198.18.x.x` 出口):

```console
$ cirquora system connect --lanes 8
connecting (0/8 lanes up)
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
$ cirquora system lanes
LANE  STATE    EXIT IP        CC  LATENCY  FLOWS  IN      OUT     IP AGE  DUP
0     healthy  198.18.40.17   DE  0 ms     0      0 B     0 B     -       -
...
$ cirquora system restore --dry-run --platform linux
DRY RUN: nothing was changed. Commands that would run:
...
```

脚本编写:使用 `--json` 时,退出码仍然携带错误类别,因此 `cirquora rotate p1 || echo "rc=$?"` 可以正常工作(轮换已停止的端点会以退出码 1 退出并给出 `endpoint is not running`,未知的名称退出码为 4)。启动大量端点时,如果只有一部分启动成功,则返回退出码 10。`--json list` 的对象结构为 `{config, effective, status}`;监听端口是 `.config.listen_port`。

## 安全行为

- 破坏性命令会提示确认,除非指定 `--yes`;在非交互模式下若没有 `--yes`,它们会以退出码 2 失败。
- 无法通过单个参数启用非环回监听;它需要配置中定义的显式启用和认证字段,并且会打印警告。
