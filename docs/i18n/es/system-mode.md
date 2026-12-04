> Traducido del original en inglés; si hay diferencias, prevalece la versión en inglés.

# Whole-system mode (guía de usuario)

El whole-system mode envía **todo el tráfico TCP de este equipo** a través de Tor, responde al DNS a través de Tor y, con la
**IP exposure protection** activada, bloquea la red en lugar de recurrir jamás a una conexión directa.
Convive con el modo anterior de **pool de proxies** (endpoints de proxy locales a los que se acogen las aplicaciones).

Diseño: [system-mode-architecture.md](../../system-mode-architecture.md).
Qué aún puede filtrarse: [system-mode-threat-model.md](../../system-mode-threat-model.md). Instalación del helper:
[system-mode-install.md](../../system-mode-install.md).

## Contenido

- [Estado: qué está verificado y qué no](#estado-qué-está-verificado-y-qué-no)
- [Cómo funciona](#cómo-funciona)
- [Activarlo](#activarlo)
- [Explicación de la IP exposure protection](#explicación-de-la-ip-exposure-protection)
- [Lanes](#lanes)
- [Ajustes](#ajustes)
- [Línea de comandos y API](#línea-de-comandos-y-api)
- [Límites: lo que no protege](#límites-lo-que-no-protege)
- [Solución de problemas](#solución-de-problemas)
- [Recuperación: cómo volver a tener red](#recuperación-cómo-volver-a-tener-red)

## Estado: qué está verificado y qué no

| Parte | Verificado ejecutándolo | No verificado |
|---|---|---|
| Daemon, IPC, integración con la CLI (connect, lanes, estadísticas con fuentes `lane:N`, bloqueado/recuperación, restore, validación de ajustes, `helper_missing`, apagado, auto-connect) | Sí: pruebas del daemon con el backend de helper **mock**, un TUN en memoria y un motor de Tor mock (sin cambios reales en la red) | - |
| Tor real (Arti) a través del orquestador con el helper mock y un TUN en memoria | Sí, una ejecución suave (consulta las notas de desarrollo) | Un soak largo |
| Cortafuegos/enrutamiento/DNS de Linux (nftables, enrutamiento por políticas) | Sí, en un laboratorio de contenedores (consulta [system-mode-linux.md](../../system-mode-linux.md)) | Prueba con captura de paquetes para cada vía de fuga; condiciones de carrera en arranque/actualización |
| Backends de macOS (pf, utun, `networksetup`) y Windows (WFP, Wintun) | Solo compilados, con pruebas dry-run y unitarias | **Nunca ejecutados contra un sistema real**. No confíes en ellos todavía |
| Entrega del dispositivo TUN del helper al daemon | Sí (unix): las pruebas del daemon usan el `NetdClient` real sobre un socket unix real contra el servidor del helper con el backend mock: el descriptor llega como `SCM_RIGHTS`, se adopta y se vuelve a tomar después de que el helper recree el TUN | Un daemon con el helper con privilegios real en una máquina real (nunca ejecutado); el proveedor de data-pipe de Windows (`HelperPipeProvider`) compila pero nunca se ejecutó |

Una ejecución en vivo (RUN, 2026-12-04): el motor Arti real sobre la red Tor pública, el helper **mock** de netd (sin cambios de
cortafuegos, rutas ni DNS en la máquina), un TUN en memoria y la CLI `cirquora` contra el daemon en el mismo proceso
(`cargo run -p cirquora-daemon --example live_system_cli`). Las ocho lanes estaban activas unos 16 s después del comando connect,
el estado pasó por `degraded (2/8)` y luego `connected`, una petición HTTP obtenida a través de TUN -> pila -> lane -> Tor respondió `HTTP/1.1 200 OK`,
y el helper mock quedó limpio tras `disconnect`. Salida de la CLI al final de la ejecución (las IP de salida son salidas reales de Tor):

```console
$ cirquora system status
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
Exit countries: AT, DE, FR, NL, SE, UA, US
Latency:      3046 ms (median of live lanes)
Flows:        0 active
Traffic:      in 888 B, out 56 B
Blocked UDP:  0 packet(s) (Tor cannot carry UDP)
$ cirquora system lanes
LANE  STATE    EXIT IP          CC  LATENCY  FLOWS  IN     OUT   IP AGE  DUP
0     healthy  192.42.116.143   NL  3276 ms  0      888 B  56 B  15s     -
1     healthy  185.220.101.169  DE  3088 ms  0      0 B    0 B   15s     -
2     healthy  109.70.100.13    AT  2034 ms  0      0 B    0 B   16s     -
3     healthy  203.55.81.1      FR  2324 ms  0      0 B    0 B   16s     -
4     healthy  204.8.96.168     US  3005 ms  0      0 B    0 B   16s     -
5     healthy  193.218.118.128  UA  3460 ms  0      0 B    0 B   12s     -
6     healthy  171.25.193.132   SE  4768 ms  0      0 B    0 B   15s     -
7     healthy  45.66.35.40      NL  1671 ms  0      0 B    0 B   14s     -
```

«Compatible» significa que un informe de pruebas lo demuestra. En el momento de escribir esto, ninguna plataforma está demostrada para uso diario.
Trata el whole-system mode como **experimental**.

## Cómo funciona

```
 applications ──TCP──▶ TUN device ──▶ userspace TCP stack ──▶ lane (one of 8-22 Tor identities) ──▶ Tor ──▶ exit
      │                                   │
      └──DNS (port 53)─────────────────▶ answered by Cirquora through Tor (the exit resolves names)
```

* El **daemon** se ejecuta sin derechos de administrador. Todo cambio de red (reglas del cortafuegos, TUN, rutas, resolutor)
  lo hace el pequeño **helper** con privilegios `cirquora-netd`, el único proceso que puede. El daemon lo alcanza por
  un socket local (por defecto `/run/cirquora-netd/netd.sock` en Linux, `/var/run/cirquora-netd/netd.sock` en macOS,
  `\\.\pipe\cirquora-netd` en Windows; se puede cambiar con la variable de entorno `CIRQUORA_NETD_SOCKET`).
* **El orden es un invariante**: primero se instalan las reglas de bloqueo, luego el TUN y las rutas, y solo entonces
  fluye el tráfico a través de Tor. La desconexión es la inversa. No hay ningún momento intermedio en el que se permita
  tráfico directo.
* UDP no puede transportarse por Tor y se bloquea (el contador «Blocked UDP» del estado muestra cuánto). IPv6 está
  bloqueado por defecto.
* La salida ve nombres, no direcciones IP: cuando una aplicación resolvió un nombre a través de Cirquora, la conexión se
  hace al **nombre** en la salida.

## Activarlo

1. **Instala el helper una vez** (necesita derechos de administrador; la aplicación lo explica en la primera conexión). Consulta
   [system-mode-install.md](../../system-mode-install.md). Sin él, todo comando de sistema falla con el error
   `helper_missing` y **no se cambia nada**.
2. Inicia el daemon (`cirquora-daemon`, o la aplicación de escritorio que lo incorpora).
3. Conecta:

   ```console
   $ cirquora system connect              # whole-system, 12 lanes (or the saved count), protection ON
   $ cirquora system connect --lanes 16
   $ cirquora system status
   ```

   `connect` regresa cuando las reglas y el TUN están instalados **y medidos**, y luego espera a las lanes. La pantalla Home de la
   aplicación de escritorio hace lo mismo con su gran botón único.
4. Opcional: `auto_connect` (ajuste `system.auto_connect`) restaura el whole-system mode cuando arranca el daemon si
   el whole-system fue el último modo que conectaste.

El modo guardado (`system.mode`) es el último modo que conectaste (el botón de escritorio y `auto_connect` lo reutilizan; el comando IPC `system_connect` sin modo también); `cirquora system connect --mode proxy-pool` inicia en su lugar el
motor y todos los endpoints de proxy configurados (no hace falta el helper).

## Explicación de la IP exposure protection

La protección es un **kill switch** en el cortafuegos del sistema operativo. Mientras el whole-system mode está activo y la
protección está **activada** (el valor predeterminado):

* el único tráfico al que se permite salir directamente de la máquina es el de loopback, el dispositivo TUN, la red local (si
  `lan_exempt`) y las propias conexiones de Cirquora a los relés de Tor;
* cuando Tor no se puede usar (arrancando, caído, todas las lanes muertas) el helper **bloquea también el túnel**. Tus aplicaciones
  se quedan entonces sin red («Blocked»). Eso es la protección funcionando, no un error. Tu dirección IP real no se
  muestra a nadie;
* el estado se **mide** a partir de las reglas reales, nunca se supone. Si las reglas no se pueden instalar o verificar, la conexión
  falla y no declara éxito;
* las reglas viven en el kernel del sistema operativo. **Sobreviven a una caída de la aplicación, del daemon o del helper** y (por
  diseño) a un apagado normal del daemon estando conectado: la máquina permanece bloqueada hasta que vuelvas a conectar, desconectes o
  ejecutes `cirquora system restore`. El daemon lo registra al detenerse y el estado muestra la protección como `blocking`.

Con la protección **desactivada**: los fallos de Tor no bloquean nada; ves una advertencia y, pasado un periodo de gracia, el túnel
se desmonta para que el tráfico directo funcione. **Tu dirección IP real queda entonces expuesta siempre que Tor esté caído.** Desactivarla
siempre requiere una confirmación explícita (`--yes` en la CLI, un cuadro de diálogo en la aplicación), y se rechaza mientras la red está
bloqueada porque Tor no está sano (restaura la red en su lugar).

Los cambios estando conectado se aplican sin interrupción: al activar la protección se arman primero las reglas; al desactivarla se eliminan
mientras el túnel sigue transportando tráfico.

## Lanes

Una **lane** es una identidad de Tor permanente de este modo: sus propios circuitos y, hasta donde Tor lo permite, su propia IP de salida. Eliges
de **8 a 22** lanes (12 por defecto); los valores fuera del rango se rechazan en todas partes (ajustes, IPC, CLI, interfaz). Las conexiones TCP
nuevas se reparten entre las lanes activas (`sticky`: el mismo destino conserva la misma lane; o `round_robin`). Una lane
muerta se sustituye por una identidad nueva con una pausa exponencial. Las lanes se vigilan con sondeos activos; cada dato mostrado
(IP de salida, país, latencia) es medido.

Estado: **Connected** = todas las lanes activas, **Degraded** = algunas activas, **Blocked** = ninguna activa (la protección bloquea).
`cirquora system refresh [lane...]` («New IP») da a las lanes elegidas o a todas una identidad nueva; dos lanes aún pueden acabar con
la misma IP de salida, que se marca como `DUP` (Tor decide las salidas; la unicidad es de mejor esfuerzo).

## Ajustes

`cirquora config get system` / `cirquora config set system.<field> <value>` (o la pantalla Settings). Los perfiles importados
nunca los cambian.

| Campo | Predeterminado | Significado |
|---|---|---|
| `mode` | `proxy_pool` | Último modo elegido |
| `ip_protection` | `true` | El kill switch |
| `lanes` | 12 | 8-22 |
| `dispatch` | `sticky` | `sticky` o `round_robin` |
| `lane_rotation_secs` | ninguno | Sustituye la identidad de cada lane con esta frecuencia (al menos 60) |
| `lan_exempt` | `true` | Los rangos privados esquivan Tor y el bloqueo |
| `ipv6` | `block` | `block` o `route` |
| `udp` | `block` | Solo `block` |
| `exit_countries` | vacío | Lista de países de salida permitidos para cada lane |
| `auto_connect` | `false` | Conectar al arrancar el daemon |

Se aplican **en vivo** estando conectado: `lanes`, `dispatch`, `lane_rotation_secs` (se inicia un pool nuevo y se cambia a él cuando
ya atiende; sin interrupción). Se aplican en la **siguiente conexión**: `ipv6`, `udp`, `lan_exempt`, `exit_countries`. `ip_protection` cambia
mediante `system protection on|off` (se rechazan las ediciones de ajustes que la desactivarían estando conectado).

### Otro uso de red del daemon

Todo lo demás que el daemon hace en la red también pasa por Tor en este modo. La única excepción es la actualización de la base de datos GeoIP
cuando tú mismo configuras `geoip_update_via` como `direct`: se conectaría **directamente** (el helper permite el tráfico propio del daemon) y
mostraría tu IP real al host de GeoIP. Con la protección **activada**, el daemon por tanto **se niega**: `connect` falla con
`direct_egress_feature` (no se instala nada), cambiar el ajuste estando conectado muestra el mismo error en el estado, y la conexión
propia del actualizador se rechaza. Con la protección **desactivada** solo avisa en el registro de actividad en cada conexión y en cada
actualización de ese tipo. Déjalo en el valor predeterminado `tor`.

### Motores de Tor con una lista de relés incompleta (C Tor)

El kill switch permite las conexiones propias de Tor por la identidad del proceso y por una lista de direcciones de relés que anuncia el motor
([relay-allowlist.md](../../relay-allowlist.md)). El motor Arti anuncia cada dirección antes de conectarse a ella (lista exacta). El motor C Tor
no puede: su lista es de mejor esfuerzo. Con la protección activada, una conexión con un motor así se **rechaza** (`relay_list_incomplete`).
`cirquora system connect --accept-incomplete-relay-list` (o `accept_incomplete_relay_list` en el comando IPC
`system_connect`) lo acepta para esa única conexión: **esto debilita el kill switch** (el cortafuegos bloquea las conexiones de Tor a relés que faltan en
la lista, así que la disponibilidad se resiente; donde la plataforma no puede reconocer al motor por su identidad, el permiso es
solo por destino). Nunca se guarda y se registra como advertencia; `auto_connect` nunca lo usa.

## Línea de comandos y API

```console
cirquora system connect [--mode whole-system|proxy-pool] [--lanes N] [--no-protection] [--accept-incomplete-relay-list] [--no-wait] [--yes]
cirquora system disconnect [--restore-network]
cirquora system status [--json]
cirquora system lanes [--json]
cirquora system refresh [<lane-id>...]
cirquora system restore [--dry-run] [--platform linux|macos|windows] [--yes]
cirquora system protection on|off [--yes]
```

Referencia completa: [cli.md](cli.md#cirquora-system). Comandos IPC locales: `system_status`, `system_connect{mode?, accept_incomplete_relay_list?}`,
`system_disconnect{restore_network?}`, `system_restore`, `system_set_protection{enabled, confirmed?}`,
`system_refresh_lanes{ids?}`; eventos (tema `system`): `system` (el `SystemStatus` completo, como máximo 4 por segundo) y
`system_blocked`. Códigos de error: `helper_missing`, `protection_unavailable`, `confirmation_required`, `wrong_state`,
`netd_failed`, `unsupported`, `relay_list_incomplete`, `direct_egress_feature`, más el habitual `invalid_config`. La API HTTP opcional en loopback tiene una ruta de solo lectura,
`GET /v1/system/status` ([api.md](../../api.md)); conectar y el interruptor de la protección deliberadamente no se exponen por HTTP.

### Entrega del TUN y deriva

El helper crea la interfaz TUN (`prepare`); el daemon recibe entonces el dispositivo de paquetes del helper con la petición de netd
`tun_handoff` (unix: el descriptor de archivo viaja como `SCM_RIGHTS` en una conexión dedicada, con el encuadre `Utun` en macOS y
`Raw` en Linux; `HelperFdSource` en `crates/cirquora-daemon/src/system.rs`). En Windows el helper conserva la sesión de Wintun y
ofrece un data pipe autenticado; el daemon lo adopta con `HelperPipeProvider` (`into_pipe`, solo comprobado en compilación, nunca ejecutado en
Windows). Las pruebas en memoria lo sustituyen por un `MemTun`; una prueba del daemon también maneja el cliente real sobre un socket unix real contra
el servidor del helper (backend mock).

El descriptor se solicita de nuevo siempre que el helper informa de un TUN recreado: el controlador ejecuta el `reconcile` del helper
periódicamente (`Timing::reconcile_interval`, 30 s), tras despertar de la suspensión (salto del reloj de pared) y con
`Manager::system_network_changed()` (para un observador de red de la plataforma, como el shell de escritorio), repara rutas, DNS y el kill
switch, y tras `tun_recreated` detiene la pila y toma un descriptor nuevo. Además, el helper ejecuta su propio
bucle (`reconcile_secs` en `netd.json`, escrito por los instaladores como 10 s, con `engine_uids` fijando la cuenta del motor). En macOS
el daemon llama `utun9` al dispositivo en su plan (el kernel nombra los dispositivos utun; el helper rechaza un `utun` a secas). Un interruptor de protección
en tiempo de ejecución lo recuerda el helper, de modo que una reparación posterior también funciona con la protección desactivada.

## Límites: lo que no protege

Versión corta; la lista completa está en [system-mode-threat-model.md](../../system-mode-threat-model.md#9-honest-limits-what-whole-system-mode-does-not-do).

* **No es Tor Browser.** Las aplicaciones conservan sus huellas digitales (user agent, fuentes, canvas, TLS, zona horaria, idioma).
  WebRTC aún puede revelar a una página las direcciones de las interfaces locales. Las cuentas con sesión iniciada y las cookies te identifican sea cual sea la IP.
* **Los relés de salida ven los destinos y el tráfico sin cifrar.** Usa HTTPS u otro cifrado de extremo a extremo.
* **La correlación de tráfico** por parte de un adversario que observe ambos extremos no está defendida; más lanes no lo cambian.
* **UDP no funciona** (QUIC/HTTP3, VoIP, juegos, NTP fuera de la LAN) e **IPv6 está bloqueado** por defecto. Los servicios que bloquean las salidas de Tor
  te bloquean a ti.
* **No protegido:** máquinas virtuales en modo puente, otros dispositivos (teléfonos que usan este equipo como punto de acceso, el router) y todo
  lo que no use la ruta de paquetes de este equipo. Un administrador local o un proceso que se ejecute con la cuenta del motor
  puede saltarse la protección.
* Tu proveedor puede ver que usas Tor (los bridges ayudan pero no lo ocultan del todo).

## Solución de problemas

| Síntoma | Causa y acción |
|---|---|
| `helper_missing` / código de salida 11 | El helper de red no está instalado o no está en ejecución, o la ruta del socket es distinta. Instálalo ([system-mode-install.md](../../system-mode-install.md)) o define `CIRQUORA_NETD_SOCKET`. No se cambió nada. |
| `relay_list_incomplete` | El motor (C Tor) no puede enumerar todos los relés con los que se conecta y la protección está activada. Usa el motor Arti, o acepta el permiso más débil para una conexión con `--accept-incomplete-relay-list`. |
| `direct_egress_feature` | Un ajuste enviaría el tráfico propio del daemon fuera de Tor (`geoip_update_via=direct`). Vuelve a ponerlo en `tor`, o desactiva la protección. No se cambió nada. |
| `protection_unavailable` / código 12 | El helper no puede instalar ni verificar el kill switch aquí (permisos, falta `nft`/`pfctl`, plataforma no admitida). La conexión se rechaza a propósito; el mensaje indica la causa. |
| Error `tun: ...` al conectar | No se pudo recibir el dispositivo TUN del helper (falló la entrega del descriptor). La red permanece bloqueada cuando la protección está activada; ejecuta `cirquora system restore` o arregla el helper y vuelve a conectar. |
| Estado `BLOCKED`, las aplicaciones no tienen red | Tor no se puede usar (ninguna lane activa). Esto es la protección. Espera a la recuperación (unos segundos de Tor estable), prueba `cirquora system refresh`, revisa `cirquora logs --component system`. Un cambio de red (un Wi-Fi nuevo) puede tardar un momento. |
| El estado se queda en `connecting (0/N lanes up)` | El cliente de Tor está haciendo el bootstrap o no tiene red. Las redes bloqueadas pueden necesitar bridges (este modo todavía no los cubre). |
| `wrong_state` / código 13 | El comando no encaja con el estado (connect estando conectado, refresh estando desconectado, cambiar la protección mientras está cambiando). |
| No se puede detener el cliente de Tor | `engine stop` se rechaza mientras el whole-system mode está conectado: primero `cirquora system disconnect`. |
| Sin internet tras detener el daemon | Por diseño: con la protección activada, un apagado normal deja el kill switch en su sitio. Inicia el daemon y conecta, o `cirquora system restore`. |
| Impresora o NAS de la LAN inalcanzable | `system.lan_exempt` está desactivado, o el dispositivo está fuera de los rangos privados. |
| Hay una VPN en ejecución | No combines dos productos de túnel; consulta V8 del modelo de amenazas. |

Registros: `cirquora logs --component system`; con el daemon en primer plano define `RUST_LOG=debug`.

## Recuperación: cómo volver a tener red

En orden de preferencia:

1. `cirquora system disconnect` (la forma normal; orden inverso, seguro).
2. `cirquora system restore` (emergencia): elimina todas las reglas, rutas, dispositivos TUN y sobrescrituras de DNS de Cirquora. Se puede ejecutar
   en cualquier momento, repetidamente. **Después, tu IP real queda expuesta a todas las aplicaciones.** Pide confirmación (`--yes` para omitirla).
   Funciona **sin el daemon**: cuando el daemon no responde, el comando ejecuta directamente el mismo código que la herramienta independiente
   `cirquora-restore` y lo indica (entonces necesita derechos de administrador). `--dry-run` imprime lo que se eliminaría y
   no cambia nada, sin contactar con nada (`--platform` muestra los comandos de otra plataforma).
3. El binario independiente `cirquora-restore` (sin daemon, sin necesidad del estado del helper; consulta [system-mode-install.md](../../system-mode-install.md#5-the-emergency-binary-cirquora-restore)).
4. La aplicación de escritorio: el botón **Restore network** en el banner de bloqueo y el menú de la bandeja.
5. Último recurso, si la máquina no puede iniciar la herramienta en absoluto: las notas de modo seguro de `RESTORE.txt` que se distribuyen con el
   binario de restauración.

Desinstalar la aplicación y el helper también elimina todas las reglas, rutas y controladores.
