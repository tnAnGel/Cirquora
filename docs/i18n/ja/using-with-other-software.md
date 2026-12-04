> 英語の原文からの翻訳です。相違がある場合は英語版が優先されます。

# 他のソフトウェアでプールを使う

他のプログラムを Cirquora のエンドポイントに向ける方法と、スクリプトからプール全体を使う方法を説明します。例では、エンドポイントとして `127.0.0.1:10801`、`127.0.0.1:10802`、...（SOCKS5）と `127.0.0.1:10803`（HTTP CONNECT）を想定しています。

**検証状況。** `curl` の例は、実際の Tor プールに対して実行しました。Firefox、Chrome、Python、Node、proxychains、Docker のレシピは、それぞれのツールの文書化された動作に従っていますが、このガイドのために**実行はしていません**。動作しない場合は[トラブルシューティング](troubleshooting.md)を参照してください。

## 目次

- [リストの取得](#リストの取得)
- [重要なルール](#重要なルール)
- [curl](#curl)
- [Firefox](#firefox)
- [Chrome と Chromium](#chrome-と-chromium)
- [Python (requests)](#python-requests)
- [Node.js](#nodejs)
- [proxychains](#proxychains)
- [Docker コンテナー内のアプリ](#docker-コンテナー内のアプリ)
- [プール全体に作業を分散する](#プール全体に作業を分散する)
- [スクリプトから新しい IP を取得する](#スクリプトから新しい-ip-を取得する)

## リストの取得

- UI: Proxies -> Actions -> **Export pool as list...**（URL または `host:port` 形式）。同じダイアログの **For apps** タブには、最も小さいポートのエンドポイント向けに、curl、Python requests、Node.js、Firefox、Chrome / Edge、proxychains のそのままコピーできるスニペットがあります。
- CLI: `cirquora list --json` でポートが得られます。URL を組み立てるには次のようにします。

```sh
cirquora --json list | python3 -c 'import json,sys; [print("socks5://127.0.0.1:%d" % p["config"]["listen_port"]) for p in json.load(sys.stdin) if p["config"]["protocol"]=="socks5"]'
```

## 重要なルール

1. ツールが区別する場合は、**`socks5` ではなく `socks5h` を使ってください**。`socks5h` はホスト名をプロキシに送るため、出口リレー（exit relay）で解決されます。単なる `socks5` では、多くのライブラリが名前をお使いのマシン上で解決するため、名前解決が漏れ、Tor でしか解決できない名前への接続が壊れることがあります。
2. プロキシは **TCP 専用**です。UDP（QUIC、多くのゲーム、UDP 上の DNS）は通りません。
3. プロキシエンドポイント（proxy endpoint）は `127.0.0.1` にバインドされています。意図的に[外部アクセス](security.md)を有効にしない限り、同じマシン（同じネットワーク名前空間）上のプログラムだけが使えます。
4. 1 エンドポイント = 1 つの分離キーです。同じエンドポイントを通る接続はサーキット（circuit）を共有し、したがって出口IPも共有することがあります。異なる出口IPが必要なら、異なるエンドポイントを使ってください。
5. 停止中のエンドポイントは接続を拒否します。直接接続へのフォールバックはありません。
6. 匿名でなければならないプログラムを、迂回できるプロキシ経由で動かさないでください。プロキシプールモードでは、Cirquora はプログラム自身による漏洩を防ぎません（[セキュリティモデル](security.md)）。
7. プロキシ設定がないプログラムや、それを守ると信用できないプログラムには、実験的な[ホールシステムモード](system-mode.md)がコンピューター全体を代わりに Tor 経由にします（プログラムごとのエンドポイントはなく、UDP と IPv6 はブロックされ、Linux のコンテナーラボでのみ検証されています）。エンドポイントを使うよう設定されたプログラムと併用しないでください。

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

多くのツールが使う環境変数: `ALL_PROXY=socks5h://127.0.0.1:10801`（curl、git、多くの CLI）、`HTTPS_PROXY=http://127.0.0.1:10803`。

## Firefox

Settings -> General -> Network Settings -> **Manual proxy configuration**: SOCKS Host に `127.0.0.1`、Port に `10801`、**SOCKS v5** を選び、**Proxy DNS when using SOCKS v5** にチェックを入れます。HTTP/HTTPS のフィールドは空のままにします。複数の出口IPが必要な場合は、別々の Firefox プロファイル（`firefox -P`）を使い、それぞれに専用のエンドポイントを割り当てます。これはプロキシ経由のブラウザーであり、Tor Browser ではありません。通常のフィンガープリントとクッキーはそのまま保持されます。

## Chrome と Chromium

```sh
chrome --proxy-server="socks5://127.0.0.1:10801" --user-data-dir=/tmp/profile-a
```

`socks5://` スキームでは、Chrome はホスト名をプロキシ経由で解決します。インスタンスごとに異なる `--user-data-dir` を使い、インスタンスごとに異なるエンドポイントを割り当ててください。Chrome は既定で一部のローカルアドレスについてプロキシ設定を無視します。ループバックの宛先まで本当にプロキシ経由にする必要がある場合にのみ、`--proxy-bypass-list="<-loopback>"` を追加してください。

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

`socks5h://`（`h` 付き）を使ってください。そうしないと `requests` は名前をローカルで解決します。`aiohttp` では `aiohttp_socks.ProxyConnector.from_url("socks5://127.0.0.1:10801", rdns=True)` を使います。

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

グローバルの `fetch`（undici）では、`undici` の `ProxyAgent` と HTTP CONNECT エンドポイント（`http://127.0.0.1:10803`）を使います。

## proxychains

`/etc/proxychains.conf`（proxychains-ng）:

```ini
strict_chain
proxy_dns
[ProxyList]
socks5 127.0.0.1 10801
```

```sh
proxychains4 -q curl https://api.ipify.org
```

`proxy_dns` により、ツールは名前をプロキシ経由で解決します。proxychains はライブラリのプリロードで動作するため、静的リンクされたプログラムや、一部の堅牢化された macOS のバイナリでは動作しません。

## Docker コンテナー内のアプリ

ホストの `127.0.0.1` 上のエンドポイントには、**コンテナーのネットワーク名前空間から到達できません**。選択肢は次のとおりです。

- **Linux、ホストネットワーキング:** `docker run --network host ...` はコンテナーをホストの名前空間に置くため、`socks5h://127.0.0.1:10801` が使えます。これにより、そのコンテナーのネットワーク分離も失われます。
- **ブリッジネットワーク:** エンドポイントにループバック以外のリッスンアドレス（たとえば Docker ブリッジのゲートウェイ `172.17.0.1`）を `allow_external: true` **と**認証付きで設定し（[設定](configuration.md#エンドポイントのフィールド)を参照）、コンテナー内で `socks5h://USER:PASSWORD@172.17.0.1:10801` を使います。ホストのファイアウォールで、Docker ネットワークだけがそのポートに到達できるよう制限してください。この方法では、そのブリッジ上のすべてのコンテナーにプロキシが公開されます。
- **Cirquora をコンテナーで実行**し、アプリを同じネットワーク名前空間に置きます（`--network container:cirquora`）。これにより、エンドポイントはループバックのままになります。

Cirquora 自身のコンテナーについては、[はじめに](getting-started.md#docker)で説明しています。

## プール全体に作業を分散する

エンドポイントを順番に使うラウンドロビンで、各ワーカーに専用の出口IPを割り当てられます。

```python
import itertools, requests

PORTS = range(10801, 10821)                      # 20 endpoints
cycle = itertools.cycle(PORTS)

def fetch(url):
    port = next(cycle)
    p = f"socks5h://127.0.0.1:{port}"
    return requests.get(url, proxies={"http": p, "https": p}, timeout=60)
```

エンドポイントごとの同時実行数は控えめにしてください。各エンドポイントには接続数の上限（`limits.max_connections_per_endpoint`、既定 512）があり、プール全体では `limits.max_connections_total`（既定 8192）を共有します。上限を超える接続は拒否されます。Tor ネットワークや接続先のサイトに配慮してください（[責任ある利用](README.md#責任ある利用)）。

## スクリプトから新しい IP を取得する

CLI（同じマシン上のデーモンに対して動作）:

```sh
cirquora rotate pool-1            # waits until the new unique IP is observed
cirquora rotate --all
cirquora --json rotate pool-1     # {"results":[{"id","name","ok","old_ip","new_ip",...}]}
```

任意の HTTP API を有効にしている場合（[api.md](../../api.md)）:

```sh
curl -X POST -H "Authorization: Bearer $(cat "$DATA_DIR/api-token")" \
  http://127.0.0.1:17650/v1/proxies/p1/rotate
```

既存の接続は古いサーキットを使い続けることに注意してください。ローテーションの後は、新しい接続を開いてください。
