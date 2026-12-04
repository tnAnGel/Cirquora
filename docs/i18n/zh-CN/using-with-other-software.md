> 本文翻译自英文原文;如有出入,以英文版本为准。

# 在其他软件中使用代理池

介绍如何让其他程序使用 Cirquora 的端点,以及如何在脚本中使用整个代理池。示例假定端点为 `127.0.0.1:10801`、`127.0.0.1:10802`……(SOCKS5)和 `127.0.0.1:10803`(HTTP CONNECT)。

**验证状态。** `curl` 示例已在真实的 Tor 代理池上运行过。Firefox、Chrome、Python、Node、proxychains 和 Docker 的用法依据这些工具的文档行为编写,但本指南**并未实际执行**;如果某个方法不起作用,请参阅[故障排查](troubleshooting.md)。

## 目录

- [获取列表](#获取列表)
- [重要规则](#重要规则)
- [curl](#curl)
- [Firefox](#firefox)
- [Chrome 与 Chromium](#chrome-与-chromium)
- [Python (requests)](#python-requests)
- [Node.js](#nodejs)
- [proxychains](#proxychains)
- [Docker 容器中的应用](#docker-容器中的应用)
- [把工作分散到代理池](#把工作分散到代理池)
- [在脚本中获取新 IP](#在脚本中获取新-ip)

## 获取列表

- UI:Proxies -> Actions -> **Export pool as list...**(URL 或 `host:port` 格式)。同一对话框的 **For apps** 标签页为端口最小的那个端点提供可直接复制的 curl、Python requests、Node.js、Firefox、Chrome / Edge 和 proxychains 配置片段。
- CLI:`cirquora list --json` 会给出端口;构造 URL 的方法:

```sh
cirquora --json list | python3 -c 'import json,sys; [print("socks5://127.0.0.1:%d" % p["config"]["listen_port"]) for p in json.load(sys.stdin) if p["config"]["protocol"]=="socks5"]'
```

## 重要规则

1. 凡是工具区分二者的地方,**请使用 `socks5h`,而不是 `socks5`**。`socks5h` 会把主机名发给代理,从而在出口中继(exit relay)处解析。使用普通的 `socks5` 时,许多库会在你的机器上解析域名,这会泄漏查询记录,还可能导致只有 Tor 才能解析的域名无法连接。
2. 代理**仅支持 TCP**。UDP(QUIC、许多游戏、基于 UDP 的 DNS)无法通过。
3. 代理端点(proxy endpoint)绑定在 `127.0.0.1` 上。除非你有意启用了[外部访问](security.md),否则只有同一台机器上(同一网络命名空间内)的程序才能使用它。
4. 一个端点 = 一个隔离标识(isolation key)。经过同一个端点的连接可能共用线路(circuit),因而共用出口 IP;要获得不同的出口 IP,请使用不同的端点。
5. 已停止的端点会拒绝连接。不存在回退到你直连网络的机制。
6. 不要让必须匿名的程序经过一个它可以绕开的代理来运行。在代理池模式下,Cirquora 无法阻止程序自身造成的泄漏([安全模型](security.md))。
7. 对于没有代理设置、或你无法确信其会遵守代理设置的程序,可以使用实验性的[整机模式](system-mode.md),让整台电脑改走 Tor(它没有按程序划分的端点;UDP 和 IPv6 会被阻断;仅在 Linux 容器实验环境中验证过)。不要把它与已配置为使用某个端点的程序组合使用。

## curl

```sh
# SOCKS5 端点,主机名在出口处解析
curl --socks5-hostname 127.0.0.1:10801 https://check.torproject.org/api/ip
# 等价写法
curl -x socks5h://127.0.0.1:10801 https://api.ipify.org
# HTTP CONNECT 端点
curl -x http://127.0.0.1:10803 https://api.ipify.org
# 带认证的端点(仅限外部端点)
curl -x socks5h://USER:PASSWORD@192.0.2.10:10801 https://api.ipify.org
```

许多工具会用到的环境变量:`ALL_PROXY=socks5h://127.0.0.1:10801`(curl、git、许多 CLI),`HTTPS_PROXY=http://127.0.0.1:10803`。

## Firefox

Settings -> General -> Network Settings -> **Manual proxy configuration**:SOCKS Host 填 `127.0.0.1`,Port 填 `10801`,选择 **SOCKS v5**,并勾选 **Proxy DNS when using SOCKS v5**。HTTP/HTTPS 字段留空。若需要多个出口 IP,请使用不同的 Firefox 配置文件(`firefox -P`),每个配置文件使用各自的端点。这是一个经过代理的浏览器,不是 Tor Browser:它保留正常的浏览器指纹和 Cookie。

## Chrome 与 Chromium

```sh
chrome --proxy-server="socks5://127.0.0.1:10801" --user-data-dir=/tmp/profile-a
```

使用 `socks5://` 方案时,Chrome 会通过代理解析主机名。每个实例使用不同的 `--user-data-dir`,并为每个实例使用不同的端点。Chrome 默认会对某些本地地址忽略代理设置;只有在确实需要让环回目标也走代理时,才添加 `--proxy-bypass-list="<-loopback>"`。

## Python (requests)

```sh
pip install "requests[socks]"
```

```python
import requests

def via(port: int) -> requests.Session:
    s = requests.Session()
    s.proxies = {
        "http": f"socks5h://127.0.0.1:{port}",
        "https": f"socks5h://127.0.0.1:{port}",
    }
    return s

print(via(10801).get("https://api.ipify.org", timeout=30).text)
```

请使用 `socks5h://`(带 `h`),否则 `requests` 会在本地解析域名。对于 `aiohttp`,请使用 `aiohttp_socks.ProxyConnector.from_url("socks5://127.0.0.1:10801", rdns=True)`。

## Node.js

```sh
npm install socks-proxy-agent
```

```js
import { SocksProxyAgent } from "socks-proxy-agent";
import https from "node:https";

const agent = new SocksProxyAgent("socks5h://127.0.0.1:10801");
https.get("https://api.ipify.org", { agent }, (res) => res.pipe(process.stdout));
```

对于全局 `fetch`(undici),请配合 HTTP CONNECT 端点(`http://127.0.0.1:10803`)使用 `undici` 的 `ProxyAgent`。

## proxychains

`/etc/proxychains.conf`(proxychains-ng):

```ini
strict_chain
proxy_dns
[ProxyList]
socks5 127.0.0.1 10801
```

```sh
proxychains4 -q curl https://api.ipify.org
```

`proxy_dns` 让工具通过代理解析域名。proxychains 的原理是预加载一个库,因此对静态链接的程序以及某些经过加固的 macOS 二进制文件不起作用。

## Docker 容器中的应用

宿主机 `127.0.0.1` 上的端点**无法从容器的网络命名空间访问**。可选方案:

- **Linux,宿主机网络模式:** `docker run --network host ...` 会让容器处于宿主机的命名空间中,因此 `socks5h://127.0.0.1:10801` 可以使用。这也会取消该容器的网络隔离。
- **桥接网络:** 给端点设置一个非环回的监听地址(例如 Docker 桥接网关 `172.17.0.1`),并配置 `allow_external: true` **以及**认证(参见[配置](configuration.md#端点字段)),然后在容器中使用 `socks5h://USER:PASSWORD@172.17.0.1:10801`。请限制宿主机防火墙,只允许 Docker 网络访问该端口。这会把代理暴露给该桥接网络上的每一个容器。
- **在容器中运行 Cirquora**,并把应用放进同一个网络命名空间(`--network container:cirquora`),这样端点仍保持在环回地址上。

Cirquora 自身的容器说明见[快速上手](getting-started.md#docker)。

## 把工作分散到代理池

在端点之间轮询,可以让每个工作线程拥有各自的出口 IP:

```python
import itertools, requests

PORTS = range(10801, 10821)                      # 20 个端点
cycle = itertools.cycle(PORTS)

def fetch(url):
    port = next(cycle)
    p = f"socks5h://127.0.0.1:{port}"
    return requests.get(url, proxies={"http": p, "https": p}, timeout=60)
```

请让每个端点的并发保持适度:每个端点都有连接上限(`limits.max_connections_per_endpoint`,默认 512),整个代理池共享 `limits.max_connections_total`(默认 8192);超出上限的连接会被拒绝。请体谅 Tor 网络以及你所访问的网站([负责任地使用](README.md#负责任地使用))。

## 在脚本中获取新 IP

CLI(适用于同一台机器上的守护进程):

```sh
cirquora rotate pool-1            # 等待直到观察到新的唯一 IP
cirquora rotate --all
cirquora --json rotate pool-1     # {"results":[{"id","name","ok","old_ip","new_ip",...}]}
```

可选的 HTTP API(如果你已启用,见 [api.md](../../api.md)):

```sh
curl -X POST -H "Authorization: Bearer $(cat "$DATA_DIR/api-token")" \
  http://127.0.0.1:17650/v1/proxies/p1/rotate
```

请记住,已有连接会保留其旧线路;轮换之后请打开新的连接。
