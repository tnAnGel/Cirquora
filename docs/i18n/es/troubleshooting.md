> Traducido del original en inglés; si hay diferencias, prevalece la versión en inglés.

# Solución de problemas

Primero los síntomas (si tienes preguntas en lugar de síntomas: [FAQ](faq.md)), después las causas probables. Todo lo marcado como *(plataforma sin probar)* procede de leer el código o la documentación de la plataforma, no de una ejecución en ella; solo se ha verificado macOS.

## Contenido

- [Primeras comprobaciones](#primeras-comprobaciones)
- [La CLI dice que el daemon no está en ejecución (código 3)](#la-cli-dice-que-el-daemon-no-está-en-ejecución-código-3)
- [Puerto en uso](#puerto-en-uso)
- [El motor se queda en bootstrap o ha fallado](#el-motor-se-queda-en-bootstrap-o-ha-fallado)
- [C Tor: no se encuentra el binario tor](#c-tor-no-se-encuentra-el-binario-tor)
- [No hay salidas para un país](#no-hay-salidas-para-un-país)
- [La base de datos GeoIP falta o no se actualiza](#la-base-de-datos-geoip-falta-o-no-se-actualiza)
- [Duplicados en el pool](#duplicados-en-el-pool)
- [La IP que veo difiere de la que informa Cirquora](#la-ip-que-veo-difiere-de-la-que-informa-cirquora)
- [Las conexiones son lentas o caducan](#las-conexiones-son-lentas-o-caducan)
- [Demasiados archivos abiertos (EMFILE) con pools grandes](#demasiados-archivos-abiertos-emfile-con-pools-grandes)
- [Errores del llavero en Linux](#errores-del-llavero-en-linux)
- [La ventana desaparece y no puedo recuperarla (Linux, GNOME)](#la-ventana-desaparece-y-no-puedo-recuperarla-linux-gnome)
- [La API HTTP responde 401, 403 o no responde](#la-api-http-responde-401-403-o-no-responde)
- [Docker: un contenedor con `--read-only` no arranca](#docker-un-contenedor-con---read-only-no-arranca)
- [Whole-system mode](#whole-system-mode)
- [Estadísticas](#estadísticas)
- [Notas por plataforma](#notas-por-plataforma)
- [FAQ](#faq)
- [Informar de un error](#informar-de-un-error)

## Primeras comprobaciones

```sh
cirquora version            # client and daemon versions, engine
cirquora status             # engine state and endpoint counts
cirquora list               # per-endpoint state, exit, UNIQUE column
cirquora logs -n 50 --level warn
```

En la interfaz: Activity (filtra por nivel) y *Last error* del inspector. Los endpoints solo atienden tráfico cuando el **motor está Ready**.

## La CLI dice que el daemon no está en ejecución (código 3)

- No hay nada escuchando en el socket. Inicia `cirquora-daemon`; o, en modo desktop, ten en cuenta que el manager embebido no tiene socket: la CLI habla con un daemon, así que usa el modo de ejecución Background (o ejecuta tú mismo el daemon).
- Socket distinto: el daemon, la CLI y la aplicación deben coincidir. Pasa `--socket PATH` o define `CIRQUORA_SOCKET` para ambos.
- `CIRQUORA_SOCKET` lo leen el daemon, la CLI y la aplicación de escritorio. Precedencia en todos: la opción `--socket`, luego `CIRQUORA_SOCKET`, después el valor predeterminado por usuario.
- `insecure socket location: directory ... must be owned by you with mode 0700`: el directorio del socket debe ser tuyo y privado (por ejemplo `chmod 700 /tmp/mydir`). Los directorios compartidos, como el propio `/tmp`, se rechazan.
- `path must be shorter than SUN_LEN`: las rutas de socket Unix están limitadas a unos 104 (macOS) o 108 (Linux) caracteres. Usa una ruta más corta.
- Un socket obsoleto de un daemon que falló se limpia en el siguiente arranque; si otro daemon sigue vivo para el mismo socket, el nuevo se niega a iniciar.

## Puerto en uso

Código de error `port_in_use`, código de salida 6 de la CLI («local port conflict»).

- Otro endpoint de Cirquora usa el puerto: los puertos son únicos por dirección.
- Otro programa lo mantiene ocupado: `lsof -nP -iTCP:10801 -sTCP:LISTEN` (macOS, Linux) o `netstat -ano | findstr 10801` (Windows).
- Usa **Suggest free port** en el cuadro de diálogo del endpoint (IPC `suggest_port`), que busca desde 10800 hacia arriba.
- Los puertos por debajo de 1024 se rechazan por diseño.
- Windows *(plataforma sin probar)*: Hyper-V/WSL pueden reservar rangos de puertos (`netsh int ipv4 show excludedportrange protocol=tcp`); el enlace dentro de uno falla aunque ningún programa lo use, y Cirquora lo informa como un conflicto.

## El motor se queda en bootstrap o ha fallado

Overview muestra *Bootstrapping NN%* o *Failed: reason*; `cirquora status` muestra lo mismo.

- Un primer arranque descarga la información del directorio: de unos pocos segundos a un minuto es normal (6-8 s en frío en nuestras ejecuciones). El bootstrap tiene un tiempo límite de 180 s para Arti.
- Comprueba la conectividad con la red Tor. Muchas redes corporativas y algunas nacionales bloquean Tor; Cirquora **no tiene bridges ni transportes conectables**, así que no puede sortearlo.
- El desfase del reloj rompe la validación del consenso de Tor: comprueba la hora del sistema.
- Arti guarda su estado en `<data_dir>/arti`; un directorio de estado solo puede usarlo un cliente a la vez. Dos daemons sobre el mismo directorio de datos entran en conflicto (`LocalResourceAlreadyInUse`).
- Lee `cirquora logs --component engine` y, para más detalle, ejecuta el daemon con `--log debug`.
- Último recurso: detén el daemon, aparta `<data_dir>/arti` (o `ctor`) y vuelve a iniciar. Esto solo descarta el estado de directorio en caché de Tor, no tus endpoints.

## C Tor: no se encuentra el binario tor

El backend C Tor necesita el ejecutable `tor` (>= 0.4.7): instálalo (Homebrew `brew install tor`, el paquete de tu distribución) y hazlo localizable mediante `PATH` o `CIRQUORA_TOR_BIN=/absolute/path/to/tor`. Si falta, el motor termina en *Failed* con un mensaje accionable; corrígelo y vuelve a iniciar el motor. Cirquora rechaza un `tor` que no sea un archivo regular ejecutable o que sea escribible por todos. Vuelve atrás con `cirquora config set engine arti`.

## No hay salidas para un país

`no exit relay available for geo policy` (código `no_exit_for_policy`, código de salida 8 de la CLI); el endpoint queda detenido o fallido, y su listener nunca se abre.

- Puede que el país no tenga ahora relés de salida utilizables: Locations muestra la disponibilidad según el motor. Algunos códigos simplemente no tienen ninguno (`ZZ`, `VA` fallaron así en pruebas en vivo, que es el comportamiento de fallo cerrado previsto).
- Los países pequeños tienen pocas salidas; una política estricta deja poco margen y la unicidad se complica.
- Quita **strict** para que el motor recurra a otra salida (registra una advertencia), o amplía la lista de permitidos.
- Arti usa un país por endpoint aunque se permitan varios; C Tor admite listas de forma nativa.
- El motor debe estar Ready; antes de eso la disponibilidad es desconocida, no vacía.

## La base de datos GeoIP falta o no se actualiza

La base de datos se descarga y actualiza automáticamente; consulta `cirquora geoip status` o Settings -> Network -> GeoIP database.

- «waiting for Tor»: la primera descarga pasa por Tor y empieza en cuanto el cliente de Tor está listo (se inicia bajo demanda salvo que lo detuvieras con **Stop engine**). Inicia el motor o espera al bootstrap.
- `error` con un mensaje de red: puede que GitHub (`raw.githubusercontent.com`) sea inalcanzable desde tus salidas de Tor o esté bloqueado para ti. Se reintenta solo (5 minutos, aumentando hasta 6 horas). Si Tor no puede alcanzarlo durante días, puedes cambiar **Download path** a Direct, sabiendo que entonces GitHub ve tu dirección IP.
- «not a valid GeoIP database» / «older than the installed one»: el servidor envió algo inutilizable; se conserva tu base de datos actual.
- Para empezar de cero, cierra la aplicación y elimina `<data dir>/geoip/`.
- Mientras no exista una base de datos, los países de salida provienen de la tabla propia del motor Tor; la ciudad y el ASN quedan vacíos.

## Duplicados en el pool

La insignia `dup` (`DUP` en `cirquora list`) significa que otro endpoint en servicio midió la misma IP de salida.

- Es normal durante unos segundos tras el arranque o tras un cambio de circuito de Tor; Cirquora rota automáticamente el endpoint más reciente si `unique_exit` está activado (valor predeterminado).
- Duplicados persistentes con `degraded` y *could not obtain a unique exit IP*: el pool es mayor que las salidas disponibles según la política de países del endpoint. Reduce el pool, amplía la política o acepta compartir.
- `unique_exit` está desactivado para ese endpoint (el inspector muestra *Unique exit IP: Off*), o el endpoint es **sticky** (los endpoints sticky nunca ceden).
- La unicidad es de mejor esfuerzo; consulta los [límites](README.md#cómo-funciona-la-unicidad-y-sus-límites) en el README. Pulsa **New IP** para forzar otro intento.
- Las IP distintas dentro de la misma /16 no son duplicados para Cirquora; si necesitas redes distintas, eso queda fuera de lo que mide.

## La IP que veo difiere de la que informa Cirquora

La IP de salida que informa Cirquora procede de su sondeo, una pequeña petición con la clave de aislamiento propia del endpoint. Las conexiones de tu aplicación pueden usar otro circuito: Tor reemplaza los circuitos periódicamente, y la rotación afecta solo a las conexiones nuevas. En una ejecución real, un `curl` a través de un endpoint de Arti salió por una IP distinta de la del último resultado del sondeo, mientras que el endpoint HTTP CONNECT coincidió. Trata la IP informada como una observación; confírmala con `curl --socks5-hostname 127.0.0.1:PORT https://check.torproject.org/api/ip`. Se hace un sondeo nuevo cada `health_interval_secs`.

## Las conexiones son lentas o caducan

Tor es más lento que una conexión directa y varía de un circuito a otro (latencias de sondeo de 0,7 s a casi 10 s en una ejecución real; no es un benchmark). Prueba **New IP** en un endpoint lento, comprueba el país de salida y reduce la concurrencia. Los clientes `socks5` (no `socks5h`) que resuelven los nombres en local pueden fallar con nombres que solo Tor sabe resolver: usa `socks5h`. Los topes de conexiones (`max_connections_per_endpoint` 512, `max_connections_total` 8192) rechazan las conexiones que los superan. UDP no pasa por el proxy.

## Demasiados archivos abiertos (EMFILE) con pools grandes

Cada endpoint es un socket de escucha y cada conexión usa más descriptores. El límite blando predeterminado es bajo en algunos sistemas (los shells y aplicaciones gráficas de macOS suelen empezar en 256, muchos sistemas Linux en 1024), así que un pool de varios cientos de endpoints puede fallar con `EMFILE`/«Too many open files». El bucle de aceptación retrocede, pero es posible que los endpoints no lleguen a iniciarse.

- En Unix, el daemon eleva su límite blando hacia el límite duro (con un tope de 65535) al arrancar y se niega a iniciar con un mensaje claro si `limits.max_endpoints` no cabe. Si tu límite duro es bajo, súbelo: `ulimit -n 65536` en el shell que inicia el daemon, `LimitNOFILE=` en una unidad de systemd (la unidad de ejemplo establece 65536), `--ulimit nofile=65536:65536` para Docker.
- macOS limita los descriptores por proceso a `kern.maxfilesperproc`; los pools muy grandes pueden necesitar `launchctl limit maxfiles`.
- Windows no tiene límite de descriptores para sockets *(plataforma sin probar)*.
- Medido: 1000 endpoints mock usaron 1015 descriptores en reposo ([performance.md](../../performance.md)); el tráfico real añade más.

## Errores del llavero en Linux

Guardar un endpoint con contraseña falla con un error del llavero/Secret Service en sistemas sin un Secret Service en ejecución (servidores sin interfaz, contenedores, gestores de ventanas mínimos sin gnome-keyring ni KWallet) *(plataforma sin probar)*.

- Instala y desbloquea un proveedor de Secret Service (gnome-keyring, KeePassXC con integración de Secret Service, KWallet).
- Para daemons sin interfaz usa en su lugar la variable de entorno: define `CIRQUORA_SECRET_<REF>` antes de iniciar el daemon; consulta [configuración](configuration.md#secretos).
- Los endpoints de loopback sin autenticación no necesitan ningún secreto.

El llavero de macOS (Keychain) y el Credential Manager de Windows funcionan sin configuración adicional (Windows sin probar).

## La ventana desaparece y no puedo recuperarla (Linux, GNOME)

Con **Close to tray** activado, cerrar la ventana la oculta. GNOME de serie no muestra iconos de bandeja sin la extensión AppIndicator, así que puede que no haya nada donde hacer clic *(plataforma sin probar)*. Instala la extensión «AppIndicator and KStatusNotifierItem Support», o desactiva **Close to tray** (está desactivado por defecto). Los eventos de clic izquierdo en la bandeja no se disparan con libappindicator en Linux; usa el menú de la bandeja (Show / Hide, Start all, Stop all, Quit).

## La API HTTP responde 401, 403 o no responde

La [API HTTP](../../api.md) existe solo en un daemon compilado con la feature `http-api` y se ejecuta solo cuando `api_enabled` es true (reinicia el daemon tras `cirquora config set api_enabled true`); entonces el registro dice `local HTTP API enabled`. Escucha en `127.0.0.1` (IPv4) en `api_port` (17650 por defecto).

- **401** `unauthorized`: falta `Authorization: Bearer <token>` o es incorrecto. El token es `<data_dir>/api-token` o `CIRQUORA_API_TOKEN` (un valor de menos de 16 caracteres se ignora y se usa el archivo).
- **403** `unexpected Host header`: el `Host` debe ser `127.0.0.1:<port>`, `localhost:<port>` o `[::1]:<port>`, con el puerto. Los proxies inversos y las redirecciones de puerto que lo reescriben se rechazan a propósito.
- **404** en una ruta del archivo OpenAPI: esa operación sigue prevista (`x-status: planned`).
- **Connection refused**: la feature no está compilada, `api_enabled` está desactivado, el puerto es otro, o usaste `[::1]`.

## Docker: un contenedor con `--read-only` no arranca

`cannot bind IPC endpoint: Read-only file system`. La capa de IPC averigua su propio id de usuario creando un pequeño archivo en el directorio temporal, así que un sistema de archivos raíz `--read-only` necesita un `/tmp` escribible. Añade `--tmpfs /tmp` (o `-e TMPDIR=/run/cirquora` con el tmpfs de `/run/cirquora`) al comando `docker run`; en un archivo compose añade `/tmp` a `tmpfs:`. Los comandos de [getting-started.md](getting-started.md#docker) ya lo hacen. Visto en linux/amd64 y linux/arm64 ([linux-verification.md](../../linux-verification.md)). Acceder a los endpoints desde el host es otro asunto: escuchan en loopback dentro del contenedor.

## Whole-system mode

Guía y tabla completa: [system-mode.md](system-mode.md#solución-de-problemas). El whole-system mode es experimental; verificado solo en un laboratorio de contenedores Linux. Las situaciones más comunes:

| Síntoma | Causa y acción |
|---|---|
| **Helper ausente**: `helper_missing`, código de salida 11 de la CLI, «the network helper (cirquora-netd) is not reachable» | El helper con privilegios no está instalado, no está en ejecución, o la ruta del socket es distinta. No se cambió nada. Instálalo ([system-mode-install.md](../../system-mode-install.md); la pantalla Home lo ofrece), inicia su servicio o apunta `CIRQUORA_NETD_SOCKET` al socket correcto. El helper todavía no se distribuye en ningún paquete: una compilación desde el código fuente debe aportar `cirquora-netd` y `cirquora-restore`. |
| **Red bloqueada**: Home dice Blocked, las aplicaciones no tienen red | La protección está activada y Tor no se puede usar (ninguna lane activa), o quedaron reglas por una caída o por un daemon que se detuvo estando conectado. Eso es el kill switch funcionando, no un error. Espera unos segundos a que las lanes se recuperen, prueba **Refresh circuits** / `cirquora system refresh`, lee `cirquora logs --component system`. Si solo quieres recuperar tu red: **Restore network** (banner de Home, Settings, bandeja) o `cirquora system restore`. |
| **Tras una restauración** | Tu IP real queda expuesta a todas las aplicaciones hasta que vuelvas a conectar. Si algo más sigue bloqueando el tráfico, ejecuta `cirquora system restore --dry-run` para ver qué se eliminaría y comprueba si hay una VPN o un gestor de cortafuegos que vuelva a añadir reglas. |
| **Restauración sin daemon** | `cirquora system restore` detecta que el daemon no responde y ejecuta él mismo el código de restauración independiente (necesita derechos de administrador: `sudo cirquora system restore --yes` en Linux y macOS, un indicador elevado en Windows). El binario independiente `cirquora-restore` hace lo mismo. Si ninguno puede iniciarse, consulta `RESTORE.txt` que se distribuye con la herramienta de restauración. |
| **C Tor: lista de relés incompleta**: `relay_list_incomplete` | El kill switch deja que Tor alcance sus relés mediante una lista que anuncia el motor. Arti anuncia cada relé antes de conectarse a él (exacto); C Tor no puede, así que con la protección activada la conexión se rechaza. Usa Arti (`cirquora config set engine arti`), o acepta el permiso más débil para esa única conexión con `cirquora system connect --accept-incomplete-relay-list` (los relés que falten en la lista se bloquean, así que la disponibilidad se resiente). Consulta [relay-allowlist.md](../../relay-allowlist.md). |
| `direct_egress_feature` | Un ajuste enviaría el tráfico propio del daemon fuera de Tor (`geoip_update_via=direct`). Vuelve a ponerlo en `tor`. |
| `protection_unavailable` (código 12) | El helper no puede instalar ni verificar el kill switch (falta `nft` o `pfctl`, permisos, plataforma no admitida). La conexión se rechaza a propósito. |
| Sin internet tras detener el daemon o la aplicación | Por diseño con la protección activada: un apagado normal estando conectado deja el kill switch en el kernel. Inicia el daemon y conecta, o restaura. |
| `engine stop` rechazado | El whole-system mode está conectado: primero `cirquora system disconnect`. |
| Nada funciona pero la protección dice Armed | Tor funciona pero el destino usa UDP (QUIC, VoIP), IPv6, o bloquea las salidas de Tor. UDP e IPv6 están bloqueados por diseño. Prueba el sitio por HTTPS en otra aplicación. |
| Impresora o NAS de la LAN inalcanzable | `system.lan_exempt` está desactivado, o el dispositivo está fuera de los rangos privados. |
| macOS o Windows | Los backends nunca se han ejecutado en un sistema real. Trata cualquier problema allí como esperado y usa la herramienta de restauración; por favor, informa de lo que viste. |

## Estadísticas

- La pantalla Statistics dice que la recopilación está desactivada: `cirquora config set stats.enabled true` (o el bloque de ajustes al final de la pantalla Statistics).
- Tarjetas vacías: las IP de salida aparecen después de que los sondeos las hayan medido; espera unos minutos tras el primer arranque.
- «Tor network now: no data»: el motor no informó de datos del consenso (el motor mock y un cliente que aún no ha hecho el bootstrap no lo hacen).
- El tráfico por IP de salida no suma el total: los bytes de un endpoint sin una salida medida se cuentan solo en el total ([cómo se atribuye el tráfico](statistics.md#cómo-se-atribuye-el-tráfico-a-una-ip-de-salida)).

## Notas por plataforma

- **macOS**: una compilación sin firmar o sin notarizar la bloquea Gatekeeper hasta que la permitas (System Settings -> Privacy & Security). Todavía no hay ninguna versión firmada.
- **Windows** *(nunca ejecutado aquí)*: la aplicación de escritorio necesita el runtime WebView2; SmartScreen avisa de las compilaciones sin firmar. El pipe IPC usa una ACL protegida (usuario actual y SYSTEM); solo se ha verificado la compilación.
- **Linux** *(daemon y CLI ejecutados en contenedores; sin sesión de escritorio real)*: la compilación de escritorio necesita las bibliotecas WebKitGTK 4.1 y appindicator; AppImage necesita FUSE (o extracción).

## FAQ

Movida a [faq.md](faq.md): qué es Cirquora, garantías de unicidad, límites, backends, seguridad y privacidad, plataformas y actualizaciones.

## Informar de un error

Abre una incidencia (issue) con: el SO y su versión, la salida de `cirquora version`, el motor (Arti o C Tor), lo que hiciste y las líneas relevantes de `cirquora logs` o del paquete de **Export diagnostics** (revísalo antes; contiene el estado del motor, los ajustes y los eventos recientes, pero ningún tráfico ni contraseñas). Para problemas de seguridad, sigue [SECURITY.md](../../../SECURITY.md) y no abras una incidencia pública.
