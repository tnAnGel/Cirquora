> 本文翻译自英文原文(`docs/system-mode.md`);如有出入,以英文版本为准。

# 整机模式(用户指南)

整机模式(whole-system mode)会让**这台电脑的所有 TCP 流量**都经由 Tor,经由 Tor 回答 DNS,并且在开启
**IP 暴露防护(IP exposure protection)**时,宁可阻断网络,也绝不回退到直连。
它与较早的**代理池(proxy pool)**模式并存(代理池模式是由应用主动选择使用的本地代理端点)。

设计:[system-mode-architecture.md](../../system-mode-architecture.md)。
仍可能泄漏什么:[system-mode-threat-model.md](../../system-mode-threat-model.md)。安装 helper:
[system-mode-install.md](../../system-mode-install.md)。

## 目录

- [状态:哪些已验证,哪些没有](#状态哪些已验证哪些没有)
- [工作原理](#工作原理)
- [启用](#启用)
- [IP 暴露防护详解](#ip-暴露防护详解)
- [通道](#通道)
- [设置](#设置)
- [命令行与 API](#命令行与-api)
- [局限:它不能保护什么](#局限它不能保护什么)
- [故障排查](#故障排查)
- [恢复:找回网络](#恢复找回网络)

## 状态:哪些已验证,哪些没有

| 部分 | 已通过实际运行验证 | 未验证 |
|---|---|---|
| 守护进程、IPC、CLI 集成(connect、lanes、带 `lane:N` 来源的统计、阻断/恢复、restore、设置校验、`helper_missing`、关闭、自动连接) | 是:使用 **mock** helper 后端、内存中的 TUN 和 mock Tor 引擎的守护进程测试(不改变真实网络) | - |
| 经由编排器、使用 mock helper 和内存 TUN 的真实 Tor(Arti) | 是,一次温和的运行(见开发说明) | 长时间 soak |
| Linux 防火墙/路由/DNS(nftables、策略路由) | 是,在容器实验环境中(见 [system-mode-linux.md](../../system-mode-linux.md)) | 对每条泄漏路径的抓包证明;开机/更新时的竞争条件 |
| macOS(pf、utun、`networksetup`)和 Windows(WFP、Wintun)后端 | 仅编译、dry-run 和单元测试 | **从未针对真实系统运行**。请暂时不要依赖它们 |
| 把 TUN 设备从 helper 交给守护进程 | 是(unix):守护进程测试通过真实的 unix 套接字,让真实的 `NetdClient` 对接带 mock 后端的 helper 服务器:描述符以 `SCM_RIGHTS` 到达并被接管,在 helper 重新创建 TUN 之后会再次获取 | 在真实机器上使用真实特权 helper 的守护进程(从未运行);Windows 数据管道提供方(`HelperPipeProvider`)可以编译,但从未运行 |

一次实际运行(RUN,2026-12-04):公共 Tor 网络上的真实 Arti 引擎、netd 的 **mock** helper(机器上没有防火墙、路由或 DNS
变更)、内存中的 TUN,以及针对进程内守护进程的 `cirquora` CLI
(`cargo run -p cirquora-daemon --example live_system_cli`)。执行 connect 命令约 16 秒后,八个通道全部存活,
状态先是 `degraded (2/8)` 然后变为 `connected`,一个经由 TUN -> 协议栈 -> 通道 -> Tor 取回的 HTTP 请求得到了 `HTTP/1.1 200 OK`,
`disconnect` 之后 mock helper 是干净的。运行结束时 CLI 的输出如下(出口 IP 是真实的 Tor 出口):

```console
$ cirquora system status
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
Exit countries: AT, DE, FR, NL, SE, UA, US
Latency:      3046 ms (median of live lanes)
Flows:        0 active
Traffic:      in 888 B, out 56 B
Blocked UDP:  0 packet(s) (Tor cannot carry UDP)
$ cirquora system lanes
LANE  STATE    EXIT IP          CC  LATENCY  FLOWS  IN     OUT   IP AGE  DUP
0     healthy  192.42.116.143   NL  3276 ms  0      888 B  56 B  15s     -
1     healthy  185.220.101.169  DE  3088 ms  0      0 B    0 B   15s     -
2     healthy  109.70.100.13    AT  2034 ms  0      0 B    0 B   16s     -
3     healthy  203.55.81.1      FR  2324 ms  0      0 B    0 B   16s     -
4     healthy  204.8.96.168     US  3005 ms  0      0 B    0 B   16s     -
5     healthy  193.218.118.128  UA  3460 ms  0      0 B    0 B   12s     -
6     healthy  171.25.193.132   SE  4768 ms  0      0 B    0 B   15s     -
7     healthy  45.66.35.40      NL  1671 ms  0      0 B    0 B   14s     -
```

“受支持”指有测试报告证明。截至撰写本文时,没有任何平台被证明可用于日常使用。请把整机模式
视为**实验性**功能。

## 工作原理

```
 applications ──TCP──▶ TUN device ──▶ userspace TCP stack ──▶ lane (one of 8-22 Tor identities) ──▶ Tor ──▶ exit
      │                                   │
      └──DNS (port 53)─────────────────▶ answered by Cirquora through Tor (the exit resolves names)
```

* **守护进程**无需管理员权限即可运行。每一项网络更改(防火墙规则、TUN、路由、解析器)
  都由小型特权 **helper** `cirquora-netd` 完成,只有它有这个能力。守护进程通过本地套接字与它通信
  (默认:Linux 上为 `/run/cirquora-netd/netd.sock`,macOS 上为 `/var/run/cirquora-netd/netd.sock`,
  Windows 上为 `\\.\pipe\cirquora-netd`;可用环境变量 `CIRQUORA_NETD_SOCKET` 覆盖)。
* **顺序是一项不变式**:先安装阻断规则,然后是 TUN 和路由,只有这之后
  流量才经由 Tor。断开则按相反顺序。在这中间没有任何一刻允许直连流量。
* UDP 无法由 Tor 承载,因此被阻断(状态中的 “Blocked UDP” 计数器会显示数量)。IPv6 默认
  被阻断。
* 出口看到的是名称,而不是 IP 地址:当应用通过 Cirquora 解析了某个名称后,连接会在出口处
  按该**名称**建立。

## 启用

1. **只需安装一次 helper**(需要管理员权限;应用会在首次连接时说明这一点)。参见
   [system-mode-install.md](../../system-mode-install.md)。没有它时,每个系统命令都会以错误
   `helper_missing` 失败,并且**不会更改任何内容**。
2. 启动守护进程(`cirquora-daemon`,或内嵌了它的桌面应用)。
3. 连接:

   ```console
   $ cirquora system connect              # 整机模式,12 个通道(或已保存的数量),保护开启
   $ cirquora system connect --lanes 16
   $ cirquora system status
   ```

   `connect` 会在规则和 TUN 安装**并测量完毕**后返回,然后等待各通道就绪。桌面应用的 Home
   界面用它那个大按钮做同样的事。
4. 可选:`auto_connect`(设置 `system.auto_connect`)会在守护进程启动时恢复整机模式,前提是
   整机模式是你上一次连接的模式。

已保存的模式(`system.mode`)是你上一次连接的模式(桌面按钮和 `auto_connect` 会沿用它;不带模式的 IPC 命令 `system_connect` 也是如此);`cirquora system connect --mode proxy-pool` 则改为启动
引擎和所有已配置的代理端点(不需要 helper)。

## IP 暴露防护详解

该防护是位于操作系统防火墙中的**终止开关(kill switch)**。当整机模式开启且
防护**开启**(默认)时:

* 唯一允许直接离开这台机器的流量是环回、TUN 设备、局域网(如果
  `lan_exempt`),以及 Cirquora 自身到 Tor 中继的连接;
* 当 Tor 不可用时(正在启动、崩溃、所有通道都已失效),helper 会**连隧道也一并阻断**。此时你的应用
  就是没有网络(“Blocked”)。这是防护在起作用,而不是缺陷。你的真实 IP 地址不会
  暴露给任何人;
* 状态是根据真实的规则**测量**得到的,绝不是假定的。如果规则无法安装或验证,连接
  会失败,而不会声称成功;
* 规则存在于操作系统内核中。它们在应用、守护进程或 helper **崩溃后依然保留**,并且(按
  设计)在连接状态下正常关闭守护进程之后也依然保留:机器会一直处于阻断状态,直到你重新连接、断开连接或
  运行 `cirquora system restore`。守护进程在停止时会记录这一点,状态会显示保护为 `blocking`。

当防护**关闭**时:Tor 故障不会阻断任何东西;你会看到一条警告,经过一个宽限期后隧道
会被拆除,从而让直连流量可以工作。**此后只要 Tor 不可用,你的真实 IP 地址就会暴露。**关闭它
总是需要显式确认(CLI 上用 `--yes`,应用中是一个对话框),并且当网络因 Tor 不健康而
被阻断时会被拒绝(请改为恢复网络)。

连接状态下的更改会无缝生效:开启防护时先布防规则;关闭它时,
在隧道仍在承载流量的情况下移除规则。

## 通道

**通道(lane)**是该模式下一个长期存在的 Tor 身份:它有自己的线路,并且在 Tor 允许的范围内有自己的出口 IP。你可以选择
**8 到 22** 个通道(默认 12);超出范围的值在所有地方(设置、IPC、CLI、UI)都会被拒绝。新的 TCP
连接会分散到存活的通道上(`sticky`:同一目标沿用同一通道;或 `round_robin`)。已失效的
通道会以一个新身份替换,并带有指数退避的停顿。通道由主动探测来监视;显示的每个字段
(出口 IP、国家、延迟)都是测得的。

状态:**Connected** = 所有通道存活,**Degraded** = 部分存活,**Blocked** = 没有通道存活(保护会阻断)。
`cirquora system refresh [lane...]`(“New IP”)会给选定的或所有通道换一个新身份;两个通道仍有可能最终得到
相同的出口 IP,此时会被标记为 `DUP`(出口由 Tor 决定;唯一性是尽力而为)。

## 设置

`cirquora config get system` / `cirquora config set system.<field> <value>`(或使用 Settings 界面)。导入的配置文件
绝不会更改它们。

| 字段 | 默认值 | 含义 |
|---|---|---|
| `mode` | `proxy_pool` | 上一次选择的模式 |
| `ip_protection` | `true` | 终止开关 |
| `lanes` | 12 | 8-22 |
| `dispatch` | `sticky` | `sticky` 或 `round_robin` |
| `lane_rotation_secs` | 无 | 每隔这么久替换每个通道的身份(至少 60) |
| `lan_exempt` | `true` | 私有范围绕过 Tor 和阻断 |
| `ipv6` | `block` | `block` 或 `route` |
| `udp` | `block` | 只能是 `block` |
| `exit_countries` | 空 | 对每个通道生效的出口国家允许列表 |
| `auto_connect` | `false` | 在守护进程启动时连接 |

连接状态下**实时**生效:`lanes`、`dispatch`、`lane_rotation_secs`(会启动一个新的池,待其开始
服务后换入;没有空档)。在**下次连接**时生效:`ipv6`、`udp`、`lan_exempt`、`exit_countries`。`ip_protection` 通过
`system protection on|off` 更改(在连接状态下会把它关闭的设置编辑会被拒绝)。

### 守护进程的其他网络使用

在该模式下,守护进程在网络上做的其他一切同样经由 Tor。唯一的例外是你自己把 `geoip_update_via` 设为 `direct` 时的 GeoIP 数据库
更新:那会**直接**连接(helper 放行守护进程自身的流量),并让 GeoIP 主机看到你的真实 IP。因此在防护**开启**时,守护进程会**拒绝**:`connect` 会以
`direct_egress_feature` 失败(不安装任何内容),在连接状态下更改该设置会在状态中显示同样的错误,
更新器自身的拨号也会被拒绝。在防护**关闭**时,它只会在每次连接和每次这类
更新时在活动日志中发出警告。请保持默认值 `tor`。

### 中继列表不完整的 Tor 引擎(C Tor)

终止开关按进程身份,以及按引擎公布的中继地址列表,放行 Tor 自身的连接
([relay-allowlist.md](../../relay-allowlist.md))。Arti 引擎在拨出每个地址之前都会先公布它(精确的列表)。C Tor 引擎
做不到:它的列表是尽力而为的。在防护开启时,使用这种引擎的连接会被**拒绝**(`relay_list_incomplete`)。
`cirquora system connect --accept-incomplete-relay-list`(或 IPC 命令
`system_connect` 中的 `accept_incomplete_relay_list`)可为这一次连接接受它:**这会削弱终止开关**(Tor 到列表中缺失的中继的连接
会被防火墙阻断,因此可用性会受影响;在平台无法按身份匹配引擎的地方,放行仅按
目的地址)。它从不被保存,并会记录为警告;`auto_connect` 从不使用它。

## 命令行与 API

```console
cirquora system connect [--mode whole-system|proxy-pool] [--lanes N] [--no-protection] [--accept-incomplete-relay-list] [--no-wait] [--yes]
cirquora system disconnect [--restore-network]
cirquora system status [--json]
cirquora system lanes [--json]
cirquora system refresh [<lane-id>...]
cirquora system restore [--dry-run] [--platform linux|macos|windows] [--yes]
cirquora system protection on|off [--yes]
```

完整参考:[cli.md](cli.md#cirquora-system)。本地 IPC 命令:`system_status`、`system_connect{mode?, accept_incomplete_relay_list?}`、
`system_disconnect{restore_network?}`、`system_restore`、`system_set_protection{enabled, confirmed?}`、
`system_refresh_lanes{ids?}`;事件(主题 `system`):`system`(完整的 `SystemStatus`,每秒最多 4 次)和
`system_blocked`。错误码:`helper_missing`、`protection_unavailable`、`confirmation_required`、`wrong_state`、
`netd_failed`、`unsupported`、`relay_list_incomplete`、`direct_egress_feature`,以及常见的 `invalid_config`。可选的仅限环回的 HTTP API 有一个只读路由,
`GET /v1/system/status`([api.md](../../api.md));连接和保护开关被有意不通过 HTTP 暴露。

### TUN 交接与漂移

helper 创建 TUN 接口(`prepare`);随后守护进程通过 netd 请求 `tun_handoff` 从 helper 接收数据包设备
(unix:文件描述符以 `SCM_RIGHTS` 经由专用连接传递,macOS 上使用 `Utun` 帧格式,Linux 上使用
`Raw`;见 `crates/cirquora-daemon/src/system.rs` 中的 `HelperFdSource`)。在 Windows 上,helper 保留 Wintun 会话并
提供一个经过认证的数据管道;守护进程用 `HelperPipeProvider`(`into_pipe`,仅通过编译检查,从未在
Windows 上运行)接管它。内存中的测试用 `MemTun` 替代它;一个守护进程测试还会通过真实的 unix 套接字让真实的客户端对接
helper 服务器(mock 后端)。

每当 helper 报告 TUN 被重新创建时,都会再次请求描述符:控制器会定期运行 helper 的 `reconcile`
(`Timing::reconcile_interval`,30 秒),在从睡眠中唤醒之后(挂钟时间跳变),以及在
`Manager::system_network_changed()` 时(供平台网络监视器使用,例如桌面外壳)运行,修复路由、DNS 和终止开关,
并在 `tun_recreated` 之后停止协议栈并获取新的描述符。helper 另外还运行自己的
循环(`netd.json` 中的 `reconcile_secs`,安装脚本将其写为 10 秒,并用 `engine_uids` 固定引擎账号)。在 macOS 上,
守护进程在其计划中把设备命名为 `utun9`(utun 设备由内核命名;helper 拒绝光秃秃的 `utun`)。运行时的
保护开关会被 helper 记住,因此之后的修复在保护关闭时同样有效。

## 局限:它不能保护什么

简短版本;完整列表见 [system-mode-threat-model.md](../../system-mode-threat-model.md#9-honest-limits-what-whole-system-mode-does-not-do)。

* **它不是 Tor Browser。**应用保留其指纹(user agent、字体、canvas、TLS、时区、语言)。
  WebRTC 仍可能向网页泄露本地网络接口地址。已登录的账号和 cookie 无论 IP 是什么都会识别出你。
* **出口中继能看到目标地址和未加密的流量。**请使用 HTTPS 或其他端到端加密。
* **流量关联**(同时观察两端的对手)不在防御范围内;增加通道数并不能改变这一点。
* **UDP 无法工作**(QUIC/HTTP3、VoIP、游戏、局域网之外的 NTP),且 **IPv6 默认被阻断**。屏蔽 Tor
  出口的服务会屏蔽你。
* **不受保护:**桥接的虚拟机、其他设备(与这台电脑共享网络的手机、路由器),以及任何
  不经过这台电脑数据包路径的东西。本地管理员或以引擎账号运行的进程
  可以绕过保护。
* 你的服务商能看到你在使用 Tor(网桥有帮助,但不能完全隐藏)。

## 故障排查

| 症状 | 原因与处理 |
|---|---|
| `helper_missing` / 退出码 11 | 网络 helper 未安装或未运行,或套接字路径不同。请安装它([system-mode-install.md](../../system-mode-install.md))或设置 `CIRQUORA_NETD_SOCKET`。没有更改任何内容。 |
| `relay_list_incomplete` | 引擎(C Tor)无法列出它拨出的每个中继,而防护已开启。请使用 Arti 引擎,或用 `--accept-incomplete-relay-list` 为一次连接接受更弱的放行。 |
| `direct_egress_feature` | 某项设置会让守护进程自身的流量绕过 Tor(`geoip_update_via=direct`)。请把它改回 `tor`,或关闭防护。没有更改任何内容。 |
| `protection_unavailable` / 退出码 12 | helper 无法在这里安装或验证终止开关(权限、缺少 `nft`/`pfctl`、不支持的平台)。连接被有意拒绝;消息中会指明原因。 |
| 连接时出现 `tun: ...` 错误 | 无法从 helper 接收 TUN 设备(描述符交接失败)。在防护开启时网络保持阻断;请运行 `cirquora system restore`,或修复 helper 后重新连接。 |
| 状态为 `BLOCKED`,应用没有网络 | Tor 不可用(没有存活的通道)。这是防护在起作用。请等待恢复(Tor 稳定几秒钟),尝试 `cirquora system refresh`,查看 `cirquora logs --component system`。网络变化(新的 Wi-Fi)可能需要一点时间。 |
| 状态一直是 `connecting (0/N lanes up)` | Tor 客户端正在引导或没有网络。被封锁的网络可能需要网桥(该模式目前尚未涵盖)。 |
| `wrong_state` / 退出码 13 | 命令与当前状态不符(已连接时再 connect、未连接时 refresh、在保护正在变化时切换保护)。 |
| 无法停止 Tor 客户端 | 整机模式处于已连接状态时,`engine stop` 会被拒绝:请先执行 `cirquora system disconnect`。 |
| 守护进程停止后没有网络 | 设计如此:防护开启时,正常关闭会把终止开关留在原处。请启动守护进程并连接,或执行 `cirquora system restore`。 |
| 局域网打印机/NAS 无法访问 | `system.lan_exempt` 已关闭,或设备不在私有范围内。 |
| 正在运行 VPN | 不要同时使用两个隧道产品;参见威胁模型 V8。 |

日志:`cirquora logs --component system`;守护进程在前台运行时,设置 `RUST_LOG=debug`。

## 恢复:找回网络

按优先顺序:

1. `cirquora system disconnect`(正常方式;按相反顺序,安全)。
2. `cirquora system restore`(应急):移除 Cirquora 的每一条规则、路由、TUN 设备和 DNS 覆盖。可以在任何
   时候安全地重复运行。**此后你的真实 IP 会暴露给所有应用。**它会请求确认(用 `--yes` 跳过)。
   它**无需守护进程即可工作**:当守护进程没有应答时,命令会直接运行与独立工具
   `cirquora-restore` 相同的代码,并说明这一点(此时需要管理员权限)。`--dry-run` 会打印将要移除的内容,
   且不做任何更改,也不联系任何东西(`--platform` 显示另一个平台的命令)。
3. 独立的 `cirquora-restore` 二进制文件(不需要守护进程,也不需要 helper 的状态;参见 [system-mode-install.md](../../system-mode-install.md#5-the-emergency-binary-cirquora-restore))。
4. 桌面应用:阻断横幅和托盘菜单中的 **Restore network** 按钮。
5. 最后手段,如果机器根本无法启动该工具:随恢复
   二进制文件一起提供的 `RESTORE.txt` 中的安全模式说明。

卸载应用和 helper 同样会移除所有规则、路由和驱动。
