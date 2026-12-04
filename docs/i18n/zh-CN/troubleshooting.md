> 本文翻译自英文原文;如有出入,以英文版本为准。

# 故障排查

先列症状(若想以提问方式查找:[常见问题](faq.md)),再列可能的原因。标有*(未测试的平台)*的内容来自阅读代码或该平台的文档,而不是在该平台上实际运行得到的;只有 macOS 经过验证。

## 目录

- [初步检查](#初步检查)
- [CLI 提示守护进程未运行(退出码 3)](#cli-提示守护进程未运行退出码-3)
- [端口被占用](#端口被占用)
- [引擎卡在引导阶段或失败](#引擎卡在引导阶段或失败)
- [C Tor:找不到 tor 二进制](#c-tor找不到-tor-二进制)
- [某个国家没有可用出口](#某个国家没有可用出口)
- [GeoIP 数据库缺失或不更新](#geoip-数据库缺失或不更新)
- [代理池中出现重复](#代理池中出现重复)
- [我看到的 IP 与 Cirquora 报告的不一致](#我看到的-ip-与-cirquora-报告的不一致)
- [连接很慢或超时](#连接很慢或超时)
- [大型代理池出现 Too many open files(EMFILE)](#大型代理池出现-too-many-open-filesemfile)
- [Linux 上的密钥库错误](#linux-上的密钥库错误)
- [窗口消失了,我找不到它(Linux、GNOME)](#窗口消失了我找不到它linuxgnome)
- [HTTP API 返回 401、403 或没有响应](#http-api-返回-401403-或没有响应)
- [Docker:`--read-only` 容器无法启动](#docker--read-only-容器无法启动)
- [整机模式](#整机模式)
- [统计](#统计)
- [平台说明](#平台说明)
- [常见问题](#常见问题)
- [报告错误](#报告错误)

## 初步检查

```sh
cirquora version            # 客户端和守护进程版本、引擎
cirquora status             # 引擎状态和端点数量
cirquora list               # 每个端点的状态、出口、UNIQUE 列
cirquora logs -n 50 --level warn
```

在 UI 中:Activity(按级别筛选)和检查器中的 *Last error*。只有当**引擎处于 Ready** 时,端点才会提供服务。

## CLI 提示守护进程未运行(退出码 3)

- 没有任何进程在监听该套接字。请启动 `cirquora-daemon`;在 desktop 模式下请注意,内嵌的 manager 没有套接字:CLI 与守护进程通信,因此请使用 Background 运行模式(或自行运行守护进程)。
- 套接字不同:守护进程、CLI 和应用必须一致。请为它们都传入 `--socket PATH` 或设置 `CIRQUORA_SOCKET`。
- `insecure socket location: directory ... must be owned by you with mode 0700`:套接字所在目录必须归你所有且是私有的(例如 `chmod 700 /tmp/mydir`)。像 `/tmp` 本身这样的共享目录会被拒绝。
- `CIRQUORA_SOCKET` 会被守护进程、CLI 和桌面应用读取。各处的优先级一致:`--socket` 参数,然后是 `CIRQUORA_SOCKET`,最后是每用户的默认值。
- `path must be shorter than SUN_LEN`:Unix 套接字路径限制在约 104(macOS)或 108(Linux)个字符。请使用更短的路径。
- 守护进程崩溃后遗留的陈旧套接字会在下次启动时被清理;如果同一个套接字上另有一个守护进程仍在运行,新的守护进程会拒绝启动。

## 端口被占用

错误码 `port_in_use`,CLI 退出码 6(“local port conflict”)。

- 另一个 Cirquora 端点使用了该端口:同一地址下端口必须唯一。
- 另一个程序占用了它:`lsof -nP -iTCP:10801 -sTCP:LISTEN`(macOS、Linux)或 `netstat -ano | findstr 10801`(Windows)。
- 在端点对话框中使用 **Suggest free port**(IPC `suggest_port`),它会从 10800 开始向上扫描。
- 按设计,小于 1024 的端口会被拒绝。
- Windows *(未测试的平台)*:Hyper-V/WSL 可能保留端口范围(`netsh int ipv4 show excludedportrange protocol=tcp`);在其中绑定会失败,即使没有任何程序在使用它,Cirquora 也会将其报告为冲突。

## 引擎卡在引导阶段或失败

Overview 显示 *Bootstrapping NN%* 或 *Failed: reason*;`cirquora status` 显示相同内容。

- 首次启动会下载目录信息:几秒到一分钟都属正常(我们的运行中冷启动为 6-8 秒)。Arti 的引导(bootstrap)超时时间为 180 秒。
- 检查到 Tor 网络的连通性。许多企业网络以及某些国家的网络会封锁 Tor;Cirquora **没有网桥或可插拔传输**,因此无法绕过这种封锁。
- 时钟偏差会破坏 Tor 共识校验:请检查系统时间。
- Arti 将其状态保存在 `<data_dir>/arti`;同一个状态目录同一时间只能被一个客户端使用。两个守护进程使用同一数据目录会冲突(`LocalResourceAlreadyInUse`)。
- 阅读 `cirquora logs --component engine`,如需更详细的信息,请以 `--log debug` 运行守护进程。
- 最后手段:停止守护进程,把 `<data_dir>/arti`(或 `ctor`)移到一边,再重新启动。这只会丢弃 Tor 缓存的目录状态,不会影响你的端点。

## C Tor:找不到 tor 二进制

C Tor 后端需要 `tor` 可执行文件(>= 0.4.7):请安装它(Homebrew 使用 `brew install tor`,或使用你的发行版的软件包),并通过 `PATH` 或 `CIRQUORA_TOR_BIN=/absolute/path/to/tor` 让它可被找到。如果找不到,引擎会以 *Failed* 结束并给出可操作的提示信息;修复后再次启动引擎即可。Cirquora 会拒绝不是可执行常规文件或全局可写的 `tor`。使用 `cirquora config set engine arti` 可切换回去。

## 某个国家没有可用出口

`no exit relay available for geo policy`(错误码 `no_exit_for_policy`,CLI 退出码 8);该端点保持 stopped 或 failed 状态,其监听器永远不会打开。

- 该国家当前可能没有可用的出口中继:Locations 显示来自引擎的可用性。有些代码就是没有(`ZZ`、`VA` 在实机测试中就是这样失败的,这正是预期的失败即关闭行为)。
- 小国家的出口很少;严格策略留给你的余地很小,唯一性也更难满足。
- 去掉 **strict** 让引擎回退到其他出口(它会记录一条警告),或者放宽允许列表。
- 即使允许了多个国家,Arti 对每个端点也只使用一个国家;C Tor 原生支持列表。
- 引擎必须处于 Ready;在此之前,可用性是未知的,而不是空的。

## GeoIP 数据库缺失或不更新

数据库会自动下载和更新;请查看 `cirquora geoip status`,或设置 -> Network -> GeoIP database。

- “waiting for Tor”:首次下载经由 Tor,在 Tor 客户端就绪后立即开始(除非你用 **Stop engine** 停止了它,否则会按需启动)。请启动引擎或等待引导完成。
- 带网络消息的 `error`:GitHub(`raw.githubusercontent.com`)可能无法通过你的 Tor 出口访问,或对你被屏蔽。它会自行重试(5 分钟,逐步增加到 6 小时)。如果 Tor 连续数天无法访问,你可以把 **Download path** 切换为 Direct,但要知道此时 GitHub 会看到你的 IP 地址。
- “not a valid GeoIP database” / “older than the installed one”:服务器发来了不可用的内容;当前数据库会被保留。
- 要从头开始,请退出应用并删除 `<data dir>/geoip/`。
- 在数据库存在之前,出口国家来自 Tor 引擎自带的表;城市和 ASN 保持为空。

## 代理池中出现重复

`dup` 徽标(`cirquora list` 中为 `DUP`)表示另有一个提供服务的端点测得了相同的出口 IP。

- 在启动后或 Tor 线路变化后的几秒内属于正常现象;如果 `unique_exit` 开启(默认),Cirquora 会自动轮换较新的那个端点。
- 持续重复,同时处于 `degraded` 并提示 *could not obtain a unique exit IP*:代理池大于该端点的国家策略下可用的出口数量。请缩小代理池、放宽策略,或接受共用。
- 该端点的 `unique_exit` 处于关闭状态(检查器显示 *Unique exit IP: Off*),或者该端点是 **sticky**(粘性端点永远不会让步)。
- 唯一性是尽力而为;参见 README 中的[局限](README.md#唯一性如何实现及其局限)。点击 **New IP** 可强制再尝试一次。
- 同一个 /16 网段中的不同 IP 对 Cirquora 而言不算重复;如果你需要不同的网络,那超出了它的测量范围。

## 我看到的 IP 与 Cirquora 报告的不一致

Cirquora 报告的出口 IP 来自它的探测,即通过该端点自己的隔离标识(isolation key)发出的一个小型请求。你的应用的连接可能使用了另一条线路(circuit):Tor 会定期替换线路,而轮换只影响新连接。在一次实机运行中,经 Arti 端点发出的 `curl` 的出口 IP 与最近一次探测结果不同,而 HTTP CONNECT 端点则一致。请把报告的 IP 视为一次观察结果;可用 `curl --socks5-hostname 127.0.0.1:PORT https://check.torproject.org/api/ip` 确认。每隔 `health_interval_secs` 会进行一次新的探测。

## 连接很慢或超时

Tor 比直连慢,并且因线路而异(在一次实机运行中探测延迟从 0.7 秒到近 10 秒不等;这不是基准测试)。请对慢的端点尝试 **New IP**,检查出口国家,并降低并发。在本地解析域名的 `socks5`(而不是 `socks5h`)客户端,可能无法解析只有 Tor 才能解析的域名:请使用 `socks5h`。连接上限(`max_connections_per_endpoint` 为 512,`max_connections_total` 为 8192)会拒绝超出的连接。UDP 不会被代理。

## 大型代理池出现 Too many open files(EMFILE)

每个端点是一个监听套接字,每个连接还会占用更多描述符。在某些系统上默认的软限制很低(macOS 的 shell 和 GUI 应用通常从 256 开始,许多 Linux 系统为 1024),因此几百个端点的代理池可能会因 `EMFILE`/“Too many open files”而失败。接受连接的循环会退避,但端点可能无法启动。

- 在 Unix 上,守护进程启动时会把软限制提高到接近硬限制(上限为 65535),如果 `limits.max_endpoints` 放不下,会拒绝启动并给出明确的提示。如果你的硬限制很低,请提高它:在启动守护进程的 shell 中使用 `ulimit -n 65536`,在 systemd 单元中使用 `LimitNOFILE=`(示例单元设置为 65536),在 Docker 中使用 `--ulimit nofile=65536:65536`。
- macOS 将每个进程的描述符数限制在 `kern.maxfilesperproc`;非常大的代理池可能需要 `launchctl limit maxfiles`。
- Windows 对套接字没有描述符限制*(未测试的平台)*。
- 实测:1000 个 mock 端点空闲时使用了 1015 个描述符([performance.md](../../performance.md));真实流量还会增加更多。

## Linux 上的密钥库错误

在没有运行 Secret Service 的系统上(无界面服务器、容器、没有 gnome-keyring 或 KWallet 的精简窗口管理器),保存带密码的端点会因密钥库/Secret Service 错误而失败*(未测试的平台)*。

- 安装并解锁一个 Secret Service 提供者(gnome-keyring、集成了 Secret Service 的 KeePassXC、KWallet)。
- 对于无界面守护进程,请改用环境变量:在启动守护进程之前设置 `CIRQUORA_SECRET_<REF>`,参见[配置](configuration.md#机密信息)。
- 不带认证的环回端点完全不需要机密信息。

macOS 钥匙串和 Windows 凭据管理器无需额外设置即可使用(Windows 未测试)。

## 窗口消失了,我找不到它(Linux、GNOME)

开启 **Close to tray** 后,关闭窗口会将其隐藏。原版 GNOME 在没有 AppIndicator 扩展时不显示托盘图标,所以可能没有任何东西可点*(未测试的平台)*。请安装“AppIndicator and KStatusNotifierItem Support”扩展,或关闭 **Close to tray**(默认是关闭的)。在 Linux 上使用 libappindicator 时,托盘的左键点击事件不会触发;请使用托盘菜单(Show / Hide、Start all、Stop all、Quit)。

## HTTP API 返回 401、403 或没有响应

[HTTP API](../../api.md) 只存在于用 `http-api` 特性构建的守护进程中,并且仅在 `api_enabled` 为 true 时运行(执行 `cirquora config set api_enabled true` 之后请重启守护进程);此时日志会显示 `local HTTP API enabled`。它在 `127.0.0.1`(IPv4)的 `api_port`(默认 17650)上监听。

- **401** `unauthorized`:缺少或错误的 `Authorization: Bearer <token>`。令牌是 `<data_dir>/api-token` 或 `CIRQUORA_API_TOKEN`(短于 16 个字符的值会被忽略,转而使用该文件)。
- **403** `unexpected Host header`:`Host` 必须是 `127.0.0.1:<port>`、`localhost:<port>` 或 `[::1]:<port>`,且带端口。改写该头的反向代理和端口转发会被有意拒绝。
- OpenAPI 文件中的某个路径返回 **404**:该操作仍在计划中(`x-status: planned`)。
- **Connection refused**:该特性未编译进去、`api_enabled` 为关闭、端口不同,或者你用了 `[::1]`。

## Docker:`--read-only` 容器无法启动

`cannot bind IPC endpoint: Read-only file system`。IPC 层通过在临时目录中创建一个小文件来获知自己的用户 id,因此 `--read-only` 的根文件系统需要一个可写的 `/tmp`。请在 `docker run` 命令中加入 `--tmpfs /tmp`(或 `-e TMPDIR=/run/cirquora` 并配合 `/run/cirquora` 的 tmpfs);在 compose 文件中,把 `/tmp` 加到 `tmpfs:` 中。[getting-started.md](getting-started.md#docker) 中的命令已经这样做了。已在 linux/amd64 和 linux/arm64 上观察到([linux-verification.md](../../linux-verification.md))。从宿主机访问端点是另一回事:它们监听的是容器内部的环回地址。

## 整机模式

指南和完整表格:[system-mode.md](system-mode.md#故障排查)。整机模式是实验性的;仅在 Linux 容器实验环境中验证过。最常见的情形:

| 症状 | 原因与处理 |
|---|---|
| **缺少 helper**:`helper_missing`,CLI 退出码 11,“the network helper (cirquora-netd) is not reachable” | 特权 helper 未安装、未运行,或套接字路径不同。没有更改任何内容。请安装它([system-mode-install.md](../../system-mode-install.md);Home 界面会提供安装),启动它的服务,或把 `CIRQUORA_NETD_SOCKET` 指向正确的套接字。helper 尚未包含在任何软件包中:从源码构建时需要自行提供 `cirquora-netd` 和 `cirquora-restore`。 |
| **网络被阻断**:Home 显示 Blocked,应用没有网络 | 保护已开启而 Tor 不可用(没有存活的通道),或者规则是由崩溃、或在连接状态下停止的守护进程遗留的。这是终止开关(kill switch)在起作用,而不是缺陷。等几秒让通道恢复,尝试 **Refresh circuits** / `cirquora system refresh`,查看 `cirquora logs --component system`。如果你只是想恢复网络:**Restore network**(Home 横幅、Settings、托盘)或 `cirquora system restore`。 |
| **恢复之后** | 在你再次连接之前,你的真实 IP 会暴露给每个应用。如果仍有其他东西在阻断流量,请运行 `cirquora system restore --dry-run` 查看将会移除什么,并检查是否有 VPN 或防火墙管理器在重新添加规则。 |
| **没有守护进程时的恢复** | `cirquora system restore` 会检测到守护进程没有应答,并自行运行独立的恢复代码(需要管理员权限:Linux 和 macOS 上用 `sudo cirquora system restore --yes`,Windows 上用提权的命令提示符)。独立的 `cirquora-restore` 二进制文件做同样的事。如果两者都无法启动,请参阅随恢复工具一起提供的 `RESTORE.txt`。 |
| **C Tor:中继列表不完整**:`relay_list_incomplete` | 终止开关让 Tor 通过引擎公布的列表访问其中继。Arti 在拨出每个中继之前都会先公布它(精确);C Tor 做不到,因此在保护开启时连接会被拒绝。请使用 Arti(`cirquora config set engine arti`),或使用 `cirquora system connect --accept-incomplete-relay-list` 为该次连接接受更弱的放行(列表中缺失的中继会被阻断,因此可用性会受影响)。参见 [relay-allowlist.md](../../relay-allowlist.md)。 |
| `direct_egress_feature` | 某项设置会让守护进程自身的流量绕过 Tor(`geoip_update_via=direct`)。请把它改回 `tor`。 |
| `protection_unavailable`(退出码 12) | helper 无法安装或验证终止开关(缺少 `nft` 或 `pfctl`、权限问题、不支持的平台)。连接被有意拒绝。 |
| 守护进程或应用停止后没有网络 | 保护开启时这是设计如此:在连接状态下正常关闭会把终止开关留在内核中。请启动守护进程并连接,或执行恢复。 |
| `engine stop` 被拒绝 | 整机模式处于已连接状态:请先执行 `cirquora system disconnect`。 |
| 什么都不能用,但保护显示 Armed | Tor 已就绪,但目标使用 UDP(QUIC、VoIP)、IPv6,或屏蔽 Tor 出口。UDP 和 IPv6 按设计被阻断。请在另一个应用中尝试通过 HTTPS 访问该站点。 |
| 局域网打印机或 NAS 无法访问 | `system.lan_exempt` 已关闭,或设备不在私有地址范围内。 |
| macOS 或 Windows | 这些后端从未在真实系统上运行过。请把那里出现的任何问题都视为预期之中,并使用恢复工具;也请报告你看到的情况。 |

## 统计

- Statistics 界面提示收集已关闭:`cirquora config set stats.enabled true`(或使用 Statistics 界面底部的设置区块)。
- 卡片为空:出口 IP 在探测测得之后才会出现;首次启动后请等待几分钟。
- “Tor network now: no data”:引擎没有报告共识信息(mock 引擎和尚未完成引导的客户端不会报告)。
- 按出口 IP 划分的流量加起来不等于总量:没有测得出口的端点的字节数只计入总量([流量如何归到出口 IP](statistics.md#流量如何归到出口-ip))。

## 平台说明

- **macOS**:未签名或未经公证的构建会被 Gatekeeper 阻止,直到你允许它(System Settings -> Privacy & Security)。目前还没有任何发布版本经过签名。
- **Windows** *(此处从未运行过)*:桌面应用需要 WebView2 运行时;SmartScreen 会对未签名的构建发出警告。IPC 管道使用受保护的 ACL(当前用户和 SYSTEM);仅验证过编译。
- **Linux** *(守护进程和 CLI 在容器中运行过;没有真实的桌面会话)*:桌面构建需要 WebKitGTK 4.1 和 appindicator 库;AppImage 需要 FUSE(或先解压)。

## 常见问题

已移至 [faq.md](faq.md):Cirquora 是什么、唯一性保证、限制、后端、安全与隐私、平台与更新。

## 报告错误

请提交 issue,并附上:操作系统及版本、`cirquora version` 的输出、引擎(Arti 或 C Tor)、你做了什么,以及 `cirquora logs` 或 **Export diagnostics** 包中的相关行(请先审阅;其中包含引擎状态、设置和近期事件,但不含流量或密码)。对于安全问题,请遵循 [SECURITY.md](../../../SECURITY.md),不要提交公开的 issue。
