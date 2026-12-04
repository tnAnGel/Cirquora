> Traducido del original en inglés; si hay diferencias, prevalece la versión en inglés.

# Modelo de seguridad

Qué protege Cirquora, qué no protege, cómo se aseguran las interfaces locales y los requisitos de endurecimiento con su estado de revisión. Para notificar una vulnerabilidad: [SECURITY.md](../../../SECURITY.md). Decisiones y no-objetivos: [design-notes.md](../../design-notes.md#security-boundaries). El catálogo de fugas del whole-system mode: [system-mode-threat-model.md](../../system-mode-threat-model.md).

## Contenido

- [Qué es y qué no es](#qué-es-y-qué-no-es)
- [Activos y límites de confianza](#activos-y-límites-de-confianza)
- [Whole-system mode](#whole-system-mode)
- [Exposición de red](#exposición-de-red)
- [Control local: IPC y API HTTP](#control-local-ipc-y-api-http)
- [Secretos y privacidad](#secretos-y-privacidad)
- [El shell de escritorio](#el-shell-de-escritorio)
- [Sondeos de salida: lo que pueden y no pueden demostrar](#sondeos-de-salida-lo-que-pueden-y-no-pueden-demostrar)
- [Brechas conocidas](#brechas-conocidas)
- [Requisitos de endurecimiento y estado](#requisitos-de-endurecimiento-y-estado)

## Qué es y qué no es

Cirquora ejecuta **endpoints de proxy locales** que envían el tráfico a través de Tor y, como segundo modo experimental, puede enrutar todo el equipo a través de Tor ([más abajo](#whole-system-mode)). En el modo de pool de proxies protege el tráfico de los programas que configuras para usar un endpoint, al modo en que lo hace Tor: el destino ve la IP de un relé de salida en lugar de la tuya, y tu ISP ve tráfico de Tor en lugar del destino.

**No** es:

- (en el modo de pool de proxies) una VPN ni un túnel para todo el sistema; no hay kill switch ni protección frente a fugas para los programas que no usan un endpoint o que ignoran su configuración de proxy. El whole-system mode añade ambos, con los límites indicados abajo;
- Tor Browser: sin resistencia a la huella digital del navegador, sin aislamiento de origen (first-party isolation);
- protección frente a que el relé de salida lea o altere el tráfico sin cifrar (usa HTTPS/TLS de extremo a extremo);
- una forma de ocultar a tu red que usas Tor (sin bridges ni transportes conectables);
- una garantía de IP de salida únicas o estables (mejor esfuerzo, consulta el [README](README.md#cómo-funciona-la-unicidad-y-sus-límites));
- una defensa frente a malware que se ejecute como tu propio usuario, ni frente a una máquina comprometida.

## Activos y límites de confianza

Activos: tu IP real (frente a los destinos), la configuración de los endpoints, las credenciales de los listeners, el canal de control local. Límites de confianza: otras máquinas de la red; otros usuarios locales; páginas web de tu navegador que pueden alcanzar el loopback; la propia red Tor; los archivos importados o compartidos que cargas. La tabla de amenazas con mitigaciones y riesgos residuales está en [architecture.md](architecture.md#modelo-de-amenazas-y-límites-de-seguridad).

## Whole-system mode

Decisión y compromisos: [design-notes.md](../../design-notes.md#whole-system-mode). Catálogo de fugas, invariantes y límites honestos: [system-mode-threat-model.md](../../system-mode-threat-model.md). Visión de usuario: [system-mode.md](system-mode.md). **Estado: experimental.** El backend de Linux superó un laboratorio de fugas con captura de paquetes en contenedores Docker; los backends de macOS y Windows **nunca se han ejecutado en un sistema real**. Ninguna revisión de seguridad independiente ha cubierto todavía este modo.

- **Separación de privilegios.** El daemon y la aplicación se ejecutan sin privilegios. El único proceso con privilegios es el helper `cirquora-netd` (root en Linux, un LaunchDaemon en macOS, un servicio en Windows). Escucha en un socket local accesible solo por su propietario (named pipe en Windows), comprueba al par, valida estrictamente cada campo del plan, limita la tasa de peticiones (las operaciones de emergencia están exentas), audita lo que hace y se ejecuta con un conjunto reducido de capabilities bajo systemd. La instalación del helper desde la aplicación de escritorio no recibe argumentos, verifica el SHA-256 de cada archivo incluido contra un hash incorporado en el ejecutable firmado y eleva privilegios mediante `pkexec`, `osascript` o UAC con arrays de argumentos ([system-mode-desktop.md](../../system-mode-desktop.md)).
- **Invariante de orden.** Primero las reglas de bloqueo, luego el dispositivo TUN y las rutas, y luego el tráfico; la desconexión es la inversa. El motor de planes rechaza un plan que viole el orden. El estado se mide a partir de las reglas reales (nunca se supone) y una conexión que no puede verificar el kill switch falla.
- **Persistencia del kill switch.** Las reglas viven en el kernel y sobreviven a una caída de la aplicación, el daemon o el helper; el helper vuelve a armar el plan persistido en el arranque y, si no puede, instala una denegación total de emergencia (fallo cerrado). El estado persistido lleva una versión de formato y un epoch monótono, de modo que se rechaza un estado revertido o de un formato más nuevo.
- **Identidad del motor.** El cortafuegos permite las conexiones del motor a los relés por la identidad del proceso (y por una lista de relés cuando no existe identidad). Un proceso que se ejecute con la cuenta del motor puede saltarse la protección; también un administrador local.
- **Lista de relés.** Arti anuncia cada relé antes de conectarse a él (exacto). C Tor no puede, así que una conexión protegida con él se rechaza a menos que el usuario acepte un permiso más débil para esa única conexión ([relay-allowlist.md](../../relay-allowlist.md)).
- **Sin salida directa.** Con la protección activada, los ajustes que enviarían el tráfico propio del daemon fuera de Tor (la actualización de GeoIP configurada en `direct`) hacen que `connect` falle.
- **Recuperación de la red.** `cirquora system restore` y `cirquora-restore` eliminan todas las reglas, rutas, dispositivos TUN y sobrescrituras de DNS y funcionan sin el daemon.
- **Lo que no da.** Ninguna resistencia a la huella digital del navegador; UDP e IPv6 bloqueados; los relés de salida ven el tráfico sin cifrar; ninguna defensa frente a la correlación de tráfico; otros dispositivos, máquinas virtuales en modo puente y una segunda VPN no quedan cubiertos; tu proveedor ve que usas Tor.

## Exposición de red

- Los endpoints se enlazan a **loopback** por defecto. Enlazar en otro lugar requiere `allow_external: true` **y** autenticación (nombre de usuario y contraseña), que se exige en la validación y de nuevo en el momento del enlace. La interfaz pide una confirmación explícita. Las credenciales viajan por la LAN en claro (la contraseña de SOCKS5 y HTTP Basic no están cifradas), así que usa el acceso externo solo en redes de confianza y añade una regla de cortafuegos.
- Los endpoints de loopback **no están autenticados** por defecto: cualquier usuario o proceso local de la máquina puede usarlos y gastar tus circuitos de Tor. En máquinas compartidas, habilita la autenticación en el endpoint o no ejecutes Cirquora allí.
- Los puertos por debajo de 1024 se rechazan.
- **Fallo cerrado:** si el motor no está Ready, o no se puede satisfacer una política geo estricta, las conexiones fallan. No hay retroceso a conexión directa en el código del proxy ni del daemon.
- **Sin DNS local:** los nombres de host se pasan a Tor y se resuelven en el relé de salida. Los clientes deben enviar nombres de host (`socks5h`); consulta [usar con otro software](using-with-other-software.md).
- Los límites de conexiones, endpoints y tasa se aplican con colas acotadas ([configuración](configuration.md#límites-de-recursos)). El servidor SOCKS5 acepta solo CONNECT; el servidor HTTP acepta solo CONNECT y rechaza las construcciones de request smuggling.

## Control local: IPC y API HTTP

- **IPC** entre el daemon, la CLI y la aplicación: un socket de dominio Unix en un directorio de tu propiedad con modo 0700, el socket con modo 0600 y una comprobación del uid del par al aceptar; en Windows, un named pipe (ACL predeterminada, **sin endurecer**, consulta las [brechas conocidas](#brechas-conocidas)). Los mensajes son JSON delimitado por saltos de línea, con tamaño limitado, deserializados en comandos tipados y validados con los mismos validadores que cualquier otro punto de entrada. La autorización es el permiso del SO sobre el socket: quien pueda abrirlo puede controlar el daemon, incluido `shutdown`.
- **API HTTP** (opcional, [api.md](../../api.md)): desactivada por defecto y ausente de las compilaciones predeterminadas; solo loopback; token Bearer con comparación en tiempo constante; lista de permitidos de la cabecera `Host` contra el DNS rebinding; sin cabeceras CORS; cuerpos JSON con tamaño limitado y campos desconocidos rechazados. El token es un archivo en el directorio de datos (0600 en Unix) o una variable de entorno; mientras la API está activada, cualquier programa local que posea el token controla tus endpoints.

## Secretos y privacidad

- Las contraseñas de los listeners viven en el llavero del sistema operativo (servicio `dev.cirquora.app`) o, para daemons sin interfaz, en variables de entorno `CIRQUORA_SECRET_<REF>` ([configuración](configuration.md#secretos)). Nunca aparecen en la base de datos, las exportaciones, los registros, los diagnósticos ni las cargas IPC; si falta un secreto, el endpoint falla al iniciar en lugar de iniciarse sin autenticación.
- Los registros y el feed de actividad recogen solo eventos de Cirquora. Los destinos y el contenido del tráfico nunca se registran; los patrones de secretos conocidos se ocultan en los registros y diagnósticos.
- **Sin telemetría**, sin analítica. La única actividad de red es el tráfico de Tor, el sondeo de salida, la descarga de la base de datos GeoIP (a través de Tor por defecto) y, en la aplicación de escritorio, la comprobación de actualizaciones, que está **inerte hasta que se configure una clave de firma** (no se hace ninguna petición; [updater.md](../../updater.md)). Las estadísticas se quedan en la base de datos local y nunca contienen destinos ni direcciones de clientes ([statistics.md](statistics.md)). Es una declaración de diseño respaldada por una revisión de código; no se ha hecho una captura de paquetes sobre una release candidate.
- Los perfiles importados no pueden cambiar ajustes relevantes para la seguridad (motor, API, límites, modo de ejecución, indicador de DNS, telemetría); el importador informa de lo que ignoró y avisa de los endpoints que se enlazan externamente o arrancan automáticamente. Aun así, trata los perfiles de otras personas como no confiables.

## El shell de escritorio

Tauri 2 con un conjunto de capabilities restringido (sin permisos de shell, sistema de archivos, HTTP, diálogos ni opener para el webview), una CSP estricta ([csp.md](../../csp.md): `default-src 'none'`, scripts solo de la aplicación, conexiones solo al IPC de Tauri), sin contenido remoto y con argumentos de comandos tipados y validados en Rust. Cada comando de la aplicación tiene su propio permiso `allow-<command>`, y una prueba mantiene sincronizados la lista de permisos, el archivo de capabilities y el gestor de comandos. El plugin del actualizador está compilado pero inactivo hasta que se configure una clave pública real. La interfaz es React simple, sin inyección de HTML sin procesar. Puntos más débiles conocidos: la CSP permite un estilo en línea con hash, el instalador del helper con privilegios depende del aviso de elevación del sistema operativo (SMAppService de macOS y el empaquetado firmado no están implementados), y los comandos del whole-system en el webview solo son tan seguros como el propio webview (un XSS equivaldría a controlar la aplicación y, con el helper instalado, el interruptor de la protección; no se encontró ninguno).

## Sondeos de salida: lo que pueden y no pueden demostrar

Para conocer la IP y el país de salida de cada endpoint, Cirquora hace una pequeña petición **HTTP simple** a través de ese endpoint a un servicio de eco de IP. Un relé de salida (o cualquiera más allá de él) puede ver y falsificar esa respuesta, de modo que la IP de salida mostrada, el valor medido de `exit_unique` y las decisiones basadas en él son observaciones, no pruebas. El país se deriva de GeoIP (la base de datos local MaxMind GeoLite2, descargada por defecto a través de Tor; consulta [design-notes.md](../../design-notes.md#geoip-database)) y puede ser incorrecto. Las políticas geo estrictas las hace cumplir el motor (y, en C Tor, se verifican contra la salida real del circuito), no el sondeo.

## Brechas conocidas

Riesgos aceptados y puntos abiertos:

- Named pipe de Windows: una DACL protegida (usuario actual y SYSTEM) y una comprobación de identidad del servidor (SID) en el cliente están implementadas y compiladas de forma cruzada para x86_64 y arm64, pero nunca se han ejecutado en Windows.
- La gestión del directorio del socket Unix aceptaba directorios compartidos con sticky bit en la versión revisada, y el cliente no verifica el uid del servidor.
- La capa de proxy bloquea por sí misma los destinos de loopback, privados, link-local y no especificados (`target_blocked`), además del motor y de las políticas de salida; está cubierta por pruebas, pero solo es configurable para pruebas.
- Los listeners de loopback no están autenticados por defecto (hosts multiusuario).
- Windows nunca se ha ejecutado y Linux solo se ejecutó sin interfaz en contenedores; Linux sin Secret Service no puede almacenar credenciales en un llavero.
- Whole-system mode: los backends de macOS y Windows nunca se han ejecutado en un sistema real; todavía no hay revisión independiente del modo; los residuos están listados en el modelo de amenazas (por ejemplo, la salida del motor se basa en el proceso y no se limita a la lista de relés).
- Avisos de dependencias: dos vulnerabilidades RustSec en crates transitivos exclusivos de Arti (baja exposición) y varias advertencias de crates sin mantenimiento se siguen en `deny.toml`.

## Requisitos de endurecimiento y estado

«Reviewed» significa que el elemento se comprobó leyendo el código; no es una prueba formal ni el resultado de un test. Los elementos sin esa marca no se han comprobado de forma independiente. Las correcciones figuran en el [changelog](../../../CHANGELOG.md).

| Requisito | Estado |
|---|---|
| Los endpoints se enlazan a loopback por defecto; el enlace externo requiere activación explícita y autenticación, en la validación y en el enlace | Reviewed; existen pruebas unitarias |
| Sin retroceso a conexiones directas ante un fallo del motor | Reviewed |
| Los nombres de host nunca se resuelven en local | Reviewed |
| API HTTP opcional desactivada por defecto, loopback, token Bearer, comprobación de Host, sin CORS | Reviewed; ejercitada en vivo contra el daemon (401 sin token, 404 para un id desconocido) |
| Límites de conexiones, endpoints y paralelismo, y colas acotadas | Reviewed; prueba de saturación con backend mock en [performance.md](../../performance.md) |
| Directorio del socket Unix 0700 y socket 0600; gestión de sockets obsoletos; comprobación del uid del par | Reviewed (con la brecha del directorio con sticky bit indicada arriba) |
| ACL del pipe de Windows limitada al usuario actual | Implementado (DACL protegida), solo verificado en compilación, nunca ejecutado en Windows |
| Peticiones IPC tipadas, con tamaño limitado y validadas | Reviewed |
| El daemon se ejecuta sin privilegios; unidad de systemd de ejemplo con sandboxing | `systemd-analyze verify` y un arranque en un contenedor Debian 12 con systemd; **no ejecutada** en un host real |
| Whole-system mode: kill switch medido y no supuesto, orden de bloqueo primero, fallo cerrado, sobrevive a caídas, restauración sin el daemon | Linux: verificado ejecutándolo en un laboratorio de fugas en contenedores con un oráculo de captura de paquetes ([system-mode-linux.md](../../system-mode-linux.md)); macOS y Windows: solo pruebas dry-run y con fixtures |
| Helper con privilegios: comprobación del par, validación estricta, sin shell, hashes de los archivos del instalador | Pruebas unitarias y de integración con un backend mock; instalaciones reales en Linux solo en contenedores; macOS y Windows solo razonados |
| Tauri: capabilities mínimas, ACL por comando, CSP estricta, sin contenido remoto, comandos tipados | Revisado y comprobado por pruebas (sincronización de ACL, CSP en [csp.md](../../csp.md)); consulta los puntos más débiles indicados arriba |
| Secretos en el llavero, ocultación en registros y exportaciones | Reviewed |
| Sin telemetría | Reviewed en el código; sin captura de red |
| Importación: límite de tamaño, comprobación de esquema, validar antes de aplicar, sin ejecución de código | Reviewed; lista de denegación de ajustes para los campos relevantes para la seguridad |
| Arrays de argumentos para procesos hijos; torrc solo a partir de valores validados (C Tor) | Descrito en [ctor-backend-notes.md](../../ctor-backend-notes.md); pruebas sin conexión |
| Rust `unsafe` solo con justificación | Sin `unsafe` en los crates del repositorio en el momento de la revisión |
| `cargo deny`, `cargo audit`, `npm audit --omit=dev` en CI; Dependabot; lockfiles incluidos en el repositorio | Configurado; la CI no se ha ejecutado en un runner alojado, las herramientas se ejecutaron en local |
| Artefactos de versión con sumas de verificación y SBOM; firma cuando existan credenciales | Flujo escrito, nunca ejecutado ([release-process.md](../../release-process.md)); todavía no existen certificados ni claves de actualización |
| Prueba de regresión de seguridad para cada vulnerabilidad corregida | Regla de proceso |
