> 本文翻译自英文原文;如有出入,以英文版本为准。

# 快速上手

Cirquora 处于 **pre-alpha 阶段,尚无发布版本**:你需要从源码构建。本页带你从一份干净的检出代码走到一个可用的本地代理。桌面应用目前只有 macOS(Apple Silicon)经过验证;守护进程和 CLI 还在 Linux 容器中运行过;对于其他系统,所列步骤依据构建工具的文档给出,并标注为未测试。

## 目录

- [所需环境](#所需环境)
- [按操作系统安装](#按操作系统安装)
- [路径 1:桌面应用](#路径-1桌面应用)
- [路径 2:守护进程与 CLI](#路径-2守护进程与-cli)
- [Docker](#docker)
- [作为服务运行(systemd)](#作为服务运行systemd)
- [发出第一个请求](#发出第一个请求)
- [数据存放位置](#数据存放位置)
- [卸载](#卸载)
- [后续步骤](#后续步骤)

## 所需环境

| 工具 | 版本 | 用途 |
|---|---|---|
| Rust | stable(见 `rust-toolchain.toml`);MSRV 1.94 | 全部 |
| Node.js | 当前 LTS | 桌面 UI |
| Tauri CLI | `^2`(`cargo install tauri-cli --version "^2" --locked`) | 桌面应用 |
| `tor` 二进制,>= 0.4.7 | 可选 | 仅在选择 C Tor 后端时需要 |
| `curl` | 任意版本 | 试用代理 |

默认后端是 **Arti**,它已编译进程序,无需另外安装 Tor。

## 按操作系统安装

| 操作系统 | 状态 | 说明 |
|---|---|---|
| macOS(Apple Silicon) | **已验证**(开发平台) | 需要 Xcode Command Line Tools。守护进程、CLI 和调试版桌面构建都已运行过。Intel 版 macOS:未测试。 |
| Linux(x86_64、ARM64) | 守护进程和 CLI 在 Debian 12 容器中运行过(真实 Arti;x86_64 为模拟运行);桌面应用在 Xvfb 下启动过;**没有真实的桌面会话** | 需要 C 工具链和 `pkg-config`;桌面应用另外需要 WebKitGTK 4.1、libsoup 3、librsvg 和 appindicator 的开发包(参见 [Tauri 2 先决条件](https://v2.tauri.app/start/prerequisites/))。守护进程和 CLI 不需要任何 GUI 软件包。 |
| Windows 10/11(x86_64、ARM64) | 仅交叉编译,**从未运行** | 桌面应用需要 MSVC Build Tools 和 WebView2 运行时。IPC 命名管道传输从未在 Windows 上运行过。 |

发布工作流的目标是生成预构建安装包(DMG、NSIS、MSI、AppImage、DEB、RPM),但**尚未发布任何版本**。验证矩阵见 [installing.md](installing.md),另见 [release-process.md](../../release-process.md)。

获取源码:

```sh
git clone <repository-url> Cirquora
cd Cirquora
```

## 路径 1:桌面应用

```sh
cd apps/desktop/ui && npm ci          # 仅需一次
cd ../src-tauri
cargo install tauri-cli --version "^2" --locked   # 仅需一次
cargo tauri dev                       # 开发窗口
cargo tauri build                     # 平台安装包(见 docs/building.md)
```

0. 可选:第一个界面是 **Home**。选择 *Proxy pool* 并点击 **Connect**,即可一步启动引擎和你的代理。*Whole system*(整机模式)需要特权 helper,属于实验性功能([system-mode.md](system-mode.md))。
1. 打开 **Overview** 并点击 **Start engine**。首次运行时,Arti 的引导(bootstrap)需要几秒到不足一分钟。
2. 打开 **Proxies -> New proxy**,为它起个名字,点击 **Suggest free port**,然后创建。若要创建整个代理池,请使用 **New proxy** 旁边的箭头 -> **New group of proxies...**,一次最多创建 200 个(参见[创建代理池](user-guide.md#创建代理池))。
3. 点击该行上的播放图标。状态依次变为 Starting、Ready、Healthy;首次探测后会显示出口 IP 和国家。
4. 从行菜单或检查器中复制端点地址(`127.0.0.1:PORT`),将其用作 SOCKS5 或 HTTP 代理。

运行模式(Settings -> General):**Desktop** 在你关闭窗口时停止所有端点;**Background** 会启动一个守护进程让端点持续运行,此时窗口通过 IPC 与它通信。更改在下次启动时生效。完整介绍见[用户指南](user-guide.md)。

## 路径 2:守护进程与 CLI

```sh
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon          # 前台运行;按 Ctrl-C 或运行 `cirquora daemon stop` 停止
```

在另一个终端中:

```sh
alias cirquora=target/release/cirquora
cirquora status
cirquora config import pool.json        # 从配置文件(profile)创建端点(见下文)
cirquora start --all                    # 若 Tor 引擎已停止,同时会启动它
cirquora list
```

`start --all` 为每个端点输出一行(`ok    pool-1 (127.0.0.1:10801) -> ready`);几秒后 `list` 会显示它们为 `healthy`,并带有出口国家、出口 IP 和 `unique`。用 `cirquora rotate pool-1` 可轮换其中一个。本节及 [CLI 参考](cli.md)中的命令都是针对真实守护进程运行的(mock 引擎,伪造的出口 IP)。

CLI 没有“创建端点”命令:端点需要在 UI 中创建,或通过导入配置文件创建。一个包含三个端点的最小配置文件:

```json
{"schema_version":1,"proxies":[
 {"id":"p1","name":"pool-1","listen_ip":"127.0.0.1","listen_port":10801,"protocol":"socks5"},
 {"id":"p2","name":"pool-2","listen_ip":"127.0.0.1","listen_port":10802,"protocol":"socks5"},
 {"id":"p3","name":"pool-3","listen_ip":"127.0.0.1","listen_port":10803,"protocol":"http_connect"}]}
```

请先用 `cirquora config validate pool.json` 或 `config import pool.json --dry-run` 进行校验。配置文件字段见[配置参考](configuration.md)。端口必须大于等于 1024。

守护进程的参数有 `--data-dir`、`--engine`、`--tor-bin`、`--socket`、`--log`(RUST_LOG 语法)。守护进程、CLI 和桌面应用都遵从 `CIRQUORA_SOCKET`(优先级:`--socket` 参数,然后是该变量,最后是每用户的默认值),因此导出一个变量就能让三者保持一致。引擎默认使用设置中保存的那一个(全新安装时为 Arti)。如需使用 C Tor 后端,请参阅[选择后端](#选择后端)。

### 选择后端

```sh
cirquora config set engine c_tor     # 或:arti
```

C Tor 需要另外安装的 `tor` 二进制文件(0.4.7 或更新;`brew install tor`、`apt install tor` 等)。Cirquora 按以下顺序查找:`cirquora-daemon --tor-bin PATH`(配合 `--engine ctor` 使用,该写法不带下划线)、环境变量 `CIRQUORA_TOR_BIN`(指向非全局可写的可执行文件的绝对路径),然后是 `PATH`。如果找不到,引擎在启动时会以 *Failed* 结束,例如 `engine error: tor binary /nonexistent/tor: No such file or directory`,`cirquora status` 会显示这一点;在你修复并再次启动引擎之前,端点保持停止。更改后请停止并重新启动引擎(或重启守护进程)。C Tor 把状态保存在 `<data_dir>/ctor`。两者的差异见 README 中的[对比](README.md#arti-与-c-tor-对比)。

## Docker

```sh
docker build -t cirquora-daemon .
docker run -d --name cirquora --read-only --cap-drop ALL \
  --tmpfs /run/cirquora:uid=10001,gid=10001,mode=0700 \
  --tmpfs /tmp \
  -v cirquora-data:/var/lib/cirquora cirquora-daemon
docker exec cirquora cirquora --socket /run/cirquora/cirquora.sock status
```

该镜像以 uid 10001 运行,使用 `/var/lib/cirquora` 作为数据目录、`/run/cirquora/cirquora.sock` 作为套接字,并带有运行 `cirquora status` 的 `HEALTHCHECK`。一个 Compose 示例文件是 [`deploy/docker-compose.example.yml`](../../../deploy/docker-compose.example.yml)。

**从宿主机访问端点。** 端点监听的是*容器内部*的 `127.0.0.1`,宿主机无法访问。要从宿主机使用它们,必须为端点设置非环回的监听地址,并配置 `allow_external: true` 和一条 `auth` 条目(密码从密钥库或 `CIRQUORA_SECRET_<REF>` 读取,参见[配置](configuration.md#机密信息)),发布该端口,并且**把发布的端口绑定到宿主机的环回地址**(`-p 127.0.0.1:10801:10801`)。不要在所有网络接口上发布代理端口。该 Docker 镜像曾使用(现在仅限开发用的)mock 引擎构建并做过一次冒烟测试;在容器中连接真实 Tor 运行尚未在此验证。

## 作为服务运行(systemd)

[`deploy/cirquora.service`](../../../deploy/cirquora.service) 是一个经过加固的示例单元:专用的 `cirquora` 用户、`StateDirectory`、供套接字使用的 `RuntimeDirectory`、沙箱选项。它**从未在真实的 systemd 主机上运行过**。请先审阅,把二进制文件安装到 `ExecStart` 所用的路径,并按需调整。

## 发出第一个请求

使用 `socks5h`(其中的 `h` 让 curl 把主机名发给代理,这样 DNS 就在出口中继处解析):

```sh
curl --socks5-hostname 127.0.0.1:10801 https://check.torproject.org/api/ip
# {"IsTor":true,"IP":"..."}
```

对于 HTTP CONNECT 端点:`curl -x http://127.0.0.1:10803 https://api.ipify.org`。更多用法(浏览器、Python、Node、proxychains、容器)见 [using-with-other-software.md](using-with-other-software.md)。

## 数据存放位置

| 操作系统 | 默认数据目录 |
|---|---|
| macOS | `~/Library/Application Support/Cirquora` |
| Linux | `$XDG_DATA_HOME/cirquora`(通常为 `~/.local/share/cirquora`) |
| Windows | `%APPDATA%\Cirquora` |

可通过 `CIRQUORA_DATA_DIR` 或守护进程的 `--data-dir` 覆盖。其中包含 `cirquora.db`(设置、端点、分组、有界的活动日志)、引擎状态(`arti/` 或 `ctor/`)、`api-token`(仅在启用 API 时存在),对于桌面应用还有 `shell.json`。IPC 套接字位于每用户独立的运行时位置(或由 `--socket` 指定)。`cirquora config path` 会输出 CLI 所见的这些路径;注意它并不知道以自定义 `--data-dir` 启动的守护进程。

## 卸载

停止守护进程(`cirquora daemon stop`),删除应用程序及其数据目录。存放在系统密钥库中的监听器密码使用服务名 `dev.cirquora.app`;请另行删除这些条目。

## 后续步骤

- [用户指南](user-guide.md):每个界面(Home、Lanes、Statistics 等)、唯一出口 IP 与轮换、地理配置文件。
- [整机模式](system-mode.md)(实验性):让整台电脑带着终止开关(kill switch)走 Tor。需要特权 helper;仅在 Linux 容器实验环境中验证过,从未在 macOS 或 Windows 上验证。
- [在其他软件中使用代理池](using-with-other-software.md)。
- [故障排查与常见问题](troubleshooting.md)。
