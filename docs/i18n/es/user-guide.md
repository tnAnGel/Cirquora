> Traducido del original en inglés; si hay diferencias, prevalece la versión en inglés.

# Guía de usuario

Esta guía recorre la aplicación de escritorio pantalla por pantalla y explica las ideas que hay detrás de un pool de proxies con IP de salida distintas, y el whole-system mode experimental. Las mismas operaciones existen en la [CLI](cli.md). Las capturas de pantalla se toman contra el backend de desarrollo de la interfaz (datos simulados y un helper simulado) y así se indica.

## Contenido

- [Conceptos en un minuto](#conceptos-en-un-minuto)
- [Disposición, atajos, paleta de comandos](#disposición-atajos-paleta-de-comandos)
- [Home](#home)
- [Lanes](#lanes)
- [Overview](#overview)
- [Proxies](#proxies)
- [Crear un pool](#crear-un-pool)
- [IP de salida únicas y rotación](#ip-de-salida-únicas-y-rotación)
- [Grupos](#grupos)
- [Ubicaciones y perfiles geo](#ubicaciones-y-perfiles-geo)
- [Statistics](#statistics)
- [Activity](#activity)
- [Settings](#settings)
- [Whole-system mode, protección y restauración](#whole-system-mode-protección-y-restauración)
- [Exportar el pool](#exportar-el-pool)
- [Modos de ejecución: escritorio y segundo plano](#modos-de-ejecución-escritorio-y-segundo-plano)

## Conceptos en un minuto

| Término | Significado |
|---|---|
| **Endpoint de proxy** (proxy endpoint) | Un listener local (`127.0.0.1:PORT`, SOCKS5 o HTTP CONNECT) al que se conecta tu software. La interfaz lo llama «proxy». |
| **Cliente de Tor / motor** (Tor client / engine) | Una instancia de una implementación de Tor (Arti o C Tor) compartida por todos los endpoints. La inicias y detienes en **Overview**. |
| **Circuito** (circuit) | Un camino a través de tres relés de Tor, construido por el motor. No se muestra por endpoint. |
| **Flujo** (stream) | Una conexión TCP proxificada, transportada sobre un circuito. |
| **Relé de salida** (exit relay) | El último relé de un circuito; es el que se conecta al destino. |
| **IP de salida** (exit IP) | La dirección que ve el destino. Cirquora la mide con un pequeño sondeo; es una observación, no una promesa. |
| **Clave de aislamiento** (isolation key) | Valor por endpoint; los flujos con claves distintas nunca comparten circuito. «New IP» le da al endpoint una clave nueva. |

Un endpoint solo puede atender tráfico cuando el motor está **Ready**. Estados del endpoint: Stopped, Starting, Bootstrapping, Ready, Healthy, Degraded, Recovering, Failed, Stopping. «En servicio» significa Ready, Healthy o Degraded.

## Disposición, atajos, paleta de comandos

Una barra lateral con nueve pantallas (Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings), una barra de estado (estado del motor, endpoints en ejecución/total, problemas, conexiones, rendimiento) y una barra de título con la paleta de comandos, la lista de atajos y los selectores de tema e idioma. Una etiqueta amarilla «Dev backend» en la barra de título indica que la interfaz funciona con datos simulados.

| Atajo (Cmd en macOS, Ctrl en el resto) | Acción |
|---|---|
| `Mod+1` ... `Mod+9` | Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings |
| `Mod+K` | Paleta de comandos (navegar, iniciar/detener todo, New IP, exportar pool, tema, idioma, acciones del motor) |
| `?` | Lista de atajos |
| `Mod+N` | New proxy |
| `Mod+B` | Contraer o expandir la barra lateral |

La interfaz está disponible en inglés y ruso (el idioma sigue al del sistema operativo en el primer arranque; cámbialo en Settings -> General o en la barra de título). Tema: del sistema, claro u oscuro.

## Home

<img src="../../assets/screenshot-home.png" alt="Home" width="720">

*Captura del backend de desarrollo: datos simulados y un helper simulado.*

La primera pantalla. Responde a una sola pregunta: «¿mi tráfico pasa por Tor y cómo lo activo o desactivo?».

- **Qué conectar.** Dos tarjetas: **Whole system** (todo el tráfico TCP de este equipo pasa por Tor, el DNS se resuelve a través de Tor, UDP e IPv6 se bloquean; necesita el helper con privilegios) y **Proxy pool** (inicia tus endpoints de proxy locales; solo los programas que apuntas a un proxy usan Tor, nada más cambia). La elección se guarda y la reutilizan el botón, la bandeja y `auto_connect`. Queda bloqueada mientras estás conectado: desconecta para cambiarla.
- **El botón.** Un gran botón **Connect** / **Disconnect** con el estado debajo: Disconnected, Connecting (con las lanes que ya están activas), Connected, Degraded (algunas lanes caídas), Blocked (véase más abajo), Failed. **Options** abre Settings -> Whole-system mode (lanes, protección y los demás [ajustes](configuration.md#ajustes-del-whole-system-mode)); **Refresh circuits** da a los circuitos una identidad nueva (disponible mientras estás conectado).
- **Tres tarjetas.** Proxies en ejecución (o lanes activas), países de salida, latencia mediana. Todos los valores son medidos.
- **IP exposure protection.** Un interruptor (On por defecto) con una explicación. **Off** pide confirmación e indica lo que expone. Se aplica solo al whole-system mode; el modo de pool de proxies nunca cambia tu red.
- **Primer Connect sin el helper.** Un cuadro de diálogo explica que hay que instalar un pequeño helper con privilegios, pide al sistema operativo derechos de administrador («Install helper and connect») y no hace nada hasta que aceptas. Consulta la [instalación del helper](../../system-mode-install.md). Con un backend de desarrollo esto está simulado.
- **Banner Blocked.** Cuando la red está bloqueada (protección activada y Tor inutilizable, o reglas que dejó una caída), el banner lo indica, con **Retry** y **Restore network**. Consulta la [recuperación](#recuperación-cómo-volver-a-tener-red).

Cerrar la ventana nunca desconecta el whole-system mode. Salir mientras la protección está armada se rechaza una vez con una advertencia, porque el kill switch permanece en el sistema hasta que desconectas o restauras.

## Lanes

<img src="../../assets/screenshot-lanes.png" alt="Lanes" width="720">

*Captura del backend de desarrollo: lanes simuladas.*

La pantalla **Lanes** muestra el whole-system mode por dentro. Una **lane** es una identidad de Tor permanente de este modo: sus propios circuitos y, hasta donde Tor lo permite, su propia IP de salida. Las conexiones TCP nuevas se reparten entre las lanes activas (**sticky**: el mismo destino conserva su lane, o **round robin**). Cinco tarjetas: lanes activas sobre el total, países de salida, latencia mediana, paquetes UDP bloqueados (Tor no puede transportar UDP) y el estado de la protección leído de las reglas del cortafuegos. La tabla tiene una fila por lane: estado (Healthy, Starting, Recovering, Failed, Stopped), IP de salida, país, latencia, flujos activos, bytes de entrada y salida, cuándo tuvo éxito el último sondeo, cuánto tiempo se ha mantenido la IP de salida, el último error y un botón **New IP** para esa lane. Filtros: All, Live, Starting, Failed, Stopped y una búsqueda por número de lane, IP o país. **Refresh all** (y el **New IP** de cada lane) da a las lanes una identidad nueva; **las conexiones de una lane renovada se cierran** y deben volver a conectarse, y la aplicación pregunta antes de reemplazar todas las lanes. Una lane que comparte su IP de salida con otra lane activa se marca como duplicada: Tor elige las salidas, así que la unicidad es de mejor esfuerzo también aquí. La pantalla está vacía (con una indicación) mientras el whole-system mode no está conectado. Los mismos datos están en `cirquora system lanes`.

## Overview

<img src="../../assets/screenshot-overview.png" alt="Overview" width="720">

*Captura del backend de desarrollo con datos de ejemplo.*

Cinco paneles: estado del motor (con porcentaje de bootstrap), endpoints en ejecución sobre el total, endpoints con problemas, conexiones activas y rendimiento (descarga y subida). Debajo: **Start engine / Stop engine** y **Refresh circuits** (circuitos nuevos para las conexiones nuevas; las conexiones existentes siguen funcionando), un breve gráfico de tráfico, la salud de los grupos y los últimos eventos importantes con un enlace a Activity.

Detener el motor detiene antes todos los endpoints.

## Proxies

<img src="../../assets/screenshot-proxies.png" alt="Proxies con inspector" width="720">

*Captura del backend de desarrollo con datos de ejemplo.*

La tabla principal (virtualizada, de modo que sigue siendo fluida con pools grandes). Columnas: estado, nombre, grupo, país, endpoint local, IP de salida, latencia, tiempo en marcha, acciones de fila; el menú **Columns** añade protocolo, conexiones, tráfico y última comprobación. Una insignia **dup** junto a la IP de salida significa que otro endpoint en servicio tiene actualmente la misma IP de salida (medido); una marca de verificación significa que es única.

- **Search** busca por nombre, puerto o IP. Filtros: estado (all / running / problems / stopped), país, grupo.
- **Acciones de fila**: iniciar o detener, **New IP** y un menú (reiniciar, editar, copiar endpoint, copiar IP de salida, eliminar).
- **Selecciona** filas con las casillas o con la barra espaciadora; el menú **Actions** actúa sobre la selección: iniciar, detener, reiniciar, **New IP for selected**, eliminar, **Export selected as list**; y sobre todo el pool: **Start all**, **Stop all**, **New IP for all running**, **Export pool as list**.
- **Inspector** (clic en una fila): detalles de conexión, latencia, tiempo en marcha, conexiones activas, tráfico, país e IP de salida, si la IP de salida es única, cuándo cambió por última vez, la política geo (propia o heredada), protocolo, grupo, enlace, inicio automático, ajustes de salida única y de rotación, eventos recientes de este endpoint y Stop / Restart / New IP / Edit / Delete.
- Teclado: flechas para moverse, barra espaciadora para seleccionar, Enter para editar.

Campos del cuadro de edición: nombre, protocolo, puerto local (con **Suggest free port**), grupo, dirección de escucha, países de salida (permitidos, excluidos, estricto), iniciar automáticamente, IP de salida única, rotación de IP y **Allow external access** (consulta [Modelo de seguridad](security.md); requiere credenciales y una confirmación explícita).

## Crear un pool

**Uno a uno.** Proxies -> **New proxy** (`Mod+N`; la parte principal del botón dividido crea un proxy, la flecha abre **New proxy...** y **New group of proxies...**). Usa **Suggest free port** cada vez; los puertos van de 1024 a 65535 y deben ser únicos.

**Un grupo entero a la vez.** Usa la flecha junto a **New proxy** (o la paleta de comandos) -> **New group of proxies...**, o cambia el cuadro de diálogo a **Multiple**. Elige cuántos (1-200, dentro del límite de endpoints), un prefijo de nombre, el primer puerto (los puertos se asignan en orden, saltando los ocupados), el protocolo, los ajustes de salida y de rotación y, opcionalmente, un grupo (ninguno, existente o nuevo). Los endpoints creados en lote siempre se crean en `127.0.0.1` (usa un proxy individual para el acceso externo). La creación se hace uno a uno, con progreso, y se puede detener; si algo falla se te dice cuántos se crearon y por qué, y puedes conservarlos o **Delete the created ones**.

**Muchos a la vez desde un archivo.** Escribe un [perfil](configuration.md#perfiles) con N endpoints e impórtalo: Settings -> Advanced -> **Import...**, o `cirquora config import pool.json`. Un generador para 20 puertos consecutivos:

```sh
python3 - > pool.json <<'EOF'
import json
print(json.dumps({"schema_version": 1, "proxies": [
    {"id": f"p{i}", "name": f"pool-{i}", "listen_ip": "127.0.0.1",
     "listen_port": 10800 + i, "protocol": "socks5", "auto_start": True}
    for i in range(1, 21)]}))
EOF
cirquora config import pool.json --dry-run && cirquora config import pool.json && cirquora start --all
```

Las importaciones se validan primero y no cambian nada si hay un error. Los archivos importados nunca cambian ajustes relevantes para la seguridad (motor, API, límites, modo de ejecución); las entradas que se enlazan fuera de loopback o que arrancan automáticamente generan advertencias.

Después, **Start all** (menú Actions) o `cirquora start --all`. Los endpoints pasan a Healthy cuando su sondeo de salida tiene éxito. Con **IP de salida únicas** activadas (el valor predeterminado), el pool converge a IP de salida distintas en los siguientes segundos o hasta cerca de un minuto; un pool de 20 tardó hasta 73 s en la prueba en vivo ([mediciones](../../arti-backend-notes.md)).

Dimensionamiento práctico: cada endpoint es una carga real de circuitos sobre la red Tor. Empieza con lo que necesites, no con 1000. Si necesitas más endpoints que salidas disponibles según tu política de países, la unicidad no puede mantenerse (véase abajo).

## IP de salida únicas y rotación

**IP de salida única** (por endpoint, activada por defecto; el valor predeterminado para endpoints nuevos está en Settings -> Network). Cuando está activada, Cirquora mide la IP de salida del endpoint y, si otro endpoint en servicio la comparte, le da a este endpoint una nueva clave de aislamiento y vuelve a sondear (hasta 8 intentos). Si no puede conseguir una IP única, el endpoint sigue activo pero pasa a **Degraded** con el mensaje «could not obtain a unique exit IP (pool larger than available exits for policy?)».

Esto es de **mejor esfuerzo**. Tor no garantiza salidas distintas; consulta los límites en el [README](README.md#cómo-funciona-la-unicidad-y-sus-límites).

**New IP.** Disponible en una fila, en el inspector, en las acciones masivas, en la paleta de comandos, en la CLI (`cirquora rotate <name|id>|--group|--all`) y en la API HTTP. Le da al endpoint una identidad nueva, sondea la salida y, si la salida única está activada, repite hasta que la nueva IP difiera de la de todos los demás endpoints en servicio (y de la anterior, en la medida de lo posible). Espera hasta aproximadamente un minuto; los endpoints que no han convergido se informan como *pending* y continúan en segundo plano. Solo cambian los endpoints elegidos; los demás conservan sus circuitos. Las conexiones existentes a través del endpoint rotado continúan por el circuito anterior; las conexiones **nuevas** usan el nuevo.

**Política de rotación de IP** (de endpoint, o predeterminada de grupo):

| Modo | Comportamiento |
|---|---|
| Bajo demanda (predeterminado) | Cambia solo cuando pulsas New IP (o cuando Tor reemplaza por sí mismo un circuito caducado). |
| Cada N segundos | New IP automático con un temporizador. Mínimo 30 s, máximo una semana. |
| Sticky | Conserva la IP actual el mayor tiempo posible: Cirquora nunca la rota por su cuenta y nunca cede en un conflicto de unicidad. Tor aún puede reemplazar un circuito caducado. Un endpoint sticky tampoco puede tener un intervalo. |

## Grupos

Un grupo comparte valores predeterminados entre endpoints: **política geo**, **ajustes de recuperación**, **política de rotación** y un valor sugerido de *salida única* que se usa para rellenar previamente los endpoints nuevos. El ajuste propio de un endpoint prevalece sobre el del grupo (la interfaz marca las excepciones). Cada grupo muestra cuántos de sus endpoints están en ejecución o tienen problemas, con **Start all** y **Stop all** para el grupo. Puedes añadir endpoints existentes a un grupo, moverlos o quitarlos, y renombrar o eliminar el grupo; eliminar un grupo desagrupa sus endpoints (conservan sus propios ajustes y siguen en ejecución, pero pierden los valores predeterminados del grupo).

Ajustes de recuperación: recuperación automática activada o desactivada, máximo de intentos (1-100), retroceso inicial (al menos 100 ms), retroceso máximo (al menos el inicial). Tras el máximo de intentos el endpoint queda **Failed** (disyuntor de circuito) hasta que lo reinicies.

## Ubicaciones y perfiles geo

**Locations** lista los países de salida con cuántos relés de salida informa actualmente el motor y cuántos de tus endpoints salen por allí. La disponibilidad proviene del motor; no se adivina nada. Si el motor no está listo, la pantalla indica que la disponibilidad es desconocida.

Una **política geo** tiene una lista de permitidos, una lista de excluidos y una marca **strict**:

- Una lista de permitidos vacía = cualquier país (salvo los excluidos).
- **Strict**: si ninguna salida cumple, el endpoint falla (código de error `no_exit_for_policy`, código de salida de la CLI 8) en lugar de relajar la política. Nunca retrocede en silencio.
- No estricto: el motor puede usar otra salida y registra una advertencia.

Un **perfil geo** es una política guardada con nombre. Créalo desde cero o a partir de países seleccionados, y luego **Apply** a endpoints seleccionados o como valor predeterminado de un grupo (copia la política; las ediciones posteriores del perfil no cambian los endpoints que ya lo usan).

Aquí importan las diferencias entre backends: Arti admite un país por flujo (varios países permitidos se emulan eligiendo uno, de modo que un endpoint se mantiene en un solo país) y emula las listas de excluidos; C Tor admite listas de permitidos y de excluidos de forma nativa. Consulta el [README](README.md#arti-frente-a-c-tor).

**Consejo.** Con una política estricta de un solo país, el número de IP de salida distintas está limitado por las salidas disponibles en ese país. Una prueba en vivo con 10 endpoints en `DE` estricto convergió a 10 IP únicas (`DE` estricto, una ejecución). Un pool mayor que el número de salidas del país elegido no puede ser único; los endpoints sobrantes quedan degradados.

## Statistics

<img src="../../assets/screenshot-stats.png" alt="Statistics" width="720">

*Captura del backend de desarrollo: datos de ejemplo, etiquetados como «Demo data» en la aplicación.*

Un registro local y medido de cómo has usado Tor (detalles y reglas exactas: [statistics.md](statistics.md)). Nada sale de tu equipo, y nunca se registran destinos ni direcciones de clientes.

- **Rango:** 24 hours, 7 days, 30 days, Year, All time.
- **Tarjetas** (algunas con una pequeña tendencia): tráfico de entrada y salida, IP de salida encontradas (distintas, medidas por sondeos) con los relés y relés de salida del consenso actual cuando el motor puede saberlo, países, redes (ASN), conexiones, cambios de identidad (cada vez que un endpoint o una lane obtuvo una salida nueva), tiempo en marcha del cliente de Tor, éxito de los sondeos, IP de salida activas.
- **Gráficos** (SVG, con detalles al pasar el cursor y una alternativa **View as table** para cada gráfico): tráfico a lo largo del tiempo (intervalos de hora, día o semana), tráfico por país de salida y por red (ASN), principales IP de salida, tráfico por endpoint y lane, la distribución de latencia de los sondeos, unicidad de IP (cambios de identidad que acabaron siendo únicos frente a un duplicado que quedó), un mapa de calor de actividad por día de la semana y hora en tu hora local, e IP de salida por periodo.
- **Tabla de IP de salida** (todas las IP de salida desde que empezó la recopilación): ordena por tráfico, veces usada, tiempo mantenida o última vez vista; busca por prefijo de IP, país, ASN u organización; copia una IP; exporta como JSON o CSV.
- **Ajustes y borrado** son un bloque al final de la pantalla Statistics: recopilar estadísticas activado o desactivado, retención en días (de 7 a 3650), **Clear statistics**.

El tráfico por IP de salida es aproximado: Tor no dice qué salida usó cada conexión, así que los bytes de un endpoint se atribuyen a la IP de salida que tenía en su último sondeo correcto. Los totales son exactos. Los mismos datos: `cirquora stats`, `cirquora stats exits`, `cirquora stats export`.

## Activity

Un registro de eventos de Cirquora en vivo y acotado (motor, proxy, salud, rotación, almacenamiento): nivel, componente, mensaje. Búsqueda, filtro por nivel (all, info y superior, advertencias y errores, solo errores), filtro por componente, pausar y reanudar, ir al último, copiar un evento. **Export diagnostics** genera un paquete sin secretos (estado del motor, ajustes, eventos recientes) para informes de errores; léelo antes de compartirlo. El registro nunca contiene tu tráfico, destinos ni contraseñas. El número de filas conservadas es `limits.log_retention_rows`.

## Settings

Diez secciones. Cada campo está documentado en la [referencia de configuración](configuration.md).

| Sección | Contenido |
|---|---|
| General | Idioma, modo de ejecución, iniciar minimizado, notificaciones, cerrar a la bandeja (desactivado por defecto; lo guarda la aplicación, no la base de datos de ajustes), detener el servicio en segundo plano |
| Appearance | Tema, barra lateral contraída (se aplican de inmediato) |
| Network | País de salida predeterminado, IP de salida únicas por defecto, DNS a través de Tor (consulta la advertencia más abajo), información de enlace local, **GeoIP database** (estado, Check now, actualización automática, ruta de descarga, ASN y City) |
| Whole-system mode | Lanes (8-22), reparto, rotación de lanes, IP exposure protection, exención de la LAN, IPv6, países de salida, auto-connect y **Restore network** ([referencia de ajustes](configuration.md#ajustes-del-whole-system-mode)) |
| Tor Engine | Arti, Tor (C) o Mock, estado del motor, qué admite el motor elegido |
| Health Monitoring | Intervalo de comprobación, reconexión automática |
| Privacy & Security | Telemetría (desactivada de forma permanente), secretos, el modelo de seguridad y sus límites |
| Integrations | API HTTP local opcional: activada/desactivada y puerto |
| Advanced | Límites de recursos, exportación de perfil (JSON o TOML) e importación |
| About | Versión, **Updates** (check now, comprobación automática, canal Stable o Beta; inactivo hasta la primera versión firmada, consulta [configuración](configuration.md#actualizaciones-aplicación-de-escritorio)), licencia, uso responsable, aviso de que no es oficial, atribución de GeoLite2 |

Los cambios en la mayoría de las secciones se preparan antes de aplicarse: usa **Save changes**, **Discard changes** o **Reset to defaults** en el pie. Appearance y el idioma se aplican al instante.

### Base de datos GeoIP

El país, la red y (opcionalmente) la ciudad de cada IP de salida proceden de bases de datos MaxMind GeoLite2 almacenadas en tu equipo; no se consulta nada en línea. **No tienes que hacer nada:** en el primer arranque la aplicación descarga la base de datos (la barra de estado muestra «Downloading GeoIP database…» y Locations dice lo mismo), después busca una más reciente en cada inicio y una vez al día, la instala en segundo plano y te lo avisa una sola vez con un pequeño aviso («GeoIP database updated automatically», más una notificación del sistema si las notificaciones están activadas). Settings -> Network -> GeoIP database muestra la fecha de compilación, la última comprobación y un botón **Check now**. Por defecto la descarga pasa por Tor, de modo que GitHub nunca ve tu dirección IP; **Direct** es una activación explícita que sí se la muestra (la pantalla te lo advierte). Si una descarga falla, la aplicación lo indica con el motivo, conserva la base de datos anterior y reintenta por sí sola; entretanto los países de salida provienen del motor Tor. Los datos GeoIP son estadísticos y pueden ser incorrectos, sobre todo en las ciudades.

## Whole-system mode, protección y restauración

El whole-system mode (experimental) envía **todo el tráfico TCP de este equipo** a través de Tor sin configurar nada por programa. Guía completa: [system-mode.md](system-mode.md). Lo esencial:

1. **Instala el helper una vez.** Todo lo que cambia la red (reglas del cortafuegos, dispositivo TUN, rutas, resolutor) lo hace el pequeño helper con privilegios `cirquora-netd`; la aplicación y el daemon se ejecutan sin derechos de administrador. El primer Connect en **Home** ofrece instalarlo. Sin él, Connect falla con `helper_missing` y no se cambia nada. Los paquetes del helper todavía no forman parte de ninguna versión, consulta [system-mode-install.md](../../system-mode-install.md).
2. **Connect** en **Home** (elige *Whole system*), o `cirquora system connect`. Primero se instalan y se miden las reglas, luego arranca el túnel y después la aplicación espera a las lanes. Estados: *connected* (todas las lanes activas), *degraded* (algunas), *blocked* (ninguna; la protección corta la red).
3. **IP exposure protection** (activada por defecto) es un kill switch en el cortafuegos del sistema operativo. Si Tor deja de funcionar, tus aplicaciones se quedan **sin red** en lugar de usar en silencio tu conexión real. Eso es la protección funcionando, no un error. Las reglas viven en el kernel: sobreviven a una caída de la aplicación, del daemon o del helper, y un apagado normal del daemon estando conectado deja la máquina bloqueada hasta que vuelvas a conectar, desconectes o restaures. Con la protección **desactivada**, un fallo de Tor expone tu dirección IP real; la aplicación pide confirmación cada vez.
4. **Lo que sigue sin funcionar.** UDP (QUIC, VoIP, juegos, NTP fuera de la LAN) está bloqueado; IPv6 está bloqueado por defecto; los servicios que bloquean las salidas de Tor te bloquean a ti; las aplicaciones conservan sus huellas digitales y las cuentas con sesión iniciada te identifican sea cual sea la IP; otros dispositivos y las máquinas virtuales en modo puente no quedan cubiertos. Consulta [los límites](system-mode.md#límites-lo-que-no-protege).
5. **Plataformas.** Verificado ejecutándolo solo en un laboratorio de contenedores Linux. Los backends de macOS y Windows existen pero **nunca se han ejecutado en un sistema real**; no confíes en ellos.
6. **C Tor.** Con la protección activada, una conexión con el motor C Tor se rechaza (`relay_list_incomplete`) porque no puede enumerar todos los relés con los que se conecta; usa Arti, o acepta un permiso de cortafuegos más débil para una conexión desde la línea de comandos ([por qué](../../relay-allowlist.md)).

### Recuperación: cómo volver a tener red

En orden de preferencia:

1. **Disconnect** en Home (orden inverso, seguro).
2. **Restore network**: el botón del banner Blocked en Home, en Settings -> Whole-system mode y en el menú de la bandeja, o `cirquora system restore`. Elimina todas las reglas, rutas, dispositivos TUN y sobrescrituras de DNS que instaló Cirquora, pide confirmación, se puede repetir sin riesgo y **funciona sin el daemon** (entonces el comando ejecuta él mismo el código independiente de `cirquora-restore` y necesita derechos de administrador). Después, tu IP real queda expuesta a todas las aplicaciones. `cirquora system restore --dry-run` imprime lo que se eliminaría y no cambia nada.
3. La herramienta independiente `cirquora-restore`, y las notas de modo seguro `RESTORE.txt` que se distribuyen con ella ([system-mode-install.md](../../system-mode-install.md#5-the-emergency-binary-cirquora-restore)).

Desinstalar la aplicación y el helper también elimina las reglas, las rutas y los controladores. Síntomas y soluciones: [solución de problemas](troubleshooting.md#whole-system-mode).

## Exportar el pool

Proxies -> Actions -> **Export pool as list...** (o la paleta de comandos, o **Export selected as list...**). Elige **URL** (`socks5://127.0.0.1:10801`; los endpoints HTTP CONNECT aparecen como `http://127.0.0.1:10803`), **host:port** (`127.0.0.1:10801`) o **For apps**, y luego copia o usa **Save as file**. Las líneas se ordenan por puerto. **For apps** muestra fragmentos listos para copiar para curl, Python requests, Node.js, Firefox, Chrome / Edge y proxychains, construidos a partir del endpoint con el puerto más bajo (cambia el puerto para usar otro). Los endpoints que requieren nombre de usuario y contraseña aparecen sin credenciales; el cuadro de diálogo te indica cuántos, y el fragmento lleva un marcador `USER:PASS`. Las recetas para usar la lista están en [using-with-other-software.md](using-with-other-software.md).

## Modos de ejecución: escritorio y segundo plano

| Modo | Dónde se ejecuta el manager | Al cerrar la ventana |
|---|---|---|
| Desktop | Dentro de la aplicación | Los endpoints se detienen |
| Background | Un `cirquora-daemon` iniciado por la aplicación | Los endpoints siguen en ejecución; Settings -> General tiene **Stop background service** |

El uso sin interfaz es el daemon y la CLI sin la aplicación. El cambio de modo de ejecución se aplica la próxima vez que se inicie la aplicación. **Close to tray** oculta la ventana en lugar de salir; en Linux/GNOME puede que la bandeja no sea visible, consulta la [solución de problemas](troubleshooting.md#la-ventana-desaparece-y-no-puedo-recuperarla-linux-gnome).
