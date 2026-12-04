> Traducido del original en inglés; si hay diferencias, prevalece la versión en inglés.

# Referencia de la CLI

Binario: `cirquora` (`crates/cirquora-cli`). Estado: implementado y cubierto por pruebas de integración contra la biblioteca y el binario del daemon en Unix (el conjunto de pruebas está restringido a Unix; verificado en macOS). Todos los comandos de abajo también se ejecutaron a mano contra un daemon real compilado con el motor mock (IP de salida falsas); el ejemplo de `rotate` más abajo es de Tor real. El transporte por named pipe de Windows no se ha probado. Las opciones y la salida aún pueden cambiar antes de la primera versión.

La CLI es un cliente ligero del daemon sobre IPC local ([design-notes.md](../../design-notes.md#ipc-and-daemon-model)); la aplicación de escritorio usa los mismos comandos. **No** inicia un daemon: ejecuta primero `cirquora-daemon` (el código de salida 3 significa que no hay ninguno alcanzable).

## Contenido

- [Opciones globales](#opciones-globales) y [códigos de salida](#códigos-de-salida)
- [Comandos](#comandos): status, list, start, stop, rotate, inspect, config, groups, logs, geoip, stats, system, daemon stop, version
- [Ejemplos](#ejemplos)
- [Comportamiento de seguridad](#comportamiento-de-seguridad)

Crear o eliminar endpoints individuales no es un comando de la CLI: crea los endpoints en la interfaz de escritorio (uno a uno, o N a la vez con **New group of proxies...**) o con `cirquora config import` (consulta [configuración](configuration.md#perfiles) y [crear un pool](user-guide.md#crear-un-pool)).

## Opciones globales

| Opción | Significado |
|---|---|
| `--json` | Salida legible por máquina en stdout (un documento JSON por comando). Si se activa, los errores van a stderr como JSON. |
| `--socket <path>` | Sobrescribe la ruta del socket/pipe del daemon. Predeterminado: ubicación de ejecución por usuario. También se lee de la variable de entorno `CIRQUORA_SOCKET`. |
| `--timeout <secs>` | Tiempo límite de la petición (10 por defecto; 240 para `start`, 120 para `rotate`; `geoip update` y `daemon stop` tienen sus propios valores predeterminados más largos, véase más abajo). |
| `--no-color` | Desactiva el color ANSI. También respeta `NO_COLOR`. |
| `-q, --quiet` | Suprime la salida no esencial. |
| `-v, --verbose` | Aumenta la verbosidad del registro del lado del cliente (repetible). |

## Códigos de salida

| Código | Significado |
|---|---|
| 0 | Éxito |
| 1 | Fallo genérico |
| 2 | Error de uso (argumentos no válidos) |
| 3 | El daemon no está en ejecución / no se puede conectar |
| 4 | No encontrado (proxy, grupo) |
| 5 | Configuración no válida |
| 6 | Conflicto de puerto |
| 7 | Límite superado |
| 8 | No hay salida disponible para la política geo |
| 9 | Tiempo agotado |
| 10 | Operación completada parcialmente (comandos por lotes; detalles en la salida) |
| 11 | `helper_missing`: el helper de red con privilegios no está instalado o no es alcanzable (whole-system mode; no se cambió nada) |
| 12 | `protection_unavailable`: el helper no puede instalar o verificar el kill switch en esta máquina |
| 13 | `wrong_state`: el comando no encaja con el estado actual (connect estando conectado, refresh estando desconectado, ...) |
| 14 | `unsupported`: el whole-system mode no está compilado en este daemon |

Los códigos 4 a 9 corresponden a los valores de `CirquoraError::code()` (`not_found`, `invalid_config`, `port_in_use`, `limit_exceeded`, `no_exit_for_policy`, `timeout`).

## Comandos

### `cirquora status`
Muestra el estado del daemon y del motor: tipo de motor, estado del motor (porcentaje de bootstrap), recuento de endpoints por estado de salud, conexiones activas, rendimiento agregado.
Código de salida 0 si el daemon responde (aunque el motor haya fallado); 3 en caso contrario. La vista de texto llama al motor C Tor `c-tor`; JSON y los ajustes usan `c_tor`. `--json` devuelve un objeto con `daemon_version`, `engine` (`kind`, `state` como un objeto, por ejemplo `{"state":"ready"}`), `endpoints` (recuentos por estado de salud más `total`), `connections`, `traffic`.

### `cirquora list`
Lista los endpoints de proxy.
Opciones: `--group <name|id>`, `--state <state>` (uno de los nueve estados de salud; un valor desconocido termina con 2), `--country <cc>`, `--sort <field>` (`id`, `name` (predeterminado), `status`, `group`, `port`, `country`, `latency`, `uptime`), `--no-header`.
Columnas: id, estado, nombre, grupo, endpoint local, país de salida, IP de salida, UNIQUE, latencia, tiempo en marcha. Los valores desconocidos se imprimen como `-`, nunca como un valor de relleno. Un endpoint detenido sigue mostrando su última salida observada hasta que se vuelva a sondear, con UNIQUE `-`.
`UNIQUE` es **medido**: `unique` cuando ningún otro endpoint en servicio tiene actualmente la misma IP de salida, `DUP` (en rojo en un terminal) cuando al menos uno la tiene, `-` cuando se desconoce. Una nota en stderr cuenta los duplicados. La salida `--json` incluye `status.exit_unique` y `status.ip_changed_at` por endpoint.

### `cirquora start <target...>`
Inicia endpoints por id, prefijo único de id o nombre, o `--group <g>` o `--all`; sin ninguno de estos el comando termina con 2. Si el motor está detenido, se inicia primero (así es como arranca un daemon sin interfaz). Espera hasta que el endpoint salga de Starting/Bootstrapping salvo que se use `--no-wait`. La salida es una línea por endpoint (`ok    pool-1 (127.0.0.1:10801) -> ready`). Código de salida 10 si alguno falló.

### `cirquora stop <target...>`
Detiene endpoints (mismos selectores). Por defecto de forma ordenada; `--force` cierra de inmediato las conexiones activas (en cualquier caso el daemon acota el drenaje). `--all` pide confirmación; sin terminal requiere `-y/--yes` o termina con 2.

### `cirquora rotate <target...>`
Nueva identidad: obtiene una IP de salida nueva para los endpoints indicados (ids, nombres, `--group <g>` o `--all`) mientras todos los demás conservan sus circuitos. Cada endpoint recibe una identidad de aislamiento nueva y se vuelve a sondear su salida; si el endpoint tiene `unique_exit` (el valor predeterminado) y otro endpoint en servicio comparte la nueva IP, se vuelve a rotar, hasta 8 intentos. También se procura que la nueva IP difiera de la anterior (mejor esfuerzo). Las conexiones existentes conservan su circuito anterior; las conexiones nuevas usan el nuevo.
Con `--all` / `--group` solo se rotan los endpoints en servicio; nombrar un endpoint detenido es un error. Opción: `--no-wait` (la rotación continúa en el daemon; los resultados se informan como `pending`).
Salida: `ok    <name>: <old ip> -> <new ip> (unique|DUP, N attempt(s))` por endpoint (`..    <name>: rotating in the background` con `--no-wait`, `FAIL  <name>: <error>` en caso de fallo); `--json` imprime `{"results":[{"id","name","ok","old_ip","new_ip","attempts","unique","pending","error"}]}`. Código de salida 10 si algunos endpoints fallaron; un único endpoint que falla termina con 1 y su error, por ejemplo `could not obtain a unique exit IP (pool larger than available exits for policy?)`.
Cirquora hace cumplir la unicidad con el mejor esfuerzo; Tor no garantiza salidas distintas (consulta [arti-backend-notes.md](../../arti-backend-notes.md)).

### `cirquora inspect <target>`
Muestra un endpoint en detalle: configuración (resuelta con herencia de grupo), estado, último error, hora de la última comprobación, conexiones, tráfico, información de salida observada (marcada como observación), si esa salida es única en el pool, cuándo cambió la IP por última vez, la política de rotación efectiva, eventos recientes.
Opción: `--events <n>` (10 por defecto).

### `cirquora config`
Subcomandos:
- `config get [key]` / `config set <key> <value>`: ajustes de la aplicación. Las claves son los nombres de los [ajustes](configuration.md#ajustes-de-la-aplicación), anidados con un punto (`limits.max_endpoints`). El valor se interpreta como JSON cuando es posible; si no, se toma como cadena; los valores de motor son `arti`, `c_tor`, `mock`. Los cambios que afectan al motor y a los listeners surten efecto tras reiniciar el motor o el daemon.
- `config export [--format json|toml] [-o file]`: exportación versionada del perfil (sin secretos).
- `config import <file> [--dry-run] [--replace]`: valida y, salvo con `--dry-run`, aplica; migra `schema_version` anteriores. Fusiona por defecto (las entradas con un id existente se informan como conflictos, no se cambia nada y el código de salida es 5); `--replace` reemplaza todos los endpoints, grupos y perfiles geo. Los ajustes relevantes para la seguridad dentro de un archivo importado no se aplican y se enumeran en stderr; se imprimen advertencias para los endpoints que no son loopback o que arrancan automáticamente.
- `config path`: imprime los directorios de datos y de configuración y la ruta del socket que usaría la CLI.
- `config validate <file>`.
Una entrada no válida termina con código 5 e imprime los errores de validación.

### `cirquora groups`
- `groups list` (id, nombre, endpoints, en servicio)
- `groups show <group>`
- `groups create <name>` / `groups delete <group> [--yes]` (eliminar conserva los endpoints, sin grupo; sin terminal se requiere `--yes`)
- `groups start <group>` / `groups stop <group>` (`nothing to start` / `nothing to stop` cuando el grupo no tiene endpoints coincidentes)

### `cirquora logs`
Muestra el registro de actividad acotado.
Opciones: `--level <error|warn|info|debug>`, `--component <name>`, `--since <duration|timestamp>`, `-n, --lines <n>` (50 por defecto), `-f, --follow`, `--grep <text>` (sin distinguir mayúsculas). `--since` acepta `30s`, `10m`, `2h`, `1d`, segundos Unix o una marca de tiempo UTC RFC 3339.
Los registros nunca contienen tráfico de usuario, destinos ni secretos; `--follow` se ejecuta hasta que se interrumpe.

### `cirquora geoip`
Base de datos GeoIP local (consulta [configuración](configuration.md#base-de-datos-geoip)).
- `geoip status`: estado (`missing`, `downloading`, `ready`, `updating`, `error`), fecha de compilación, última comprobación y última actualización, origen (`tor` o `direct`), ediciones instaladas, último error. `--json` imprime el objeto `GeoipStatus`.
- `geoip update [--no-wait]`: comprueba ahora si hay una base de datos más reciente y espera el resultado (acotado por `--timeout`, 600 s por defecto); `--no-wait` solo dispara la comprobación. Si la espera se corta por `--timeout`, el comando termina con 1 («timed out waiting for the GeoIP check») mientras el daemon sigue con lo suyo. La aplicación lo hace por su cuenta; úsalo para forzar una comprobación o en scripts. El motor mock no tiene red, así que allí el estado se queda en `missing`.

### `cirquora stats`
Estadísticas locales de uso (solo medidas, nunca destinos ni clientes; consulta [statistics](statistics.md)).
- `stats [--range day|week|month|year|all] [--json]`: resumen del rango (`week` por defecto): tráfico de entrada/salida, conexiones, IP de salida distintas vistas y activas ahora, países y redes, cambios de identidad, éxito de los sondeos, tasa de unicidad, sesiones y tiempo listo del cliente de Tor, datos de la red Tor (o «no data from the engine»), las 10 principales IP de salida por tráfico y los países. `--json` imprime el `StatsReport` completo.
- `stats exits [--sort traffic|used|time|last] [--limit N] [--offset N] [--search TEXT] [--json]`: tabla de IP de salida (IP, país, red, veces usada, tiempo mantenida, entrada, salida, última vez vista). `--limit` 1-1000 (20 por defecto); `--search` coincide con un prefijo de IP, un código de país, un ASN o una organización. `--json` imprime `{"rows": [...], "total": n}`.
- `stats export [--format json|csv] [--out FILE]`: la tabla de IP de salida como JSON o CSV en stdout, o en `FILE` (modo 0600). El daemon rechaza exportaciones superiores a 48 MiB (usa `stats exits --limit/--offset`).
- `stats reset [--yes]`: elimina todas las estadísticas. Pide confirmación en un terminal; sin terminal se requiere `--yes` (código de salida 2). La recopilación continúa si está activada.

La recopilación y la retención son ajustes: `cirquora config set stats.enabled false`, `cirquora config set stats.retention_days 90` (7-3650); los cambios se aplican de inmediato.

### `cirquora system`
Whole-system mode: todo el tráfico TCP de este equipo a través de Tor con la IP exposure protection (kill switch). Guía: [system-mode.md](system-mode.md). Necesita el helper con privilegios `cirquora-netd` para todo salvo `status`, `lanes` y `restore --dry-run`; sin él `connect` termina con 11 y no cambia nada.

- `system connect [--mode whole-system|proxy-pool] [--lanes N] [--no-protection] [--accept-incomplete-relay-list] [--no-wait] [--yes]`: conecta el modo (`whole-system` por defecto; el modo elegido se guarda como `system.mode`, que reutilizan el botón único de la aplicación de escritorio y `auto_connect`). `--lanes` debe ser 8-22 (un valor fuera de rango, o que no sea un número, termina con 2 antes de cualquier petición; el daemon vuelve a validar, código 5). `--no-protection` conecta sin el kill switch: tu IP real queda expuesta si Tor falla; requiere confirmación (`--yes`, o código 2 si no es interactivo) y se guarda hasta `system protection on`. `--lanes` y `--no-protection` se guardan en los ajustes. `--accept-incomplete-relay-list` DEBILITA el kill switch (requiere confirmación como `--no-protection`): el motor C Tor no puede enumerar todos los relés con los que se conectará, así que por defecto una conexión protegida con él se rechaza (`relay_list_incomplete`); la opción acepta un permiso de cortafuegos de mejor esfuerzo para las conexiones de Tor solo durante esta conexión (nunca se guarda). Para `whole-system` el comando espera (hasta `--timeout`, 180 s por defecto) a que el estado sea `connected` o `degraded` e imprime el progreso en stderr; `--no-wait` regresa cuando las reglas y el TUN están instalados y medidos. Código 0 connected/degraded, 9 si sigue conectando al agotarse el tiempo (la red permanece protegida), 11/12/13 véase la tabla de arriba, 1 falló. `--mode proxy-pool` inicia el motor y todos los endpoints configurados (sin intervención del helper).
- `system disconnect [--restore-network]`: bloquea, desmonta, desarma (orden inverso). `--restore-network` ejecuta además la restauración de emergencia sin estado. Los endpoints de proxy no se tocan (usa `stop --all`).
- `system status [--json]`: modo, estado (`connected (12/12 lanes)`, `BLOCKED`, ...), protección (medida: `on (armed)`, `on (BLOCKING since ...)`, `OFF`, `UNAVAILABLE`), lanes activas, países de salida, latencia mediana, flujos, tráfico, paquetes UDP bloqueados, último error. `--json` imprime el objeto `SystemStatus`. Código 0 siempre que el daemon responda.
- `system lanes [--json]`: una línea por lane (LANE, STATE, EXIT IP, CC, LATENCY, FLOWS, IN, OUT, IP AGE, DUP). Todos los valores son medidos; `-` cuando se desconocen; `DUP` marca una IP de salida compartida con otra lane activa. `--json` imprime el array de objetos de lane. Vacío (y con una nota) cuando no está conectado.
- `system refresh [<lane-id>...]`: identidad nueva para las lanes indicadas, todas las lanes si no se indica ninguna. Código 13 si no está conectado.
- `system restore [--dry-run] [--platform linux|macos|windows] [--yes]`: restauración de emergencia, elimina todas las reglas, rutas, dispositivos TUN y sobrescrituras de DNS; idempotente. Pide confirmación (no interactivo sin `--yes`: código 2). **Funciona sin el daemon**: si el daemon no está en ejecución (o no puede alcanzar su helper) el comando ejecuta directamente el mismo código que el binario `cirquora-restore` y lo indica en stderr (necesita derechos de administrador). `--dry-run` nunca contacta con el daemon y no cambia nada; imprime los comandos que se ejecutarían (`--platform` muestra los de otra plataforma; solo con `--dry-run`).
- `system protection on|off [--yes]`: cambia el kill switch en tiempo de ejecución. `off` siempre requiere confirmación (`--yes`, o código 2 si no es interactivo) y se rechaza mientras la red está bloqueada porque Tor no está sano (código 13; usa `system restore` si necesitas recuperar la red).

### `cirquora daemon stop`
Pide al daemon que se detenga de forma ordenada (comando IPC `shutdown`): detiene todos los endpoints y el motor, libera los puertos y elimina el socket. La CLI espera hasta que el socket deja de aceptar conexiones (acotado por `--timeout`, 30 s por defecto). Código de salida 3 si no hay ningún daemon en ejecución, 9 si el daemon aceptó la petición pero sigue en ejecución. La autorización es el permiso exclusivo del propietario sobre el socket, como en todos los demás comandos. `--json` imprime `{"stopped": true}`.

### `cirquora version`
Imprime la versión del cliente, la versión del daemon (si es alcanzable), el backend del motor y su versión, y el target de compilación. Admite `--json`. Funciona sin daemon (código de salida 0; sin los campos del daemon).

## Ejemplos

La salida de `rotate` de abajo es real, de un pool sobre la red Tor real (Arti). Las demás salidas las produjo un daemon con el motor mock (salidas falsas `198.18.x.x`), por eso la latencia es `0ms`:

```console
$ cirquora status
Engine:       mock (ready)
Endpoints:    3 total, 3 serving, 0 with problems
              healthy 3
...
$ cirquora list --country DE
ID  STATUS   NAME    GROUP  LOCAL            EXIT  EXIT IP         UNIQUE  LATENCY  UPTIME
p1  healthy  pool-1  -      127.0.0.1:10801  DE    198.18.63.108   unique  0ms      7s
$ cirquora rotate pool-1
ok    pool-1: 204.8.96.81 -> 147.90.235.20 (unique, 1 attempt(s))
$ cirquora rotate --all --no-wait
..    pool-1: rotating in the background
$ cirquora inspect pool-1 --events 5
$ cirquora logs -f --level warn
$ cirquora --json list | jq '.[].status.exit'
{ "country": "DE", "ip": "198.18.96.38" }
$ cirquora config export --format toml -o backup.toml
exported to backup.toml
$ cirquora config set unique_exit_default false
unique_exit_default updated
$ cirquora config import pool.json --dry-run
would apply: 3 added, 0 updated, 0 removed
$ cirquora daemon stop
daemon stopped
```

Whole-system mode (daemon con el motor mock y el helper mock, como en las pruebas; salidas falsas `198.18.x.x`):

```console
$ cirquora system connect --lanes 8
connecting (0/8 lanes up)
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
$ cirquora system lanes
LANE  STATE    EXIT IP        CC  LATENCY  FLOWS  IN      OUT     IP AGE  DUP
0     healthy  198.18.40.17   DE  0 ms     0      0 B     0 B     -       -
...
$ cirquora system restore --dry-run --platform linux
DRY RUN: nothing was changed. Commands that would run:
...
```

Automatización: con `--json` el código de salida sigue indicando la clase de error, así que `cirquora rotate p1 || echo "rc=$?"` funciona (rotar un endpoint detenido termina con 1 y `endpoint is not running`, un nombre desconocido termina con 4). Iniciar muchos endpoints devuelve el código de salida 10 si solo se iniciaron algunos. Los objetos de `--json list` tienen la forma `{config, effective, status}`; el puerto de escucha es `.config.listen_port`.

## Comportamiento de seguridad

- Los comandos destructivos piden confirmación salvo con `--yes`; en modo no interactivo sin `--yes` fallan con código de salida 2.
- Habilitar la escucha fuera de loopback no está disponible mediante una sola opción; requiere la activación explícita y los campos de autenticación definidos en la configuración, e imprime una advertencia.
