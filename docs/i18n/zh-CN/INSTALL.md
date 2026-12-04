# 安装 Cirquora

英文原文:[INSTALL.md](../../../INSTALL.md)

有两种方式:从 Releases 页面下载现成的文件(最简单),或者从源码自己构建。任选其一即可。

> Cirquora 目前是 beta 版(0.9.8)。安装包没有签名,所以 macOS 和 Windows 在第一次启动时会给出警告。这是预期的行为,方式一的第 3 步说明了如何放行。

## 目录

- [方式一 下载发布版](#方式一-下载发布版)
- [方式二 从源码构建](#方式二-从源码构建)
  - [macOS](#macos)
  - [Linux](#linux)
  - [Windows](#windows)
- [运行并确认它能用](#运行并确认它能用)
- [仅命令行(无窗口)](#仅命令行无窗口)
- [出了问题](#出了问题)
- [卸载](#卸载)

## 方式一 下载发布版

1. 打开 [Releases 页面](https://github.com/tnAnGel/Cirquora/releases),选最新的版本。如果页面是空的,说明还没有发布版,请用[方式二](#方式二-从源码构建)。
2. 在 **Assets** 下,下载适合你系统的文件:

   | 系统 | 文件 |
   |---|---|
   | macOS,Apple Silicon(M1 及以后) | `cirquora-<version>-macos-arm64.dmg` |
   | macOS,Intel | `cirquora-<version>-macos-x86_64.dmg` |
   | Windows 10/11 | `cirquora-<version>-windows-x86_64-setup.exe` |
   | Linux,Debian/Ubuntu | `cirquora-<version>-linux-x86_64.deb`(ARM:`linux-arm64`) |
   | Linux,Fedora/openSUSE | `cirquora-<version>-linux-x86_64.rpm` |
   | Linux,通用 | `cirquora-<version>-linux-x86_64.AppImage` |

   不确定自己的 Mac 是哪种?打开苹果菜单 → **关于本机**:显示"Apple M1/M2/M3…"就是 arm64,显示"Intel"就是 x86_64。
3. 安装。由于文件没有签名,系统会要求你确认一次:
   - **macOS:** 打开 DMG,把 Cirquora 拖到"应用程序",然后尝试打开。macOS 拒绝时,进入**系统设置 → 隐私与安全性**,向下滚动,点击**仍要打开**。如果提示应用"已损坏",在终端里运行一次下面的命令,然后再打开:
     ```sh
     xattr -dr com.apple.quarantine /Applications/Cirquora.app
     ```
   - **Windows:** 运行安装程序。出现"Windows 已保护你的电脑"时,点击**更多信息 → 仍要运行**。
   - **Linux:** `.deb` 运行 `sudo apt install ./cirquora-<version>-linux-x86_64.deb`。`.rpm` 运行 `sudo dnf install ./cirquora-<version>-linux-x86_64.rpm`。AppImage 先加上可执行权限再启动:
     ```sh
     chmod +x cirquora-<version>-linux-x86_64.AppImage
     ./cirquora-<version>-linux-x86_64.AppImage
     ```
4. 可选:校验下载的文件。把同一个发布版里的 `SHA256SUMS` 放在文件旁边,运行 `shasum -a 256 -c SHA256SUMS --ignore-missing`(macOS)或 `sha256sum -c SHA256SUMS --ignore-missing`(Linux)。详细说明和 Windows 上的做法见 [docs/installing.md](../../installing.md)。

## 方式二 从源码构建

你需要用到终端。macOS 上是**终端**(应用程序 → 实用工具),Windows 上是**命令提示符**或 PowerShell,Linux 上用你自己的终端即可。请逐条复制命令;以 `#` 开头的行是注释。

### 先准备这些

| 工具 | 版本 | 获取方式 |
|---|---|---|
| Git | 任意 | macOS:包含在下面的 Command Line Tools 里。Linux:`sudo apt install git`。Windows:`winget install Git.Git`。 |
| Rust | 1.94 或更新 | [rustup.rs](https://rustup.rs):运行页面上的那条一行安装命令,然后打开新的终端。用 `rustc --version` 检查。 |
| Node.js | 20.19 或更新,或 22 LTS | [nodejs.org](https://nodejs.org)(点 LTS 按钮)。用 `node --version` 检查。Node 18 不行。只有桌面应用需要它。 |

然后按操作系统安装系统部分。

### macOS

```sh
xcode-select --install            # 编译器和 git;如果提示已安装,就跳过
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
scripts/build.sh --yes
```

`--yes` 让脚本自己安装缺少的构建辅助工具(Tauri 工具和前端依赖)。第一次构建要花一阵子,因为所有东西都要从头编译(15 到 30 分钟是正常的)。脚本显示的是进度条,而不是构建时的大量输出;每一步的完整日志在 `dist/logs/` 里。

结果:`dist/<version>/macos-<arch>/` 里有应用(`Cirquora.app` 和一个 `.dmg`)、命令行工具 `cirquora` 和 `cirquora-daemon`。双击打开应用,或者在终端里运行:

```sh
open dist/*/macos-*/Cirquora.app
```

### Linux

先安装构建所需的软件包(Debian/Ubuntu;其他发行版见 [docs/building.md](../../building.md)):

```sh
sudo apt update
sudo apt install -y git curl build-essential pkg-config libwebkit2gtk-4.1-dev \
  libayatana-appindicator3-dev librsvg2-dev libgtk-3-dev libssl-dev libxdo-dev patchelf
```

然后构建:

```sh
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
scripts/build.sh --yes
```

结果:`dist/<version>/linux-<arch>/` 里有 `.deb`、`.AppImage`(如果装了 `rpm`,还有 `.rpm`)、`cirquora` 和 `cirquora-daemon`。`.deb` 按方式一的方法安装,或者直接运行 AppImage。

不需要窗口(比如服务器)?那就不用装 GTK 软件包,也不需要 Node。见[仅命令行](#仅命令行无窗口)。

### Windows

Windows 还没有测试过,所以这条路径可能需要一些小修补。遇到失败的地方请反馈。

1. 安装 **Visual Studio Build Tools**,并选上"使用 C++ 的桌面开发"工作负载:
   ```bat
   winget install Microsoft.VisualStudio.2022.BuildTools
   ```
   Windows 11 自带 WebView2 运行时;Windows 10 可能需要从 [Microsoft](https://developer.microsoft.com/microsoft-edge/webview2/) 获取。
2. 按上面的表格安装 Rust(使用 MSVC 工具链,这是默认的)和 Node.js,然后打开一个**新的**命令提示符。
3. 构建:
   ```bat
   git clone https://github.com/tnAnGel/Cirquora.git
   cd Cirquora
   scripts\build.bat --yes
   ```
   结果:`dist\<version>\windows-<arch>\` 里有安装程序(`.exe`、`.msi`)、`cirquora.exe` 和 `cirquora-daemon.exe`。Windows 版本没有整机模式,只有代理池。

如果构建因"路径过长"错误而中止,请开启一次长路径支持:`git config --global core.longpaths true`,并克隆到一个较短的文件夹,比如 `C:\src`。

### 其他构建选项

```sh
scripts/build.sh --list                          # 这台电脑能构建什么
scripts/build.sh --component daemon,cli          # 只构建命令行部分(不需要 Node 和 GUI 软件包)
scripts/build.sh linux-x86_64 --component daemon,cli   # 为另一个系统交叉构建
scripts/build.sh check                           # 格式、lint 和全部测试
```

更多内容:[docs/building.md](../../building.md) 和 [docs/cross-compilation.md](../../cross-compilation.md)。

## 运行并确认它能用

1. 启动应用。在 **Proxies → New proxy** 中创建一个代理并启动它(或者在 **Home** 上点 **Connect**)。等它的状态变成 *Running*,并显示出口 IP 和国家。
2. 复制它的地址(例如 `127.0.0.1:45801`),在终端里试一下:
   ```sh
   curl --proxy socks5h://127.0.0.1:45801 https://check.torproject.org/api/ip
   ```
   返回内容里应该包含 `"IsTor":true`。`socks5h` 里的 `h` 很重要:它让域名解析也走 Tor。
3. 要在浏览器或其他程序里使用,在该程序的代理设置里填入同一个 SOCKS5 地址。见 [docs/using-with-other-software.md](../../using-with-other-software.md)。

**整机模式**(这台电脑的所有流量)是实验性的,需要用管理员密码一次性安装一个 helper。请先阅读 [docs/system-mode.md](../../system-mode.md)。它只在 Linux 上验证过,暂时不要在 macOS 或 Windows 上依赖它。

## 仅命令行(无窗口)

用于服务器或快速测试时,不需要桌面应用:

```sh
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon &         # 在这个终端的后台启动
target/release/cirquora status
```

作为服务运行:见 [docs/getting-started.md 中的 systemd 和 Docker](../../getting-started.md)。

## 出了问题

| 现象 | 解决办法 |
|---|---|
| `command not found: cargo` 或 `rustc` | 安装 Rust 后打开一个**新的**终端,或者运行 `source ~/.cargo/env`。 |
| `rustc` 太旧,提示 "requires rustc 1.94" | `rustup update stable` |
| Node 或 Vite 报错,如 `styleText is not a function` | Node 太旧。请安装 Node 20.19+ 或 22 LTS。 |
| Linux:`Package webkit2gtk-4.1 was not found` | 缺少 Linux 步骤里的 GTK/WebKit 软件包。 |
| macOS:应用"已损坏"或"无法打开" | 使用方式一第 3 步里的 `xattr` 命令,或者**仍要打开**。 |
| 构建在中途失败 | 打开错误信息里指出的日志 `dist/logs/<step>.log`,最后几行会说明原因。再运行一次脚本:已完成的部分会被复用。 |
| 链接时内存不足 | 关闭其他程序;内存不足 8 GB 时,只构建 `--component daemon,cli`。 |

更多内容:[docs/troubleshooting.md](../../troubleshooting.md)。如果仍然解决不了,请开一个 [issue](https://github.com/tnAnGel/Cirquora/issues),附上操作系统、所用的命令和日志的最后几行。

## 卸载

按通常的方式删除应用(macOS 在"应用程序"里,Windows 在*应用*里,Linux 用 `sudo apt remove cirquora`)。如果你为整机模式安装了后台服务,请先在应用的 **Settings** 里移除它,或者运行 `cirquora system restore`,具体步骤见 [docs/installing.md](../../installing.md#uninstalling)。你的数据(代理和统计)保存在那里列出的用户数据文件夹中;想彻底清理就删除它。
