> 本文翻译自英文原文(`docs/README.md`);如有出入,以英文版本为准。因本目录的 `README.md` 对应项目根目录的 README,文档索引在此以 `index.md` 命名。

# Cirquora 文档

Cirquora 是一个跨平台的编排器,用于管理由本地 Tor 代理(SOCKS5 与 HTTP CONNECT)组成的代理池:出口 IP 互不相同,一键“New IP”,并可按端点控制出口国家,另有带“终止开关(kill switch)”的实验性整机模式(whole-system mode)。它处于 pre-alpha 阶段:代理池已在 macOS 上验证(无界面部分也在 Linux 容器中验证);整机模式属于实验性功能,仅在 Linux 容器实验环境中验证过。请先阅读[项目 README](README.md),了解概览、架构图以及坦率的局限性说明。

## 阅读顺序

| 如果你想…… | 请阅读 |
|---|---|
| 首次构建并运行 | [快速上手](getting-started.md) |
| 了解每个界面(Home、Lanes、Overview、Proxies、Groups、Locations、Statistics、Activity、Settings)、唯一 IP、轮换、地理配置文件 | [用户指南](user-guide.md) |
| 让整台电脑走 Tor(实验性)、理解保护机制、恢复网络 | [整机模式](system-mode.md)、[安装 helper](../../system-mode-install.md)、[桌面应用](../../system-mode-desktop.md) |
| 了解 Cirquora 记录了哪些使用数据(以及绝不记录什么) | [统计](statistics.md) |
| 把代理池接入 curl、浏览器、Python、Node、proxychains、Docker 应用 | [在其他软件中使用代理池](using-with-other-software.md) |
| 用脚本控制 | [CLI 参考](cli.md)、[HTTP API](../../api.md)、[OpenAPI](../../openapi.yaml) |
| 查阅某项设置或配置文件字段 | [配置参考](configuration.md) |
| 解决问题 | [故障排查](troubleshooting.md) |
| 快速获得答案(唯一性、限制、后端、隐私、更新、整机模式) | [常见问题](faq.md) |
| 理解其工作原理 | [架构](architecture.md)、[整机模式架构](../../system-mode-architecture.md)、[design-notes.md](../../design-notes.md) |
| 参与贡献 | [开发指南](../../development.md)、[构建](../../building.md)、[交叉编译](../../cross-compilation.md)、[模糊测试](../../fuzzing.md)、[CONTRIBUTING](../../../CONTRIBUTING.md) |
| 发布版本 | [发布流程](../../release-process.md)、[安装与验证矩阵](installing.md)、[CI](../../ci.md)、[更新器](../../updater.md)、[Windows 构建说明](../../windows-build-notes.md) |
| 了解已完成与待完成的工作 | [路线图](../../roadmap.md) |

## 整机模式(实验性)

| 文档 | 内容 |
|---|---|
| [system-mode.md](system-mode.md) | 用户指南:工作原理、启用、保护、通道(lane)、设置、限制、恢复。开篇说明哪些已验证、哪些未验证 |
| [system-mode-install.md](../../system-mode-install.md) | 各操作系统上的 helper 安装、权限、开机重新布防、应急工具 `cirquora-restore` |
| [system-mode-desktop.md](../../system-mode-desktop.md) | Home 界面、托盘、通知、退出规则、helper 打包 |
| [system-mode-architecture.md](../../system-mode-architecture.md) | 编排器:状态机、连接顺序、中继允许列表循环、漂移处理、不变式 |
| [system-mode-threat-model.md](../../system-mode-threat-model.md) | 泄漏清单、不变式、坦率的局限性 |
| [system-mode-linux.md](../../system-mode-linux.md) | Linux 后端与 Docker 泄漏实验环境(唯一经实际运行验证的平台) |
| [system-mode-macos.md](../../system-mode-macos.md)、[system-mode-windows.md](../../system-mode-windows.md) | macOS(pf、utun)与 Windows(WFP、Wintun)后端:仅编译并做过 dry-run;验收清单 |
| [relay-allowlist.md](../../relay-allowlist.md) | 引擎告知防火墙的中继范围(Arti 精确,C Tor 部分) |

## 参考资料与实测依据

| 文档 | 内容 |
|---|---|
| [Arti 后端说明](../../arti-backend-notes.md) | 能力、局限、实机测试结果以及出口唯一代理池的测量数据 |
| [C Tor 后端说明](../../ctor-backend-notes.md) | 进程模型、按端点选择出口、局限、实机验证 |
| [Soak 测试结果](../../soak-results.md) | 真实 Tor 容量爬升(10、25、50 个端点)与 12 至 15 分钟的小型 soak;发现的缺陷。没有 24 小时结果 |
| [唯一性](../../uniqueness.md) | “出口 IP 互不相同”这一目标的模型与实测成色 |
| [性能](../../performance.md) | 基准测试方法与 mock 后端结果(不代表 Tor 的性能) |
| [统计](statistics.md) | 统计功能说明 |
| [Linux 验证](../../linux-verification.md) | x86_64(模拟)构建、软件包、干净容器安装、Docker 镜像、systemd |
| [macOS 验证](../../macos-verification.md) | DMG、签名、单实例 |
| [Windows 构建说明](../../windows-build-notes.md) | Windows 仅做过交叉编译,从未运行 |
| [无障碍](../../accessibility.md) | 桌面 UI 的 WCAG 2.2 AA 检查与未解决的问题 |
| [CSP](../../csp.md) | 桌面 UI 的内容安全策略 |
| [更新器](../../updater.md) | 签名自动更新设计;在配置密钥之前不启用 |
| [路线图](../../roadmap.md) | 阶段、已完成与待完成的事项 |
| [更新日志](../../../CHANGELOG.md) | 变更内容 |



## 术语

在 Cirquora 的代码、UI 和文档中,这些术语绝不可互换:**代理端点(proxy endpoint)**(一个本地监听器)、**Tor 客户端(Tor client)**(共享的引擎实例)、**线路(circuit)**(穿过 Tor 中继的路径)、**流(stream)**(一条被代理的连接)、**出口中继(exit relay)**(最后一跳中继)、**出口 IP(exit IP)**(目标站点看到的地址;一种观察结果)。参见 [architecture.md](architecture.md#术语)。

## 翻译

英文为源语言。各语言的翻译按 `zh-CN`、`ru`、`es`、`pt-BR`、`fr`、`de`、`ja`、`ko` 在 `docs/i18n/<code>/` 下镜像本目录树;翻译可能滞后于英文文本,如有出入以英文为准。`docs/assets/` 中的截图为各语言共用。

## 约定

- 实测事实都会标明测量了什么、在哪里测量以及如何测量;未经测试的平台会如实说明。
- 除非图注另有说明,截图均来自 UI 的开发用后端,显示的是示例数据。
- 并非 Tor Project 官方产品;“Tor”是 Tor Project, Inc. 的商标。
