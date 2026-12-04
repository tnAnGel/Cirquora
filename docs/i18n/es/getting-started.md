> Traducido del original en inglés; si hay diferencias, prevalece la versión en inglés.

# Primeros pasos

Cirquora está en **pre-alfa y todavía no tiene versiones publicadas**: se compila desde el código fuente. Esta página te lleva desde un checkout limpio hasta un proxy local funcional. Solo se ha verificado macOS (Apple Silicon) para la aplicación de escritorio; el daemon y la CLI también se ejecutaron en contenedores Linux; para los demás sistemas, los pasos son los que documentan las herramientas de compilación y están marcados como sin probar.

## Contenido

- [Qué necesitas](#qué-necesitas)
- [Instalación según el sistema operativo](#instalación-según-el-sistema-operativo)
- [Ruta 1: aplicación de escritorio](#ruta-1-aplicación-de-escritorio)
- [Ruta 2: daemon y CLI](#ruta-2-daemon-y-cli)
- [Docker](#docker)
- [Ejecutar como servicio (systemd)](#ejecutar-como-servicio-systemd)
- [Tu primera petición](#tu-primera-petición)
- [Dónde se guardan los datos](#dónde-se-guardan-los-datos)
- [Desinstalación](#desinstalación)
- [Siguientes pasos](#siguientes-pasos)

## Qué necesitas

| Herramienta | Versión | Para |
|---|---|---|
| Rust | estable (consulta `rust-toolchain.toml`); MSRV 1.94 | todo |
| Node.js | LTS actual | interfaz de escritorio |
| Tauri CLI | `^2` (`cargo install tauri-cli --version "^2" --locked`) | aplicación de escritorio |
| binario `tor`, >= 0.4.7 | opcional | solo si eliges el backend C Tor |
| `curl` | cualquiera | probar el proxy |

El backend predeterminado es **Arti**, que viene compilado dentro; no hace falta instalar Tor por separado.

## Instalación según el sistema operativo

| SO | Estado | Notas |
|---|---|---|
| macOS (Apple Silicon) | **Verificado** (plataforma de desarrollo) | Xcode Command Line Tools. Se ejecutaron el daemon, la CLI y una compilación de depuración de escritorio. macOS con Intel: sin probar. |
| Linux (x86_64, ARM64) | Daemon y CLI ejecutados en contenedores Debian 12 (Arti en vivo; x86_64 bajo emulación); aplicación de escritorio iniciada bajo Xvfb; **sin sesión de escritorio real** | Una cadena de herramientas de C y `pkg-config`; la aplicación de escritorio necesita además los paquetes de desarrollo de WebKitGTK 4.1, libsoup 3, librsvg y appindicator (consulta los [requisitos previos de Tauri 2](https://v2.tauri.app/start/prerequisites/)). El daemon y la CLI no necesitan paquetes de interfaz gráfica. |
| Windows 10/11 (x86_64, ARM64) | Solo compilación cruzada, **nunca ejecutado** | MSVC Build Tools y el runtime WebView2 para la aplicación de escritorio. El transporte IPC por named pipe nunca se ha ejecutado en Windows. |

El flujo de publicación apunta a instaladores precompilados (DMG, NSIS, MSI, AppImage, DEB, RPM), pero **no se ha publicado ninguna versión**. Consulta [installing.md](installing.md) para la matriz de verificación y [release-process.md](../../release-process.md).

Obtén el código fuente:

```sh
git clone <repository-url> Cirquora
cd Cirquora
```

## Ruta 1: aplicación de escritorio

```sh
cd apps/desktop/ui && npm ci          # once
cd ../src-tauri
cargo install tauri-cli --version "^2" --locked   # once
cargo tauri dev                       # development window
cargo tauri build                     # platform bundle (see docs/building.md)
```

0. Opcional: la primera pantalla es **Home**. Elige *Proxy pool* y pulsa **Connect** para iniciar el motor y tus proxies en un solo paso. *Whole system* necesita el helper con privilegios y es experimental ([system-mode.md](system-mode.md)).
1. Abre **Overview** y pulsa **Start engine**. Arti hace el bootstrap en unos pocos segundos o hasta menos de un minuto en la primera ejecución.
2. Abre **Proxies -> New proxy**, ponle un nombre, pulsa **Suggest free port** y créalo. Para un pool entero usa la flecha junto a **New proxy** -> **New group of proxies...** y crea hasta 200 de una vez (consulta [crear un pool](user-guide.md#crear-un-pool)).
3. Pulsa el icono de reproducción en su fila. El estado pasa por Starting, Ready, Healthy; la IP de salida y el país aparecen tras el primer sondeo.
4. Copia el endpoint (`127.0.0.1:PORT`) desde el menú de la fila o desde el inspector y úsalo como proxy SOCKS5 o HTTP.

Modo de ejecución (Settings -> General): **Desktop** detiene todos los endpoints al cerrar la ventana; **Background** inicia un daemon que los mantiene en ejecución, y la ventana se comunica entonces con él por IPC. Un cambio se aplica en el siguiente arranque. Para el recorrido completo consulta la [guía de usuario](user-guide.md).

## Ruta 2: daemon y CLI

```sh
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon          # foreground; Ctrl-C or `cirquora daemon stop` to stop
```

En otro terminal:

```sh
alias cirquora=target/release/cirquora
cirquora status
cirquora config import pool.json        # create endpoints from a profile (see below)
cirquora start --all                    # also starts the Tor engine if it is stopped
cirquora list
```

`start --all` imprime una línea por endpoint (`ok    pool-1 (127.0.0.1:10801) -> ready`); unos segundos después, `list` los muestra `healthy` con país de salida, IP de salida y `unique`. Rota uno con `cirquora rotate pool-1`. Los comandos de esta sección y de la [referencia de la CLI](cli.md) se ejecutaron contra un daemon real (motor mock, IP de salida falsas).

La CLI no tiene un comando para «crear endpoint»: los endpoints se crean en la interfaz o importando un perfil. Un perfil mínimo con tres endpoints:

```json
{"schema_version":1,"proxies":[
 {"id":"p1","name":"pool-1","listen_ip":"127.0.0.1","listen_port":10801,"protocol":"socks5"},
 {"id":"p2","name":"pool-2","listen_ip":"127.0.0.1","listen_port":10802,"protocol":"socks5"},
 {"id":"p3","name":"pool-3","listen_ip":"127.0.0.1","listen_port":10803,"protocol":"http_connect"}]}
```

Valídalo antes con `cirquora config validate pool.json` o `config import pool.json --dry-run`. Los campos del perfil están en la [referencia de configuración](configuration.md). Los puertos deben ser 1024 o superiores.

Las opciones del daemon son `--data-dir`, `--engine`, `--tor-bin`, `--socket`, `--log` (sintaxis de RUST_LOG). El daemon, la CLI y la aplicación de escritorio respetan `CIRQUORA_SOCKET` (precedencia: la opción `--socket`, luego la variable y después el valor predeterminado por usuario), de modo que una sola variable exportada los mantiene de acuerdo. El motor es por defecto el almacenado en los ajustes (Arti en una instalación nueva). Para usar el backend C Tor, consulta [Elegir un backend](#elegir-un-backend).

### Elegir un backend

```sh
cirquora config set engine c_tor     # or: arti
```

C Tor necesita un binario `tor` instalado por separado (0.4.7 o posterior; `brew install tor`, `apt install tor`, ...). Cirquora lo busca, en este orden, en `cirquora-daemon --tor-bin PATH` (úsalo con `--engine ctor`, que escribe el motor sin el guion bajo), en la variable de entorno `CIRQUORA_TOR_BIN` (una ruta absoluta a un ejecutable que no sea escribible por todos) y luego en `PATH`. Si falta, el motor termina en *Failed* al iniciarse, por ejemplo `engine error: tor binary /nonexistent/tor: No such file or directory`, y `cirquora status` lo muestra; los endpoints siguen detenidos hasta que lo arregles y vuelvas a iniciar el motor. Detén e inicia el motor (o reinicia el daemon) tras cambiarlo. C Tor guarda su estado en `<data_dir>/ctor`. Las diferencias están en la [comparación](README.md#arti-frente-a-c-tor) del README.

## Docker

```sh
docker build -t cirquora-daemon .
docker run -d --name cirquora --read-only --cap-drop ALL \
  --tmpfs /run/cirquora:uid=10001,gid=10001,mode=0700 \
  --tmpfs /tmp \
  -v cirquora-data:/var/lib/cirquora cirquora-daemon
docker exec cirquora cirquora --socket /run/cirquora/cirquora.sock status
```

La imagen se ejecuta como uid 10001, usa `/var/lib/cirquora` como directorio de datos y `/run/cirquora/cirquora.sock` como socket, y tiene un `HEALTHCHECK` que ejecuta `cirquora status`. Un ejemplo de archivo Compose es [`deploy/docker-compose.example.yml`](../../../deploy/docker-compose.example.yml).

**Acceder a los endpoints desde el host.** Los endpoints escuchan en `127.0.0.1` *dentro del contenedor*, al que el host no puede llegar. Para usarlos desde el host debes darle al endpoint una dirección de escucha que no sea loopback con `allow_external: true` y una entrada `auth` (la contraseña se lee del llavero o de `CIRQUORA_SECRET_<REF>`, consulta [configuración](configuration.md#secretos)), publicar el puerto y **enlazar el puerto publicado al loopback del host** (`-p 127.0.0.1:10801:10801`). No publiques puertos de proxy en todas las interfaces. La imagen de Docker se compiló y se probó una vez de forma básica con el motor mock (ahora solo para desarrollo); aquí no se ha verificado su ejecución contra Tor real dentro de un contenedor.

## Ejecutar como servicio (systemd)

[`deploy/cirquora.service`](../../../deploy/cirquora.service) es una unidad de ejemplo endurecida: usuario dedicado `cirquora`, `StateDirectory`, un `RuntimeDirectory` para el socket y opciones de sandboxing. **No se ha ejecutado en un host systemd real**. Revísala, instala el binario en la ruta que usa `ExecStart` y ajústala.

## Tu primera petición

Usa `socks5h` (la `h` hace que curl envíe el nombre de host al proxy, de modo que el DNS se resuelve en el relé de salida):

```sh
curl --socks5-hostname 127.0.0.1:10801 https://check.torproject.org/api/ip
# {"IsTor":true,"IP":"..."}
```

Para un endpoint HTTP CONNECT: `curl -x http://127.0.0.1:10803 https://api.ipify.org`. Hay más recetas (navegadores, Python, Node, proxychains, contenedores) en [using-with-other-software.md](using-with-other-software.md).

## Dónde se guardan los datos

| SO | Directorio de datos predeterminado |
|---|---|
| macOS | `~/Library/Application Support/Cirquora` |
| Linux | `$XDG_DATA_HOME/cirquora` (normalmente `~/.local/share/cirquora`) |
| Windows | `%APPDATA%\Cirquora` |

Se puede cambiar con `CIRQUORA_DATA_DIR` o con `--data-dir` del daemon. Contiene `cirquora.db` (ajustes, endpoints, grupos, registro de actividad acotado), el estado del motor (`arti/` o `ctor/`), `api-token` (solo si la API está habilitada) y, para la aplicación de escritorio, `shell.json`. El socket IPC está en una ubicación de ejecución por usuario (o `--socket`). `cirquora config path` imprime la vista que tiene la CLI de estas rutas; ten en cuenta que no conoce un daemon iniciado con un `--data-dir` personalizado.

## Desinstalación

Detén el daemon (`cirquora daemon stop`), elimina la aplicación y su directorio de datos. Las contraseñas de los listeners guardadas en el llavero del sistema operativo usan el nombre de servicio `dev.cirquora.app`; elimina esas entradas por separado.

## Siguientes pasos

- [Guía de usuario](user-guide.md): cada pantalla (Home, Lanes, Statistics, ...), IP de salida únicas y rotación, perfiles geo.
- [Whole-system mode](system-mode.md) (experimental): envía todo el equipo a través de Tor con un kill switch. Necesita un helper con privilegios; verificado solo en un laboratorio de contenedores Linux, nunca en macOS ni en Windows.
- [Usar el pool con otro software](using-with-other-software.md).
- [Solución de problemas y FAQ](troubleshooting.md).
