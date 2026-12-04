> 本文翻译自英文原文;如有出入,以英文版本为准。

# 安装

状态:**目前尚无发布版本。** Cirquora 处于 pre-alpha 阶段,因此需要从源码构建(参见 [getting-started.md](getting-started.md) 和 [building.md](../../building.md))。本页说明将会发布哪些内容、如何验证它们,以及平台验证矩阵。在下表中某个平台显示为“verified(已验证)”之前,请不要认为它受到支持。整机模式(实验性)在下文有单独的矩阵。

## 目录

- [验证矩阵](#验证矩阵)
- [验证下载内容](#验证下载内容)
- [各平台说明](#各平台说明)
- [无界面 / Docker / systemd](#无界面--docker--systemd)
- [数据位置](#数据位置)
- [卸载](#卸载)

## 验证矩阵

“已验证”指:发布工作流生成了构建产物,在该平台的真实硬件或干净的虚拟机上安装过,并且运行了核心场景(启动守护进程/应用、创建端点、经由 mock 或真实后端代理一个请求、干净地停止)。目前**没有任何平台上的安装包**经过验证。除安装包之外,源码构建已在 macOS(Apple Silicon)上运行过:守护进程、CLI、针对真实网络的两个 Tor 后端,以及一个调试版桌面构建。

| 平台 | 架构 | 安装包 | 状态 |
|---|---|---|---|
| Windows 10/11 | x86_64 | NSIS、MSI | 未测试 |
| Windows 11 | ARM64 | NSIS、MSI | 未测试 |
| macOS | Apple Silicon | DMG | 已在无界面环境下构建;DMG 已挂载,应用从副本启动,引擎达到 Ready,正常退出;仅有 ad hoc 签名(参见 [macos-verification.md](../../macos-verification.md));未在打包后的应用中检查经由代理端点的流量 |
| macOS | Intel | DMG | 未测试 |
| Linux | x86_64 | AppImage、DEB、RPM | 已在模拟的干净 amd64 容器中构建并安装(Debian 12、Ubuntu 24.04、Fedora;AppImage 已解压),应用在 Xvfb 下启动并完成 Arti 引导;**没有真实的 x86_64 硬件,没有真实的桌面会话**([linux-verification.md](../../linux-verification.md)) |
| Linux | ARM64 | AppImage、DEB、RPM | DEB 已构建(Debian 12 arm64 容器,15.7 MiB),按安装后的形式运行的二进制文件在 Xvfb 下启动;AppImage/RPM 未测试 |
| Linux | x86_64 | 无界面守护进程二进制 | 已从 macOS 交叉构建,并在 amd64 容器中构建;在干净容器中使用真实 Arti 运行(经由两个端点得到 `IsTor:true`);未在真实硬件上运行 |
| Linux | ARM64 | 无界面守护进程二进制 | 源码构建、CLI、mock 引擎以及真实 Arti 运行已在 Debian 12 容器中验证(以 root 和非特权用户身份);无安装包 |
| Docker | linux/arm64 和 linux/amd64 | 镜像 | 两者均已构建、健康并启动(amd64 为模拟运行);`--read-only` 需要配合 `--tmpfs /tmp`;未测试经由容器的真实 Tor 流量 |

### Linux 软件包包含什么

**DEB 和 RPM 只包含桌面二进制文件**(`/usr/bin/cirquora-desktop`、图标、desktop 文件和一个 GStreamer 插件)。它们**不**包含 `cirquora` CLI、`cirquora-daemon` 或整机模式 helper(`cirquora-netd`、`cirquora-restore`)。安装后,`cirquora` 不在你的 PATH 中:请从源码构建 CLI 和守护进程(`cargo build --release --locked -p cirquora-daemon -p cirquora-cli`),或使用 `scripts/build.sh` 生成的二进制文件。桌面应用内嵌了自己的管理器,因此不需要守护进程即可工作;CLI 需要守护进程,所以请使用 Background 运行模式,并另外安装 `cirquora-daemon`([getting-started.md](getting-started.md))。软件包的维护者字段是占位符。

### 整机模式矩阵(实验性)

helper 尚未包含在任何安装包中;参见 [system-mode-install.md](../../system-mode-install.md) 和 [system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources)。

| 平台 | 后端 | 状态 |
|---|---|---|
| Linux | nftables、策略路由、`ip tuntap` | 已在 Docker 泄漏实验环境中通过实际运行验证(Debian 12,抓包作为判定依据);安装脚本在容器中检查过;**从未在真实机器或真实网卡上运行**([system-mode-linux.md](../../system-mode-linux.md)) |
| macOS | pf、utun、`networksetup` | 仅编译、dry-run 和单元测试;**从未针对真实系统运行**([system-mode-macos.md](../../system-mode-macos.md)) |
| Windows | WFP、Wintun | 仅编译、fixture 和 dry-run 测试;**从未运行**([system-mode-windows.md](../../system-mode-windows.md)) |

## 验证下载内容

每个发布版本都会附带 `SHA256SUMS` 和 CycloneDX SBOM(Rust 和 npm)。

```sh
sha256sum -c SHA256SUMS --ignore-missing      # Linux
shasum -a 256 -c SHA256SUMS --ignore-missing  # macOS
Get-FileHash .\Cirquora_x64-setup.exe -Algorithm SHA256   # Windows PowerShell
```

与文件一同发布的校验和可以防范文件损坏,但无法防范发布页面本身被入侵。只有在确实使用了相应凭据时,发布说明中才会提及代码签名(Windows Authenticode、Apple 公证)。

## 各平台说明

- **Windows**:Tauri 应用依赖 WebView2 运行时。未签名的构建会触发 SmartScreen 警告。
- **macOS**:未签名或未经公证的构建会被 Gatekeeper 阻止,直到被明确允许。
- **Linux**:AppImage 需要 FUSE(或先解压);DEB/RPM 需要 WebKitGTK 4.1 运行时软件包(DEB 声明了 `libwebkit2gtk-4.1-0`、`libgtk-3-0`、`libayatana-appindicator3-1`)。没有 D-Bus 会话总线时,应用会记录一条警告并在没有单实例保护的情况下启动;没有 Secret Service(GNOME Keyring/KWallet/KeePassXC)时,把代理凭据保存到密钥库会失败并给出可操作的提示,请改用 `CIRQUORA_SECRET_<REF>`。当 `XDG_RUNTIME_DIR` 未设置时,IPC 套接字回退到 `/tmp/cirquora-<uid>/`。

## 无界面 / Docker / systemd

示例位于 `deploy/`(`cirquora.service`、`docker-compose.example.yml`)。Docker 镜像已在 arm64 和 amd64 上构建并启动(Arti 引擎完成了引导);`--read-only` 容器需要 `--tmpfs /tmp`。systemd 单元通过了 `systemd-analyze verify`,并在带 systemd 的 Debian 12 容器中运行过(arm64;amd64 模拟时使用 Rosetta drop-in),但尚未在真实的 systemd 主机上运行过。用户级单元是 `deploy/cirquora.user.service`;macOS LaunchAgent 安装脚本是 `scripts/macos/install-service.sh`(已验证);参见 [service-install.md](../../service-install.md)。说明:

- 容器:容器内部的环回地址无法从宿主机访问;把端口发布到宿主机会使端点暴露到环回之外,因此需要显式启用带认证的外部访问(参见 [design-notes.md](../../design-notes.md#security-boundaries))。请把发布的端口绑定到宿主机的 `127.0.0.1`。
- 以非特权用户运行;systemd 单元应用了沙箱选项。

## 数据位置

在运行时按各平台惯例解析(macOS 上为 Application Support,Windows 上为 `%APPDATA%`,Linux 上为 XDG 目录)。`CIRQUORA_DATA_DIR` 可覆盖。`cirquora config path` 会输出 CLI 所见的路径(参见 [getting-started.md](getting-started.md#数据存放位置))。

## 卸载

删除应用程序及其数据目录。存放在系统密钥库中、使用 Cirquora 服务名的机密信息应另行删除。如果你安装了整机模式 helper,请先断开连接(或运行 `cirquora system restore`),再运行 helper 的卸载脚本(`scripts/system/uninstall-linux.sh`、`uninstall-macos.sh` 或 Windows 脚本),它会在移除任何内容之前先恢复网络([system-mode-install.md](../../system-mode-install.md))。
