# Using the pool with other software

How to point other programs at Cirquora endpoints, and how to use the whole pool from a script. Examples assume endpoints `127.0.0.1:10801`, `127.0.0.1:10802`, ... (SOCKS5) and `127.0.0.1:10803` (HTTP CONNECT).

**Verification status.** The `curl` examples were run against a live Tor pool. The Firefox, Chrome, Python, Node, proxychains and Docker recipes follow the documented behaviour of those tools but were **not executed** for this guide; if one does not work, see [troubleshooting](troubleshooting.md).

## Contents

- [Getting the list](#getting-the-list)
- [Rules that matter](#rules-that-matter)
- [curl](#curl)
- [Firefox](#firefox)
- [Chrome and Chromium](#chrome-and-chromium)
- [Python (requests)](#python-requests)
- [Node.js](#nodejs)
- [proxychains](#proxychains)
- [Apps in Docker containers](#apps-in-docker-containers)
- [Spreading work over the pool](#spreading-work-over-the-pool)
- [Getting a new IP from your script](#getting-a-new-ip-from-your-script)

## Getting the list

- UI: Proxies -> Actions -> **Export pool as list...** (URL or `host:port` format). The **For apps** tab of the same dialog gives copy-ready snippets for curl, Python requests, Node.js, Firefox, Chrome / Edge and proxychains, for the endpoint with the lowest port.
- CLI: `cirquora list --json` gives ports; to build URLs:

```sh
cirquora --json list | python3 -c 'import json,sys; [print("socks5://127.0.0.1:%d" % p["config"]["listen_port"]) for p in json.load(sys.stdin) if p["config"]["protocol"]=="socks5"]'
```

## Rules that matter

1. **Use `socks5h`, not `socks5`**, wherever the tool distinguishes them. `socks5h` sends the hostname to the proxy so it is resolved at the exit relay. With plain `socks5` many libraries resolve the name on your machine, which leaks the lookup and can break connections to names only Tor can resolve.
2. The proxy is **TCP only**. UDP (QUIC, many games, DNS over UDP) does not go through.
3. A proxy endpoint is bound to `127.0.0.1`. Only programs on the same machine (same network namespace) can use it, unless you deliberately enabled [external access](security.md).
4. One endpoint = one isolation key. Connections through the same endpoint may share circuits and therefore the exit IP; use different endpoints for different exit IPs.
5. A stopped endpoint refuses connections. There is no fallback to your direct connection.
6. Do not run a program that must be anonymous through a proxy it can bypass. In proxy-pool mode Cirquora does not stop leaks from the program itself ([security model](security.md)).
7. For programs that have no proxy setting, or that you cannot trust to honour it, the experimental [whole-system mode](system-mode.md) routes the whole computer through Tor instead (it has no per-program endpoints; UDP and IPv6 are blocked; verified only in a Linux container lab). Do not combine it with a program that is configured to use an endpoint.

## curl

```sh
# SOCKS5 endpoint, hostname resolved at the exit
curl --socks5-hostname 127.0.0.1:10801 https://check.torproject.org/api/ip
# equivalent
curl -x socks5h://127.0.0.1:10801 https://api.ipify.org
# HTTP CONNECT endpoint
curl -x http://127.0.0.1:10803 https://api.ipify.org
# endpoint with authentication (external endpoints only)
curl -x socks5h://USER:PASSWORD@192.0.2.10:10801 https://api.ipify.org
```

Environment variables used by many tools: `ALL_PROXY=socks5h://127.0.0.1:10801` (curl, git, many CLIs), `HTTPS_PROXY=http://127.0.0.1:10803`.

## Firefox

Settings -> General -> Network Settings -> **Manual proxy configuration**: SOCKS Host `127.0.0.1`, Port `10801`, **SOCKS v5**, and tick **Proxy DNS when using SOCKS v5**. Leave the HTTP/HTTPS fields empty. For several exit IPs use separate Firefox profiles (`firefox -P`), each with its own endpoint. This is a proxied browser, not Tor Browser: it keeps its normal fingerprint and cookies.

## Chrome and Chromium

```sh
chrome --proxy-server="socks5://127.0.0.1:10801" --user-data-dir=/tmp/profile-a
```

With the `socks5://` scheme Chrome resolves hostnames through the proxy. Use a distinct `--user-data-dir` per instance, and a different endpoint per instance. Chrome ignores proxy settings for some local addresses by default; add `--proxy-bypass-list="<-loopback>"` only if you really need loopback destinations proxied.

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

Use `socks5h://` (with the `h`), otherwise `requests` resolves names locally. For `aiohttp` use `aiohttp_socks.ProxyConnector.from_url("socks5://127.0.0.1:10801", rdns=True)`.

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

For the global `fetch` (undici) use `undici`'s `ProxyAgent` with the HTTP CONNECT endpoint (`http://127.0.0.1:10803`).

## proxychains

`/etc/proxychains.conf` (proxychains-ng):

```ini
strict_chain
proxy_dns
[ProxyList]
socks5 127.0.0.1 10801
```

```sh
proxychains4 -q curl https://api.ipify.org
```

`proxy_dns` makes the tool resolve names through the proxy. proxychains works by preloading a library, so it does not work with statically linked programs or some hardened macOS binaries.

## Apps in Docker containers

An endpoint on `127.0.0.1` of the host is **not reachable from a container's network namespace**. Options:

- **Linux, host networking:** `docker run --network host ...` puts the container in the host's namespace, so `socks5h://127.0.0.1:10801` works. This also removes network isolation for that container.
- **Bridge network:** give the endpoint a non-loopback listen address (for example the Docker bridge gateway `172.17.0.1`) with `allow_external: true` **and** authentication (see [configuration](configuration.md#endpoint-fields)), and use `socks5h://USER:PASSWORD@172.17.0.1:10801` in the container. Restrict the host firewall so only the Docker network can reach that port. This exposes the proxy to every container on that bridge.
- **Run Cirquora in a container** and put the apps in the same network namespace (`--network container:cirquora`), which keeps the endpoints on loopback.

Cirquora's own container is described in [getting-started](getting-started.md#docker).

## Spreading work over the pool

A round-robin over endpoints gives each worker its own exit IP:

```python
import itertools, requests

PORTS = range(10801, 10821)                      # 20 endpoints
cycle = itertools.cycle(PORTS)

def fetch(url):
    port = next(cycle)
    p = f"socks5h://127.0.0.1:{port}"
    return requests.get(url, proxies={"http": p, "https": p}, timeout=60)
```

Keep concurrency per endpoint modest: each endpoint has a connection cap (`limits.max_connections_per_endpoint`, default 512) and the whole pool shares `limits.max_connections_total` (default 8192); connections beyond the cap are refused. Be considerate of the Tor network and of the sites you contact ([responsible use](../README.md#responsible-use)).

## Getting a new IP from your script

CLI (works for a daemon on the same machine):

```sh
cirquora rotate pool-1            # waits until the new unique IP is observed
cirquora rotate --all
cirquora --json rotate pool-1     # {"results":[{"id","name","ok","old_ip","new_ip",...}]}
```

Optional HTTP API, if you enabled it ([api.md](api.md)):

```sh
curl -X POST -H "Authorization: Bearer $(cat "$DATA_DIR/api-token")" \
  http://127.0.0.1:17650/v1/proxies/p1/rotate
```

Remember that existing connections keep their old circuit; open a new connection after the rotation.
