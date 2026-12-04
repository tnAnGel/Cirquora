> Traducido del original en inglés; si hay diferencias, prevalece la versión en inglés.

# Referencia de configuración

Todo lo que puedes configurar: ajustes de la aplicación, campos de endpoints y de grupos, perfiles, variables de entorno y opciones del daemon. Los nombres de campo son los nombres JSON/TOML usados en los perfiles, en `cirquora config get|set` y en las interfaces IPC y HTTP.

## Contenido

- [Dónde se almacena la configuración](#dónde-se-almacena-la-configuración)
- [Ajustes de la aplicación](#ajustes-de-la-aplicación)
- [Ajustes del whole-system mode](#ajustes-del-whole-system-mode)
- [Ajustes de estadísticas](#ajustes-de-estadísticas)
- [Base de datos GeoIP](#base-de-datos-geoip)
- [Límites de recursos](#límites-de-recursos)
- [Campos del endpoint](#campos-del-endpoint)
- [Valores predeterminados de grupo y herencia](#valores-predeterminados-de-grupo-y-herencia)
- [Política geo y perfiles geo](#política-geo-y-perfiles-geo)
- [Política de rotación](#política-de-rotación)
- [Ajustes de recuperación](#ajustes-de-recuperación)
- [Perfiles](#perfiles)
- [Actualizaciones (aplicación de escritorio)](#actualizaciones-aplicación-de-escritorio)
- [Secretos](#secretos)
- [Variables de entorno](#variables-de-entorno)
- [Opciones del daemon](#opciones-del-daemon)
- [Reglas de validación](#reglas-de-validación)

## Dónde se almacena la configuración

Los ajustes, endpoints, grupos y perfiles geo viven en la base de datos SQLite `cirquora.db` del directorio de datos ([ubicaciones](getting-started.md#dónde-se-guardan-los-datos)). No hay un archivo de configuración que se edite a mano: cámbialos en la interfaz, con `cirquora config set` o importando un perfil. Además, el shell de escritorio guarda preferencias exclusivas del shell en el mismo directorio: `shell.json` (`{"close_to_tray": false}`; **Close to tray**, desactivado por defecto) y `update.json` (preferencias de actualización, consulta [Actualizaciones](#actualizaciones-aplicación-de-escritorio)). No forman parte de la tabla de ajustes de abajo y no se exportan con los perfiles.

## Ajustes de la aplicación

`cirquora config get [key]` los imprime; `config set <key> <value>` cambia uno (las claves anidadas con un punto, p. ej. `limits.max_endpoints`). Los valores predeterminados son los de una instalación nueva.

| Clave | Tipo | Predeterminado | Significado |
|---|---|---|---|
| `language` | `"en"` \| `"ru"` | `"en"` | Idioma de la interfaz. |
| `theme` | `"system"` \| `"light"` \| `"dark"` | `"system"` | Tema de la interfaz. |
| `run_mode` | `"desktop"` \| `"background"` | `"desktop"` | Desktop: la aplicación aloja el manager y cerrarla detiene los endpoints. Background: la aplicación inicia y usa `cirquora-daemon`; los endpoints sobreviven al cierre de la ventana. Se aplica en el siguiente arranque de la aplicación. |
| `engine` | `"arti"` \| `"c_tor"` \| `"mock"` | `"arti"` | Backend de Tor. `c_tor` necesita un `tor` instalado por separado (>= 0.4.7). `mock` es un motor simulado para desarrollo y solo está disponible en compilaciones con la feature `mock-engine`. Surte efecto cuando el motor se (re)inicia. |
| `default_exit_country` | ISO 3166-1 alpha-2 o `null` | `null` | Cuando un endpoint **nuevo** no tiene política geo propia ni valor geo predeterminado de grupo, este país se establece como lista de permitidos no estricta. |
| `unique_exit_default` | bool | `true` | Valor predeterminado de `unique_exit` para endpoints nuevos. |
| `auto_reconnect` | bool | `true` | Se almacena y se muestra en Settings -> Health Monitoring. La recuperación de endpoints se rige en realidad por los [ajustes de recuperación](#ajustes-de-recuperación); en el código actual este indicador no tiene efecto propio. |
| `dns_via_tor` | bool | `true` | Se muestra por transparencia. Los endpoints de proxy siempre resuelven los nombres en el relé de salida; no existe ninguna ruta de código que resuelva en local. No lo desactives. |
| `health_interval_secs` | entero | `60` | Segundos entre sondeos activos de salida de cada endpoint. Válido 5-86400 (la interfaz ofrece 5-3600). |
| `notifications` | bool | `true` | Notificaciones de escritorio para fallos del motor y de endpoints. |
| `start_minimized` | bool | `false` | La aplicación de escritorio arranca oculta (bandeja/barra de tareas). |
| `limits` | objeto | ver abajo | [Límites de recursos](#límites-de-recursos). |
| `api_enabled` | bool | `false` | Inicia la [API HTTP](../../api.md) opcional (solo en un daemon compilado con la feature `http-api`). |
| `api_port` | entero | `17650` | Puerto de loopback de la API HTTP; al menos 1024. |
| `telemetry` | bool | `false` | Siempre false; `true` se rechaza. Cirquora no tiene telemetría. |
| `geoip_auto_update` | bool | `true` | Mantiene la [base de datos GeoIP](#base-de-datos-geoip) actualizada automáticamente (comprobación al inicio y luego a diario). |
| `geoip_update_via` | `"tor"` \| `"direct"` | `"tor"` | Ruta de descarga de la base de datos GeoIP. `direct` revela tu dirección IP a GitHub; nunca se toma de un perfil importado. |
| `geoip_asn` | bool | `true` | Mantiene también la base de datos ASN (unos 9 MB). |
| `geoip_city` | bool | `false` | Mantiene también la base de datos City (unos 50 MB). |
| `system` | objeto | ver abajo | [Ajustes del whole-system mode](#ajustes-del-whole-system-mode) (`system.mode`, `system.lanes`, ...). |
| `stats` | objeto | ver abajo | [Ajustes de estadísticas](#ajustes-de-estadísticas) (`stats.enabled`, `stats.retention_days`). |

`config set` almacena un valor como JSON cuando se interpreta como JSON, así que `config set unique_exit_default false` es un booleano y `config set engine c_tor` una cadena.

## Ajustes del whole-system mode

El bloque `system` de los ajustes ([guía](system-mode.md)). Imprímelo con `cirquora config get system`, cambia un campo con `cirquora config set system.<field> <value>`, o usa Settings -> Whole-system mode. Los perfiles importados nunca los cambian (el importador ignora todo el bloque). Todo se valida de forma idéntica en la interfaz, la CLI, el IPC y el shell de escritorio; un valor fuera de su rango se rechaza con `invalid_config` y no se guarda nada.

| Clave | Tipo | Predeterminado | Válido | Significado |
|---|---|---|---|---|
| `system.mode` | `"proxy_pool"` \| `"whole_system"` | `"proxy_pool"` | | El último modo que conectaste. El botón de Home, `auto_connect` y `system_connect` sin modo lo reutilizan. `cirquora system connect` lo guarda. |
| `system.ip_protection` | bool | `true` | | El kill switch. Desactívalo con `cirquora system protection off` (requiere confirmación), no editando el ajuste estando conectado (se rechaza). Con él desactivado, tu IP real queda expuesta siempre que Tor esté caído. |
| `system.lanes` | entero | `12` | **8-22** | Número de lanes (identidades de Tor). Se aplica en vivo estando conectado (se cambia a un pool nuevo sin interrupción). `connect --lanes N` lo guarda. |
| `system.dispatch` | `"sticky"` \| `"round_robin"` | `"sticky"` | | Cómo eligen lane las conexiones TCP nuevas (sticky: el mismo destino conserva su lane). En vivo. |
| `system.lane_rotation_secs` | entero o `null` | `null` | al menos 60 | Sustituye la identidad de cada lane con esta frecuencia. En vivo. |
| `system.lan_exempt` | bool | `true` | | Los rangos de direcciones privadas esquivan Tor y el bloqueo (impresoras, NAS, el router). En la siguiente conexión. |
| `system.ipv6` | `"block"` \| `"route"` | `"block"` | | IPv6 se bloquea, o se enruta al túnel. En la siguiente conexión. `route` no se ha ejecutado en vivo en ninguna plataforma. |
| `system.udp` | `"block"` | `"block"` | solo `block` | Tor no puede transportar UDP; se descarta y se cuenta. |
| `system.exit_countries` | lista de códigos ISO | `[]` | como máximo 64 | Lista de países de salida permitidos para cada lane. En la siguiente conexión. |
| `system.auto_connect` | bool | `false` | | Reconecta el whole-system mode cuando arranca el daemon si fue el último modo conectado. Nunca usa `--accept-incomplete-relay-list`. |

Ubicación del helper: `CIRQUORA_NETD_SOCKET` (variable de entorno) sobrescribe el socket predeterminado del helper (`/run/cirquora-netd/netd.sock` en Linux, `/var/run/cirquora-netd/netd.sock` en macOS, `\\.\pipe\cirquora-netd` en Windows); `CIRQUORA_NETD_STATE_DIR` sobrescribe el directorio de estado del helper (Linux, `/var/lib/cirquora-netd` por defecto). El helper lee su propio archivo `netd.json`, propiedad de root (lo escriben los instaladores: `reconcile_secs`, `engine_uids`, ...); no forma parte de los ajustes de la aplicación y no se exporta ([system-mode-install.md](../../system-mode-install.md)).

## Ajustes de estadísticas

El bloque `stats` ([statistics](statistics.md)). Los cambios se aplican de inmediato.

| Clave | Tipo | Predeterminado | Válido | Significado |
|---|---|---|---|---|
| `stats.enabled` | bool | `true` | | Registra estadísticas localmente. Desactivarlo detiene el registro al instante; los datos existentes permanecen hasta que los borres (`cirquora stats reset --yes`, o el bloque de ajustes al final de la pantalla Statistics). |
| `stats.retention_days` | entero | `365` | 7-3650 | Cuánto tiempo se conservan los datos. Las filas más antiguas se eliminan al arrancar, una vez al día y de inmediato cuando acortas el periodo. |

Las estadísticas viven en el mismo `cirquora.db`. Nunca contienen destinos, puertos ni direcciones de clientes.

## Base de datos GeoIP

Las IP de salida se resuelven a país, red (ASN) y ciudad **de forma local** con las bases de datos MaxMind GeoLite2; no se contacta con ningún servicio de consulta. Nunca tienes que gestionarlas: se descargan en el primer arranque y se actualizan automáticamente ([design-notes.md](../../design-notes.md#geoip-database)).

* Ubicación: `<data dir>/geoip/` con `GeoLite2-Country.mmdb`, `GeoLite2-ASN.mmdb` y `GeoLite2-City.mmdb` opcionales, una copia `.prev` del archivo anterior de cada uno (respaldo) y `meta.json` (ETag por archivo, fechas de compilación, última comprobación, última actualización, origen). Elimina el directorio para forzar una descarga limpia.
* Origen: `https://raw.githubusercontent.com/P3TERX/GeoLite.mmdb/download/<file>` (un espejo de MaxMind GeoLite2). La comprobación de versión es una petición condicional (`If-None-Match` con el ETag almacenado); un `304` cuesta unos cientos de bytes.
* Programación: la primera comprobación ocurre unos 5 segundos después del inicio (espera a que el cliente de Tor esté listo; el cliente se inicia bajo demanda salvo que lo hayas detenido), y después cada 24 horas con jitter; los fallos se reintentan con espera creciente (de 5 minutos hasta 6 horas). `cirquora geoip update` o **Check now** en Settings comprueban de inmediato.
* Ruta: a través del cliente de Tor por defecto (clave de aislamiento `sys:geoip`). `geoip_update_via: direct` descarga desde este equipo y muestra tu dirección IP a GitHub.
* Seguridad: cada archivo tiene límite de tamaño, se valida (mmdb real, edición correcta, fecha de compilación plausible, recorrido completo de integridad, no más antiguo que el instalado) y se sustituye de forma atómica; una descarga defectuosa nunca reemplaza una base de datos buena.
* Atribución: este producto incluye datos GeoLite2 creados por MaxMind, disponibles en <https://www.maxmind.com> (EULA de GeoLite2, CC BY-SA 4.0). Las bases de datos no se incluyen; se descargan en tiempo de ejecución.

## Límites de recursos

Los aplican el manager y la capa de proxy. `cirquora config set limits.<name> <n>`.

| Clave | Predeterminado | Válido | Significado |
|---|---|---|---|
| `max_endpoints` | 1000 | 1-10000 | Crear más falla con `limit_exceeded`. |
| `max_connections_total` | 8192 | >= 1 | Conexiones de cliente concurrentes entre todos los endpoints; por encima, las conexiones nuevas se rechazan. |
| `max_connections_per_endpoint` | 512 | >= 1 | Conexiones concurrentes por endpoint. |
| `max_parallel_health_checks` | 4 | >= 1 | Sondeos de salida concurrentes. |
| `max_parallel_starts` | 16 | >= 1 | Endpoints que arrancan a la vez (`start --all`). |
| `event_queue_capacity` | 1024 | 16-1000000 | Cola de eventos acotada; el desbordamiento se notifica a los suscriptores como un evento lagged. |
| `log_retention_rows` | 10000 | 100-1000000 | Filas del registro de actividad conservadas en la base de datos. |

El límite de archivos abiertos del sistema operativo también acota el pool; consulta la [solución de problemas](troubleshooting.md#demasiados-archivos-abiertos-emfile-con-pools-grandes).

## Campos del endpoint

Una entrada de `proxies` en un perfil (`ProxyConfig`).

| Campo | Tipo | Predeterminado | Significado |
|---|---|---|---|
| `id` | cadena | (obligatorio en perfiles) | Identificador estable; cualquier cadena única (la interfaz genera UUID). Los comandos de la CLI aceptan un id, un prefijo único de id o el nombre. |
| `name` | cadena | (obligatorio) | 1-64 caracteres imprimibles, sin caracteres de control. |
| `group` | id de grupo o `null` | `null` | Grupo al que pertenece el endpoint. |
| `listen_ip` | dirección IP | `127.0.0.1` en la interfaz | Dirección de escucha. Loopback salvo que `allow_external`. |
| `listen_port` | entero | (obligatorio) | 1024-65535. Debe ser único por dirección; una dirección comodín entra en conflicto con todas las direcciones de ese puerto. |
| `protocol` | `"socks5"` \| `"http_connect"` | (obligatorio) | SOCKS5 (solo CONNECT; sin UDP, sin BIND) o HTTP CONNECT. |
| `overrides` | objeto | `{}` | Excepciones por endpoint a los valores predeterminados del grupo: `geo`, `recovery`, `rotation`, `unique_exit`. Consulta la [herencia](#valores-predeterminados-de-grupo-y-herencia). |
| `allow_external` | bool | `false` | Activación explícita para un `listen_ip` que no sea loopback. Requiere `auth`. |
| `auth` | `{username, secret_ref}` o `null` | `null` | Usuario/contraseña del listener. Solo se almacena una **referencia** a la contraseña; consulta [Secretos](#secretos). |
| `auto_start` | bool | `false` | Iniciar junto con el motor. |
| `unique_exit` | bool | `true` | Aplicar IP de salida únicas, de mejor esfuerzo, a este endpoint. |
| `rotation` | política de rotación o `null` | `null` | Rotación automática o sticky; `null` hereda el valor predeterminado del grupo (si no, solo bajo demanda). |

## Valores predeterminados de grupo y herencia

Un grupo (`groups` en un perfil) tiene `id`, `name` (1-64 caracteres) y `defaults`: `geo`, `recovery`, `rotation`, `unique_exit`. Para un endpoint, el valor efectivo es: el valor propio del endpoint si está definido; si no, el del grupo; si no, el valor predeterminado de la aplicación (sin restricción geo, ajustes de recuperación predeterminados, rotación bajo demanda). `unique_exit` en un grupo es solo una **sugerencia** que se usa para rellenar previamente los endpoints nuevos en la interfaz; el indicador que cuenta es el de cada endpoint. `cirquora inspect` muestra los valores resueltos.

## Política geo y perfiles geo

| Campo | Significado |
|---|---|
| `allow` | Países de salida permitidos (ISO alpha-2, almacenados en mayúsculas). Vacío = cualquiera. |
| `exclude` | Países de salida excluidos. |
| `strict` | `true`: falla (`no_exit_for_policy`) cuando ninguna salida cumple; nunca relaja la política. `false`: el motor puede usar otra salida y registra una advertencia. |

Un país no puede estar en ambas listas. Un **perfil geo** (`geo_profiles` en un perfil) es `{id, name, policy}`: una política guardada que la interfaz copia en endpoints o grupos. La compatibilidad varía según el backend (la [comparación](README.md#arti-frente-a-c-tor) del README).

## Política de rotación

| Campo | Significado |
|---|---|
| `interval_secs` | New IP automático cada N segundos; 30-604800; `null` = bajo demanda. |
| `sticky` | Nunca rota automáticamente y nunca cede en un conflicto de unicidad. No se puede combinar con `interval_secs`. |

## Ajustes de recuperación

| Campo | Predeterminado | Significado |
|---|---|---|
| `enabled` | `true` | Recuperación automática de un endpoint degradado o fallido. |
| `max_attempts` | 5 | Intentos consecutivos antes de que el endpoint quede en `failed` (disyuntor de circuito). Interfaz: 1-100. |
| `base_backoff_ms` | 1000 | Retroceso exponencial inicial (con jitter). Interfaz: al menos 100. |
| `max_backoff_ms` | 60000 | Tope del retroceso; al menos el valor inicial. |

## Perfiles

Un perfil es el documento portable y versionado para copias de seguridad y creación masiva. Formatos: JSON o TOML.

```json
{
  "schema_version": 1,
  "settings": { "...": "optional; only the safe subset is applied on import" },
  "groups": [
    {"id": "g-de", "name": "germany", "defaults": {"geo": {"allow": ["DE"], "strict": true}}}
  ],
  "proxies": [
    {"id": "p1", "name": "pool-1", "listen_ip": "127.0.0.1", "listen_port": 10801,
     "protocol": "socks5", "auto_start": true, "group": "g-de"}
  ],
  "geo_profiles": [
    {"id": "gp1", "name": "EU", "policy": {"allow": ["DE", "NL", "SE"], "exclude": [], "strict": false}}
  ]
}
```

- `schema_version` es obligatorio; las versiones anteriores se migran al importar.
- Exportar: `cirquora config export [--format json|toml] [-o file]`, o Settings -> Advanced. Las exportaciones **no contienen secretos**.
- Importar: `cirquora config validate <file>`, `config import <file> [--dry-run] [--replace]`, o Settings -> Advanced -> Import (límite de 8 MB en la interfaz). La validación cubre cada entrada; no se aplica nada si algo no es válido. La fusión informa de los conflictos de id; `--replace` reemplaza todos los endpoints, grupos y perfiles geo.
- Los **ajustes** relevantes para la seguridad dentro de un archivo importado (`engine`, `api_enabled`, `api_port`, `run_mode`, `limits`, `dns_via_tor`, `telemetry`, `system`) nunca se aplican; el importador los enumera. Los endpoints importados que se enlazan fuera de loopback o que arrancan automáticamente generan advertencias.
- `settings` en el ejemplo es un marcador de posición: omite la clave o proporciona un objeto de ajustes completo (`cirquora config export` muestra la forma). Los endpoints y grupos con la forma mostrada se verificaron importándolos en un daemon en ejecución.

## Actualizaciones (aplicación de escritorio)

El shell de escritorio incluye un actualizador firmado (Settings -> About -> Updates: versión actual, **Check now**, **Check for updates automatically**, **Update channel** Stable o Beta). Las preferencias se guardan en `update.json` (`auto_check`, `true` por defecto; `channel`, `stable` por defecto). Comprueba 45 segundos después del arranque y luego cada 24 horas, solo ofrece versiones estrictamente más nuevas (el canal stable nunca ofrece versiones preliminares), verifica una firma minisign contra la clave pública integrada en la aplicación e instala solo después de que pulses **Install update** (antes se hace una copia de seguridad de la base de datos como `cirquora.db.pre-update-<version>`). **Estado:** el código está en el árbol, pero la clave de firma y la primera versión todavía no existen, así que una compilación sin una clave pública real informa «Updates are not available in this build» y no hace ninguna petición de red; está inactivo hasta que se configuren las claves de firma, previsto con la primera versión ([updater.md](../../updater.md)). El daemon y la CLI nunca comprueban actualizaciones.

## Secretos

Las contraseñas de los endpoints (para `auth`) nunca se escriben en la base de datos, en los perfiles, en los registros ni en los diagnósticos. `auth.secret_ref` es un nombre que sirve para buscar la contraseña:

1. **Llavero del sistema operativo**, nombre de servicio `dev.cirquora.app`, cuenta = `secret_ref` (macOS Keychain, Windows Credential Manager, Secret Service en Linux). La aplicación de escritorio la escribe cuando guardas un endpoint con credenciales.
2. **Variable de entorno** `CIRQUORA_SECRET_<REF>` para daemons sin interfaz: `<REF>` es `secret_ref` en mayúsculas con cada carácter no alfanumérico sustituido por `_` (`pool-1` pasa a ser `CIRQUORA_SECRET_POOL_1`). El daemon prueba primero el llavero y después el entorno.

En Linux sin Secret Service (servidores sin interfaz, escritorios mínimos) el llavero no está disponible; usa la variable de entorno. Consulta la [solución de problemas](troubleshooting.md#errores-del-llavero-en-linux).

## Variables de entorno

| Variable | Usada por | Significado |
|---|---|---|
| `CIRQUORA_DATA_DIR` | daemon, CLI, escritorio | Directorio de datos (predeterminado según el SO). |
| `CIRQUORA_SOCKET` | daemon, CLI, escritorio (la opción `--socket` prevalece) | Ruta del socket IPC o nombre del pipe de Windows. El directorio debe ser tuyo con modo 0700; la ruta debe ser más corta que el límite de ruta de socket del SO (unos 104 caracteres en macOS, 108 en Linux). |
| `CIRQUORA_ENGINE` | shell de escritorio | Sobrescritura para desarrollo: `arti`, `ctor` o `mock` (`mock` necesita una compilación con la feature `mock-engine`). |
| `CIRQUORA_TRAY` | shell de escritorio | `1` o `0` fuerza la suposición de «el icono de la bandeja es visible» que usa **Close to tray** en Linux (si no, se deduce de `XDG_CURRENT_DESKTOP`). |
| `CIRQUORA_DAEMON_BIN` | shell de escritorio | Ruta del binario `cirquora-daemon` que se lanzará en modo background. |
| `CIRQUORA_TOR_BIN` | backend C Tor | Ruta del binario `tor` (si no, `PATH`). Debe ser una ruta absoluta a un ejecutable no escribible por todos. |
| `CIRQUORA_API_TOKEN` | daemon con `http-api` | Token Bearer (al menos 16 caracteres) en lugar de `<data_dir>/api-token`. Un valor más corto se ignora en silencio y se usa el archivo del token. |
| `CIRQUORA_UPDATE_ENDPOINT` | shell de escritorio | Sobrescribe la URL del manifiesto de actualizaciones (solo https); consulta [Actualizaciones](#actualizaciones-aplicación-de-escritorio). |
| `CIRQUORA_NETD_SOCKET` | daemon, CLI, shell de escritorio | Socket (en Windows, pipe) del helper con privilegios `cirquora-netd`; consulta los [ajustes del whole-system mode](#ajustes-del-whole-system-mode). |
| `CIRQUORA_NETD_STATE_DIR` | helper (Linux) | Directorio de estado del helper (plan, epoch, marcadores). |
| `CIRQUORA_SECRET_<REF>` | daemon | Contraseña del listener; consulta [Secretos](#secretos). |
| `RUST_LOG` | daemon | Filtro de registro (prevalece sobre `--log`). |
| `NO_COLOR` | CLI | Desactiva los colores. |

## Opciones del daemon

`cirquora-daemon [run] [--data-dir <dir>] [--engine <arti|ctor>] [--tor-bin <path>] [--socket <path>] [--log <filter>]` (`--log` usa la sintaxis de RUST_LOG, `info` por defecto). Sin `--engine`, el daemon usa el motor de los ajustes almacenados. Ten en cuenta la grafía: el valor de la opción es `ctor`, mientras que el valor del ajuste almacenado es `c_tor`. `--engine mock` existe solo en compilaciones con la feature `mock-engine`. `--tor-bin` (o `CIRQUORA_TOR_BIN`, y luego `PATH`) indica el binario `tor` para C Tor; deliberadamente no es un ajuste almacenado. El daemon se ejecuta en primer plano; detenlo con `cirquora daemon stop`, SIGTERM o Ctrl-C. En Unix, al arrancar eleva su límite blando de archivos abiertos hacia el límite duro (con un tope de 65535) y se niega a iniciar con un mensaje claro si `limits.max_endpoints` no cabe.

## Reglas de validación

Se aplican de forma idéntica en cada frontera (interfaz, CLI, IPC, importación, API):

- Nombre: 1-64 caracteres imprimibles.
- Puerto: 1024-65535 (los puertos privilegiados se rechazan), sin dos endpoints en la misma dirección y puerto.
- Un `listen_ip` que no sea loopback requiere `allow_external: true` y `auth`.
- Intervalo de rotación 30-604800 s, no junto con `sticky`.
- Los códigos de país son dos letras ASCII; un país no puede estar a la vez permitido y excluido.
- Ajustes del whole-system mode: lanes 8-22, rotación de al menos 60 s, como máximo 64 países de salida, `udp` solo `block`.
- Estadísticas: `stats.retention_days` 7-3650.
- Ajustes: `language` es `en` o `ru`; `health_interval_secs` 5-86400; `api_port` >= 1024; `telemetry` debe ser false; los límites dentro de los rangos anteriores.
