> Перевод с английского оригинала; при расхождениях приоритет у английской версии.

# Использование пула с другим ПО

Как направить другие программы на эндпоинты Cirquora и как использовать весь пул из скрипта. В примерах предполагаются эндпоинты `127.0.0.1:10801`, `127.0.0.1:10802`, ... (SOCKS5) и `127.0.0.1:10803` (HTTP CONNECT).

**Статус проверки.** Примеры с `curl` запускались на живом пуле Tor. Рецепты для Firefox, Chrome, Python, Node, proxychains и Docker следуют документированному поведению этих инструментов, но для этого руководства **не выполнялись**; если один из них не работает, см. [устранение неполадок](troubleshooting.md).

## Содержание

- [Получение списка](#получение-списка)
- [Важные правила](#важные-правила)
- [curl](#curl)
- [Firefox](#firefox)
- [Chrome и Chromium](#chrome-и-chromium)
- [Python (requests)](#python-requests)
- [Node.js](#nodejs)
- [proxychains](#proxychains)
- [Приложения в контейнерах Docker](#приложения-в-контейнерах-docker)
- [Распределение работы по пулу](#распределение-работы-по-пулу)
- [Новый IP из вашего скрипта](#новый-ip-из-вашего-скрипта)

## Получение списка

- Интерфейс: Прокси -> Действия -> **Экспорт пула списком…** (формат URL или `host:port`). Вкладка **«Для приложений»** того же диалога даёт готовые к копированию фрагменты для curl, Python requests, Node.js, Firefox, Chrome / Edge и proxychains для эндпоинта с наименьшим портом.
- CLI: `cirquora list --json` выдаёт порты; чтобы собрать URL:

```sh
cirquora --json list | python3 -c 'import json,sys; [print("socks5://127.0.0.1:%d" % p["config"]["listen_port"]) for p in json.load(sys.stdin) if p["config"]["protocol"]=="socks5"]'
```

## Важные правила

1. **Используйте `socks5h`, а не `socks5`** везде, где инструмент их различает. `socks5h` передаёт имя хоста прокси, и оно разрешается на выходном узле (exit relay). При обычном `socks5` многие библиотеки разрешают имя на вашей машине: это раскрывает запрос и может сломать соединения с именами, которые умеет разрешать только Tor.
2. Прокси работает **только по TCP**. UDP (QUIC, многие игры, DNS поверх UDP) не проходит.
3. Прокси-эндпоинт (proxy endpoint) привязан к `127.0.0.1`. Использовать его могут только программы на той же машине (в том же сетевом пространстве имён), если вы намеренно не включили [внешний доступ](security.md).
4. Один эндпоинт = один ключ изоляции (isolation key). Соединения через один и тот же эндпоинт могут делить цепочки (circuit) и, следовательно, выходной IP (exit IP); для разных выходных IP используйте разные эндпоинты.
5. Остановленный эндпоинт отклоняет соединения. Отката на ваше прямое соединение нет.
6. Не запускайте программу, которая должна быть анонимной, через прокси, который она может обойти. В режиме прокси-пула Cirquora не предотвращает утечки из самой программы ([модель безопасности](security.md)).
7. Для программ, у которых нет настройки прокси или которым нельзя доверять в её соблюдении, экспериментальный [режим «Вся система»](system-mode.md) направляет через Tor весь компьютер (в нём нет эндпоинтов для отдельных программ; UDP и IPv6 блокируются; проверен только в лаборатории на контейнерах Linux). Не сочетайте его с программой, настроенной на использование эндпоинта.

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

Переменные окружения, которые понимают многие инструменты: `ALL_PROXY=socks5h://127.0.0.1:10801` (curl, git, многие CLI), `HTTPS_PROXY=http://127.0.0.1:10803`.

## Firefox

Настройки -> Основные -> Параметры сети -> **Ручная настройка прокси**: узел SOCKS `127.0.0.1`, порт `10801`, **SOCKS v5**, и отметьте **Прокси-DNS при использовании SOCKS v5**. Поля HTTP/HTTPS оставьте пустыми. Для нескольких выходных IP используйте отдельные профили Firefox (`firefox -P`), каждый со своим эндпоинтом. Это браузер с прокси, а не Tor Browser: у него остаются обычный отпечаток и cookie.

## Chrome и Chromium

```sh
chrome --proxy-server="socks5://127.0.0.1:10801" --user-data-dir=/tmp/profile-a
```

Со схемой `socks5://` Chrome разрешает имена хостов через прокси. Используйте отдельный `--user-data-dir` для каждого экземпляра и разные эндпоинты для разных экземпляров. По умолчанию Chrome игнорирует настройки прокси для некоторых локальных адресов; добавляйте `--proxy-bypass-list="<-loopback>"` только если вам действительно нужно проксировать адреса назначения на loopback.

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

Используйте `socks5h://` (с буквой `h`), иначе `requests` разрешает имена локально. Для `aiohttp` используйте `aiohttp_socks.ProxyConnector.from_url("socks5://127.0.0.1:10801", rdns=True)`.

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

Для глобального `fetch` (undici) используйте `ProxyAgent` из `undici` с эндпоинтом HTTP CONNECT (`http://127.0.0.1:10803`).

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

`proxy_dns` заставляет инструмент разрешать имена через прокси. proxychains работает через подгрузку библиотеки, поэтому не работает со статически слинкованными программами и некоторыми защищёнными бинарными файлами macOS.

## Приложения в контейнерах Docker

Эндпоинт на `127.0.0.1` хоста **недоступен из сетевого пространства имён контейнера**. Варианты:

- **Linux, сеть хоста:** `docker run --network host ...` помещает контейнер в пространство имён хоста, так что `socks5h://127.0.0.1:10801` работает. Это также снимает сетевую изоляцию этого контейнера.
- **Сеть bridge:** задайте эндпоинту адрес прослушивания не на loopback (например, шлюз моста Docker `172.17.0.1`) с `allow_external: true` **и** аутентификацией (см. [конфигурацию](configuration.md#поля-эндпоинта)) и используйте `socks5h://USER:PASSWORD@172.17.0.1:10801` в контейнере. Ограничьте файрволом хоста доступ к этому порту, чтобы до него могла дотянуться только сеть Docker. Это открывает прокси всем контейнерам на этом мосту.
- **Запустите Cirquora в контейнере** и поместите приложения в то же сетевое пространство имён (`--network container:cirquora`): эндпоинты остаются на loopback.

Собственный контейнер Cirquora описан в [начале работы](getting-started.md#docker).

## Распределение работы по пулу

Round-robin по эндпоинтам даёт каждому исполнителю свой выходной IP:

```python
import itertools, requests

PORTS = range(10801, 10821)                      # 20 endpoints
cycle = itertools.cycle(PORTS)

def fetch(url):
    port = next(cycle)
    p = f"socks5h://127.0.0.1:{port}"
    return requests.get(url, proxies={"http": p, "https": p}, timeout=60)
```

Держите параллелизм на каждый эндпоинт умеренным: у каждого эндпоинта есть предел соединений (`limits.max_connections_per_endpoint`, по умолчанию 512), а весь пул делит `limits.max_connections_total` (по умолчанию 8192); соединения сверх предела отклоняются. Проявляйте уважение к сети Tor и к сайтам, с которыми работаете ([ответственное использование](README.md#ответственное-использование)).

## Новый IP из вашего скрипта

CLI (работает для демона на той же машине):

```sh
cirquora rotate pool-1            # waits until the new unique IP is observed
cirquora rotate --all
cirquora --json rotate pool-1     # {"results":[{"id","name","ok","old_ip","new_ip",...}]}
```

Необязательное HTTP API, если вы его включили ([api.md](../../api.md), английский):

```sh
curl -X POST -H "Authorization: Bearer $(cat "$DATA_DIR/api-token")" \
  http://127.0.0.1:17650/v1/proxies/p1/rotate
```

Помните, что существующие соединения сохраняют свою старую цепочку; после смены IP открывайте новое соединение.
