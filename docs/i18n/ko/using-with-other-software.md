> 영어 원문을 번역한 문서입니다. 내용이 다를 경우 영어 버전이 우선합니다.

# 다른 소프트웨어와 함께 풀 사용하기

다른 프로그램이 Cirquora 엔드포인트를 사용하도록 설정하는 방법과, 스크립트에서 풀 전체를 사용하는 방법을 설명합니다. 예제는 엔드포인트 `127.0.0.1:10801`, `127.0.0.1:10802`, ...(SOCKS5)와 `127.0.0.1:10803`(HTTP CONNECT)이 있다고 가정합니다.

**검증 상태.** `curl` 예제는 실제 Tor 풀에서 실행해 보았습니다. Firefox, Chrome, Python, Node, proxychains, Docker 예시는 각 도구의 문서화된 동작을 따랐지만 이 가이드를 위해 **실행해 보지는 않았습니다**. 동작하지 않으면 [문제 해결](troubleshooting.md)을 참고하십시오.

## 목차

- [목록 가져오기](#목록-가져오기)
- [중요한 규칙](#중요한-규칙)
- [curl](#curl)
- [Firefox](#firefox)
- [Chrome과 Chromium](#chrome과-chromium)
- [Python (requests)](#python-requests)
- [Node.js](#nodejs)
- [proxychains](#proxychains)
- [Docker 컨테이너의 앱](#docker-컨테이너의-앱)
- [풀에 작업 분산하기](#풀에-작업-분산하기)
- [스크립트에서 새 IP 받기](#스크립트에서-새-ip-받기)

## 목록 가져오기

- UI: Proxies -> Actions -> **Export pool as list...**(URL 또는 `host:port` 형식). 같은 대화 상자의 **For apps** 탭은 가장 낮은 포트의 엔드포인트에 대해 curl, Python requests, Node.js, Firefox, Chrome / Edge, proxychains용 복사 가능한 스니펫을 제공합니다.
- CLI: `cirquora list --json`은 포트를 제공합니다. URL을 만들려면 다음과 같이 합니다.

```sh
cirquora --json list | python3 -c 'import json,sys; [print("socks5://127.0.0.1:%d" % p["config"]["listen_port"]) for p in json.load(sys.stdin) if p["config"]["protocol"]=="socks5"]'
```

## 중요한 규칙

1. 도구가 구분하는 경우에는 **`socks5`가 아니라 `socks5h`를 사용하십시오.** `socks5h`는 호스트 이름을 프록시로 보내므로 출구 릴레이에서 해석됩니다. 일반 `socks5`에서는 많은 라이브러리가 이름을 사용자의 컴퓨터에서 해석하는데, 이는 조회 내용을 유출하며 Tor만 해석할 수 있는 이름에 대한 연결을 깨뜨릴 수 있습니다.
2. 프록시는 **TCP 전용**입니다. UDP(QUIC, 많은 게임, UDP 기반 DNS)는 통과하지 않습니다.
3. 프록시 엔드포인트는 `127.0.0.1`에 바인딩됩니다. [외부 접근](security.md)을 의도적으로 활성화하지 않는 한, 같은 컴퓨터(같은 네트워크 네임스페이스)의 프로그램만 사용할 수 있습니다.
4. 엔드포인트 하나는 격리 키 하나입니다. 같은 엔드포인트를 통한 연결은 회로를 공유할 수 있으며, 따라서 출구 IP도 같을 수 있습니다. 출구 IP를 다르게 하려면 서로 다른 엔드포인트를 사용하십시오.
5. 중지된 엔드포인트는 연결을 거부합니다. 직접 연결로의 대체는 없습니다.
6. 우회할 수 있는 프록시를 통해 익명성이 필요한 프로그램을 실행하지 마십시오. 프록시 풀 모드에서 Cirquora는 프로그램 자체에서 발생하는 유출을 막지 못합니다([보안 모델](security.md)).
7. 프록시 설정이 없거나 설정을 따를 것이라고 신뢰할 수 없는 프로그램에는, 실험적인 [whole-system mode](system-mode.md)가 대신 컴퓨터 전체를 Tor로 라우팅합니다(프로그램별 엔드포인트는 없으며, UDP와 IPv6는 차단되고, Linux 컨테이너 랩에서만 검증됨). 엔드포인트를 사용하도록 설정된 프로그램과 함께 사용하지 마십시오.

## curl

```sh
# SOCKS5 엔드포인트, 호스트 이름은 출구에서 해석
curl --socks5-hostname 127.0.0.1:10801 https://check.torproject.org/api/ip
# 동일한 방법
curl -x socks5h://127.0.0.1:10801 https://api.ipify.org
# HTTP CONNECT 엔드포인트
curl -x http://127.0.0.1:10803 https://api.ipify.org
# 인증이 있는 엔드포인트 (외부 엔드포인트만 해당)
curl -x socks5h://USER:PASSWORD@192.0.2.10:10801 https://api.ipify.org
```

많은 도구가 사용하는 환경 변수: `ALL_PROXY=socks5h://127.0.0.1:10801`(curl, git, 많은 CLI), `HTTPS_PROXY=http://127.0.0.1:10803`.

## Firefox

Settings -> General -> Network Settings -> **Manual proxy configuration**: SOCKS Host `127.0.0.1`, Port `10801`, **SOCKS v5**를 선택하고 **Proxy DNS when using SOCKS v5**를 체크합니다. HTTP/HTTPS 필드는 비워 둡니다. 출구 IP를 여러 개 사용하려면 Firefox 프로필을 따로 만들고(`firefox -P`) 각 프로필마다 별도의 엔드포인트를 지정하십시오. 이것은 프록시를 거치는 브라우저일 뿐 Tor Browser가 아니며, 일반 핑거프린트와 쿠키를 그대로 유지합니다.

## Chrome과 Chromium

```sh
chrome --proxy-server="socks5://127.0.0.1:10801" --user-data-dir=/tmp/profile-a
```

`socks5://` 스킴을 사용하면 Chrome은 프록시를 통해 호스트 이름을 해석합니다. 인스턴스마다 서로 다른 `--user-data-dir`을, 인스턴스마다 다른 엔드포인트를 사용하십시오. Chrome은 기본적으로 일부 로컬 주소에 대해 프록시 설정을 무시합니다. 루프백 목적지를 정말 프록시해야 하는 경우에만 `--proxy-bypass-list="<-loopback>"`을 추가하십시오.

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

`socks5h://`(`h` 포함)를 사용하십시오. 그렇지 않으면 `requests`가 이름을 로컬에서 해석합니다. `aiohttp`의 경우 `aiohttp_socks.ProxyConnector.from_url("socks5://127.0.0.1:10801", rdns=True)`를 사용하십시오.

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

전역 `fetch`(undici)의 경우 HTTP CONNECT 엔드포인트(`http://127.0.0.1:10803`)와 함께 `undici`의 `ProxyAgent`를 사용하십시오.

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

`proxy_dns`는 도구가 이름을 프록시를 통해 해석하도록 합니다. proxychains는 라이브러리를 미리 로드하는 방식으로 동작하므로, 정적으로 링크된 프로그램이나 일부 강화된 macOS 바이너리에서는 동작하지 않습니다.

## Docker 컨테이너의 앱

호스트의 `127.0.0.1`에 있는 엔드포인트는 **컨테이너의 네트워크 네임스페이스에서 접근할 수 없습니다**. 선택지는 다음과 같습니다.

- **Linux, 호스트 네트워킹:** `docker run --network host ...`는 컨테이너를 호스트의 네임스페이스에 두므로 `socks5h://127.0.0.1:10801`이 동작합니다. 이 방법은 해당 컨테이너의 네트워크 격리도 제거합니다.
- **브리지 네트워크:** 엔드포인트에 루프백이 아닌 수신 주소(예: Docker 브리지 게이트웨이 `172.17.0.1`)를 `allow_external: true` **및** 인증과 함께 지정하고([설정 레퍼런스](configuration.md#엔드포인트-필드) 참고), 컨테이너에서 `socks5h://USER:PASSWORD@172.17.0.1:10801`을 사용합니다. 호스트 방화벽을 제한하여 Docker 네트워크만 해당 포트에 접근할 수 있게 하십시오. 이 방법은 해당 브리지의 모든 컨테이너에 프록시를 노출합니다.
- **Cirquora를 컨테이너에서 실행**하고 앱을 같은 네트워크 네임스페이스에 둡니다(`--network container:cirquora`). 이렇게 하면 엔드포인트가 루프백에 머뭅니다.

Cirquora 자체의 컨테이너는 [시작하기](getting-started.md#docker)에 설명되어 있습니다.

## 풀에 작업 분산하기

엔드포인트에 대한 라운드 로빈은 각 워커에 고유한 출구 IP를 부여합니다.

```python
import itertools, requests

PORTS = range(10801, 10821)                      # 엔드포인트 20개
cycle = itertools.cycle(PORTS)

def fetch(url):
    port = next(cycle)
    p = f"socks5h://127.0.0.1:{port}"
    return requests.get(url, proxies={"http": p, "https": p}, timeout=60)
```

엔드포인트당 동시성은 적당하게 유지하십시오. 각 엔드포인트에는 연결 상한(`limits.max_connections_per_endpoint`, 기본값 512)이 있고 풀 전체는 `limits.max_connections_total`(기본값 8192)을 공유하며, 상한을 넘는 연결은 거부됩니다. Tor 네트워크와 접속하는 사이트를 배려하십시오([책임 있는 사용](README.md#책임-있는-사용)).

## 스크립트에서 새 IP 받기

CLI(같은 컴퓨터의 데몬에서 동작):

```sh
cirquora rotate pool-1            # 새 고유 IP가 관측될 때까지 대기
cirquora rotate --all
cirquora --json rotate pool-1     # {"results":[{"id","name","ok","old_ip","new_ip",...}]}
```

선택적 HTTP API를 활성화했다면([api.md](../../api.md)):

```sh
curl -X POST -H "Authorization: Bearer $(cat "$DATA_DIR/api-token")" \
  http://127.0.0.1:17650/v1/proxies/p1/rotate
```

기존 연결은 이전 회로를 유지한다는 점을 기억하십시오. 교체 후에는 새 연결을 여십시오.
