> Traducido del original en inglés; si hay diferencias, prevalece la versión en inglés.

# Preguntas frecuentes

Respuestas breves con un enlace a la página que tiene el detalle. Para síntomas y soluciones consulta la [solución de problemas](troubleshooting.md). Cirquora está en pre-alfa y verificado solo en macOS.

## Contenido

- [Qué es](#qué-es)
- [IP de salida y rotación](#ip-de-salida-y-rotación)
- [Pools y límites](#pools-y-límites)
- [Backends: Arti y C Tor](#backends-arti-y-c-tor)
- [Seguridad y privacidad](#seguridad-y-privacidad)
- [Whole-system mode y estadísticas](#whole-system-mode-y-estadísticas)
- [Uso](#uso)
- [Plataformas y actualizaciones](#plataformas-y-actualizaciones)

## Qué es

**¿Qué hace Cirquora?** Ejecuta un pool de endpoints de proxy locales (SOCKS5 o HTTP CONNECT en `127.0.0.1:PORT`) que envían el tráfico a través de Tor, intenta dar a cada endpoint una IP de salida distinta y te permite obtener una IP nueva para un endpoint con un clic o un comando. Consulta el [README](README.md).

**¿Es una VPN?** En el modo de pool de proxies, que es el predeterminado, no: solo los programas que apuntas a un endpoint usan Tor, no se toca nada más y no hay kill switch. El **whole-system mode** experimental sí envía todo el tráfico TCP del equipo a través de Tor con un kill switch, pero solo está verificado en un laboratorio de contenedores Linux, nunca en macOS ni en Windows, y no es Tor Browser ([system-mode.md](system-mode.md), [modelo de seguridad](security.md)).

**¿Es Tor Browser?** No. No tiene resistencia a la huella digital del navegador; es un pool de proxies para programas. Consulta [usar con otro software](using-with-other-software.md).

**¿Es un producto oficial del Tor Project?** No. «Tor» es una marca registrada del Tor Project, Inc.

## IP de salida y rotación

**¿Se garantiza que las IP de salida sean únicas?** No. Tor no garantiza salidas distintas. Con **unique exit** activado (el valor predeterminado), Cirquora mide la IP de salida de cada endpoint y, si otro endpoint en servicio la comparte, rota ese endpoint (hasta 8 intentos). Si no lo consigue, el endpoint se marca como **Degraded** y lo indica. Consulta la [guía de usuario](user-guide.md#ip-de-salida-únicas-y-rotación).

**¿Cómo obtengo una IP nueva?** **New IP** en una fila, en el inspector, en el menú Actions masivo o en la paleta de comandos; `cirquora rotate <name|id>`, `--group <g>` o `--all`; `POST /v1/proxies/{id}/rotate` en la [API HTTP](../../api.md). Solo cambian los endpoints elegidos. Las conexiones existentes conservan su circuito anterior; las conexiones nuevas usan el nuevo.

**¿Puede un endpoint rotar por sí solo?** Sí: define un intervalo de **IP rotation** (de 30 s a una semana) en el endpoint o en su grupo. Los endpoints **sticky** nunca rotan por sí mismos y nunca ceden en un conflicto de unicidad.

**La IP que ve mi programa difiere de la que muestra Cirquora.** La IP mostrada es el resultado del propio sondeo de Cirquora con la clave de aislamiento del endpoint; Tor puede usar otro circuito para tus conexiones. Consulta la [solución de problemas](troubleshooting.md#la-ip-que-veo-difiere-de-la-que-informa-cirquora).

**¿Puedo elegir el país de salida?** Sí, por endpoint o por grupo (lista de permitidos, lista de excluidos, **strict**). Arti usa un país por endpoint; C Tor admite listas de forma nativa. Consulta la [política geo](configuration.md#política-geo-y-perfiles-geo).

**¿De dónde salen el país, la ciudad y el ASN?** De las bases de datos MaxMind GeoLite2 que Cirquora descarga en el primer arranque y mantiene actualizadas por sí mismo, por defecto a través de Tor. Las consultas son locales; no se contacta con ningún servicio de consulta. Consulta la [base de datos GeoIP](configuration.md#base-de-datos-geoip).

## Pools y límites

**¿Cuántos endpoints puedo ejecutar?** El límite predeterminado es 1000 (`limits.max_endpoints`, 1-10000). Cada endpoint con tráfico usa circuitos de la red pública de Tor y las salidas de los países que elijas son finitas, así que usa los menos que necesites. Mediciones: [performance.md](../../performance.md).

**¿Cómo creo muchos endpoints?** Escritorio: la flecha junto a **New proxy** -> **New group of proxies...** (de 1 a 200 a la vez, con los puertos asignados en orden). Sin interfaz: escribe un [perfil](configuration.md#perfiles) y ejecuta `cirquora config import`. Consulta [crear un pool](user-guide.md#crear-un-pool).

**¿Cómo le paso todo el pool a otro programa?** Proxies -> Actions -> **Export pool as list...** (líneas URL o `host:port`, copiar o guardar como archivo). Consulta [usar con otro software](using-with-other-software.md#obtener-la-lista).

## Backends: Arti y C Tor

**¿Arti o C Tor?** Arti viene compilado dentro, no necesita nada instalado y es el predeterminado. C Tor controla un binario `tor` instalado por separado (0.4.7 o posterior) y admite de forma nativa listas de permitidos y de excluidos de varios países. Comparación: [Arti frente a C Tor](README.md#arti-frente-a-c-tor) en el README.

**¿Cómo uso C Tor?** Instala `tor` (`brew install tor`, el paquete de tu distribución), hazlo localizable en `PATH` o define `CIRQUORA_TOR_BIN=/absolute/path/to/tor` (opción del daemon `--tor-bin`), luego `cirquora config set engine c_tor` (o Settings -> Tor Engine) y reinicia el motor. Consulta [primeros pasos](getting-started.md#elegir-un-backend) y la [solución de problemas](troubleshooting.md#c-tor-no-se-encuentra-el-binario-tor).

**¿Puedo usar bridges u obfs4?** No en Cirquora hoy. **¿Servicios onion (.onion)?** No están habilitados en esta compilación.

## Seguridad y privacidad

**¿Registra mi tráfico?** No. El registro de actividad contiene solo eventos de Cirquora, nunca destinos ni contenido, y las exportaciones de diagnóstico no contienen secretos.

**¿Llama a casa?** No hay telemetría ni analítica. La actividad de red es el tráfico de Tor, el sondeo de salida (una petición HTTP simple a un servicio de eco de IP a través de Tor) y la descarga de la base de datos GeoIP (a través de Tor por defecto). Cuando el actualizador esté activo (consulta [plataformas y actualizaciones](#plataformas-y-actualizaciones)), la aplicación de escritorio también obtendrá un pequeño manifiesto de actualización por HTTPS, al arrancar y a diario salvo que lo desactives en Settings -> About; el daemon y la CLI nunca lo hacen.

**¿Dónde se guardan las contraseñas?** Las contraseñas de los listeners nunca se escriben en la base de datos, los perfiles ni los registros. Viven en el llavero del sistema operativo (servicio `dev.cirquora.app`) o, para daemons sin interfaz, en variables de entorno `CIRQUORA_SECRET_<REF>`. Consulta [secretos](configuration.md#secretos).

**¿Puedo acceder a los endpoints desde otra máquina?** Solo con la activación explícita de **Allow external access** más un nombre de usuario y una contraseña, y conviene añadir una regla de cortafuegos. Por defecto es solo loopback.

**¿Está activada la API HTTP?** No. Está desactivada por defecto y existe solo en daemons compilados con la feature `http-api`. Consulta [api.md](../../api.md).

## Whole-system mode y estadísticas

**¿Qué es el whole-system mode?** Un botón en Home que envía todo el tráfico TCP del equipo a través de Tor, responde al DNS a través de Tor y bloquea UDP e IPv6, sin configurar cada programa. Ejecuta entre 8 y 22 identidades de Tor («lanes») y necesita un pequeño helper con privilegios. Experimental. [Guía](system-mode.md).

**¿Qué es la IP exposure protection?** Un kill switch en el cortafuegos del sistema operativo, activado por defecto: si Tor deja de funcionar, tus aplicaciones se quedan sin red en lugar de usar tu conexión real. Se mide a partir de las reglas reales, sobrevive a caídas y desactivarla requiere confirmación. [Detalles](system-mode.md#explicación-de-la-ip-exposure-protection).

**Me he quedado sin internet.** Probablemente sea la protección: Tor no se puede usar, o el daemon se detuvo estando conectado. Pulsa **Restore network** (o `cirquora system restore`, que funciona sin el daemon). [Recuperación](system-mode.md#recuperación-cómo-volver-a-tener-red).

**¿Puedo usarlo con C Tor?** Con la protección activada, una conexión con C Tor se rechaza porque su lista de relés es incompleta; usa Arti o acepta un permiso más débil para una conexión ([relay-allowlist.md](../../relay-allowlist.md)).

**¿Es seguro usarlo en macOS o Windows?** Todavía no. Esos backends compilan y superan pruebas con fixtures, pero nunca se han ejecutado en un sistema real.

**¿Qué registra Statistics?** Las IP de salida que usaron tus endpoints y lanes, el tráfico por hora y salida, los cambios de identidad y los resultados de los sondeos, todo en local. Nunca destinos, puertos ni direcciones de clientes. Puedes desactivarlo, acortar la retención, exportarlo y borrarlo ([statistics.md](statistics.md)).

## Uso

**¿Por qué `socks5h` y no `socks5`?** `socks5h` envía el nombre de host al proxy para que el DNS se resuelva en el relé de salida. Consulta las [reglas importantes](using-with-other-software.md#reglas-importantes).

**¿Funciona UDP?** No. Los endpoints solo hacen proxy de TCP (SOCKS5 CONNECT; sin UDP ASSOCIATE ni BIND). En el whole-system mode, UDP (QUIC, VoIP, juegos) está bloqueado e IPv6 está bloqueado por defecto.

**¿Qué pasa cuando cierro la ventana?** En el modo de ejecución **Desktop**, todos los endpoints se detienen. En el modo **Background**, un daemon los mantiene en ejecución; Settings -> General tiene **Stop background service**. **Close to tray** (desactivado por defecto) oculta la ventana en lugar de salir. Consulta los [modos de ejecución](user-guide.md#modos-de-ejecución-escritorio-y-segundo-plano).

**¿Puedo automatizarlo?** Sí: la [CLI](cli.md) (`--json` en cada comando) y, opcionalmente, la [API HTTP](../../api.md).

## Plataformas y actualizaciones

**¿Qué plataformas funcionan?** macOS (Apple Silicon) está totalmente verificado para el pool de proxies. En Linux, el daemon y la CLI se ejecutaron en contenedores (arm64 y x86_64 emulado) y la aplicación de escritorio arrancó bajo Xvfb; no hay una prueba en un escritorio real. Windows se compiló de forma cruzada y nunca se ejecutó. Whole-system mode: solo laboratorio de contenedores Linux; los backends de macOS y Windows nunca se han ejecutado en un sistema real. Se agradecen los informes; consulta [CONTRIBUTING.md](../../../CONTRIBUTING.md).

**¿Cómo se entregan las actualizaciones?** Hoy se recompila desde el código fuente; no se ha publicado ninguna versión. La aplicación de escritorio incluye un actualizador firmado (Settings -> About -> Updates: **Check now**, comprobación automática, canal Stable o Beta) que nunca instala sin tu confirmación y verifica una firma contra una clave integrada en la aplicación. Permanece inactivo hasta la primera versión firmada (entonces dice «Updates are not available in this build»), así que considéralo **previsto con la 1.0**. El daemon y la CLI nunca comprueban actualizaciones. Detalles: [configuración](configuration.md#actualizaciones-aplicación-de-escritorio), [installing.md](installing.md), [changelog](../../../CHANGELOG.md).
