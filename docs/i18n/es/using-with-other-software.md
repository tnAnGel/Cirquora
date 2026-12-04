> Traducido del original en inglés; si hay diferencias, prevalece la versión en inglés.

# Usar el pool con otro software

Cómo apuntar otros programas a los endpoints de Cirquora y cómo usar todo el pool desde un script. Los ejemplos asumen los endpoints `127.0.0.1:10801`, `127.0.0.1:10802`, ... (SOCKS5) y `127.0.0.1:10803` (HTTP CONNECT).

**Estado de verificación.** Los ejemplos de `curl` se ejecutaron contra un pool de Tor real. Las recetas de Firefox, Chrome, Python, Node, proxychains y Docker siguen el comportamiento documentado de esas herramientas pero **no se ejecutaron** para esta guía; si alguna no funciona, consulta la [solución de problemas](troubleshooting.md).

## Contenido

- [Obtener la lista](#obtener-la-lista)
- [Reglas importantes](#reglas-importantes)
- [curl](#curl)
- [Firefox](#firefox)
- [Chrome y Chromium](#chrome-y-chromium)
- [Python (requests)](#python-requests)
- [Node.js](#nodejs)
- [proxychains](#proxychains)
- [Aplicaciones en contenedores Docker](#aplicaciones-en-contenedores-docker)
- [Repartir el trabajo por el pool](#repartir-el-trabajo-por-el-pool)
- [Obtener una IP nueva desde tu script](#obtener-una-ip-nueva-desde-tu-script)

## Obtener la lista

- Interfaz: Proxies -> Actions -> **Export pool as list...** (formato URL o `host:port`). La pestaña **For apps** del mismo cuadro de diálogo da fragmentos listos para copiar para curl, Python requests, Node.js, Firefox, Chrome / Edge y proxychains, para el endpoint con el puerto más bajo.
- CLI: `cirquora list --json` da los puertos; para construir las URL:

```sh
cirquora --json list | python3 -c 'import json,sys; [print("socks5://127.0.0.1:%d" % p["config"]["listen_port"]) for p in json.load(sys.stdin) if p["config"]["protocol"]=="socks5"]'
```

## Reglas importantes

1. **Usa `socks5h`, no `socks5`**, siempre que la herramienta los distinga. `socks5h` envía el nombre de host al proxy para que se resuelva en el relé de salida. Con `socks5` simple, muchas bibliotecas resuelven el nombre en tu máquina, lo que filtra la consulta y puede romper conexiones a nombres que solo Tor sabe resolver.
2. El proxy es **solo TCP**. UDP (QUIC, muchos juegos, DNS sobre UDP) no pasa.
3. Un endpoint de proxy está enlazado a `127.0.0.1`. Solo los programas de la misma máquina (el mismo espacio de nombres de red) pueden usarlo, salvo que hayas habilitado deliberadamente el [acceso externo](security.md).
4. Un endpoint = una clave de aislamiento. Las conexiones por el mismo endpoint pueden compartir circuitos y, por tanto, la IP de salida; usa endpoints distintos para IP de salida distintas.
5. Un endpoint detenido rechaza las conexiones. No hay retroceso a tu conexión directa.
6. No ejecutes a través de un proxy un programa que deba ser anónimo si puede saltárselo. En el modo de pool de proxies, Cirquora no impide las fugas del propio programa ([modelo de seguridad](security.md)).
7. Para los programas que no tienen ajuste de proxy, o de los que no puedes fiarte de que lo respeten, el [whole-system mode](system-mode.md) experimental enruta todo el equipo a través de Tor (no tiene endpoints por programa; UDP e IPv6 se bloquean; verificado solo en un laboratorio de contenedores Linux). No lo combines con un programa configurado para usar un endpoint.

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

Variables de entorno que usan muchas herramientas: `ALL_PROXY=socks5h://127.0.0.1:10801` (curl, git, muchas CLI), `HTTPS_PROXY=http://127.0.0.1:10803`.

## Firefox

Settings -> General -> Network Settings -> **Manual proxy configuration**: SOCKS Host `127.0.0.1`, Port `10801`, **SOCKS v5**, y marca **Proxy DNS when using SOCKS v5**. Deja vacíos los campos HTTP/HTTPS. Para varias IP de salida usa perfiles de Firefox distintos (`firefox -P`), cada uno con su propio endpoint. Es un navegador con proxy, no Tor Browser: conserva su huella digital y sus cookies normales.

## Chrome y Chromium

```sh
chrome --proxy-server="socks5://127.0.0.1:10801" --user-data-dir=/tmp/profile-a
```

Con el esquema `socks5://`, Chrome resuelve los nombres de host a través del proxy. Usa un `--user-data-dir` distinto por instancia y un endpoint distinto por instancia. Por defecto, Chrome ignora la configuración de proxy para algunas direcciones locales; añade `--proxy-bypass-list="<-loopback>"` solo si realmente necesitas que los destinos de loopback pasen por el proxy.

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

Usa `socks5h://` (con la `h`); de lo contrario `requests` resuelve los nombres en local. Para `aiohttp` usa `aiohttp_socks.ProxyConnector.from_url("socks5://127.0.0.1:10801", rdns=True)`.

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

Para el `fetch` global (undici) usa el `ProxyAgent` de `undici` con el endpoint HTTP CONNECT (`http://127.0.0.1:10803`).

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

`proxy_dns` hace que la herramienta resuelva los nombres a través del proxy. proxychains funciona precargando una biblioteca, por lo que no sirve con programas enlazados estáticamente ni con algunos binarios de macOS endurecidos.

## Aplicaciones en contenedores Docker

Un endpoint en `127.0.0.1` del host **no es accesible desde el espacio de nombres de red de un contenedor**. Opciones:

- **Linux, red del host:** `docker run --network host ...` coloca el contenedor en el espacio de nombres del host, de modo que `socks5h://127.0.0.1:10801` funciona. Esto también elimina el aislamiento de red de ese contenedor.
- **Red bridge:** dale al endpoint una dirección de escucha que no sea loopback (por ejemplo, la puerta de enlace del bridge de Docker `172.17.0.1`) con `allow_external: true` **y** autenticación (consulta [configuración](configuration.md#campos-del-endpoint)), y usa `socks5h://USER:PASSWORD@172.17.0.1:10801` en el contenedor. Restringe el cortafuegos del host para que solo la red de Docker pueda alcanzar ese puerto. Esto expone el proxy a todos los contenedores de ese bridge.
- **Ejecuta Cirquora en un contenedor** y coloca las aplicaciones en el mismo espacio de nombres de red (`--network container:cirquora`), lo que mantiene los endpoints en loopback.

El contenedor propio de Cirquora se describe en [primeros pasos](getting-started.md#docker).

## Repartir el trabajo por el pool

Un round-robin sobre los endpoints le da a cada worker su propia IP de salida:

```python
import itertools, requests

PORTS = range(10801, 10821)                      # 20 endpoints
cycle = itertools.cycle(PORTS)

def fetch(url):
    port = next(cycle)
    p = f"socks5h://127.0.0.1:{port}"
    return requests.get(url, proxies={"http": p, "https": p}, timeout=60)
```

Mantén una concurrencia moderada por endpoint: cada endpoint tiene un tope de conexiones (`limits.max_connections_per_endpoint`, 512 por defecto) y todo el pool comparte `limits.max_connections_total` (8192 por defecto); las conexiones que superan el tope se rechazan. Sé considerado con la red Tor y con los sitios con los que contactas ([uso responsable](README.md#uso-responsable)).

## Obtener una IP nueva desde tu script

CLI (funciona con un daemon en la misma máquina):

```sh
cirquora rotate pool-1            # waits until the new unique IP is observed
cirquora rotate --all
cirquora --json rotate pool-1     # {"results":[{"id","name","ok","old_ip","new_ip",...}]}
```

API HTTP opcional, si la habilitaste ([api.md](../../api.md)):

```sh
curl -X POST -H "Authorization: Bearer $(cat "$DATA_DIR/api-token")" \
  http://127.0.0.1:17650/v1/proxies/p1/rotate
```

Recuerda que las conexiones existentes conservan su circuito anterior; abre una conexión nueva después de la rotación.
