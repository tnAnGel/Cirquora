> 本文翻译自英文原文;如有出入,以英文版本为准。

# 用户指南

本指南逐个界面介绍桌面应用,并解释“出口 IP 互不相同的代理池”背后的思路,以及实验性的整机模式(whole-system mode)。相同的操作在 [CLI](cli.md) 中也都有对应命令。截图取自 UI 的开发用后端(模拟数据和模拟的 helper),并已如此标注。

## 目录

- [一分钟了解核心概念](#一分钟了解核心概念)
- [布局、快捷键、命令面板](#布局快捷键命令面板)
- [Home](#home)
- [Lanes](#lanes)
- [Overview](#overview)
- [Proxies](#proxies)
- [创建代理池](#创建代理池)
- [唯一出口 IP 与轮换](#唯一出口-ip-与轮换)
- [Groups](#groups)
- [Locations 与地理配置文件](#locations-与地理配置文件)
- [Statistics](#statistics)
- [Activity](#activity)
- [Settings](#settings)
- [整机模式、保护与恢复](#整机模式保护与恢复)
- [导出代理池](#导出代理池)
- [运行模式:Desktop 与 Background](#运行模式desktop-与-background)

## 一分钟了解核心概念

| 术语 | 含义 |
|---|---|
| **代理端点(Proxy endpoint)** | 一个本地监听器(`127.0.0.1:PORT`,SOCKS5 或 HTTP CONNECT),你的软件连接到它。UI 中称之为“proxy”。 |
| **Tor 客户端(Tor client)/ 引擎** | 一个 Tor 实现实例(Arti 或 C Tor),由所有端点共用。你在 **Overview** 中启动和停止它。 |
| **线路(Circuit)** | 由引擎构建的、穿过三个 Tor 中继的路径。不会按端点单独显示。 |
| **流(Stream)** | 在一条线路上承载的一条被代理的 TCP 连接。 |
| **出口中继(Exit relay)** | 线路的最后一个中继;由它连接到目标站点。 |
| **出口 IP(Exit IP)** | 目标站点看到的地址。Cirquora 用一个小型探测来测量它;这是观察结果,不是承诺。 |
| **隔离标识(Isolation key)** | 每个端点各自的值;带有不同标识的流永远不会共用一条线路。“New IP”会给端点换一个新的标识。 |

只有引擎处于 **Ready** 状态时,端点才能提供服务。端点状态:Stopped、Starting、Bootstrapping、Ready、Healthy、Degraded、Recovering、Failed、Stopping。“提供服务(Serving)”指处于 Ready、Healthy 或 Degraded。

## 布局、快捷键、命令面板

界面包含:带九个界面入口(Home、Lanes、Overview、Proxies、Groups、Locations、Statistics、Activity、Settings)的侧边栏、状态栏(引擎状态、运行中/总端点数、问题数、连接数、吞吐量),以及带有命令面板、快捷键列表、主题和语言切换器的标题栏。标题栏中黄色的 “Dev backend” 标签表示 UI 正在使用模拟数据运行。

| 快捷键(macOS 上为 Cmd,其他系统为 Ctrl) | 操作 |
|---|---|
| `Mod+1` ... `Mod+9` | Home、Lanes、Overview、Proxies、Groups、Locations、Statistics、Activity、Settings |
| `Mod+K` | 命令面板(导航、全部启动/停止、New IP、导出代理池、主题、语言、引擎操作) |
| `?` | 快捷键列表 |
| `Mod+N` | New proxy |
| `Mod+B` | 折叠或展开侧边栏 |

界面提供英文和俄文两种语言(首次启动时语言跟随操作系统;可在 Settings -> General 或标题栏中更改)。主题:跟随系统、浅色或深色。

## Home

<img src="../../assets/screenshot-home.png" alt="Home" width="720">

*开发用后端的截图:模拟数据和模拟的 helper。*

第一个界面。它只回答一个问题:“我的流量是否正在经由 Tor,我该如何开启或关闭它?”

- **连接什么。** 两张卡片:**Whole system**(本机所有 TCP 流量都走 Tor,DNS 经由 Tor 解析,UDP 和 IPv6 被阻断;需要特权 helper)和 **Proxy pool**(启动你的本地代理端点;只有你指向某个代理的程序才使用 Tor,其他一切都不变)。你的选择会被保存,并被按钮、托盘和 `auto_connect` 复用。连接期间该选择被锁定:要更改请先断开连接。
- **按钮。** 一个大的 **Connect** / **Disconnect** 按钮,下方显示状态:Disconnected、Connecting(含已就绪的通道(lane)数)、Connected、Degraded(部分通道不可用)、Blocked(见下文)、Failed。**Options** 会打开 Settings -> Whole-system mode(通道数、保护以及其他[设置](configuration.md#整机模式设置));**Refresh circuits** 为线路换一个新身份(连接期间可用)。
- **三张卡片。** 运行中的代理(或活跃的通道)、出口国家、延迟中位数。所有数值都是测量得到的。
- **IP 暴露防护(IP exposure protection)。** 一个开关(默认 On),附有说明。**Off** 会要求确认,并说明它会暴露什么。它只对整机模式生效;代理池模式绝不会改变你的网络。
- **没有 helper 时的首次 Connect。** 会弹出对话框,说明必须安装一个小型特权 helper,向操作系统请求管理员权限(“Install helper and connect”),在你同意之前不会做任何事。参见[安装 helper](../../system-mode-install.md)。在开发用后端下,这一过程是模拟的。
- **Blocked 横幅。** 当网络被阻断(保护开启且 Tor 不可用,或崩溃后遗留了规则)时,横幅会说明这一点,并提供 **Retry** 和 **Restore network**。参见[恢复](#恢复找回网络)。

关闭窗口绝不会断开整机模式。在保护处于布防状态时退出,会先被拒绝一次并给出警告,因为终止开关(kill switch)会一直留在系统中,直到你断开连接或执行恢复。

## Lanes

<img src="../../assets/screenshot-lanes.png" alt="Lanes" width="720">

*开发用后端的截图:模拟的通道。*

**Lanes** 界面从内部展示整机模式。**通道(lane)**是该模式下一个长期存在的 Tor 身份:它有自己的线路,并且在 Tor 允许的范围内有自己的出口 IP。新的 TCP 连接会分散到存活的通道上(**sticky**:同一目标沿用同一通道,或 **round robin**)。共五张卡片:存活通道数/总数、出口国家、延迟中位数、被阻断的 UDP 数据包(Tor 无法承载 UDP),以及从防火墙规则读出的保护状态。表格中每个通道一行:状态(Healthy、Starting、Recovering、Failed、Stopped)、出口 IP、国家、延迟、活动流数、进出字节数、上次探测成功的时间、该出口 IP 已保持多久、最近一次错误,以及针对该通道的 **New IP** 按钮。筛选:All、Live、Starting、Failed、Stopped,以及按通道编号、IP 或国家搜索。**Refresh all**(以及每个通道的 **New IP**)会给通道换一个新身份;**被刷新通道上的连接会被关闭**,必须重新连接,并且在替换所有通道之前应用会先询问。与另一个存活通道共用出口 IP 的通道会被标记为重复:出口由 Tor 选择,所以这里的唯一性同样是尽力而为。整机模式未连接时,该界面为空(并带有提示)。相同的数据可通过 `cirquora system lanes` 获得。

## Overview

<img src="../../assets/screenshot-overview.png" alt="Overview" width="720">

*开发用后端的截图,显示示例数据。*

五个磁贴:引擎状态(含引导进度百分比)、运行中端点数/总数、有问题的端点数、活动连接数、吞吐量(下行和上行)。下方是:**Start engine / Stop engine** 和 **Refresh circuits**(为新连接创建新线路;已有连接继续运行)、一张简短的流量图、分组健康状况,以及最新的重要事件(带有指向 Activity 的链接)。

停止引擎会先停止所有端点。

## Proxies

<img src="../../assets/screenshot-proxies.png" alt="带检查器的 Proxies 界面" width="720">

*开发用后端的截图,显示示例数据。*

主表格(采用虚拟化,因此在大型代理池下依然保持流畅)。列:状态、名称、分组、国家、本地端点、出口 IP、延迟、运行时长、行操作;**Columns** 菜单可添加协议、连接数、流量和上次检查时间。出口 IP 旁的 **dup** 徽标表示当前另有一个提供服务的端点拥有相同的出口 IP(测得的);对勾表示唯一。

- **Search** 可匹配名称、端口或 IP。筛选条件:状态(all / running / problems / stopped)、国家、分组。
- **行操作**:启动或停止、**New IP**,以及一个菜单(重启、编辑、复制端点、复制出口 IP、删除)。
- 用复选框或空格键**选择**行;**Actions** 菜单对选中项生效:启动、停止、重启、**New IP for selected**、删除、**Export selected as list**;对整个代理池生效的有:**Start all**、**Stop all**、**New IP for all running**、**Export pool as list**。
- **检查器(Inspector)**(点击某一行):连接详情、延迟、运行时长、活动连接数、流量、出口国家和 IP、该出口 IP 是否唯一、上次变化的时间、地理策略(自有或继承)、协议、分组、绑定、自动启动、唯一出口与轮换设置、该端点的近期事件,以及 Stop / Restart / New IP / Edit / Delete。
- 键盘:方向键移动,空格键选择,回车键编辑。

编辑对话框的字段:名称、协议、本地端口(带 **Suggest free port**)、分组、监听地址、出口国家(允许、排除、严格)、自动启动、唯一出口 IP、IP 轮换,以及 **Allow external access**(参见[安全模型](security.md);需要凭据和明确的确认)。

## 创建代理池

**逐个创建。** Proxies -> **New proxy**(`Mod+N`;拆分按钮的主体部分创建一个代理,箭头会打开 **New proxy...** 和 **New group of proxies...**)。每次都使用 **Suggest free port**;端口范围为 1024-65535 且必须唯一。

**一次创建一整组。** 使用 **New proxy** 旁边的箭头(或命令面板)-> **New group of proxies...**,或把对话框切换到 **Multiple**。选择数量(1-200,不超过端点上限)、名称前缀、起始端口(端口按顺序分配,跳过已占用的)、协议、出口和轮换设置,以及可选的分组(无、已有或新建)。批量创建的端点始终位于 `127.0.0.1`(需要外部访问时请使用单个代理)。创建逐个进行并显示进度,可以中止;如果出现失败,会告诉你已创建了多少个以及原因,你可以保留它们,或选择 **Delete the created ones**。

**通过文件批量创建。** 请编写一个包含 N 个端点的[配置文件(profile)](configuration.md#配置文件profile)并导入:Settings -> Advanced -> **Import...**,或 `cirquora config import pool.json`。下面是一个生成 20 个连续端口的脚本:

```sh
python3 - > pool.json <<'EOF'
import json
print(json.dumps({"schema_version": 1, "proxies": [
    {"id": f"p{i}", "name": f"pool-{i}", "listen_ip": "127.0.0.1",
     "listen_port": 10800 + i, "protocol": "socks5", "auto_start": True}
    for i in range(1, 21)]}))
EOF
cirquora config import pool.json --dry-run && cirquora config import pool.json && cirquora start --all
```

导入会先做校验,出错时不会改动任何内容。导入的文件永远不会更改与安全相关的设置(引擎、API、限制、运行模式);绑定到环回之外或自动启动的条目会产生警告。

然后执行 **Start all**(Actions 菜单)或 `cirquora start --all`。端点在其出口探测成功后变为 Healthy。启用**唯一出口 IP**(默认开启)时,代理池会在接下来的几秒到约一分钟内收敛为互不相同的出口 IP;在实机测试中,20 个端点的代理池最长耗时 73 秒([测量数据](../../arti-backend-notes.md))。

实际规模建议:每个端点都会给 Tor 网络带来真实的线路负载。按需启动,而不是一上来就是 1000 个。如果你需要的端点数多于你的国家策略下可用的出口数,唯一性就无法保持(见下文)。

## 唯一出口 IP 与轮换

**唯一出口 IP(Unique exit IP)**(按端点设置,默认开启;新端点的默认值在 Settings -> Network 中设置)。开启后,Cirquora 会测量该端点的出口 IP,如果另有提供服务的端点与它相同,就会给该端点换一个新的隔离标识并再次探测(最多尝试 8 次)。如果仍无法得到唯一的 IP,该端点会保持运行,但变为 **Degraded**,并显示消息“could not obtain a unique exit IP (pool larger than available exits for policy?)”。

这是**尽力而为**。Tor 不保证出口互不相同;局限请参见 [README](README.md#唯一性如何实现及其局限)。

**New IP。** 可用于行、检查器、批量操作、命令面板、CLI(`cirquora rotate <name|id>|--group|--all`)以及 HTTP API。它会给端点换一个全新的身份,探测出口;如果开启了唯一出口,则会重复直到新 IP 与其他所有提供服务的端点都不同(并尽力做到与旧 IP 也不同)。它最多等待大约一分钟;尚未收敛的端点会被报告为 *pending*,并继续在后台进行。只有所选端点会变化;其他端点保持各自的线路。经过已轮换端点的现有连接继续使用旧线路;**新**连接使用新线路。

**IP 轮换策略(IP rotation policy)**(端点级,或分组默认值):

| 模式 | 行为 |
|---|---|
| On demand(默认) | 仅在你点击 New IP 时更换(或在 Tor 自行替换过期线路时更换)。 |
| Every N seconds | 按定时器自动执行 New IP。最小 30 秒,最大一周。 |
| Sticky | 尽可能长时间保持当前 IP:Cirquora 绝不会自行轮换它,在唯一性冲突中也绝不让步。Tor 仍可能替换过期线路。粘性端点不能同时设置间隔。 |

## Groups

分组在端点之间共享默认值:**地理策略(geo policy)**、**恢复设置(recovery settings)**、**轮换策略(rotation policy)**,以及一个建议的*唯一出口*值(用于预填新端点)。端点自身的设置会覆盖分组的设置(UI 会标出被覆盖的项)。每个分组会显示其端点中有多少在运行或有问题,并提供针对该分组的 **Start all** 和 **Stop all**。你可以把已有端点加入分组、移动或移出它们、重命名或删除分组;删除分组会使其端点脱离分组(它们保留自己的设置并继续运行,但失去分组默认值)。

恢复设置:自动恢复开或关、最大尝试次数(1-100)、初始退避时间(至少 100 ms)、最大退避时间(至少等于初始值)。达到最大尝试次数后,端点保持 **Failed**(熔断器),直到你手动重启它。

## Locations 与地理配置文件

**Locations** 列出各出口国家,以及引擎当前报告的出口中继数量和你有多少端点从该国出口。可用性数据来自引擎,不做任何猜测。如果引擎尚未就绪,该界面会提示可用性未知。

**地理策略(geo policy)**包含一个允许列表、一个排除列表和一个 **strict(严格)**标志:

- 允许列表为空 = 任意国家(被排除的除外)。
- **Strict**:如果没有符合条件的出口,端点会失败(错误码 `no_exit_for_policy`,CLI 退出码 8),而不是放宽条件。它绝不会静默回退。
- 非严格:引擎可以使用其他出口,并记录一条警告。

**地理配置文件(geo profile)**是已保存的、有名称的策略。可以从零创建,也可以从选中的国家创建,然后将其 **Apply** 到选中的端点,或设为某个分组的默认值(这会复制该策略;此后对配置文件的修改不会影响已经使用它的端点)。

后端差异在这里很重要:Arti 每条流只支持一个国家(多个允许国家通过选取其一来模拟,因此一个端点始终待在一个国家),并以模拟方式实现排除列表;C Tor 原生支持允许与排除列表。参见 [README](README.md#arti-与-c-tor-对比)。

**提示。** 在严格的单国家策略下,互不相同的出口 IP 的数量受该国可用出口数量的限制。一次 10 个端点、严格 `DE` 的实机测试收敛为 10 个唯一 IP(严格 `DE`,一次运行)。大于所选国家出口数量的代理池无法做到唯一;多出来的端点会保持降级状态。

## Statistics

<img src="../../assets/screenshot-stats.png" alt="Statistics" width="720">

*开发用后端的截图:示例数据,在应用中标注为 “Demo data”。*

一份本地的、基于测量的记录,说明你是如何使用 Tor 的(细节和确切规则:[statistics.md](statistics.md))。任何内容都不会离开你的电脑,目标地址和客户端地址从不被记录。

- **范围:**24 小时、7 天、30 天、Year、All time。
- **卡片**(部分带有小趋势图):进出流量、发现的出口 IP(不同的,由探测测得),以及引擎能够获知时当前共识中的中继数和出口中继数、国家、网络(ASN)、连接数、身份变更(每当某个端点或通道获得新的出口)、Tor 客户端运行时长、探测成功率、存活出口 IP。
- **图表**(SVG,带悬停详情,且每个图表都有 **View as table** 替代视图):流量随时间变化(按小时、天或周分桶)、按出口国家和按网络(ASN)划分的流量、热门出口 IP、按端点和通道划分的流量、探测延迟分布、IP 唯一性(以唯一结束与以残留重复结束的身份变更对比)、按星期和小时(你的本地时间)划分的活动热力图,以及各时段的出口 IP 数。
- **出口 IP 表**(自开始收集以来的所有出口 IP):可按流量、使用次数、保持时长或最近出现时间排序;可按 IP 前缀、国家、ASN 或组织搜索;可复制 IP;可导出为 JSON 或 CSV。
- **设置与清除**是 Statistics 界面底部的一个区块:收集统计开或关、保留天数(7 至 3650)、**Clear statistics**。

按出口 IP 划分的流量是近似值:Tor 不会告知每个连接使用了哪个出口,因此端点的字节数会归到它上一次成功探测时所拥有的出口 IP。总量是精确的。相同的数据:`cirquora stats`、`cirquora stats exits`、`cirquora stats export`。

## Activity

一份实时的、有界的 Cirquora 事件日志(引擎、代理、健康、轮换、存储):包含级别、组件、消息。支持搜索、级别筛选(全部、info 及以上、警告与错误、仅错误)、组件筛选、暂停与恢复、跳到最新、复制事件。**Export diagnostics** 会生成一个不含机密的包(引擎状态、设置、近期事件),可用于错误报告;分享前请先阅读。日志绝不包含你的流量、目标地址或密码。保留的行数由 `limits.log_retention_rows` 决定。

## Settings

共十个分区。每个字段都记录在[配置参考](configuration.md)中。

| 分区 | 内容 |
|---|---|
| General | 语言、运行模式、启动时最小化、通知、关闭到托盘(默认关闭;由应用保存,不在设置数据库中)、停止后台服务 |
| Appearance | 主题、折叠侧边栏(立即生效) |
| Network | 默认出口国家、默认启用唯一出口 IP、通过 Tor 进行 DNS(见下方警告)、本地绑定信息、**GeoIP database**(状态、Check now、自动更新、下载路径、ASN 和 City) |
| Whole-system mode | 通道(8-22)、调度方式、通道轮换、IP 暴露防护、局域网豁免、IPv6、出口国家、自动连接,以及 **Restore network**([设置参考](configuration.md#整机模式设置)) |
| Tor Engine | Arti、Tor (C) 或 Mock,引擎状态,所选引擎支持的功能 |
| Health Monitoring | 检查间隔、自动重连 |
| Privacy & Security | 遥测(永久关闭)、机密信息、安全模型及其局限 |
| Integrations | 可选的本地 HTTP API:开关和端口 |
| Advanced | 资源限制、配置文件导出(JSON 或 TOML)与导入 |
| About | 版本、**Updates**(Check now、自动检查、Stable 或 Beta 通道;在首个签名发布版本之前不启用,参见[配置](configuration.md#更新桌面应用))、许可证、负责任地使用、非官方声明、GeoLite2 署名 |

大多数分区中的更改是暂存的:使用页脚中的 **Save changes**、**Discard changes** 或 **Reset to defaults**。Appearance 和语言会立即生效。

### GeoIP 数据库

每个出口 IP 的国家、网络和(可选的)城市来自存储在你电脑上的 MaxMind GeoLite2 数据库;不会在线查询。**你无需做任何事:**首次启动时应用会下载数据库(状态栏显示 “Downloading GeoIP database…”,Locations 也显示同样的内容),之后每次启动以及每天一次检查是否有更新的版本,在后台安装,并用一条小提示告知你一次(“GeoIP database updated automatically”;若开启了通知,还会有系统通知)。设置 -> Network -> GeoIP database 显示构建日期、上次检查和一个 **Check now** 按钮。默认情况下下载经由 Tor,因此 GitHub 永远看不到你的 IP 地址;**Direct** 是需要主动选择的选项,会让它看到(界面会给出警告)。如果下载失败,应用会说明原因,保留旧数据库并自行重试;在此期间出口国家来自 Tor 引擎。GeoIP 数据是统计性的,可能有误,城市尤其如此。

## 整机模式、保护与恢复

整机模式(实验性)无需对每个程序做任何设置,就能把**本机所有 TCP 流量**送入 Tor。完整指南:[system-mode.md](system-mode.md)。要点如下:

1. **只需安装一次 helper。** 所有会改变网络的操作(防火墙规则、TUN 设备、路由、解析器)都由小型特权 helper `cirquora-netd` 完成;应用和守护进程无需管理员权限即可运行。**Home** 上的首次 Connect 会提示安装它。没有它时,Connect 会以 `helper_missing` 失败,并且不会更改任何内容。helper 的安装包尚未包含在任何发布版本中,参见 [system-mode-install.md](../../system-mode-install.md)。
2. 在 **Home** 上 **Connect**(选择 *Whole system*),或使用 `cirquora system connect`。先安装规则并加以测量,然后启动隧道,最后应用等待各通道就绪。状态:*connected*(所有通道存活)、*degraded*(部分存活)、*blocked*(没有存活,保护会切断网络)。
3. **IP 暴露防护**(默认开启)是位于操作系统防火墙中的终止开关(kill switch)。如果 Tor 停止工作,你的应用会**没有网络**,而不是悄悄使用你的真实连接。这是保护在起作用,而不是缺陷。规则存在于内核中:它们在应用、守护进程或 helper 崩溃后依然保留,并且在连接状态下正常关闭守护进程后,机器会一直处于阻断状态,直到你重新连接、断开连接或执行恢复。保护**关闭**时,Tor 故障会暴露你的真实 IP 地址;应用每次都会要求确认。
4. **仍然不起作用的部分。**UDP(QUIC、VoIP、游戏、局域网之外的 NTP)被阻断;IPv6 默认被阻断;屏蔽 Tor 出口的服务会屏蔽你;应用保留其指纹,而无论 IP 是什么,已登录的账号都会识别出你;其他设备和桥接的虚拟机不在覆盖范围内。参见[局限](system-mode.md#局限它不能保护什么)。
5. **平台。**仅在 Linux 容器实验环境中通过实际运行验证过。macOS 和 Windows 后端已存在,但**从未在真实系统上运行过**;请不要依赖它们。
6. **C Tor。**在保护开启时,使用 C Tor 引擎的连接会被拒绝(`relay_list_incomplete`),因为它无法列出自己拨出的每一个中继;请使用 Arti,或在命令行中为一次连接接受更弱的防火墙放行([原因](../../relay-allowlist.md))。

### 恢复:找回网络

按优先顺序:

1. 在 Home 上 **Disconnect**(按相反顺序撤销,安全)。
2. **Restore network**:Home 上阻断横幅中的按钮、Settings -> Whole-system mode 中以及托盘菜单中的按钮,或 `cirquora system restore`。它会移除 Cirquora 安装的每一条规则、路由、TUN 设备和 DNS 覆盖,会要求确认,重复执行是安全的,并且**无需守护进程即可工作**(此时命令会自行运行独立的 `cirquora-restore` 代码,并需要管理员权限)。此后你的真实 IP 会暴露给所有应用。`cirquora system restore --dry-run` 会打印将要移除的内容,且不做任何更改。
3. 独立的 `cirquora-restore` 工具,以及随它一起提供的安全模式说明 `RESTORE.txt`([system-mode-install.md](../../system-mode-install.md#5-the-emergency-binary-cirquora-restore))。

卸载应用和 helper 同样会移除规则、路由和驱动。症状与解决办法:[故障排查](troubleshooting.md#整机模式)。

## 导出代理池

Proxies -> Actions -> **Export pool as list...**(或使用命令面板,或 **Export selected as list...**)。选择 **URL**(`socks5://127.0.0.1:10801`;HTTP CONNECT 端点列为 `http://127.0.0.1:10803`)、**host:port**(`127.0.0.1:10801`)或 **For apps**,然后复制或 **Save as file**。各行按端口排序。**For apps** 会显示可直接复制的 curl、Python requests、Node.js、Firefox、Chrome / Edge 和 proxychains 配置片段,基于端口最小的那个端点生成(替换端口即可使用其他端点)。需要用户名和密码的端点在列表中不带凭据;对话框会告诉你有多少个这样的端点,片段中带有 `USER:PASS` 占位符。使用该列表的方法见 [using-with-other-software.md](using-with-other-software.md)。

## 运行模式:Desktop 与 Background

| 模式 | Manager 的运行位置 | 关闭窗口时 |
|---|---|---|
| Desktop | 应用内部 | 端点停止 |
| Background | 由应用启动的 `cirquora-daemon` | 端点继续运行;Settings -> General 中有 **Stop background service** |

无界面使用指的是不带应用、只用守护进程和 CLI。运行模式的更改在应用下次启动时生效。**Close to tray** 会隐藏窗口而不是退出;在 Linux/GNOME 上托盘可能不可见,参见[故障排查](troubleshooting.md#窗口消失了我找不到它linuxgnome)。
