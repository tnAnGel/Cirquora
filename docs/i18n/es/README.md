> Traducido del original en inglés; si hay diferencias, prevalece la versión en inglés.

<div align="center">

<img src="../../assets/logo.svg" alt="Logotipo de Cirquora" width="120" height="120">

# Cirquora

**Un pool de proxies Tor locales con IP de salida distintas, un «New IP» con un clic y control de país por endpoint. O envía todo el equipo a través de Tor con un kill switch (experimental).**
Ejecútalo como aplicación de escritorio o como servicio sin interfaz, 24/7.

[![License: MIT](https://img.shields.io/badge/license-MIT-2ea44f.svg)](../../../LICENSE)
[![Rust](https://img.shields.io/badge/rust-stable%20%E2%89%A5%201.94-dea584.svg?logo=rust&logoColor=white)](../../building.md)
[![Tauri 2](https://img.shields.io/badge/desktop-Tauri%202-24c8db.svg?logo=tauri&logoColor=white)](../../../apps/desktop)
[![Status: pre-alpha](https://img.shields.io/badge/status-pre--alpha-orange.svg)](../../roadmap.md)
[![Verified on: macOS](https://img.shields.io/badge/proxy%20pool%20verified%20on-macOS%20(Apple%20Silicon)-lightgrey.svg?logo=apple&logoColor=white)](installing.md)
[![Whole-system mode: experimental](https://img.shields.io/badge/whole--system%20mode-experimental%2C%20Linux%20verified-orange.svg)](system-mode.md)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [Русский](../ru/README.md) · **Español** · [Português (Brasil)](../pt-BR/README.md) · [Français](../fr/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [한국어](../ko/README.md)

</div>

<p align="center">
  <img src="../../assets/screenshot-proxies.png" alt="Pantalla Proxies de Cirquora con el inspector abierto" width="900"><br>
  <sub>La pantalla Proxies con el inspector. Captura de la interfaz funcionando con el <b>backend de desarrollo (datos de ejemplo)</b>, no con una red Tor real. Tomada el 2026-12-04.</sub>
</p>

> **Beta (primera versión pública 0.9.8).** El modo de pool de proxies solo está verificado por completo en macOS (Apple Silicon); en Linux solo se ejecutaron el demonio y la CLI en línea de comandos (arm64 y x86_64 emulado), con Tor real en contenedores Debian 12. **El modo de todo el sistema es experimental:** su backend de Linux superó un laboratorio de fugas con captura de paquetes en contenedores Docker (nunca en un escritorio real ni con una tarjeta de red real), los **backends de macOS y Windows nunca se han ejecutado en un sistema real**, y en Windows no se ha probado nada (solo compilación cruzada). Los archivos de la versión los genera el workflow de publicación al subir una etiqueta de versión (la primera es `0.9.8`, una versión preliminar con instaladores sin firmar; véase [Inicio rápido](#inicio-rápido)); si la página de releases de este repositorio aún no muestra ninguna, compile desde el código fuente. Las interfaces pueden cambiar. Detalle por plataforma y función: [Estado](#estado-y-verificación).

> **No es un producto oficial del Tor Project.** Cirquora es un proyecto independiente, sin afiliación, respaldo ni patrocinio del Tor Project. «Tor» es una marca registrada del Tor Project, Inc.

## Qué es

Muchas herramientas necesitan un proxy: scrapers, entornos de pruebas, navegadores, gestores de descargas, bots, suites de QA. Cirquora te ofrece **un pool de endpoints de proxy locales**, cada uno con SOCKS5 o HTTP CONNECT (eliges por endpoint), por ejemplo `127.0.0.1:10801`, `127.0.0.1:10802`, ... Cada endpoint envía su tráfico a través de Tor y está aislado de los demás, de modo que endpoints distintos usan circuitos distintos. Después, Cirquora **mide la IP de salida de cada endpoint** y, cuando dos endpoints coinciden en la misma IP de salida, rota uno de ellos hasta que el pool tenga IP de salida distintas.

Entonces puedes:

- apuntar cualquier software a cualquier endpoint (`socks5h://127.0.0.1:10801`), o exportar todo el pool como una lista con un clic;
- pulsar **New IP** para obtener una IP de salida nueva en un endpoint, en una selección o en todo el pool, mientras el resto conserva la suya;
- fijar un endpoint a países de salida (lista de permitidos, lista de excluidos, estricto o mejor esfuerzo);
- mantenerlo en ejecución desatendida como daemon (se proporcionan una unidad de systemd, un instalador de LaunchAgent para macOS y una imagen de Docker; la unidad de systemd no se ha ejecutado en un host real) y controlarlo desde la CLI, o usar la interfaz de escritorio.

Todos los endpoints comparten un único cliente de Tor: un pool de 1000 endpoints son 1000 listeners locales, no 1000 procesos de Tor.

**Modo de todo el sistema (whole-system mode, experimental).** En lugar de apuntar cada programa a un endpoint, un botón de la pantalla **Home** envía todo el tráfico TCP del equipo a través de Tor, responde al DNS a través de Tor, bloquea UDP e IPv6 y (con **IP exposure protection**, activada por defecto) corta la red en lugar de recurrir jamás a una conexión directa. Necesita un pequeño helper con privilegios (`cirquora-netd`) y ejecuta en paralelo entre 8 y 22 identidades de Tor («lanes»). Lee [docs/system-mode.md](system-mode.md) y sus [límites](system-mode.md#límites-lo-que-no-protege) antes de usarlo; **no** está verificado en macOS ni en Windows.

## Funcionalidades

| | |
|---|---|
| **Pool de salidas únicas** | IP de salida medida por endpoint, detección de duplicados (insignia `dup`, columna `UNIQUE`), rotación automática del más reciente de dos endpoints en colisión. Mejor esfuerzo; consulta [Cómo funciona la unicidad](#cómo-funciona-la-unicidad-y-sus-límites). |
| **New IP** | Por endpoint, selección, grupo o pool completo desde la interfaz; desde la CLI (`cirquora rotate`); un endpoint cada vez desde la API HTTP opcional. Los demás endpoints conservan sus circuitos. |
| **Rotación automática y sticky** | New IP cada N segundos (mínimo 30), o «sticky» para conservar una IP el mayor tiempo posible (un endpoint sticky también queda exento de la rotación por unicidad). |
| **País de salida por endpoint** | Listas de permitidos y de excluidos, modo estricto que falla de forma cerrada en lugar de relajar la política. Perfiles geo guardados, valores predeterminados por grupo con excepciones por endpoint. |
| **Dos backends de Tor** | Arti (Rust puro, predeterminado) y el binario de Tor en C, tras una única interfaz `TorEngine`. Consulta [la comparación](#arti-frente-a-c-tor). |
| **SOCKS5 y HTTP CONNECT** | Loopback por defecto; el DNS se resuelve en el relé de salida. Sin retroceso silencioso a una conexión directa. Se rechazan las direcciones de destino de loopback y privadas. |
| **Salud y recuperación** | Máquina de salud de nueve estados, sondeos activos de salida, retroceso acotado con disyuntor de circuito. La **recuperación automática** (activada por defecto, por proxy o grupo) reinicia un endpoint caído con un ritmo lento que nunca se rinde, y nunca reinicia uno que hayas detenido tú. Un endpoint con fallos no afecta a los demás. |
| **Escritorio, daemon, CLI** | Interfaz Tauri 2 + React (tema oscuro, claro o del sistema; inglés y ruso; banderas de países), `cirquora-daemon` sin interfaz, CLI `cirquora` automatizable con `--json`. |
| **GeoIP local** | País de salida y red (ASN) resueltos en tu equipo a partir de datos GeoLite (la ciudad es un interruptor opcional, unos 50 MB). Se descarga a través de Tor en el primer arranque y se actualiza automáticamente; no se envía nada a ningún servicio de consulta. Consulta [design-notes.md](../../design-notes.md#geoip-database). |
| **Exportación para otro software** | Líneas `socks5://127.0.0.1:PORT` o `host:port`; la interfaz copia fragmentos listos para curl, Firefox, Chrome, Python, Node y proxychains; las recetas de Docker están en [la guía](using-with-other-software.md). |
| **Whole-system mode** (experimental) | «Connect» con un botón en **Home**: todo el TCP del equipo a través de Tor, DNS respondido a través de Tor, UDP e IPv6 bloqueados, exención opcional de la LAN. Dispositivo TUN propio y pila TCP en espacio de usuario, sin configurar cada aplicación. [Guía](system-mode.md). |
| **Lanes** | Entre 8 y 22 identidades de Tor permanentes con sus propios circuitos; las conexiones nuevas se reparten entre ellas (sticky o round robin), las lanes caídas se sustituyen y se señalan las IP de salida duplicadas. Pantalla **Lanes** y `cirquora system lanes`. |
| **IP exposure protection** | Un kill switch en el cortafuegos del sistema operativo, activado por defecto en el whole-system mode: si Tor no se puede usar, la red se bloquea en lugar de filtrar tráfico. El estado se lee de vuelta a partir de las reglas reales. Desactivarla exige confirmación explícita. `cirquora system restore` devuelve la red, incluso sin el daemon. |
| **Statistics** | Un registro local y medido de las IP de salida encontradas y usadas, el tráfico por hora, endpoint y salida, los cambios de identidad y los resultados de los sondeos, con una biblioteca de gráficos SVG (área, barras, anillo, mapa de calor, histograma) y exportación JSON/CSV. Nunca destinos ni clientes. [Detalles](statistics.md). |
| **Seguro por defecto** | Socket de control local accesible solo por su propietario, listeners solo en loopback, credenciales en el llavero del sistema (o en una variable de entorno en hosts sin interfaz), sin telemetría. Consulta [Modelo de seguridad](#modelo-de-seguridad). |

## Capturas de pantalla

<table>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-home.png" alt="Pantalla Home con Whole system conectado"></td>
    <td width="50%"><img src="../../assets/screenshot-lanes.png" alt="Pantalla Lanes"></td>
  </tr>
  <tr>
    <td align="center"><sub>Home: un botón, elección de modo, IP exposure protection</sub></td>
    <td align="center"><sub>Lanes: las identidades de Tor del whole-system mode</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-stats.png" alt="Pantalla Statistics"></td>
    <td width="50%"><img src="../../assets/screenshot-overview.png" alt="Pantalla Overview"></td>
  </tr>
  <tr>
    <td align="center"><sub>Statistics (los datos de ejemplo aparecen etiquetados como «Demo data» en la aplicación)</sub></td>
    <td align="center"><sub>Overview</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-settings.png" alt="Pantalla Settings"></td>
    <td></td>
  </tr>
  <tr>
    <td align="center"><sub>Settings</sub></td>
    <td></td>
  </tr>
</table>

<sub>Tema oscuro, capturas del 2026-12-04 contra el **backend de desarrollo de la interfaz (datos simulados y un helper simulado)**, etiquetado como «Dev backend» en la barra de título. Las direcciones IP, las lanes y las cifras mostradas son datos de ejemplo, no una red Tor real ni un cambio de red real. Las ejecuciones reales sobre Tor aparecen en la salida de la línea de comandos más abajo.</sub>

## Arquitectura

<p align="center">
  <img src="../../assets/architecture.svg" alt="Arquitectura de Cirquora: su software se conecta a endpoints de proxy locales; los endpoints abren flujos mediante un único TorEngine compartido (Arti o C Tor) hacia la red Tor y los sitios de destino; el Manager controla los endpoints y el motor; la aplicación de escritorio, la CLI y la API HTTP controlan el Manager por IPC" width="100%">
</p>

Un cliente de Tor, muchos endpoints, una clave de aislamiento por endpoint. Más detalles en [architecture.md](architecture.md).

El **whole-system mode** añade un segundo frontal al mismo motor: el tráfico del sistema operativo entra en un dispositivo TUN, una pila TCP en espacio de usuario lo convierte en flujos, y los flujos se reparten entre 8 y 22 lanes sobre el motor compartido. El helper con privilegios `cirquora-netd` (un proceso aparte) instala el kill switch del cortafuegos, el dispositivo TUN, las rutas y los ajustes de DNS; el propio daemon no necesita derechos de administrador.

<p align="center">
  <img src="../../assets/system-mode-path.svg" alt="Whole-system mode: todas las aplicaciones entran en un dispositivo TUN; una pila TCP en espacio de usuario dentro del daemon de Cirquora reparte los flujos entre lanes sobre el TorEngine compartido y hacia la red Tor; el helper con privilegios cirquora-netd crea el dispositivo TUN e instala el kill switch del cortafuegos; cirquora-restore lo elimina todo sin el daemon" width="100%">
</p>

Diseño: [docs/system-mode-architecture.md](../../system-mode-architecture.md), [design-notes.md](../../design-notes.md#whole-system-mode), modelo de amenazas [docs/system-mode-threat-model.md](../../system-mode-threat-model.md).

## Cómo funciona la unicidad y sus límites

Tor elige los relés de salida ponderando por ancho de banda y **no promete** que dos circuitos obtengan salidas distintas. A medida que el pool crece (el efecto cumpleaños) o cuando una política de países deja pocas salidas, las colisiones se vuelven probables. Por eso Cirquora no da la unicidad por supuesta: la mide y la hace cumplir:

1. Cuando un endpoint queda listo, Cirquora envía una pequeña petición HTTP simple usando la clave de aislamiento propia de ese endpoint y registra la **IP de salida** que observa.
2. Mantiene un registro `IP de salida -> endpoints` de los endpoints *en servicio*. Si la nueva IP de salida ya está ocupada, el endpoint más reciente recibe una **nueva clave de aislamiento** (circuitos nuevos, sin tocar los demás endpoints) y se vuelve a sondear, hasta 8 intentos.
3. Si no consigue una IP de salida única (por ejemplo, porque el pool es mayor que el número de salidas disponibles según su política de países), el endpoint sigue activo pero se marca como **degraded** con un mensaje explícito. Nunca finge.
4. `exit_unique` en el estado es siempre el estado **medido**: unique, duplicate o unknown.

Cuánto se sostiene esto depende del tamaño del pool y de la política de países: una política estricta para un país con pocos relés de salida no puede dar IP distintas a un pool grande. Las tasas de colisión esperadas, los techos por país y las comprobaciones en vivo están en [docs/uniqueness.md](../../uniqueness.md).

Lo que esto **no** te da:

- Ninguna garantía. La unicidad es de mejor esfuerzo y puede fallar o perderse brevemente (por ejemplo, cuando Tor sustituye por su cuenta un circuito caducado).
- Las conexiones existentes conservan su circuito anterior cuando un endpoint rota; solo las conexiones nuevas usan el nuevo.
- Dos IP distintas pueden pertenecer al mismo operador o a la misma red /16. «IP distinta» no significa «operador distinto».
- La IP que informa el daemon es la que vio el sondeo, y el sondeo es una petición HTTP simple, así que el relé de salida que la transporta podría informar una IP falsa. En ejecuciones reales, una petición `curl` a través de un endpoint SOCKS5 a veces salió desde una IP distinta de la del último resultado del sondeo (consulta la captura más abajo; probablemente un reemplazo de circuito entre el sondeo y la petición). Trata la salida informada como una observación. Consulta [docs/arti-backend-notes.md](../../arti-backend-notes.md) para los resultados medidos de las pruebas del pool.
- Los países de salida provienen de datos GeoIP (la base de datos local GeoLite, o la propia tabla del motor de Tor hasta que se descargue) y pueden ser incorrectos.
- Este producto incluye datos GeoLite creados por MaxMind, disponibles en <https://www.maxmind.com>. Las bases de datos se descargan en tiempo de ejecución y no forman parte de este repositorio.

## Inicio rápido

> **¿Eres nuevo? Sigue [INSTALL.md](INSTALL.md):** instrucciones paso a paso para descargar una versión o compilar desde el código fuente en macOS, Linux y Windows, con una comprobación de que funciona. Las secciones de abajo son la versión corta.

Los **paquetes de versión** (instaladores de escritorio para macOS, Linux y Windows, y archivos de CLI + daemon) se adjuntan a la pre-release de GitHub de cada etiqueta de versión, a partir de `0.9.8`; los nombres de archivo, la verificación de sumas de comprobación y los pasos de Gatekeeper/SmartScreen para las compilaciones sin firmar están en [docs/installing.md](installing.md). Si todavía no hay versión publicada, compila desde el código fuente: Rust estable (al menos 1.94, que necesitan las dependencias bloqueadas) y, para la aplicación de escritorio, Node.js 20.19+ o 22 LTS y los [requisitos previos de Tauri 2](https://v2.tauri.app/start/prerequisites/). Detalles completos: [docs/getting-started.md](getting-started.md) y [docs/building.md](../../building.md).

### Aplicación de escritorio

```sh
git clone https://github.com/tnAnGel/Cirquora.git && cd Cirquora
cd apps/desktop/ui && npm ci && cd ../src-tauri
cargo install tauri-cli --version "^2" --locked
cargo tauri dev                      # or: cargo tauri build
```

Crea un proxy en **Proxies -> New proxy**, inicia el motor (**Overview**), inicia el proxy y copia su endpoint; o pulsa **Connect** en **Home** con *Proxy pool* seleccionado. Con el backend de desarrollo (`npm run dev` en `apps/desktop/ui`) la interfaz muestra solo datos de ejemplo y el whole-system mode está simulado (etiquetado como «Dev backend»).

### Whole-system mode (experimental)

Instala una vez el helper con privilegios (la aplicación lo ofrece en el primer Connect; los pasos por línea de comandos están en [docs/system-mode-install.md](../../system-mode-install.md)) y luego pulsa **Connect** con *Whole system* seleccionado en **Home**, o:

```sh
cirquora system connect            # 12 lanes (the saved count), IP exposure protection ON
cirquora system status
cirquora system disconnect         # or, if anything is stuck:
cirquora system restore            # removes every rule, route, TUN device and DNS override; works without the daemon
```

Lee primero [docs/system-mode.md](system-mode.md). El backend de Linux se verificó en un laboratorio de fugas con Docker y en una máquina virtual real Debian 12 (arm64) con systemd y Tor real ([linux-verification.md](../../linux-verification.md)); **no confíes todavía en macOS ni en Windows** (nunca se ha ejecutado en un sistema real). Todavía no hay una versión empaquetada; el paquete de escritorio compilado con `scripts/build.sh` incluye los binarios del helper y el botón **Install background service** los instala ([docs/system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources)).

### Script de compilación

`scripts/build.sh` (macOS, Linux) y `scripts\build.bat` (Windows) compilan la interfaz, la aplicación de escritorio, el daemon y la CLI para una o varias plataformas y escriben los artefactos y `SHA256SUMS` en `dist/<version>/<os>-<arch>/`:

```sh
scripts/build.sh                      # on a terminal: interactive menu; otherwise the host platform
scripts/build.sh --list               # which platforms this host builds natively or by cross-compiling
scripts/build.sh linux-x86_64 --component daemon,cli
scripts/build.sh check                # fmt, clippy, tests, UI lint/typecheck/tests
```

Los instaladores de escritorio solo se pueden compilar de forma nativa en su propio sistema operativo; para las demás plataformas se obtienen los binarios de línea de comandos mediante compilación cruzada (macOS: para Linux y Windows hace falta tener instalados zigbuild / xwin). Se produjeron desde macOS compilaciones cruzadas de la CLI y el daemon para los otros cinco destinos y los dos de Linux se ejecutaron en contenedores; los de Windows y macOS x86_64 nunca se ejecutaron. Solo la compilación para macOS arm64 se ejecutó de principio a fin; consulta [docs/building.md](../../building.md) y [docs/cross-compilation.md](../../cross-compilation.md). Para el paquete de escritorio, el script prepara los binarios del helper (`cirquora-netd`, `cirquora-restore`, `cirquora-gateway`, `cirquora-daemon`) con `scripts/system/stage-helper-bins.sh` (consulta [docs/system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources)).

### Daemon y CLI

```sh
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon &                 # runs in the foreground; use systemd or Docker for a service
target/release/cirquora status
```

### Docker (daemon sin interfaz)

```sh
docker build -t cirquora-daemon .
docker run -d --name cirquora --read-only --tmpfs /tmp --cap-drop ALL \
  --tmpfs /run/cirquora:uid=10001,gid=10001,mode=0700 \
  -v cirquora-data:/var/lib/cirquora cirquora-daemon
docker exec cirquora cirquora --socket /run/cirquora/cirquora.sock status
```

Comprobado el 2026-12-03 (arm64, OrbStack): la imagen se compila, el daemon arranca y el motor Arti empieza el bootstrap; sin `--tmpfs /tmp`, un contenedor con `--read-only` no consigue enlazar su socket. No se probó el tráfico de endpoints a través de un contenedor, ni tampoco linux/amd64. Los endpoints escuchan en loopback **dentro** del contenedor. Para alcanzarlos desde el host hace falta la activación explícita del acceso externo con autenticación (consulta [getting-started.md](getting-started.md#docker) y [design-notes.md](../../design-notes.md#security-boundaries)).

## La CLI en acción

Un pool de tres endpoints sobre la **red Tor real** (backend Arti, macOS Apple Silicon, una ejecución el 2026-12-03, compilación release, directorio de datos temporal nuevo; para la captura se usaron los puertos 45801-45803). La salida es literal, salvo que el `list` mostrado es el obtenido unos 25 segundos después de `start`:

```console
$ cirquora config import pool.json
applied: 3 added, 0 updated, 0 removed
$ cirquora start --all
ok    pool-1 (127.0.0.1:45801) -> ready
ok    pool-2 (127.0.0.1:45802) -> ready
ok    pool-3 (127.0.0.1:45803) -> ready
$ cirquora list
ID  STATUS   NAME    GROUP  LOCAL            EXIT  EXIT IP        UNIQUE  LATENCY  UPTIME
p1  healthy  pool-1  -      127.0.0.1:45801  NL    192.42.116.19  unique  2372ms   27s
p2  healthy  pool-2  -      127.0.0.1:45802  US    23.129.64.174  unique  3847ms   27s
p3  healthy  pool-3  -      127.0.0.1:45803  LU    107.189.8.181  unique  2193ms   27s
$ curl --socks5-hostname 127.0.0.1:45801 https://check.torproject.org/api/ip
{"IsTor":true,"IP":"171.25.193.132"}
$ curl -x http://127.0.0.1:45803 https://check.torproject.org/api/ip
{"IsTor":true,"IP":"107.189.8.181"}
$ cirquora rotate pool-1
ok    pool-1: 192.42.116.19 -> 45.66.35.42 (unique, 1 attempt(s))
$ cirquora daemon stop
daemon stopped
```

Fíjate en la primera línea de `curl`: la IP de salida (`171.25.193.132`) difiere de la `192.42.116.19` del sondeo para el mismo endpoint, como se explicó antes; el endpoint HTTP CONNECT (`pool-3`) coincidió con su sondeo. Inmediatamente después de `start`, `list` muestra los endpoints como `ready` y todavía sin salida; pasan a `healthy` tras el primer sondeo de salida. La columna de latencia es el tiempo de ida y vuelta del sondeo de salida a través de Tor, no una prueba de velocidad.

Whole-system mode, una ejecución el 2026-12-04 con el **motor Arti real sobre la red Tor pública**, pero con el helper **simulado (mock)** (sin cambios de cortafuegos, rutas ni DNS en este equipo) y el dispositivo TUN en memoria ([docs/system-mode.md](system-mode.md#estado-qué-está-verificado-y-qué-no)). Muestra lanes y salidas, no un equipo protegido:

```console
$ cirquora system status
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
Exit countries: AT, DE, FR, NL, SE, UA, US
Latency:      3046 ms (median of live lanes)
Blocked UDP:  0 packet(s) (Tor cannot carry UDP)
$ cirquora system lanes
LANE  STATE    EXIT IP          CC  LATENCY  FLOWS  IN     OUT   IP AGE  DUP
0     healthy  192.42.116.143   NL  3276 ms  0      888 B  56 B  15s     -
1     healthy  185.220.101.169  DE  3088 ms  0      0 B    0 B   15s     -
2     healthy  109.70.100.13    AT  2034 ms  0      0 B    0 B   16s     -
...
```

El archivo de pool usado arriba (`pool.json`) es un perfil (los puertos son simplemente puertos libres); la CLI completa está en [docs/cli.md](cli.md):

```json
{"schema_version":1,"proxies":[
 {"id":"p1","name":"pool-1","listen_ip":"127.0.0.1","listen_port":45801,"protocol":"socks5"},
 {"id":"p2","name":"pool-2","listen_ip":"127.0.0.1","listen_port":45802,"protocol":"socks5"},
 {"id":"p3","name":"pool-3","listen_ip":"127.0.0.1","listen_port":45803,"protocol":"http_connect"}]}
```

## Arti frente a C Tor

Ambos backends se sitúan tras el mismo contrato `TorEngine` y el mismo manager los usa a los dos. Elige uno en **Settings -> Tor Engine** o con `cirquora config set engine arti|c_tor`.

| | **Arti** (predeterminado) | **C Tor** |
|---|---|---|
| Implementación | Biblioteca Rust, en el mismo proceso | El binario oficial `tor`, lanzado y controlado a través de su puerto de control (un proceso para todo el motor) |
| Instalación | Nada adicional (para compilar hace falta Rust 1.94+) | Debe estar instalado `tor` >= 0.4.7 (en PATH, o `CIRQUORA_TOR_BIN`); verificado en vivo solo con 0.4.9.17 |
| Países de salida por endpoint | Un país por stream; varios países permitidos se emulan eligiendo uno; las listas de excluidos se emulan | Listas nativas de permitidos y excluidos; el modo estricto se verifica contra el país de salida real y las violaciones se cierran |
| Nueva identidad por endpoint | Nuevo token de aislamiento | Nueva identidad SOCKS y un circuito construido por el controlador |
| Coste de arranque con muchos endpoints | Menor | La construcción de circuitos para cada nueva identidad se serializa por motor |
| Bridges, transportes conectables, servicios onion | No habilitados en esta compilación | Posibles en Tor, **no integrados** en Cirquora |
| Madurez | Arti es 0.x y su API cambia cada mes | Tor maduro, pero la integración del control es nueva aquí |
| Verificado | Ejecuciones en vivo en macOS (pool de 20, DE estricto, rotación) | Una ejecución en vivo en macOS (52 países de salida, DE estricto, rotación) más pruebas sin conexión |

Detalles y límites: [docs/arti-backend-notes.md](../../arti-backend-notes.md) y [docs/ctor-backend-notes.md](../../ctor-backend-notes.md).

## Cifras medidas

Lo que se midió y cómo:

- **Sobrecarga propia de Cirquora** (backend simulado, servidor echo local, Apple M3 Max, 5 ejecuciones por tamaño): 1000 endpoints arrancan en unos 27 ms, en reposo ocupan unos 48 MiB de RSS y 1015 descriptores de archivo, sin fugas de descriptores ni de tareas tras el apagado. Estas cifras **no dicen nada** sobre la velocidad de Tor. Método, tabla y salvedades: [docs/performance.md](../../performance.md).
- **Tor real, Arti, pool de 20** (una ejecución, macOS): 20 de 20 endpoints tenían IP de salida distintas tras 73 s (19 tras 14 s); «New IP» en un endpoint tardó 1,9 s; la rotación automática a 30 s cambió la IP en cada uno de 3 ciclos; 10 endpoints con `DE` estricto convergieron a 10 IP únicas tras 65 s. 10 endpoints sostuvieron 240 s de tráfico keep-alive con 0 reinicios de conexión. Fuente y salvedades: [docs/arti-backend-notes.md](../../arti-backend-notes.md).
- **Rampa de capacidad y mini-soak, Arti en vivo** (una máquina, de 12 a 15 minutos, **no** un resultado de 24 h): 10 y 25 endpoints, todos healthy con salidas distintas en 12 a 18 s; con 50 endpoints uno falló por un timeout de salida y el pool necesitó unos 10 minutos para llegar a 49 de 50 salidas distintas; entre el 96 y el 100 % de las peticiones ligeras tuvieron éxito. No se ha hecho una ejecución de 24 horas. Hallazgos y salvedades: [docs/soak-results.md](../../soak-results.md).
- **Salidas duplicadas esperadas** sin aplicar la unicidad (modelo a partir de un consenso real): alrededor de un 52 % de probabilidad de al menos un duplicado en un pool de 25, y un 94 % con 50. Tabla, techos por país y comprobaciones en vivo: [docs/uniqueness.md](../../uniqueness.md).
- Las cifras de una sola ejecución en la red pública varían con el consenso. No son garantías.

## Modelo de seguridad

- **Solo local por defecto.** Los listeners se enlazan a `127.0.0.1`. Un enlace fuera de loopback requiere una activación explícita por endpoint **y** un nombre de usuario y contraseña.
- **Fallo cerrado.** Si Tor no está listo o no se puede cumplir una política estricta de países, las conexiones fallan; no hay retroceso a conexión directa. Los nombres de host se resuelven en el relé de salida, nunca en local.
- **El whole-system mode** añade un helper con privilegios (`cirquora-netd`) que es el único proceso autorizado a cambiar el cortafuegos, las rutas, el TUN y el DNS; se accede a él por un socket local accesible solo por su propietario, valida cada plan y rechaza las peticiones que romperían el orden «primero bloquear, después hacer el túnel». El kill switch vive en el kernel y sobrevive a caídas de la aplicación, el daemon y el helper. Límites y catálogo de fugas: [system-mode-threat-model.md](../../system-mode-threat-model.md).
- **El control local** es un socket Unix con permisos solo para el propietario (en Windows, un named pipe con una ACL restringida, compilado pero nunca ejecutado en Windows). La API HTTP opcional está tras la característica de cargo `http-api` (no incluida en las compilaciones predeterminadas), desactivada en tiempo de ejecución por defecto, solo en loopback y protegida con token bearer; consulta [docs/api.md](../../api.md).
- **Los secretos** (contraseñas de los listeners) viven en el llavero del sistema operativo, o en variables de entorno `CIRQUORA_SECRET_<REF>` en hosts sin interfaz; las exportaciones, los registros y los diagnósticos no contienen ninguno. **Sin telemetría.** Las únicas peticiones que Cirquora hace por sí mismo son la descarga de la base de datos GeoIP (a través de Tor por defecto) y, en la aplicación de escritorio, la comprobación de actualizaciones, que está inerte (no se hace ninguna petición) hasta que se configura una clave de firma ([docs/updater.md](../../updater.md)). La interfaz de escritorio se ejecuta bajo una Content Security Policy estricta ([docs/csp.md](../../csp.md)). Las estadísticas se quedan en tu equipo y nunca registran destinos ni clientes ([docs/statistics.md](statistics.md)).
- Los workflows de CI ejecutan `cargo deny`, `cargo audit` y `npm audit` (nocturno), pero **ninguno de los workflows se ha ejecutado todavía en GitHub** ([docs/ci.md](../../ci.md)).las vulnerabilidades se notifican según [SECURITY.md](../../../SECURITY.md).

**Lo que Cirquora no hace:**

- En el **modo de pool de proxies** no es una VPN: solo el software que apuntas a un endpoint se enruta por Tor, todo lo demás usa tu conexión normal, y no hay kill switch. El **whole-system mode** cambia eso, pero es experimental, solo se ha verificado en un laboratorio de contenedores Linux y en una máquina virtual Debian 12 y **no es Tor Browser**: UDP (QUIC, VoIP) no funciona, IPv6 está bloqueado, las aplicaciones conservan sus huellas digitales y las cuentas te identifican sea cual sea la IP. Consulta sus [límites](system-mode.md#límites-lo-que-no-protege).
- No es Tor Browser y no ofrece resistencia a la huella digital del navegador.
- No garantiza IP de salida únicas ni estables.
- No protege el tráfico sin cifrar frente al relé de salida que lo transporta, ni oculta a tu ISP que usas Tor (Cirquora no incluye bridges ni transportes conectables). No autentica el sondeo de la IP de salida (consulta más arriba).
- En el modo de pool de proxies no impide que se filtren las aplicaciones que ignoran su configuración de proxy; la respuesta a eso es el whole-system mode con la protección activada, dentro de los límites indicados arriba.

Lee [docs/security.md](security.md) para el modelo completo.

## Uso responsable

Tor es un recurso público compartido que mantienen voluntarios. Usa Cirquora conforme a las [directrices del Tor Project](https://community.torproject.org/): no abuses de servicios de terceros, no satures sitios, no recolectes ni escanees direcciones IP, y respeta los términos de los servicios a los que te conectes. Un pool con muchos circuitos multiplica tu carga sobre la red; mantenlo tan pequeño como requiera tu trabajo. Cirquora no es una herramienta para eludir restricciones que un servicio te haya impuesto, y eres responsable de lo que hagas con ella.

## Estado y verificación

«Verificado» significa que se ejecutó, aquí, y la página enlazada en la fila explica cómo. Todo lo demás es código que compila y está cubierto por pruebas, o solo razonado. Nada se ha publicado, firmado ni ejecutado todavía en CI.

**Por plataforma**

| Plataforma | Pool de proxies, daemon, CLI | Aplicación de escritorio | Whole-system mode |
|---|---|---|---|
| macOS (Apple Silicon) | **Verificado** (Tor real, ambos motores) | DMG compilado, iniciado, cierre limpio; firma ad hoc ([macos-verification.md](../../macos-verification.md)) | Backend compilado, solo pruebas dry-run y unitarias; el helper nunca se ha instalado ni ejecutado en un sistema real. **Sin verificar** ([system-mode-macos.md](../../system-mode-macos.md)) |
| Linux arm64 / x86_64 | El daemon y la CLI se ejecutan en contenedores Debian 12 con Arti en vivo (x86_64 bajo emulación); unidad de systemd verificada con `systemd-analyze`, nunca ejecutada en un host real ([linux-verification.md](../../linux-verification.md)) | deb, rpm y AppImage compilados; el binario arrancó bajo Xvfb; **ninguna sesión de escritorio real** | **Laboratorio y una máquina virtual real**: kill switch con nftables, TUN, rutas y DNS verificados en contenedores Docker con un oráculo de captura de paquetes (consulta [system-mode-linux.md](../../system-mode-linux.md)), y la cadena instalada completa (helper, gateway, motor, 12 carriles, Tor real, terminaciones forzadas, reinicio, desinstalación) en una máquina virtual Debian 12 arm64 durante aproximadamente una hora; sin prueba de larga duración, suspensión/reanudación, NetworkManager ni tarjeta de red física |
| Windows | Solo compilación cruzada y lint, **nunca ejecutado** ([windows-build-notes.md](../../windows-build-notes.md)) | Nunca compilada aquí | Backend WFP y Wintun compilado, solo pruebas con fixtures y dry-run. **Sin verificar** ([system-mode-windows.md](../../system-mode-windows.md)) |

**Por funcionalidad**

| Funcionalidad | Estado |
|---|---|
| Núcleo, abstracción del motor, listeners de proxy, salud, métricas, almacenamiento | Implementado y probado |
| Backend Arti | Verificado en vivo en macOS y en contenedores Linux |
| Backend C Tor | Verificado en vivo en macOS con Tor 0.4.9.17, una ejecución. Con la protección del whole-system mode activada se **rechaza** porque su lista de relés es incompleta ([relay-allowlist.md](../../relay-allowlist.md)); Arti da una lista exacta |
| Pool de salidas únicas, New IP, rotación automática, exportación del pool | Implementado; pruebas con mock más ejecuciones en vivo con Arti |
| Capacidad y soak, Tor real | 10, 25 y 50 endpoints, un mini-soak de 12 a 15 minutos; **sin ejecución de 24 h** ([soak-results.md](../../soak-results.md)) |
| Daemon, IPC, CLI, llavero, `daemon stop` | Implementado; probado en macOS y en contenedores Linux |
| Base de datos GeoIP local | Implementado; descarga a través de Tor, País + ASN verificados en vivo el 2026-12-03 |
| Statistics (`cirquora stats`, pantalla Statistics) | Implementado; pruebas del daemon y de la interfaz; la interfaz solo se vio contra su backend de desarrollo ([statistics.md](statistics.md)) |
| Whole-system mode: orquestación, lanes, DNS, pila TCP | Implementado; probado con el helper mock, un TUN en memoria y un motor mock; una ejecución en vivo con Arti y el helper mock (8 de 8 lanes, un HTTP 200 a través de la pila) |
| Helper con privilegios `cirquora-netd`, `cirquora-restore` | Linux: laboratorio de fugas y una máquina virtual real. macOS, Windows: **nunca ejecutado** en un sistema real. El empaquetado del helper para publicación no está hecho |
| Interfaz de escritorio y shell de Tauri | Nueve pantallas (Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings); CSP estricta ([csp.md](../../csp.md)); comprobaciones de accesibilidad en el chrome ([accessibility.md](../../accessibility.md)); flujos cubiertos por pruebas de componentes, no ejecutados en una ventana real en cada sistema operativo |
| Actualizador | Existen código y pruebas; **inactivo** hasta que haya claves de firma y una primera versión ([updater.md](../../updater.md)) |
| Script de compilación (`scripts/build.sh`) | macOS arm64 de principio a fin; compilaciones cruzadas de CLI y daemon para otros cinco destinos producidas desde macOS; `build.bat` nunca ejecutado en Windows |
| API HTTP opcional (característica de cargo `http-api`) | Parcial (estado, proxies, grupos, GeoIP, estadísticas, estado del whole-system); consulta [docs/api.md](../../api.md) |
| Imagen de Docker | Compilada e iniciada en arm64 y amd64; `--read-only` necesita `--tmpfs /tmp`; tráfico de Tor real a través de ella sin probar |
| Traducciones (8 idiomas) | Pueden contener errores; el inglés es la versión de referencia; se agradecen correcciones |
| Versiones, instaladores firmados, CI en un runner alojado | Ninguno todavía |

Hoja de ruta: [docs/roadmap.md](../../roadmap.md).

## Documentación

Índice completo: [docs/README.md](index.md).

| Documento | Contenido |
|---|---|
| [Instalación paso a paso](INSTALL.md) | Descargar o compilar, según el sistema operativo, para principiantes |
| [Primeros pasos](getting-started.md) | Instalación, primer pool, primera petición |
| [Guía de usuario](user-guide.md) | Cada pantalla (Home, Lanes, Statistics, ...), IP única y rotación, perfiles geo, whole-system mode, restauración |
| [Whole-system mode](system-mode.md) | Guía, protección explicada, límites, recuperación; [instalación del helper](../../system-mode-install.md), [modelo de amenazas](../../system-mode-threat-model.md), [arquitectura](../../system-mode-architecture.md) |
| [Statistics](statistics.md) | Qué se registra, qué no se registra nunca, cómo se atribuye el tráfico |
| [Usar el pool con otro software](using-with-other-software.md) | curl, navegadores, Python, Node, proxychains, aplicaciones en Docker |
| [Referencia de la CLI](cli.md) | Comandos (incluidos `system` y `stats`), opciones, códigos de salida |
| [API HTTP](../../api.md) y [OpenAPI](../../openapi.yaml) | API local opcional |
| [Referencia de configuración](configuration.md) | Cada ajuste (incluidos `system.*` y `stats.*`), campos de endpoint y de grupo, variables de entorno |
| [Solución de problemas](troubleshooting.md) y [FAQ](faq.md) | Puerto en uso, bootstrap, EMFILE, llavero, bandeja del sistema, helper ausente, red bloqueada, restauración |
| [Arquitectura](architecture.md) | Componentes, terminología, máquina de salud |
| [Modelo de seguridad](security.md) | Límites, lista de comprobación de endurecimiento |
| [Guía de desarrollo](../../development.md) | Compilación, pruebas, benchmarks, scripts de pruebas en vivo; [building.md](../../building.md) |
| [Proceso de publicación](../../release-process.md), [Instalación](installing.md) | Etiquetado, CI, matriz de verificación |
| Evidencia: [soak](../../soak-results.md), [unicidad](../../uniqueness.md), [rendimiento](../../performance.md), [Arti](../../arti-backend-notes.md), [C Tor](../../ctor-backend-notes.md), [Linux](../../linux-verification.md), [macOS](../../macos-verification.md) | Hechos medidos y límites |
| [Notas de diseño](../../design-notes.md) | Qué elegimos y por qué |
| [CONTRIBUTING](../../../CONTRIBUTING.md), [SECURITY](../../../SECURITY.md), [CODE_OF_CONDUCT](../../../CODE_OF_CONDUCT.md), [CHANGELOG](../../../CHANGELOG.md) | Políticas del proyecto |

## Licencia

[MIT](../../../LICENSE). Las bibliotecas de terceros, incluida Arti, conservan sus propias licencias. GeoLite Data es creado por MaxMind y se descarga en tiempo de ejecución según los términos de MaxMind (consulta [design-notes.md](../../design-notes.md#geoip-database)).

## Autor

Maxim Belyakov · Telegram [@Namnes](https://t.me/Namnes) · Correo: darkzeit00@gmail.com

Atribuciones de terceros: datos GeoLite de MaxMind, banderas de flag-icons (MIT). Véase [THIRD_PARTY_NOTICES.md](../../../apps/desktop/ui/THIRD_PARTY_NOTICES.md).
