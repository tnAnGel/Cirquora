> Traduzido do original em inglês; em caso de divergência, prevalece a versão em inglês.

# Usando o pool com outros softwares

Como apontar outros programas para os endpoints do Cirquora e como usar o pool inteiro a partir de um script. Os exemplos pressupõem os endpoints `127.0.0.1:10801`, `127.0.0.1:10802`, ... (SOCKS5) e `127.0.0.1:10803` (HTTP CONNECT).

**Status de verificação.** Os exemplos com `curl` foram executados contra um pool Tor real. As receitas de Firefox, Chrome, Python, Node, proxychains e Docker seguem o comportamento documentado dessas ferramentas, mas **não foram executadas** para este guia; se alguma não funcionar, veja a [solução de problemas](troubleshooting.md).

## Conteúdo

- [Obtendo a lista](#obtendo-a-lista)
- [Regras que importam](#regras-que-importam)
- [curl](#curl)
- [Firefox](#firefox)
- [Chrome e Chromium](#chrome-e-chromium)
- [Python (requests)](#python-requests)
- [Node.js](#nodejs)
- [proxychains](#proxychains)
- [Aplicativos em contêineres Docker](#aplicativos-em-contêineres-docker)
- [Distribuindo o trabalho pelo pool](#distribuindo-o-trabalho-pelo-pool)
- [Obtendo um novo IP a partir do seu script](#obtendo-um-novo-ip-a-partir-do-seu-script)

## Obtendo a lista

- Interface: Proxies -> Actions -> **Export pool as list...** (formato URL ou `host:port`). A aba **For apps** do mesmo diálogo traz trechos prontos para copiar para curl, Python requests, Node.js, Firefox, Chrome / Edge e proxychains, para o endpoint com a menor porta.
- CLI: `cirquora list --json` fornece as portas; para montar as URLs:

```sh
cirquora --json list | python3 -c 'import json,sys; [print("socks5://127.0.0.1:%d" % p["config"]["listen_port"]) for p in json.load(sys.stdin) if p["config"]["protocol"]=="socks5"]'
```

## Regras que importam

1. **Use `socks5h`, não `socks5`**, onde quer que a ferramenta faça a distinção. O `socks5h` envia o nome do host ao proxy, para que ele seja resolvido no relay de saída. Com o `socks5` simples, muitas bibliotecas resolvem o nome na sua máquina, o que vaza a consulta e pode quebrar conexões a nomes que só o Tor consegue resolver.
2. O proxy é **somente TCP**. UDP (QUIC, muitos jogos, DNS sobre UDP) não passa.
3. Um endpoint de proxy faz bind em `127.0.0.1`. Somente programas na mesma máquina (mesmo namespace de rede) podem usá-lo, a menos que você tenha habilitado deliberadamente o [acesso externo](security.md).
4. Um endpoint = uma chave de isolamento. Conexões pelo mesmo endpoint podem compartilhar circuitos e, portanto, o IP de saída; use endpoints diferentes para IPs de saída diferentes.
5. Um endpoint parado recusa conexões. Não há fallback para a sua conexão direta.
6. Não execute, por meio de um proxy que ele possa contornar, um programa que precise ser anônimo. No modo de pool de proxies, o Cirquora não impede vazamentos causados pelo próprio programa ([modelo de segurança](security.md)).
7. Para programas que não têm configuração de proxy, ou em cujo respeito a ela você não pode confiar, o [modo de sistema inteiro](system-mode.md) experimental roteia o computador inteiro pelo Tor (ele não tem endpoints por programa; UDP e IPv6 são bloqueados; verificado apenas em um laboratório de contêineres Linux). Não o combine com um programa configurado para usar um endpoint.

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

Variáveis de ambiente usadas por muitas ferramentas: `ALL_PROXY=socks5h://127.0.0.1:10801` (curl, git, muitas CLIs), `HTTPS_PROXY=http://127.0.0.1:10803`.

## Firefox

Settings -> General -> Network Settings -> **Manual proxy configuration**: SOCKS Host `127.0.0.1`, Port `10801`, **SOCKS v5**, e marque **Proxy DNS when using SOCKS v5**. Deixe os campos HTTP/HTTPS vazios. Para vários IPs de saída, use perfis separados do Firefox (`firefox -P`), cada um com o seu próprio endpoint. Este é um navegador com proxy, não o Tor Browser: ele mantém o seu fingerprint e os cookies normais.

## Chrome e Chromium

```sh
chrome --proxy-server="socks5://127.0.0.1:10801" --user-data-dir=/tmp/profile-a
```

Com o esquema `socks5://`, o Chrome resolve os nomes de host pelo proxy. Use um `--user-data-dir` distinto por instância e um endpoint diferente por instância. Por padrão, o Chrome ignora as configurações de proxy para alguns endereços locais; adicione `--proxy-bypass-list="<-loopback>"` somente se você realmente precisar que destinos em loopback passem pelo proxy.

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

Use `socks5h://` (com o `h`); caso contrário, o `requests` resolve os nomes localmente. Para o `aiohttp`, use `aiohttp_socks.ProxyConnector.from_url("socks5://127.0.0.1:10801", rdns=True)`.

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

Para o `fetch` global (undici), use o `ProxyAgent` do `undici` com o endpoint HTTP CONNECT (`http://127.0.0.1:10803`).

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

O `proxy_dns` faz a ferramenta resolver os nomes pelo proxy. O proxychains funciona pré-carregando uma biblioteca, portanto não funciona com programas linkados estaticamente nem com alguns binários protegidos do macOS.

## Aplicativos em contêineres Docker

Um endpoint em `127.0.0.1` do host **não é alcançável a partir do namespace de rede de um contêiner**. Opções:

- **Linux, rede do host:** `docker run --network host ...` coloca o contêiner no namespace do host, de modo que `socks5h://127.0.0.1:10801` funciona. Isso também remove o isolamento de rede desse contêiner.
- **Rede bridge:** dê ao endpoint um endereço de escuta fora do loopback (por exemplo, o gateway da bridge do Docker, `172.17.0.1`) com `allow_external: true` **e** autenticação (veja [configuração](configuration.md#campos-do-endpoint)), e use `socks5h://USER:PASSWORD@172.17.0.1:10801` no contêiner. Restrinja o firewall do host para que somente a rede Docker possa alcançar essa porta. Isso expõe o proxy a todos os contêineres dessa bridge.
- **Execute o Cirquora em um contêiner** e coloque os aplicativos no mesmo namespace de rede (`--network container:cirquora`), o que mantém os endpoints em loopback.

O contêiner do próprio Cirquora é descrito em [primeiros passos](getting-started.md#docker).

## Distribuindo o trabalho pelo pool

Um round-robin entre os endpoints dá a cada worker o seu próprio IP de saída:

```python
import itertools, requests

PORTS = range(10801, 10821)                      # 20 endpoints
cycle = itertools.cycle(PORTS)

def fetch(url):
    port = next(cycle)
    p = f"socks5h://127.0.0.1:{port}"
    return requests.get(url, proxies={"http": p, "https": p}, timeout=60)
```

Mantenha a concorrência por endpoint moderada: cada endpoint tem um limite de conexões (`limits.max_connections_per_endpoint`, padrão 512) e o pool inteiro compartilha `limits.max_connections_total` (padrão 8192); as conexões além do limite são recusadas. Seja cuidadoso com a rede Tor e com os sites que você contata ([uso responsável](README.md#uso-responsável)).

## Obtendo um novo IP a partir do seu script

CLI (funciona para um daemon na mesma máquina):

```sh
cirquora rotate pool-1            # waits until the new unique IP is observed
cirquora rotate --all
cirquora --json rotate pool-1     # {"results":[{"id","name","ok","old_ip","new_ip",...}]}
```

API HTTP opcional, se você a habilitou ([api.md](../../api.md)):

```sh
curl -X POST -H "Authorization: Bearer $(cat "$DATA_DIR/api-token")" \
  http://127.0.0.1:17650/v1/proxies/p1/rotate
```

Lembre-se de que as conexões existentes mantêm o circuito antigo; abra uma nova conexão após a rotação.
