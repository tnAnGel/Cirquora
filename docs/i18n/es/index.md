> Traducido del original en inglés; si hay diferencias, prevalece la versión en inglés.

# Documentación de Cirquora

Cirquora es un orquestador multiplataforma de un pool de proxies Tor locales (SOCKS5 y HTTP CONNECT) con IP de salida distintas, un «New IP» con un clic y control del país de salida por endpoint, además de un whole-system mode experimental con kill switch. Está en pre-alfa: el pool de proxies está verificado en macOS (y, sin interfaz, en contenedores Linux); el whole-system mode es experimental y solo está verificado en un laboratorio de contenedores Linux. Empieza por el [README del proyecto](README.md) para ver la visión general, el diagrama de arquitectura y los límites reales.

> Este archivo es la traducción de `docs/README.md` (índice de la documentación); se llama `index.md` porque `README.md` en esta carpeta es la traducción del README raíz del proyecto.

## Léelo en este orden

| Si quieres... | Lee |
|---|---|
| Compilarlo y ejecutarlo por primera vez | [Primeros pasos](getting-started.md) |
| Conocer cada pantalla (Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings), las IP únicas, la rotación, los perfiles geo | [Guía de usuario](user-guide.md) |
| Enviar todo el equipo a través de Tor (experimental), entender la protección, recuperar la red | [Whole-system mode](system-mode.md), [instalación del helper](../../system-mode-install.md), [aplicación de escritorio](../../system-mode-desktop.md) |
| Ver qué registra Cirquora sobre tu uso (y qué no registra nunca) | [Statistics](statistics.md) |
| Conectar el pool a curl, navegadores, Python, Node, proxychains, aplicaciones en Docker | [Usar el pool con otro software](using-with-other-software.md) |
| Automatizarlo | [Referencia de la CLI](cli.md), [API HTTP](../../api.md), [OpenAPI](../../openapi.yaml) |
| Consultar un ajuste o un campo de perfil | [Referencia de configuración](configuration.md) |
| Resolver un problema | [Solución de problemas](troubleshooting.md) |
| Obtener respuestas rápidas (unicidad, límites, backends, privacidad, actualizaciones, whole-system mode) | [FAQ](faq.md) |
| Entender cómo funciona | [Arquitectura](architecture.md), [arquitectura del system mode](../../system-mode-architecture.md), [design-notes.md](../../design-notes.md) |
| Contribuir | [Guía de desarrollo](../../development.md), [Compilación](../../building.md), [Compilación cruzada](../../cross-compilation.md), [Fuzzing](../../fuzzing.md), [CONTRIBUTING](../../../CONTRIBUTING.md) |
| Publicar una versión | [Proceso de publicación](../../release-process.md), [Instalación y matriz de verificación](installing.md), [CI](../../ci.md), [Actualizador](../../updater.md), [Notas de compilación para Windows](../../windows-build-notes.md) |
| Ver qué está hecho y qué falta | [Hoja de ruta](../../roadmap.md) |

## Whole-system mode (experimental)

| Documento | Contenido |
|---|---|
| [system-mode.md](system-mode.md) | Guía de usuario: cómo funciona, activación, protección, lanes, ajustes, límites, recuperación. Empieza por lo que está y no está verificado |
| [system-mode-install.md](../../system-mode-install.md) | Instalación del helper en cada sistema operativo, privilegios, rearme al arrancar, la herramienta de emergencia `cirquora-restore` |
| [system-mode-desktop.md](../../system-mode-desktop.md) | Pantalla Home, bandeja, notificaciones, reglas de salida, empaquetado del helper |
| [system-mode-architecture.md](../../system-mode-architecture.md) | El orquestador: máquina de estados, orden de conexión, bucle de lista de relés permitidos, gestión de deriva, invariantes |
| [system-mode-threat-model.md](../../system-mode-threat-model.md) | Catálogo de fugas, invariantes, límites honestos |
| [system-mode-linux.md](../../system-mode-linux.md) | Backend de Linux y el laboratorio de fugas con Docker (la única plataforma verificada ejecutándola) |
| [system-mode-macos.md](../../system-mode-macos.md), [system-mode-windows.md](../../system-mode-windows.md) | Backends de macOS (pf, utun) y Windows (WFP, Wintun): solo compilados y con dry-run; listas de aceptación |
| [relay-allowlist.md](../../relay-allowlist.md) | Qué relés comunica el motor al cortafuegos (Arti exacto, C Tor parcial) |

## Referencia y evidencias

| Documento | Contenido |
|---|---|
| [Notas del backend Arti](../../arti-backend-notes.md) | Capacidades, límites, resultados de pruebas en vivo y mediciones del pool de salidas únicas |
| [Notas del backend C Tor](../../ctor-backend-notes.md) | Modelo de procesos, selección de salida por endpoint, límites, verificación en vivo |
| [Resultados de soak](../../soak-results.md) | Rampa de capacidad con Tor real (10, 25, 50 endpoints) y un mini-soak de 12 a 15 minutos; errores encontrados. Sin resultado de 24 h |
| [Unicidad](../../uniqueness.md) | Modelo y mediciones de cuánto se sostiene «IP de salida distintas» |
| [Rendimiento](../../performance.md) | Metodología de benchmarks y resultados con backend mock (no es rendimiento de Tor) |
| [Statistics](statistics.md) | Descripción de la funcionalidad de estadísticas |
| [Verificación en Linux](../../linux-verification.md) | Compilación x86_64 (emulada), paquetes, instalaciones en contenedores limpios, imagen de Docker, systemd |
| [Verificación en macOS](../../macos-verification.md) | DMG, firma, instancia única |
| [Notas de compilación para Windows](../../windows-build-notes.md) | Windows solo se compila de forma cruzada; nunca se ha ejecutado |
| [Accesibilidad](../../accessibility.md) | Comprobaciones WCAG 2.2 AA y problemas abiertos de la interfaz de escritorio |
| [CSP](../../csp.md) | Content Security Policy de la interfaz de escritorio |
| [Actualizador](../../updater.md) | Diseño de actualización automática firmada; inactivo hasta que se configuren las claves |
| [Hoja de ruta](../../roadmap.md) | Fases, qué está hecho, qué falta |
| [Changelog](../../../CHANGELOG.md) | Qué ha cambiado |



## Terminología

Estos términos nunca son intercambiables en el código, la interfaz ni los documentos de Cirquora: **endpoint de proxy** (proxy endpoint; un listener local), **cliente de Tor** (Tor client; la instancia compartida del motor), **circuito** (circuit; un camino a través de relés de Tor), **flujo** (stream; una conexión proxificada), **relé de salida** (exit relay; el último relé), **IP de salida** (exit IP; lo que ve el destino; una observación). Consulta [architecture.md](architecture.md#terminología).

## Traducciones

El inglés es el original. Las traducciones replican este árbol en `docs/i18n/<code>/` para `zh-CN`, `ru`, `es`, `pt-BR`, `fr`, `de`, `ja`, `ko`; pueden ir por detrás del texto en inglés, que prevalece ante cualquier diferencia. Las capturas de pantalla de `docs/assets/` son compartidas.

## Convenciones

- Los hechos medidos se etiquetan con lo que se midió, dónde y cómo; las plataformas sin probar lo indican.
- Las capturas de pantalla proceden del backend de desarrollo de la interfaz y muestran datos de ejemplo, salvo que un pie diga lo contrario.
- No es un producto oficial del Tor Project; «Tor» es una marca registrada del Tor Project, Inc.
