> Aus dem englischen Original übersetzt; bei Abweichungen gilt die englische Fassung.

# Den Pool mit anderer Software nutzen

Wie Sie andere Programme auf Cirquora-Endpunkte richten und wie Sie den ganzen Pool aus einem Skript verwenden. Die Beispiele setzen die Endpunkte `127.0.0.1:10801`, `127.0.0.1:10802`, ... (SOCKS5) und `127.0.0.1:10803` (HTTP CONNECT) voraus.

**Verifizierungsstatus.** Die `curl`-Beispiele wurden gegen einen echten Tor-Pool ausgeführt. Die Rezepte für Firefox, Chrome, Python, Node, proxychains und Docker folgen dem dokumentierten Verhalten dieser Werkzeuge, wurden für dieses Handbuch aber **nicht ausgeführt**; funktioniert eines nicht, siehe [Fehlerbehebung](troubleshooting.md).

## Inhalt

- [Die Liste beziehen](#die-liste-beziehen)
- [Regeln, die zählen](#regeln-die-zählen)
- [curl](#curl)
- [Firefox](#firefox)
- [Chrome und Chromium](#chrome-und-chromium)
- [Python (requests)](#python-requests)
- [Node.js](#nodejs)
- [proxychains](#proxychains)
- [Apps in Docker-Containern](#apps-in-docker-containern)
- [Arbeit über den Pool verteilen](#arbeit-über-den-pool-verteilen)
- [Eine neue IP aus Ihrem Skript anfordern](#eine-neue-ip-aus-ihrem-skript-anfordern)

## Die Liste beziehen

- Oberfläche: Proxies -> Actions -> **Export pool as list...** (Format URL oder `host:port`). Der Tab **For apps** desselben Dialogs liefert kopierfertige Snippets für curl, Python requests, Node.js, Firefox, Chrome / Edge und proxychains, für den Endpunkt mit dem niedrigsten Port.
- CLI: `cirquora list --json` liefert die Ports; um URLs zu erzeugen:

```sh
cirquora --json list | python3 -c 'import json,sys; [print("socks5://127.0.0.1:%d" % p["config"]["listen_port"]) for p in json.load(sys.stdin) if p["config"]["protocol"]=="socks5"]'
```

## Regeln, die zählen

1. **Verwenden Sie `socks5h`, nicht `socks5`**, wo immer das Werkzeug beides unterscheidet. `socks5h` sendet den Hostnamen an den Proxy, sodass er am Exit-Relay aufgelöst wird. Bei einfachem `socks5` lösen viele Bibliotheken den Namen auf Ihrem Rechner auf, was die Abfrage preisgibt und Verbindungen zu Namen, die nur Tor auflösen kann, scheitern lassen kann.
2. Der Proxy ist **nur TCP**. UDP (QUIC, viele Spiele, DNS über UDP) wird nicht durchgeleitet.
3. Ein Proxy-Endpunkt ist an `127.0.0.1` gebunden. Nur Programme auf demselben Rechner (im selben Netzwerk-Namespace) können ihn nutzen, es sei denn, Sie haben bewusst den [externen Zugriff](security.md) aktiviert.
4. Ein Endpunkt = ein Isolationsschlüssel. Verbindungen über denselben Endpunkt können sich Circuits und damit die Exit-IP teilen; verwenden Sie verschiedene Endpunkte für verschiedene Exit-IPs.
5. Ein gestoppter Endpunkt verweigert Verbindungen. Es gibt keinen Rückfall auf Ihre direkte Verbindung.
6. Betreiben Sie kein Programm, das anonym sein muss, über einen Proxy, den es umgehen kann. Im Modus Proxy pool verhindert Cirquora Leaks des Programms selbst nicht ([Sicherheitsmodell](security.md)).
7. Für Programme, die keine Proxy-Einstellung haben oder denen Sie nicht zutrauen, sie einzuhalten, leitet der experimentelle [Whole-system mode](system-mode.md) stattdessen den ganzen Computer über Tor (er hat keine Endpunkte pro Programm; UDP und IPv6 sind blockiert; nur in einem Linux-Container-Labor verifiziert). Kombinieren Sie ihn nicht mit einem Programm, das auf einen Endpunkt konfiguriert ist.

## curl

```sh
# SOCKS5-Endpunkt, Hostname wird am Exit aufgelöst
curl --socks5-hostname 127.0.0.1:10801 https://check.torproject.org/api/ip
# gleichwertig
curl -x socks5h://127.0.0.1:10801 https://api.ipify.org
# HTTP-CONNECT-Endpunkt
curl -x http://127.0.0.1:10803 https://api.ipify.org
# Endpunkt mit Authentifizierung (nur externe Endpunkte)
curl -x socks5h://USER:PASSWORD@192.0.2.10:10801 https://api.ipify.org
```

Umgebungsvariablen, die viele Werkzeuge verwenden: `ALL_PROXY=socks5h://127.0.0.1:10801` (curl, git, viele CLIs), `HTTPS_PROXY=http://127.0.0.1:10803`.

## Firefox

Settings -> General -> Network Settings -> **Manual proxy configuration**: SOCKS Host `127.0.0.1`, Port `10801`, **SOCKS v5**, und aktivieren Sie **Proxy DNS when using SOCKS v5**. Lassen Sie die HTTP/HTTPS-Felder leer. Für mehrere Exit-IPs verwenden Sie getrennte Firefox-Profile (`firefox -P`), jedes mit eigenem Endpunkt. Dies ist ein Browser hinter einem Proxy, nicht der Tor Browser: Er behält seinen normalen Fingerprint und seine Cookies.

## Chrome und Chromium

```sh
chrome --proxy-server="socks5://127.0.0.1:10801" --user-data-dir=/tmp/profile-a
```

Mit dem Schema `socks5://` löst Chrome Hostnamen über den Proxy auf. Verwenden Sie pro Instanz ein eigenes `--user-data-dir` und pro Instanz einen anderen Endpunkt. Chrome ignoriert Proxy-Einstellungen standardmäßig für einige lokale Adressen; ergänzen Sie `--proxy-bypass-list="<-loopback>"` nur, wenn Sie Loopback-Ziele wirklich über den Proxy leiten müssen.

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

Verwenden Sie `socks5h://` (mit dem `h`), sonst löst `requests` Namen lokal auf. Für `aiohttp` verwenden Sie `aiohttp_socks.ProxyConnector.from_url("socks5://127.0.0.1:10801", rdns=True)`.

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

Für das globale `fetch` (undici) verwenden Sie den `ProxyAgent` von `undici` mit dem HTTP-CONNECT-Endpunkt (`http://127.0.0.1:10803`).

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

`proxy_dns` bewirkt, dass das Werkzeug Namen über den Proxy auflöst. proxychains funktioniert durch das Vorladen einer Bibliothek und daher nicht mit statisch gelinkten Programmen oder einigen gehärteten macOS-Binärdateien.

## Apps in Docker-Containern

Ein Endpunkt auf `127.0.0.1` des Hosts ist **aus dem Netzwerk-Namespace eines Containers nicht erreichbar**. Optionen:

- **Linux, Host-Netzwerk:** `docker run --network host ...` versetzt den Container in den Namespace des Hosts, sodass `socks5h://127.0.0.1:10801` funktioniert. Das hebt auch die Netzwerkisolation dieses Containers auf.
- **Bridge-Netzwerk:** Geben Sie dem Endpunkt eine Listen-Adresse außerhalb von Loopback (zum Beispiel das Docker-Bridge-Gateway `172.17.0.1`) mit `allow_external: true` **und** Authentifizierung (siehe [Konfiguration](configuration.md#endpunktfelder)) und verwenden Sie im Container `socks5h://USER:PASSWORD@172.17.0.1:10801`. Beschränken Sie die Host-Firewall so, dass nur das Docker-Netzwerk diesen Port erreicht. Dies macht den Proxy für jeden Container an dieser Bridge zugänglich.
- **Cirquora in einem Container betreiben** und die Apps im selben Netzwerk-Namespace ausführen (`--network container:cirquora`), wodurch die Endpunkte auf Loopback bleiben.

Cirquoras eigener Container ist in [Erste Schritte](getting-started.md#docker) beschrieben.

## Arbeit über den Pool verteilen

Ein Round-Robin über die Endpunkte gibt jedem Worker seine eigene Exit-IP:

```python
import itertools, requests

PORTS = range(10801, 10821)                      # 20 Endpunkte
cycle = itertools.cycle(PORTS)

def fetch(url):
    port = next(cycle)
    p = f"socks5h://127.0.0.1:{port}"
    return requests.get(url, proxies={"http": p, "https": p}, timeout=60)
```

Halten Sie die Parallelität pro Endpunkt moderat: Jeder Endpunkt hat eine Verbindungsobergrenze (`limits.max_connections_per_endpoint`, Standard 512), und der gesamte Pool teilt sich `limits.max_connections_total` (Standard 8192); Verbindungen über der Obergrenze werden abgewiesen. Nehmen Sie Rücksicht auf das Tor-Netzwerk und die Websites, die Sie kontaktieren ([verantwortungsvolle Nutzung](README.md#verantwortungsvolle-nutzung)).

## Eine neue IP aus Ihrem Skript anfordern

CLI (funktioniert für einen Daemon auf demselben Rechner):

```sh
cirquora rotate pool-1            # wartet, bis die neue eindeutige IP beobachtet wird
cirquora rotate --all
cirquora --json rotate pool-1     # {"results":[{"id","name","ok","old_ip","new_ip",...}]}
```

Optionale HTTP-API, falls aktiviert ([api.md](../../api.md), englisch):

```sh
curl -X POST -H "Authorization: Bearer $(cat "$DATA_DIR/api-token")" \
  http://127.0.0.1:17650/v1/proxies/p1/rotate
```

Denken Sie daran, dass bestehende Verbindungen ihren alten Circuit behalten; öffnen Sie nach der Rotation eine neue Verbindung.
