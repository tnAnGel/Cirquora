> 本文翻译自英文原文;如有出入,以英文版本为准。

<div align="center">

<img src="../../assets/logo.svg" alt="Cirquora 标志" width="120" height="120">

# Cirquora

**一个由本地 Tor 代理组成的代理池:出口 IP 互不相同,一键“New IP”,并可按端点控制出口国家。也可以让整台电脑带着终止开关(kill switch)走 Tor(实验性)。**
既可作为桌面应用运行,也可作为无界面服务 7×24 小时运行。

[![License: MIT](https://img.shields.io/badge/license-MIT-2ea44f.svg)](../../../LICENSE)
[![Rust](https://img.shields.io/badge/rust-stable%20%E2%89%A5%201.94-dea584.svg?logo=rust&logoColor=white)](../../building.md)
[![Tauri 2](https://img.shields.io/badge/desktop-Tauri%202-24c8db.svg?logo=tauri&logoColor=white)](../../../apps/desktop)
[![Status: pre-alpha](https://img.shields.io/badge/status-pre--alpha-orange.svg)](../../roadmap.md)
[![Verified on: macOS](https://img.shields.io/badge/proxy%20pool%20verified%20on-macOS%20(Apple%20Silicon)-lightgrey.svg?logo=apple&logoColor=white)](installing.md)
[![Whole-system mode: experimental](https://img.shields.io/badge/whole--system%20mode-experimental%2C%20Linux%20verified-orange.svg)](system-mode.md)

[English](../../../README.md) · **简体中文** · [Русский](../ru/README.md) · [Español](../es/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Français](../fr/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [한국어](../ko/README.md)

</div>

<p align="center">
  <img src="../../assets/screenshot-proxies.png" alt="打开检查器的 Cirquora“Proxies”界面" width="900"><br>
  <sub>带检查器的“Proxies”界面。截图为 UI 连接<b>开发用后端(示例数据)</b>时的画面,并非真实的 Tor 网络。拍摄于 2026-12-04。</sub>
</p>

> **Beta(首个公开版本 0.9.8)。** 代理池模式仅在 macOS(Apple Silicon)上得到完整验证;在 Linux 上只运行了命令行守护进程和 CLI(arm64,以及模拟运行的 x86_64),使用 Debian 12 容器中的真实 Tor。**“整个系统”模式是实验性的:** 其 Linux 后端在 Docker 容器中通过了带抓包的泄漏实验室测试(从未在真实桌面或真实网卡上运行),**macOS 和 Windows 后端从未在真实系统上运行过**,在 Windows 上这里没有做过任何测试(仅交叉编译)。发布文件由发布工作流在推送版本标签时生成(第一个是 `0.9.8`,带未签名安装包的预发布版本;见[快速开始](#快速开始));如果本仓库的 Releases 页面还没有发布版本,请从源码构建。接口仍可能变化。各平台和各功能的详细情况见[状态](#状态与验证)。

> **并非 Tor Project 官方产品。** Cirquora 是独立项目,与 Tor Project 没有隶属、认可或赞助关系。“Tor”是 Tor Project, Inc. 的商标。

## 简介

许多工具都需要代理:爬虫、测试框架、浏览器、下载管理器、机器人、QA 测试套件。Cirquora 为你提供**一个由本地代理端点(proxy endpoint)组成的代理池**,每个端点使用 SOCKS5 或 HTTP CONNECT(按端点选择),例如 `127.0.0.1:10801`、`127.0.0.1:10802`……每个端点都把流量经由 Tor 转发,并与其他端点相互隔离,因此不同端点使用不同的线路(circuit)。Cirquora 会**测量每个端点的出口 IP**;当两个端点落在同一个出口 IP 上时,它会轮换其中一个,直到代理池中的出口 IP 互不相同。

之后你可以:

- 让任意软件使用任意端点(`socks5h://127.0.0.1:10801`),或一键把整个代理池导出为列表;
- 点击 **New IP**,为单个端点、一组选中的端点或整个代理池换取新的出口 IP,其余端点保持原样;
- 将端点固定到指定的出口国家(允许列表、排除列表,严格模式或尽力而为模式);
- 以守护进程形式无人值守运行(提供了 systemd 单元、macOS LaunchAgent 安装脚本和 Docker 镜像;systemd 单元尚未在真实主机上运行过),通过 CLI 控制,或使用桌面 UI。

所有端点共用一个 Tor 客户端(Tor client):1000 个端点的代理池是 1000 个本地监听器,而不是 1000 个 Tor 进程。

**整机模式(whole-system mode,实验性)。**无需让每个程序都指向某个端点,**Home** 界面上的一个按钮就会让这台电脑的所有 TCP 流量走 Tor,经由 Tor 回答 DNS,阻断 UDP 和 IPv6,并且(在默认开启的 **IP 暴露防护(IP exposure protection)**下)宁可切断网络,也绝不回退到直连。它需要一个小型特权 helper(`cirquora-netd`),并并行运行 8 至 22 个 Tor 身份(“通道”,lane)。使用前请阅读 [system-mode.md](system-mode.md) 及其[局限](system-mode.md#局限它不能保护什么);它在 macOS 和 Windows 上**未经验证**。

## 功能特性

| | |
|---|---|
| **出口唯一的代理池** | 测量每个端点的出口 IP,检测重复(`dup` 徽标、`UNIQUE` 列),并自动轮换发生冲突的两个端点中较新的一个。尽力而为,参见[唯一性如何实现](#唯一性如何实现及其局限)。 |
| **New IP** | 可通过 UI 作用于单个端点、选中项、分组或整个代理池;可通过 CLI(`cirquora rotate`);可选的 HTTP API 一次针对一个端点。其他端点保持各自的线路。 |
| **自动轮换与粘性轮换** | 每 N 秒换一次 New IP(最小 30 秒),或使用“sticky(粘性)”尽可能长时间保持同一 IP(粘性端点同样不参与唯一性轮换)。 |
| **按端点设置出口国家** | 允许列表与排除列表;严格模式在无法满足时直接失败而不放宽。支持已保存的地理配置文件(geo profile)、分组默认值及按端点覆盖。 |
| **两种 Tor 后端** | Arti(纯 Rust,默认)与 C Tor 二进制,二者位于同一个 `TorEngine` 接口之后。参见[对比](#arti-与-c-tor-对比)。 |
| **SOCKS5 与 HTTP CONNECT** | 默认仅监听环回地址;DNS 在出口中继(exit relay)处解析。不会静默回退到直连。环回和私有的目标地址会被拒绝。 |
| **健康检查与恢复** | 九状态健康状态机、主动出口探测、带熔断器的有界退避。**自动恢复**(默认开启,可按代理或分组设置)会以缓慢、永不放弃的节奏重启失败的端点,并且绝不会重启你自己停止的端点。单个端点故障不会影响其他端点。 |
| **桌面、守护进程、CLI** | Tauri 2 + React UI(深色、浅色或跟随系统的主题;英文与俄文;国家旗帜),无界面的 `cirquora-daemon`,支持 `--json` 的可脚本化 `cirquora` CLI。 |
| **本地 GeoIP** | 出口的国家和网络(ASN)通过 GeoLite 数据在你的电脑上解析(城市是需要主动开启的选项,约 50 MB)。首次启动时经由 Tor 下载并自动更新;不会向任何查询服务发送数据。参见 [design-notes.md](../../design-notes.md#geoip-database)。 |
| **导出给其他软件使用** | `socks5://127.0.0.1:PORT` 或 `host:port` 行;UI 可复制适用于 curl、Firefox、Chrome、Python、Node 和 proxychains 的现成片段;Docker 用法见[指南](using-with-other-software.md)。 |
| **整机模式**(实验性) | **Home** 上的一键“Connect”:这台电脑的所有 TCP 都走 Tor,DNS 经由 Tor 作答,UDP 和 IPv6 被阻断,可选局域网豁免。自带 TUN 设备和用户态 TCP 栈,无需逐个应用设置。[指南](system-mode.md)。 |
| **通道(Lanes)** | 8 至 22 个长期存在的 Tor 身份,各有自己的线路;新连接分散到它们之上(sticky 或 round robin),失效的通道会被替换,重复的出口 IP 会被标记。**Lanes** 界面和 `cirquora system lanes`。 |
| **IP 暴露防护** | 位于操作系统防火墙中的终止开关(kill switch),整机模式下默认开启:如果 Tor 不可用,网络会被阻断,而不是泄漏。状态从真实的规则中读回。关闭它需要显式确认。`cirquora system restore` 可以找回网络,即使没有守护进程。 |
| **统计(Statistics)** | 一份本地的、基于测量的记录:发现和使用的出口 IP、按小时、端点和出口划分的流量、身份变更和探测结果,带有 SVG 图表库(面积图、柱状图、环形图、热力图、直方图)和 JSON/CSV 导出。绝不记录目标地址或客户端。[详情](statistics.md)。 |
| **默认安全** | 仅属主可访问的本地控制套接字、仅环回监听、凭据存放在系统密钥库(无界面主机上用环境变量)、无遥测。参见[安全模型](#安全模型)。 |

## 截图

<table>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-home.png" alt="已连接整机模式的 Home 界面"></td>
    <td width="50%"><img src="../../assets/screenshot-lanes.png" alt="Lanes 界面"></td>
  </tr>
  <tr>
    <td align="center"><sub>Home:一个按钮、模式选择、IP 暴露防护</sub></td>
    <td align="center"><sub>Lanes:整机模式的 Tor 身份</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-stats.png" alt="Statistics 界面"></td>
    <td width="50%"><img src="../../assets/screenshot-overview.png" alt="Overview 界面"></td>
  </tr>
  <tr>
    <td align="center"><sub>Statistics(示例数据在应用中标注为 “Demo data”)</sub></td>
    <td align="center"><sub>Overview</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-settings.png" alt="Settings 界面"></td>
    <td></td>
  </tr>
  <tr>
    <td align="center"><sub>Settings</sub></td>
    <td></td>
  </tr>
</table>

<sub>深色主题,拍摄于 2026-12-04,针对 UI 的**开发用后端(模拟数据和模拟的 helper)**,标题栏中标注为 “Dev backend”。图中显示的 IP 地址、通道和数字都是示例数据,并非真实的 Tor 网络,也不是真实的网络变更。针对真实 Tor 的运行结果见下方命令行输出。</sub>

## 架构

<p align="center">
  <img src="../../assets/architecture.svg" alt="Cirquora 架构：您的软件连接到本地代理端点；端点通过一个共享的 TorEngine（Arti 或 C Tor）打开流，进入 Tor 网络并到达目标网站；Manager 控制端点和引擎；桌面应用、CLI 和 HTTP API 通过 IPC 控制 Manager" width="100%">
</p>

一个 Tor 客户端,多个端点,每个端点一个隔离标识(isolation key)。更多内容见 [architecture.md](architecture.md)。

**整机模式**为同一个引擎增加了第二种前端:操作系统的流量进入一个 TUN 设备,用户态 TCP 栈把它转成流,这些流被分散到共享引擎上的 8 至 22 个通道。特权 helper `cirquora-netd`(一个独立的进程)负责安装防火墙终止开关、TUN 设备、路由和 DNS 设置;守护进程本身不需要管理员权限。

<p align="center">
  <img src="../../assets/system-mode-path.svg" alt="整机模式：所有应用进入一个 TUN 设备；Cirquora 守护进程中的用户态 TCP 栈把流分散到共享 TorEngine 上的通道，进入 Tor 网络；特权 helper cirquora-netd 创建 TUN 设备并安装防火墙终止开关；cirquora-restore 在没有守护进程的情况下移除所有内容" width="100%">
</p>

设计:[system-mode-architecture.md](../../system-mode-architecture.md)、[design-notes.md](../../design-notes.md#whole-system-mode),威胁模型 [system-mode-threat-model.md](../../system-mode-threat-model.md)。

## 唯一性如何实现及其局限

Tor 按带宽加权选择出口中继,并且**不承诺**两条线路会得到不同的出口。随着代理池变大(生日效应),或某个国家策略只剩很少的出口时,冲突就很可能发生。因此 Cirquora 不假定唯一性,而是去测量并强制保证它:

1. 端点就绪后,Cirquora 通过该端点自己的隔离标识发送一个小型明文 HTTP 请求,并记录观察到的**出口 IP**。
2. 它维护一份*正在提供服务*的端点的登记表 `出口 IP -> 端点`。如果新的出口 IP 已被占用,较新的端点会获得**新的隔离标识**(新线路,其他端点不受影响)并再次探测,最多尝试 8 次。
3. 如果始终无法得到唯一的出口 IP(例如代理池大于其国家策略下可用的出口数量),该端点仍保持运行,但会被标记为**降级(degraded)**并附带明确的提示信息。它从不假装一切正常。
4. 状态中的 `exit_unique` 始终是**测得**的状态:唯一、重复或未知。

这种做法的效果取决于代理池的规模和国家策略:对出口中继很少的国家使用严格策略,无法让一个大型代理池得到互不相同的 IP。预期的冲突率、各国上限以及实机检查见 [docs/uniqueness.md](../../uniqueness.md)。

这**不能**给你的保证:

- 没有保证。唯一性是尽力而为,可能失败或短暂失效(例如 Tor 自行替换了过期线路)。
- 端点轮换时,已有连接仍沿用旧线路;只有新连接才使用新线路。
- 两个不同的 IP 可能属于同一运营者或同一个 /16 网段。“IP 不同”不等于“运营者不同”。
- 守护进程报告的 IP 是探测所见,而探测是一个明文 HTTP 请求,因此承载它的出口中继可能报告一个虚假的 IP。在实机运行中,经 SOCKS5 端点发出的 `curl` 请求有时会从与最近一次探测结果不同的 IP 出口(见下方的抓取结果;很可能是探测与请求之间线路被替换了)。请把报告的出口视为一次观察结果。代理池测试的实测结果见 [docs/arti-backend-notes.md](../../arti-backend-notes.md)。
- 出口国家来自 GeoIP 数据(本地 GeoLite 数据库,在其下载完成之前使用 Tor 引擎自身的表),可能有误。
- 本产品包含由 MaxMind 创建的 GeoLite 数据,可从 <https://www.maxmind.com> 获取。数据库在运行时下载,不属于本仓库。

## 快速开始

> **刚接触?请看 [INSTALL.md](INSTALL.md):** 分步说明如何在 macOS、Linux 和 Windows 上下载发布版或从源码构建,并包含确认可用的检查。下面各节是简短版本。

**发布包**(适用于 macOS、Linux 和 Windows 的桌面安装包,以及 CLI + 守护进程压缩包)会附在从 `0.9.8` 起每个版本标签对应的 GitHub 预发布版本上;文件名、校验和验证,以及未签名构建所需的 Gatekeeper/SmartScreen 步骤见 [installing.md](installing.md)。如果还没有发布版,请从源码构建:Rust stable(至少 1.94,这是已锁定的依赖项所需要的);桌面应用还需要 Node.js 20.19+ 或 22 LTS,以及 [Tauri 2 先决条件](https://v2.tauri.app/start/prerequisites/)。详细说明见:[getting-started.md](getting-started.md) 和 [docs/building.md](../../building.md)。

### 桌面应用

```sh
git clone https://github.com/tnAnGel/Cirquora.git && cd Cirquora
cd apps/desktop/ui && npm ci && cd ../src-tauri
cargo install tauri-cli --version "^2" --locked
cargo tauri dev                      # 或:cargo tauri build
```

在 **Proxies -> New proxy** 中创建代理,在 **Overview** 中启动引擎,启动该代理,然后复制它的端点地址;或者在 **Home** 上选择 *Proxy pool* 后点击 **Connect**。使用开发用后端(在 `apps/desktop/ui` 中运行 `npm run dev`)时,UI 只显示示例数据,整机模式是模拟的(标注为 “Dev backend”)。

### 整机模式(实验性)

只需安装一次特权 helper(应用会在首次 Connect 时提示;命令行步骤见 [docs/system-mode-install.md](../../system-mode-install.md)),然后在 **Home** 上选择 *Whole system* 后点击 **Connect**,或者:

```sh
cirquora system connect            # 12 个通道(已保存的数量),IP 暴露防护开启
cirquora system status
cirquora system disconnect         # 或者,如果有任何东西卡住:
cirquora system restore            # 移除每一条规则、路由、TUN 设备和 DNS 覆盖;无需守护进程即可工作
```

请先阅读 [system-mode.md](system-mode.md)。Linux 后端在 Docker 泄漏实验环境和一台真实的 Debian 12(arm64)虚拟机(带 systemd 和真实 Tor)上验证过([linux-verification.md](../../linux-verification.md));**请暂时不要依赖 macOS 或 Windows**(从未在真实系统上运行过)。目前没有打包好的发布版本;用 `scripts/build.sh` 构建的桌面应用包自带 helper 二进制文件,**Install background service** 按钮会安装它们([docs/system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources))。

### 构建脚本

`scripts/build.sh`(macOS、Linux)和 `scripts\build.bat`(Windows)会为一个或多个平台构建 UI、桌面应用、守护进程和 CLI,并把产物和 `SHA256SUMS` 写入 `dist/<version>/<os>-<arch>/`:

```sh
scripts/build.sh                      # 在终端中:交互式菜单;否则构建宿主平台
scripts/build.sh --list               # 本机能原生构建或交叉编译哪些平台
scripts/build.sh linux-x86_64 --component daemon,cli
scripts/build.sh check                # fmt、clippy、测试、UI lint/typecheck/测试
```

桌面安装包只能在各自的操作系统上原生构建;其他平台通过交叉编译得到命令行二进制文件(macOS:Linux 和 Windows 需要安装 zigbuild / xwin)。CLI 和守护进程针对另外五个目标的交叉构建是在 macOS 上产出的,其中两个 Linux 目标在容器中运行过;Windows 和 macOS x86_64 的从未运行过。只有 macOS arm64 构建被完整地端到端运行过;参见 [docs/building.md](../../building.md) 和 [docs/cross-compilation.md](../../cross-compilation.md)。对于桌面应用包,该脚本会用 `scripts/system/stage-helper-bins.sh` 暂存 helper 二进制文件(`cirquora-netd`、`cirquora-restore`、`cirquora-gateway`、`cirquora-daemon`)(参见 [docs/system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources))。

### 守护进程与 CLI

```sh
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon &                 # 在前台运行;作为服务请使用 systemd 或 Docker
target/release/cirquora status
```

### Docker(无界面守护进程)

```sh
docker build -t cirquora-daemon .
docker run -d --name cirquora --read-only --tmpfs /tmp --cap-drop ALL \
  --tmpfs /run/cirquora:uid=10001,gid=10001,mode=0700 \
  -v cirquora-data:/var/lib/cirquora cirquora-daemon
docker exec cirquora cirquora --socket /run/cirquora/cirquora.sock status
```

检查于 2026-12-03(arm64,OrbStack):镜像可以构建,守护进程可以启动,Arti 引擎开始引导;没有 `--tmpfs /tmp` 时,`--read-only` 容器无法绑定其套接字。经由容器的端点流量没有测试,linux/amd64 也没有测试。端点监听的是容器**内部**的环回地址。要从宿主机访问它们,需要显式启用带认证的外部访问(参见 [getting-started.md](getting-started.md#docker) 和 [design-notes.md](../../design-notes.md#security-boundaries))。

## CLI 实战

在**真实 Tor 网络**上的三个端点组成的代理池(Arti 后端,macOS Apple Silicon,2026-12-03 的一次运行,release 构建,全新的临时数据目录;抓取时使用了端口 45801-45803)。输出为原样,只是所示的 `list` 输出取自 `start` 之后约 25 秒:

```console
$ cirquora config import pool.json
applied: 3 added, 0 updated, 0 removed
$ cirquora start --all
ok    pool-1 (127.0.0.1:45801) -> ready
ok    pool-2 (127.0.0.1:45802) -> ready
ok    pool-3 (127.0.0.1:45803) -> ready
$ cirquora list
ID  STATUS   NAME    GROUP  LOCAL            EXIT  EXIT IP        UNIQUE  LATENCY  UPTIME
p1  healthy  pool-1  -      127.0.0.1:45801  NL    192.42.116.19  unique  2372ms   27s
p2  healthy  pool-2  -      127.0.0.1:45802  US    23.129.64.174  unique  3847ms   27s
p3  healthy  pool-3  -      127.0.0.1:45803  LU    107.189.8.181  unique  2193ms   27s
$ curl --socks5-hostname 127.0.0.1:45801 https://check.torproject.org/api/ip
{"IsTor":true,"IP":"171.25.193.132"}
$ curl -x http://127.0.0.1:45803 https://check.torproject.org/api/ip
{"IsTor":true,"IP":"107.189.8.181"}
$ cirquora rotate pool-1
ok    pool-1: 192.42.116.19 -> 45.66.35.42 (unique, 1 attempt(s))
$ cirquora daemon stop
daemon stopped
```

注意第一条 `curl` 命令:其出口 IP(`171.25.193.132`)与同一端点探测得到的 `192.42.116.19` 不同,原因如上文所述;而 HTTP CONNECT 端点(`pool-3`)与它的探测结果一致。`start` 之后立即执行 `list`,端点显示为 `ready` 且还没有出口;它们在首次出口探测之后变为 `healthy`。延迟列是穿过 Tor 的出口探测往返时间,并非速度测试。

整机模式,2026-12-04 的一次运行,使用**公共 Tor 网络上的真实 Arti 引擎**,但 helper 是 **mock** 的(这台机器上没有防火墙、路由或 DNS 变更),TUN 设备在内存中([docs/system-mode.md](system-mode.md#状态哪些已验证哪些没有))。它展示的是通道和出口,而不是一台受保护的机器:

```console
$ cirquora system status
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
Exit countries: AT, DE, FR, NL, SE, UA, US
Latency:      3046 ms (median of live lanes)
Blocked UDP:  0 packet(s) (Tor cannot carry UDP)
$ cirquora system lanes
LANE  STATE    EXIT IP          CC  LATENCY  FLOWS  IN     OUT   IP AGE  DUP
0     healthy  192.42.116.143   NL  3276 ms  0      888 B  56 B  15s     -
1     healthy  185.220.101.169  DE  3088 ms  0      0 B    0 B   15s     -
2     healthy  109.70.100.13    AT  2034 ms  0      0 B    0 B   16s     -
...
```

上面使用的代理池文件(`pool.json`)是一个配置文件(profile)(端口只是随便选的空闲端口);完整 CLI 见 [cli.md](cli.md):

```json
{"schema_version":1,"proxies":[
 {"id":"p1","name":"pool-1","listen_ip":"127.0.0.1","listen_port":45801,"protocol":"socks5"},
 {"id":"p2","name":"pool-2","listen_ip":"127.0.0.1","listen_port":45802,"protocol":"socks5"},
 {"id":"p3","name":"pool-3","listen_ip":"127.0.0.1","listen_port":45803,"protocol":"http_connect"}]}
```

## Arti 与 C Tor 对比

两个后端都位于同一个 `TorEngine` 契约之后,并由同一个 manager 使用。可在 **Settings -> Tor Engine** 中选择,或使用 `cirquora config set engine arti|c_tor`。

| | **Arti**(默认) | **C Tor** |
|---|---|---|
| 实现方式 | Rust 库,进程内运行 | 官方 `tor` 二进制,通过其控制端口启动并控制(整个引擎只有一个进程) |
| 安装 | 无需额外安装(构建需要 Rust 1.94+) | 必须安装 `tor` >= 0.4.7(位于 PATH,或通过 `CIRQUORA_TOR_BIN` 指定);仅用 0.4.9.17 做过实机验证 |
| 每个端点的出口国家 | 每条流(stream)一个国家;多个允许国家通过选取其一来模拟;排除列表为模拟实现 | 原生支持允许列表与排除列表;严格模式会对照真实出口国家进行验证,违规则关闭 |
| 每个端点的新身份 | 新的隔离令牌 | 新的 SOCKS 身份,以及由控制器构建的线路 |
| 端点很多时的启动开销 | 较低 | 每个新身份的线路构建在每个引擎内串行进行 |
| 网桥、可插拔传输、洋葱服务 | 此构建中未启用 | Tor 本身可以,但 Cirquora **尚未接入** |
| 成熟度 | Arti 为 0.x 版本,API 每月都会变动 | Tor 本身成熟,但这里的控制集成是新的 |
| 验证情况 | 在 macOS 上实机运行(20 个代理的代理池、严格 DE、轮换) | 在 macOS 上实机运行一次(52 个出口国家、严格 DE、轮换)加离线测试 |

详情与局限:[docs/arti-backend-notes.md](../../arti-backend-notes.md) 和 [docs/ctor-backend-notes.md](../../ctor-backend-notes.md)。

## 实测数据

以下是实测内容及其方法:

- **Cirquora 自身开销**(mock 后端、本地回显服务器、Apple M3 Max、每种规模运行 5 次):1000 个端点约 27 ms 启动完毕,空闲时约 48 MiB RSS 和 1015 个文件描述符,关闭后没有描述符或任务泄漏。这些数字**完全不能**说明 Tor 的速度。方法、表格和注意事项:[docs/performance.md](../../performance.md)。
- **真实 Tor、Arti、20 个端点的代理池**(一次运行,macOS):73 秒后 20 个端点中 20 个拥有互不相同的出口 IP(14 秒后为 19 个);对单个端点执行“New IP”耗时 1.9 秒;30 秒的自动轮换在 3 个周期中每个周期都会更换 IP;启用严格 `DE` 的 10 个端点在 65 秒后收敛为 10 个唯一 IP。10 个端点承载了 240 秒的 keep-alive 流量,0 次重置。来源和注意事项:[docs/arti-backend-notes.md](../../arti-backend-notes.md)。
- **容量爬升与小型 soak,真实 Arti**(一台机器,12 至 15 分钟,**不是** 24 小时的结果):10 个和 25 个端点在 12 至 18 秒内全部健康且出口互不相同;在 50 个端点时有一个端点因出口超时而失败,代理池用了约 10 分钟才达到 50 个中有 49 个出口互不相同;约 96% 至 100% 的轻量请求成功。尚未做过 24 小时的运行。发现和注意事项:[docs/soak-results.md](../../soak-results.md)。
- **未做强制时预期的重复出口**(来自真实共识的模型):25 个端点的代理池中至少出现一个重复的概率约为 52%,50 个时为 94%。表格、各国上限和实机检查:[docs/uniqueness.md](../../uniqueness.md)。
- 在公共网络上一次运行得到的数字会随共识(consensus)而变化,不构成保证。

## 安全模型

- **默认仅限本地。** 监听器绑定到 `127.0.0.1`。绑定非环回地址需要对每个端点显式启用,**并且**设置用户名和密码。
- **失败即关闭(fail closed)。** 如果 Tor 未就绪,或严格的国家策略无法满足,连接会失败;不存在回退到直连的路径。主机名在出口中继处解析,绝不在本地解析。
- **整机模式**增加了一个特权 helper(`cirquora-netd`),它是唯一被允许更改防火墙、路由、TUN 和 DNS 的进程;它通过仅属主可访问的本地套接字接入,校验每一份计划,并拒绝会破坏“先阻断,后建隧道”这一顺序的请求。终止开关存在于内核中,在应用、守护进程和 helper 崩溃后依然保留。坦率的局限和泄漏清单:[system-mode-threat-model.md](../../system-mode-threat-model.md)。
- **本地控制**使用 Unix 套接字,仅属主可访问(在 Windows 上为带受限 ACL 的命名管道,已编译但从未在 Windows 上运行)。可选的 HTTP API 位于 `http-api` cargo 特性之后(不在默认构建中),运行时默认关闭,仅限环回,并受 Bearer 令牌保护;参见 [docs/api.md](../../api.md)。
- **机密信息**(监听器密码)存放在系统密钥库中,在无界面主机上则存放在 `CIRQUORA_SECRET_<REF>` 环境变量中;导出文件、日志和诊断信息中都不含机密。**无遥测。**Cirquora 自己发出的请求只有 GeoIP 数据库下载(默认通过 Tor),以及在桌面应用中的更新检查,而更新检查在配置签名密钥之前处于未启用状态(不会发出任何请求)([docs/updater.md](../../updater.md))。桌面 UI 在严格的内容安全策略(CSP)下运行([docs/csp.md](../../csp.md))。统计数据保留在你的电脑上,绝不记录目标地址或客户端([docs/statistics.md](statistics.md))。
- CI 工作流会运行 `cargo deny`、`cargo audit` 和 `npm audit`(每晚),但**所有工作流都尚未在 GitHub 上运行过**([docs/ci.md](../../ci.md))。漏洞请提交到 [SECURITY.md](../../../SECURITY.md)。

**Cirquora 不做的事:**

- 在**代理池模式**下它不是 VPN:只有你指向某个端点的软件才会经过 Tor,其他一切仍使用你的正常连接,也没有 kill switch(断网保护开关)。**整机模式**改变了这一点,但它是实验性的,只在 Linux 容器实验环境和一台 Debian 12 虚拟机中验证过,并且它**不是 Tor Browser**:UDP(QUIC、VoIP)无法工作,IPv6 被阻断,应用保留其指纹,而无论 IP 是什么,账号都会识别出你。参见其[局限](system-mode.md#局限它不能保护什么)。
- 它不是 Tor Browser,不提供浏览器指纹抵抗能力。
- 它不保证出口 IP 唯一或稳定。
- 它不会保护未加密的流量不被承载它的出口中继看到,也不会向你的 ISP 隐藏你在使用 Tor(Cirquora 中没有网桥或可插拔传输)。它不会对出口 IP 探测做认证(见上文)。
- 在代理池模式下,它无法阻止忽略代理设置的应用程序发生泄漏;在开启保护的情况下,整机模式就是对此的回答,但仍受上述局限约束。

完整模型请阅读 [docs/security.md](security.md)。

## 负责任地使用

Tor 是由志愿者运营的共享公共资源。请依照 [Tor Project 的准则](https://community.torproject.org/)使用 Cirquora:不要滥用第三方服务,不要对网站发起高频请求,不要收集或扫描 IP 地址,并遵守你所连接服务的条款。包含大量线路的代理池会成倍增加你给网络带来的负载;请保持其规模仅满足工作所需。Cirquora 不是用来规避服务对你施加的限制的工具,你需要为自己使用它的行为负责。

## 状态与验证

“已验证(Verified)”指它在这里被实际运行过,并且该行中链接的页面说明了具体方式。其他一切要么是能编译并有测试覆盖的代码,要么只是推理得出。目前没有发布过任何版本,没有签名,也没有在 CI 中运行过。

**按平台**

| 平台 | 代理池、守护进程、CLI | 桌面应用 | 整机模式 |
|---|---|---|---|
| macOS(Apple Silicon) | **已验证**(真实 Tor,两种引擎) | DMG 已构建、启动并正常退出;ad hoc 签名([macos-verification.md](../../macos-verification.md)) | 后端仅编译、dry-run 和单元测试;helper 从未在真实系统上安装或运行。**未验证**([system-mode-macos.md](../../system-mode-macos.md)) |
| Linux arm64 / x86_64 | 守护进程和 CLI 在 Debian 12 容器中使用真实 Arti 运行(x86_64 为模拟运行);systemd 单元已通过 `systemd-analyze` 验证,从未在真实主机上运行([linux-verification.md](../../linux-verification.md)) | 已构建 deb、rpm、AppImage;二进制文件在 Xvfb 下启动;**没有真实的桌面会话** | **实验环境加一台真实虚拟机**:nftables 终止开关、TUN、路由和 DNS 在带抓包判定依据的 Docker 容器中验证(参见 [system-mode-linux.md](../../system-mode-linux.md)),完整的已安装链路(helper、网关、引擎、12 条通道、真实 Tor、强制终止、重启、卸载)在一台 Debian 12 arm64 虚拟机上运行了约一小时;没有长时间浸泡测试、睡眠/恢复、NetworkManager 或物理网卡 |
| Windows | 仅交叉编译和 lint,**从未运行**([windows-build-notes.md](../../windows-build-notes.md)) | 此处从未构建 | WFP 和 Wintun 后端仅编译、fixture 和 dry-run 测试。**未验证**([system-mode-windows.md](../../system-mode-windows.md)) |

**按功能**

| 功能 | 状态 |
|---|---|
| 核心、引擎抽象、代理监听器、健康检查、指标、存储 | 已实现并经过测试 |
| Arti 后端 | 在 macOS 和 Linux 容器中实机验证 |
| C Tor 后端 | 在 macOS 上使用 Tor 0.4.9.17 实机验证,一次运行。在整机模式保护开启时它会被**拒绝**,因为其中继列表不完整([relay-allowlist.md](../../relay-allowlist.md));Arti 提供精确的列表 |
| 出口唯一的代理池、New IP、自动轮换、代理池导出 | 已实现;mock 测试加 Arti 实机运行 |
| 容量与 soak,真实 Tor | 10、25 和 50 个端点,12 至 15 分钟的小型 soak;**没有 24 小时的运行**([soak-results.md](../../soak-results.md)) |
| 守护进程、IPC、CLI、密钥库、`daemon stop` | 已实现;在 macOS 和 Linux 容器中测试过 |
| 本地 GeoIP 数据库 | 已实现;通过 Tor 下载,Country + ASN 于 2026-12-03 实机验证 |
| 统计(`cirquora stats`、Statistics 界面) | 已实现;有守护进程和 UI 测试;UI 只在其开发用后端上看过([statistics.md](statistics.md)) |
| 整机模式:编排、通道、DNS、TCP 栈 | 已实现;使用 mock helper、内存 TUN 和 mock 引擎测试;使用 mock helper 做过一次真实的 Arti 运行(8 个通道全部存活,经由协议栈得到一个 HTTP 200) |
| 特权 helper `cirquora-netd`、`cirquora-restore` | Linux:泄漏实验环境和一台真实虚拟机。macOS、Windows:**从未在真实系统上运行**。helper 的发布打包尚未完成 |
| 桌面 UI 与 Tauri 外壳 | 九个界面(Home、Lanes、Overview、Proxies、Groups、Locations、Statistics、Activity、Settings);严格的 CSP([csp.md](../../csp.md));对界面框架做过无障碍检查([accessibility.md](../../accessibility.md));流程由组件测试覆盖,并未在每个操作系统的真实窗口中驱动过 |
| 更新器 | 代码和测试已存在;在所有者提供签名密钥和首个发布版本之前**未启用**([updater.md](../../updater.md)) |
| 构建脚本(`scripts/build.sh`) | macOS arm64 端到端;针对另外五个目标的 CLI 和守护进程交叉构建在 macOS 上产出;`build.bat` 从未在 Windows 上运行 |
| 可选的 HTTP API(cargo 特性 `http-api`) | 部分实现(状态、代理、分组、GeoIP、统计、整机模式状态);参见 [docs/api.md](../../api.md) |
| Docker 镜像 | 在 arm64 和 amd64 上构建并启动;`--read-only` 需要 `--tmpfs /tmp`;未测试经由它的真实 Tor 流量 |
| 翻译(8 种语言) | 可能包含错误;以英文为准;欢迎提出更正 |
| 发布版本、已签名的安装包、托管运行器上的 CI | 暂无 |

路线图:[docs/roadmap.md](../../roadmap.md)。

## 文档

完整索引:[docs/README.md](index.md)。

| 文档 | 内容 |
|---|---|
| [分步安装](INSTALL.md) | 面向新手,按操作系统说明下载或构建 |
| [快速上手](getting-started.md) | 安装、第一个代理池、第一个请求 |
| [用户指南](user-guide.md) | 每个界面(Home、Lanes、Statistics 等)、唯一 IP 与轮换、地理配置文件、整机模式、恢复 |
| [整机模式](system-mode.md) | 指南、保护详解、局限、恢复;[安装 helper](../../system-mode-install.md)、[威胁模型](../../system-mode-threat-model.md)、[架构](../../system-mode-architecture.md) |
| [统计](statistics.md) | 记录什么、绝不记录什么、流量如何归属 |
| [在其他软件中使用代理池](using-with-other-software.md) | curl、浏览器、Python、Node、proxychains、Docker 应用 |
| [CLI 参考](cli.md) | 命令(包括 `system` 和 `stats`)、参数、退出码 |
| [HTTP API](../../api.md) 与 [OpenAPI](../../openapi.yaml) | 可选的本地 API |
| [配置参考](configuration.md) | 每项设置(包括 `system.*` 和 `stats.*`)、端点与分组字段、环境变量 |
| [故障排查](troubleshooting.md)与[常见问题](faq.md) | 端口被占用、引导、EMFILE、密钥库、托盘、缺少 helper、网络被阻断、恢复 |
| [架构](architecture.md) | 组件、术语、健康状态机 |
| [安全模型](security.md) | 边界、加固检查清单 |
| [开发指南](../../development.md) | 构建、测试、基准测试、实机测试脚本;[building.md](../../building.md) |
| [发布流程](../../release-process.md)、[安装](installing.md) | 打标签、CI、验证矩阵 |
| 实测依据:[soak](../../soak-results.md)、[唯一性](../../uniqueness.md)、[性能](../../performance.md)、[Arti](../../arti-backend-notes.md)、[C Tor](../../ctor-backend-notes.md)、[Linux](../../linux-verification.md)、[macOS](../../macos-verification.md) | 实测事实与局限 |
| [设计说明](../../design-notes.md) | 我们的选择及原因 |
| [CONTRIBUTING](../../../CONTRIBUTING.md)、[SECURITY](../../../SECURITY.md)、[CODE_OF_CONDUCT](../../../CODE_OF_CONDUCT.md)、[CHANGELOG](../../../CHANGELOG.md) | 项目政策 |

## 许可证

[MIT](../../../LICENSE)。包括 Arti 在内的第三方库保留各自的许可证。GeoLite 数据由 MaxMind 创建,在运行时按 MaxMind 的条款下载(参见 [design-notes.md](../../design-notes.md#geoip-database))。

## 作者

Maxim Belyakov · Telegram [@Namnes](https://t.me/Namnes) · 邮箱: darkzeit00@gmail.com

第三方声明:MaxMind 的 GeoLite 数据,flag-icons(MIT)国旗图标。见 [THIRD_PARTY_NOTICES.md](../../../apps/desktop/ui/THIRD_PARTY_NOTICES.md)。
