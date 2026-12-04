> 本文翻译自英文原文(`docs/faq.md`);如有出入,以英文版本为准。

# 常见问题

简短的回答,并附有指向详细页面的链接。症状与解决办法请参阅[故障排查](troubleshooting.md)。Cirquora 处于 pre-alpha 阶段,仅在 macOS 上验证过。

## 目录

- [它是什么](#它是什么)
- [出口 IP 与轮换](#出口-ip-与轮换)
- [代理池与限制](#代理池与限制)
- [后端:Arti 与 C Tor](#后端arti-与-c-tor)
- [安全与隐私](#安全与隐私)
- [整机模式与统计](#整机模式与统计)
- [使用](#使用)
- [平台与更新](#平台与更新)

## 它是什么

**Cirquora 是做什么的?** 它运行一个由本地代理端点(`127.0.0.1:PORT` 上的 SOCKS5 或 HTTP CONNECT)组成的代理池,把流量经由 Tor 转发,尝试让每个端点拥有不同的出口 IP,并让你通过一次点击或一条命令为某个端点获取新的 IP。参见 [README](README.md)。

**这是 VPN 吗?** 在默认的代理池模式下不是:只有你指向某个端点的程序才使用 Tor,其他一切都不受影响,也没有终止开关(kill switch)。实验性的**整机模式(whole-system mode)**确实会让这台电脑的所有 TCP 流量带着终止开关走 Tor,但它只在 Linux 容器实验环境中验证过,从未在 macOS 或 Windows 上验证,并且不是 Tor Browser([system-mode.md](system-mode.md)、[安全模型](security.md))。

**它是 Tor Browser 吗?** 不是。它没有浏览器指纹抵抗能力;它是面向程序的代理池。参见[在其他软件中使用](using-with-other-software.md)。

**它是 Tor Project 的官方产品吗?** 不是。“Tor”是 Tor Project, Inc. 的商标。

## 出口 IP 与轮换

**出口 IP 保证唯一吗?** 不保证。Tor 不保证出口互不相同。开启**唯一出口(unique exit)**(默认)时,Cirquora 会测量每个端点的出口 IP,如果另有提供服务的端点与它相同,就会轮换该端点(最多尝试 8 次)。如果无法成功,该端点会被标记为 **Degraded** 并如实说明。参见[用户指南](user-guide.md#唯一出口-ip-与轮换)。

**如何获取新的 IP?** 在某一行、检查器、批量 Actions 菜单或命令面板中点击 **New IP**;`cirquora rotate <name|id>`、`--group <g>` 或 `--all`;[HTTP API](../../api.md) 上的 `POST /v1/proxies/{id}/rotate`。只有被选中的端点会变化。已有连接保留其旧线路;新连接使用新线路。

**端点可以自行轮换吗?** 可以:在端点或其分组上设置 **IP rotation** 间隔(30 秒到一周)。**Sticky** 端点绝不会自行轮换,在唯一性冲突中也绝不让步。

**我的程序看到的 IP 与 Cirquora 显示的不同。** 显示的 IP 是 Cirquora 自己通过该端点的隔离标识进行探测的结果;Tor 可能为你的连接使用另一条线路。参见[故障排查](troubleshooting.md#我看到的-ip-与-cirquora-报告的不一致)。

**我可以选择出口国家吗?** 可以,按端点或分组设置(允许列表、排除列表、**strict**)。Arti 每个端点使用一个国家;C Tor 原生支持列表。参见[地理策略](configuration.md#地理策略与地理配置文件)。

**国家、城市和 ASN 从哪里来?** 来自 MaxMind GeoLite2 数据库,Cirquora 在首次启动时下载,并自行保持更新,默认通过 Tor。查询都在本地进行;不会联系任何查询服务。参见 [GeoIP 数据库](configuration.md#geoip-数据库)。

## 代理池与限制

**我可以运行多少个端点?** 默认上限是 1000(`limits.max_endpoints`,1-10000)。每个有流量的端点都会占用公共 Tor 网络上的线路,而你所选国家中的出口是有限的,所以请只用你需要的数量。测量数据:[performance.md](../../performance.md)。

**如何创建大量端点?** 桌面端:**New proxy** 旁边的箭头 -> **New group of proxies...**(一次 1-200 个,端口按顺序分配)。无界面:编写一个[配置文件(profile)](configuration.md#配置文件profile)并运行 `cirquora config import`。参见[创建代理池](user-guide.md#创建代理池)。

**如何把整个代理池交给另一个程序?** Proxies -> Actions -> **Export pool as list...**(URL 或 `host:port` 行,复制或保存为文件)。参见[在其他软件中使用](using-with-other-software.md#获取列表)。

## 后端:Arti 与 C Tor

**选 Arti 还是 C Tor?** Arti 已编译进程序,无需安装任何东西,是默认选项。C Tor 驱动另外安装的 `tor` 二进制文件(0.4.7 或更新),并原生支持多国家的允许和排除列表。对比:README 中的 [Arti 与 C Tor 对比](README.md#arti-与-c-tor-对比)。

**如何使用 C Tor?** 安装 `tor`(`brew install tor`,或你所用发行版的软件包),让它能在 `PATH` 中被找到,或设置 `CIRQUORA_TOR_BIN=/absolute/path/to/tor`(守护进程参数 `--tor-bin`),然后执行 `cirquora config set engine c_tor`(或 Settings -> Tor Engine)并重启引擎。参见[快速上手](getting-started.md#选择后端)和[故障排查](troubleshooting.md#c-tor找不到-tor-二进制)。

**可以使用网桥或 obfs4 吗?** 目前 Cirquora 中不行。**洋葱服务(.onion)?** 此构建中未启用。

## 安全与隐私

**它会记录我的流量吗?** 不会。活动日志只包含 Cirquora 的事件,绝不含目标地址或内容,诊断导出也不含机密。

**它会“回传”数据吗?** 没有遥测,也没有分析统计。网络活动包括 Tor 流量、出口探测(通过 Tor 向某个 IP 回显服务发出的一个普通 HTTP 请求)和 GeoIP 数据库下载(默认通过 Tor)。一旦更新器启用(参见[平台与更新](#平台与更新)),桌面应用还会通过 HTTPS 获取一个小型更新清单,启动时一次,之后每天一次,除非你在 Settings -> About 中关闭它;守护进程和 CLI 从不这样做。

**密码存放在哪里?** 监听器密码绝不会写入数据库、配置文件或日志。它们存放在系统密钥库中(服务名 `dev.cirquora.app`),对于无界面守护进程则存放在 `CIRQUORA_SECRET_<REF>` 环境变量中。参见[机密信息](configuration.md#机密信息)。

**我能从另一台机器访问这些端点吗?** 只有在显式选择启用 **Allow external access** 并设置用户名和密码之后才行,而且你应该再添加一条防火墙规则。默认仅限环回。

**HTTP API 是开启的吗?** 没有。它默认关闭,并且只存在于用 `http-api` 特性构建的守护进程中。参见 [api.md](../../api.md)。

## 整机模式与统计

**什么是整机模式?** Home 上的一个按钮,它会让这台电脑的所有 TCP 流量走 Tor,经由 Tor 回答 DNS,并阻断 UDP 和 IPv6,无需逐个程序设置。它运行 8 到 22 个 Tor 身份(“通道(lane)”),并需要一个小型特权 helper。实验性功能。[指南](system-mode.md)。

**什么是 IP 暴露防护?** 位于操作系统防火墙中的终止开关(kill switch),默认开启:如果 Tor 停止工作,你的应用会没有网络,而不是使用你的真实连接。它是根据真实的规则测量得到的,在崩溃后依然保留,关闭它需要确认。[详情](system-mode.md#ip-暴露防护详解)。

**我的网络没了。** 很可能是防护的缘故:Tor 不可用,或守护进程在连接状态下停止了。请点击 **Restore network**(或使用 `cirquora system restore`,它无需守护进程即可工作)。[恢复](system-mode.md#恢复找回网络)。

**我可以配合 C Tor 使用吗?** 在防护开启时,使用 C Tor 的连接会因为其中继列表不完整而被拒绝;请使用 Arti,或为一次连接接受更弱的放行([relay-allowlist.md](../../relay-allowlist.md))。

**在 macOS 或 Windows 上使用安全吗?** 目前不安全。这些后端可以编译并通过 fixture 测试,但从未在真实系统上运行过。

**Statistics 记录什么?** 在本地记录你的端点和通道使用过的出口 IP、按小时和按出口划分的流量、身份变更和探测结果。绝不记录目标地址、端口或客户端地址。你可以关闭它、缩短保留期、导出和清除它([statistics.md](statistics.md))。

## 使用

**为什么用 `socks5h` 而不是 `socks5`?** `socks5h` 会把主机名发给代理,因此 DNS 在出口中继处解析。参见[重要规则](using-with-other-software.md#重要规则)。

**UDP 能用吗?** 不能。端点只代理 TCP(SOCKS5 CONNECT;不支持 UDP ASSOCIATE 或 BIND)。在整机模式下,UDP(QUIC、VoIP、游戏)被阻断,IPv6 默认也被阻断。

**关闭窗口时会发生什么?** 在 **Desktop** 运行模式下,所有端点都会停止。在 **Background** 模式下,由守护进程让它们继续运行;Settings -> General 中有 **Stop background service**。**Close to tray**(默认关闭)会隐藏窗口而不是退出。参见[运行模式](user-guide.md#运行模式desktop-与-background)。

**我可以用脚本控制它吗?** 可以:使用 [CLI](cli.md)(每个命令都支持 `--json`),以及可选的 [HTTP API](../../api.md)。

## 平台与更新

**哪些平台可用?** 对于代理池,macOS(Apple Silicon)已完全验证。在 Linux 上,守护进程和 CLI 在容器中运行过(arm64 和模拟的 x86_64),桌面应用在 Xvfb 下启动过;没有真实桌面的测试。Windows 仅做过交叉编译,从未运行。整机模式:仅在 Linux 容器实验环境中;macOS 和 Windows 后端从未在真实系统上运行过。欢迎反馈,参见 [CONTRIBUTING.md](../../../CONTRIBUTING.md)。

**更新是如何分发的?** 目前你需要从源码重新构建;尚未发布任何版本。桌面应用包含一个带签名的更新器(Settings -> About -> Updates:**Check now**、自动检查、Stable 或 Beta 通道),它绝不会在未经你确认的情况下安装,并会用内置于应用的密钥验证签名。在首个签名发布版本之前它处于未启用状态(届时会提示 “Updates are not available in this build”),所以请把它视为**随 1.0 推出**。守护进程和 CLI 从不检查更新。详情:[配置](configuration.md#更新桌面应用)、[installing.md](installing.md)、[更新日志](../../../CHANGELOG.md)。
