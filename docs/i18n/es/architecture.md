> Traducido del original en inglés; si hay diferencias, prevalece la versión en inglés.

# Arquitectura

Estado: pre-alfa. El pool de proxies está verificado en macOS (y sin interfaz en contenedores Linux); el whole-system mode es experimental y solo está verificado en un laboratorio de contenedores Linux ([system-mode.md](system-mode.md#estado-qué-está-verificado-y-qué-no)). Implementado y probado: el núcleo, la abstracción del motor, el backend Arti (verificado en vivo), el backend C Tor (verificado en vivo una vez con Tor 0.4.9.17), los listeners de proxy, la salud y las métricas, el almacenamiento SQLite, el manager y el daemon, el IPC (socket Unix; el pipe de Windows sin probar), la CLI, el pool de salidas únicas con rotación, la API HTTP opcional (feature de cargo `http-api`, parcial), el resolvedor de secretos del llavero del SO, y la interfaz de escritorio y el shell de Tauri (incluido un actualizador firmado que está inactivo hasta que se configuren las claves de firma), las estadísticas de uso y el whole-system mode (lanes, TUN con una pila TCP en espacio de usuario, DNS a través de Tor, el helper con privilegios y el kill switch). Consulta [roadmap.md](../../roadmap.md), las notas de los backends ([Arti](../../arti-backend-notes.md), [C Tor](../../ctor-backend-notes.md)) y las [notas de diseño](../../design-notes.md).

## Contenido

- [Componentes](#componentes)
- [Terminología](#terminología)
- [Flujo de datos](#flujo-de-datos)
- [Whole-system mode](#whole-system-mode)
- [Estadísticas](#estadísticas)
- [Máquina de estados de salud](#máquina-de-estados-de-salud)
- [Modelos de proceso](#modelos-de-proceso)
- [Modelo de amenazas y límites de seguridad](#modelo-de-amenazas-y-límites-de-seguridad)

## Componentes

<p align="center">
  <img src="../../assets/components.svg" alt="Componentes de Cirquora: los clientes acceden al demonio por IPC o la aplicación de escritorio incrusta el Manager; el Manager controla los listeners de proxy, el monitor de salud y las métricas, con almacenamiento SQLite, una base GeoIP local y cirquora-core; los listeners llaman al trait TorEngine (Arti, C Tor o un mock solo para pruebas) hacia la red Tor" width="100%">
</p>

Los límites entre crates y las fusiones (p. ej. el pool dentro del manager, los datos geo procedentes del motor) están en el [design-notes.md](../../design-notes.md#workspace-layout).

### Crates

| Crate | Función |
|---|---|
| `cirquora-core` | Modelos de dominio, ajustes, validación, códigos de error, enumeraciones de estado de salud y de motor |
| `cirquora-engine` | El trait `TorEngine`, opciones de flujo de aislamiento y de política geo, motor mock (solo desarrollo) |
| `cirquora-engine-arti` | Backend Arti |
| `cirquora-engine-ctor` | Backend C Tor (un proceso hijo `tor`, conector al puerto de control) |
| `cirquora-proxy` | Listeners SOCKS5 y HTTP CONNECT, relay, límites de conexiones |
| `cirquora-health` | Máquina de estados de salud por endpoint y supervisor |
| `cirquora-metrics` | Métricas agregadas y lotes de estado con tasa acotada |
| `cirquora-storage` | Almacenamiento SQLite, migraciones, importación y exportación de perfiles |
| `cirquora-geo` | GeoIP local: lector GeoLite2 intercambiable en caliente (`maxminddb`), actualizador atómico con validación, servicio de actualización autónomo ([design-notes.md](../../design-notes.md#geoip-database)) |
| `cirquora-ipc` | Protocolo JSON versionado delimitado por saltos de línea, transporte por socket Unix / named pipe, cliente y servidor |
| `cirquora-lanes` | Whole-system mode: el pool de 8 a 22 lanes (identidades de Tor persistentes con sondeos, sustitución con retroceso, marcas de salida duplicada) y el despachador (sticky o round robin) |
| `cirquora-tunstack` | Whole-system mode: pila TCP/IP en espacio de usuario sobre un dispositivo TUN; cada flujo TCP va a un gestor de flujos (lane más motor), el DNS del puerto 53 a un gestor de DNS, y todo lo demás es política (UDP e IPv6 bloqueados) |
| `cirquora-dns` | Whole-system mode: responde mensajes DNS en bruto resolviendo a través del motor de Tor (`TorEngine::resolve`), nunca con el resolutor del sistema; sobre UDP y TCP |
| `cirquora-netd` | El helper con privilegios `cirquora-netd`, el independiente `cirquora-restore`, el motor de planes que impone el orden, el protocolo de comunicación, el cliente y los backends de Linux (nftables, enrutamiento por políticas), macOS (pf, utun) y Windows (WFP, Wintun) |
| `cirquora-system` | El orquestador del whole-system mode (`SystemController`): máquina de estados, orden de conexión, gestión de la caída de Tor, bucle de lista de relés permitidos, reparación de deriva, enganche de estadísticas |
| `cirquora-stats` | Registro de estadísticas por lotes y que preserva la privacidad (agregados por hora y por día) y consultas de informe acotadas |
| `cirquora-daemon` | La biblioteca manager y el binario `cirquora-daemon` sin interfaz; API HTTP opcional solo en loopback (feature `http-api`: token Bearer, comprobación de `Host`, [api.md](../../api.md)); factoría de motores (`arti`, `ctor`, `mock` según la feature); resolvedor de secretos del llavero / entorno; lógica de salida única y rotación; integración del servicio GeoIP; alojamiento del controlador del sistema y del registrador de estadísticas |
| `cirquora-cli` | El comando `cirquora` |
| `apps/desktop` | Shell Tauri 2 (`src-tauri`: backend embebido o de daemon en segundo plano, bandeja, cerrar a la bandeja, escritor del llavero, actualizador firmado (inactivo hasta que existan las claves), comandos de instalación del helper, bandeja) e interfaz React (`ui`: nueve pantallas y una biblioteca de gráficos SVG) |

### Base de datos GeoIP

El manager posee un `GeoDb` (sin bloqueos, intercambiable en caliente) y un `GeoService`. El motor entregado a cada consumidor está envuelto de modo que cada salida sondeada se enriquece localmente con país (solo cuando el motor no informó ninguno), ciudad y ASN. El servicio descarga y actualiza los archivos GeoLite2 a través del cliente de Tor (clave de aislamiento `sys:geoip`) o, como activación explícita, de forma directa; consulta [design-notes.md](../../design-notes.md#geoip-database) para la comprobación de versión, la validación, el reemplazo atómico y las notas de licencia.

## Terminología

Estos términos no son intercambiables en el código, la interfaz ni la documentación.

| Término | Significado en Cirquora | Pertenece a |
|---|---|---|
| **Endpoint de proxy** (proxy endpoint) | Un listener local (`ProxyConfig`: IP, puerto, protocolo) que acepta clientes SOCKS5 o HTTP CONNECT. Un «endpoint lógico». | `cirquora-proxy` / manager |
| **Cliente de Tor** (Tor client) | Una instancia del motor (`TorEngine`): hace el bootstrap, mantiene el estado del directorio y de los guards, construye circuitos. Compartido por todos los endpoints. | backend del motor |
| **Circuito** (circuit) | Un camino a través de relés de Tor construido por el cliente de Tor. Interno al motor; no se expone por endpoint. | backend del motor |
| **Flujo** (stream) | Una conexión TCP proxificada, transportada sobre un circuito. Se abre mediante `TorEngine::connect`. | backend del motor |
| **Clave de aislamiento** (isolation key) | Valor por endpoint; los flujos con claves distintas no deben compartir circuito. | manager / motor |
| **Relé de salida** (exit relay) | El último relé de un circuito, que se conecta al destino. | red Tor |
| **IP de salida** (exit IP) | La dirección que ve el destino. Una observación obtenida de `probe_exit`; Tor nunca promete que sea única ni estable. Cirquora hace cumplir la unicidad dentro del pool con el mejor esfuerzo (véase abajo), no la da por supuesta. | `ExitInfo` |

1000 endpoints lógicos no son 1000 circuitos independientes ni 1000 IP únicas.

### Salidas únicas y rotación (mejor esfuerzo)

Tor elige las salidas ponderando por ancho de banda y no evita dar la misma salida a dos claves de aislamiento, por lo que las colisiones aumentan con el tamaño del pool (efecto cumpleaños) y con una política geo restrictiva. Por eso el manager mantiene un registro acotado `IP de salida -> endpoints` de los endpoints *en servicio*, alimentado solo con sondeos medidos (el sondeo usa la misma clave de aislamiento que el tráfico del endpoint). Cuando un endpoint con `unique_exit` queda listo, cambia de salida o es el más reciente de dos endpoints que comparten una salida, el manager llama a `TorEngine::rotate_isolation(key)` (un nuevo token de aislamiento solo para ese endpoint; los demás conservan sus circuitos), vuelve a sondear y repite hasta 8 veces con un pequeño retardo con jitter y bajo un límite global de concurrencia (4). Si no consigue converger, el endpoint se mantiene en `Degraded` con un `last_error` claro; `exit_unique` en `ProxyStatus` es siempre el estado medido. Los endpoints sticky nunca ceden y nunca se rotan automáticamente; un temporizador rota los endpoints con `rotation.interval_secs` (mínimo 30 s).

## Flujo de datos

<p align="center">
  <img src="../../assets/data-flow.svg" alt="Flujo de datos en siete pasos: aplicación, listener de proxy, TorEngine connect, circuito y flujo de Tor con bytes copiados en ambos sentidos, y después actualizaciones de salud, métricas y almacenamiento; sin conexión directa de respaldo" width="100%">
</p>

1. Una aplicación se conecta a `127.0.0.1:<port>` y habla SOCKS5 o HTTP CONNECT.
2. El listener de proxy comprueba los límites (topes de conexiones por endpoint y globales) y luego analiza la petición. Los nombres de dominio se mantienen sin resolver.
3. Llama a `engine.connect(target, StreamOptions { isolation, geo })`. El motor selecciona o construye un circuito coherente con la clave de aislamiento y la política geo, o falla.
4. Si tiene éxito, los bytes se copian en ambos sentidos; los contadores de bytes y de conexiones alimentan el agregador de métricas. Si falla, el cliente recibe un error apropiado para el protocolo. No hay retroceso a conexión directa.
5. Los recuentos pasivos de errores y los sondeos activos de baja frecuencia (`probe_exit`) alimentan la máquina de estados de salud, que actualiza el estado del endpoint.
6. El agregador de métricas publica instantáneas con tasa acotada; la interfaz, la CLI y la API reciben solo agregados y cambios de estado, nunca eventos por conexión.
7. El almacenamiento recibe los cambios de configuración, las entradas acotadas del registro de actividad y las estadísticas agregadas.

## Whole-system mode

Un segundo frontal para el mismo `TorEngine`. En lugar de un listener local por endpoint, el tráfico del sistema operativo entra en un dispositivo TUN; la pila de `cirquora-tunstack` termina cada flujo TCP y lo entrega a una lane; el DNS lo responde a través de Tor `cirquora-dns`; UDP e IPv6 se bloquean. El daemon se ejecuta sin derechos de administrador: el único proceso con privilegios es el helper `cirquora-netd`, que instala primero el kill switch, después el dispositivo TUN, las rutas y el resolutor, y entrega el descriptor del TUN al daemon por un socket local. El orden «primero bloquear, después hacer el túnel» lo impone el motor de planes del helper, no una convención.

<p align="center">
  <img src="../../assets/system-mode-path.svg" alt="Ruta del whole-system mode: aplicaciones, dispositivo TUN, pila TCP en espacio de usuario, lanes, TorEngine compartido, red Tor; el helper con privilegios cirquora-netd crea el dispositivo TUN y el kill switch del cortafuegos; cirquora-restore lo elimina todo sin el daemon" width="100%">
</p>

Detalles: [system-mode-architecture.md](../../system-mode-architecture.md) (máquina de estados, orden de conexión, bucle de lista de relés permitidos, reparación de deriva, invariantes), [system-mode-sequence.svg](../../assets/system-mode-sequence.svg) y [system-mode-states.svg](../../assets/system-mode-states.svg), la decisión [design-notes.md](../../design-notes.md#whole-system-mode) y el catálogo de fugas [system-mode-threat-model.md](../../system-mode-threat-model.md). El pool de proxies y el whole-system mode se pueden elegir en **Home**; son modos separados (`system.mode`) sobre un único motor. Verificación: solo laboratorio de contenedores Linux; los backends de macOS y Windows nunca se han ejecutado en un sistema real.

## Estadísticas

El daemon posee un único registrador (`Manager::stats_recorder()`); las fuentes son los ids de endpoint y, en el whole-system mode, `lane:N`. Los eventos (salida vista, cambio de identidad, resultado de un sondeo, contadores de tráfico) se agrupan en lotes en agregados por hora y por día en SQLite sin tocar la ruta del tráfico, con un periodo de retención y topes estrictos de filas. Los destinos y las direcciones de clientes no tienen columna ni API. Los informes son consultas acotadas (`stats_report`, `stats_overview`, `stats_exit_ips`) usadas por la pantalla Statistics, `cirquora stats` y dos rutas HTTP de solo lectura. Consulta [statistics.md](statistics.md).

## Máquina de estados de salud

Nueve estados (`HealthState` en `cirquora-core`). La implementación está en `cirquora-health` (`machine.rs`); el diagrama muestra las transiciones implementadas allí, no un boceto de diseño anterior: `Recovering` vuelve a `Starting` con el temporizador de recuperación (o a `Failed` cuando se agotan los intentos), `Failed` solo se abandona con un `start` manual, un fallo del motor lleva a los endpoints a `Recovering`, un error fatal a `Failed`, y `stop` se acepta desde cualquier estado en ejecución.

<p align="center">
  <img src="../../assets/health-states.svg" alt="Máquina de estados de salud del endpoint con nueve estados: Stopped, Starting, Bootstrapping, Ready, Healthy, Degraded, Recovering, Failed, Stopping, y las transiciones entre ellos" width="100%">
</p>

Propiedades exigidas por la especificación: reintentos acotados, retroceso exponencial con jitter, un disyuntor de circuito que evita bucles de reinicio, un tope de sondeos concurrentes y aislamiento (un endpoint que falla no debe afectar a los demás). `is_serving()` abarca Ready, Healthy y Degraded; `is_problem()` abarca Degraded, Recovering y Failed.

Nota: el estado del motor (`EngineState`: stopped, bootstrapping, ready, failed, stopping) es independiente del `HealthState` de cada endpoint.

## Modelos de proceso

| Modo | Dónde se ejecuta el manager | Cuando se cierra la GUI |
|---|---|---|
| Desktop | Embebido en el proceso de Tauri | Los endpoints se detienen |
| Background | `cirquora-daemon` | Los endpoints siguen en ejecución |
| Sin interfaz / CLI | `cirquora-daemon`, controlado por la CLI | n/a |

Canal de control: socket de dominio Unix (verificado en macOS) o named pipe de Windows (implementado, nunca ejecutado en Windows) con permisos solo para el propietario, peticiones/respuestas JSON delimitadas por saltos de línea ([design-notes.md](../../design-notes.md#ipc-and-daemon-model)). El comando `shutdown` detiene el daemon de forma ordenada (`cirquora daemon stop` y el «Stop background service» del escritorio).

Las contraseñas de los listeners viven en el llavero del SO (servicio `dev.cirquora.app`, cuenta = el `secret_ref` del endpoint). El shell de escritorio las escribe; el manager embebido y `cirquora-daemon` las leen (daemon: llavero y después variables de entorno `CIRQUORA_SECRET_<REF>`). El ajuste del modo de ejecución surte efecto en el siguiente arranque de la aplicación; no se cambia en caliente.

## Modelo de amenazas y límites de seguridad

Activos: la IP real del usuario (frente a los destinos), las configuraciones de los endpoints, las credenciales de los listeners, el canal de control local.

| Amenaza | Mitigación | Riesgo residual |
|---|---|---|
| Otras máquinas alcanzan un endpoint local | Enlace a loopback por defecto; el enlace externo requiere activación explícita, autenticación y advertencia | Cortafuegos mal configurado cuando se ha activado |
| Otros usuarios locales controlan el daemon | Socket/pipe solo para el propietario | El malware de la misma cuenta queda fuera de alcance |
| Una página web maliciosa habla con el proxy local o la API | API desactivada por defecto, loopback, autenticación por token; el proxy exige un handshake de protocolo explícito; sin permisos CORS | Los ataques desde el navegador a servicios de loopback son una clase conocida; consulta [security.md](security.md) |
| Entrada malformada de configuración/IPC (inyección, path traversal) | Validación tipada en cada frontera | Errores; cubierto por pruebas de regresión de seguridad (previstas) |
| Fuga de secretos | Llavero, registros con datos ocultados, sin secretos en las exportaciones | La disponibilidad del llavero varía según la plataforma |
| Conexión directa silenciosa | Contrato de `TorEngine::connect`: fallo cerrado | Las aplicaciones que saltan el proxy no las gestiona Cirquora |
| Agotamiento de recursos | Límites de endpoints, conexiones, arranques/sondeos paralelos; colas acotadas | Capacidad real sin medir |
| Dependencias vulnerables | cargo-deny, cargo-audit, npm audit en CI | Zero-days |

Fuera de alcance en el modo de pool de proxies (consulta el [design-notes.md](../../design-notes.md#security-boundaries); el whole-system mode sustituye parcialmente los puntos 1, 2 y 7 para sí mismo, consulta el [design-notes.md](../../design-notes.md#whole-system-mode) y su [modelo de amenazas](../../system-mode-threat-model.md)): protección frente a fugas en todo el sistema, aplicaciones que ignoran el proxy, huella digital de las aplicaciones, UDP, salidas únicas garantizadas (la unicidad se hace cumplir solo con el mejor esfuerzo), protección frente a la observación del tráfico sin cifrar por parte del relé de salida.
