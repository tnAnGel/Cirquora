> Traducido del original en inglés; si hay diferencias, prevalece la versión en inglés.

# Instalación

Estado: **todavía no existen versiones publicadas.** Cirquora está en pre-alfa, así que se compila desde el código fuente (consulta [getting-started.md](getting-started.md) y [building.md](../../building.md)). Esta página define qué se publicará, cómo verificarlo y la matriz de verificación por plataforma. No consideres ninguna plataforma como soportada hasta que aparezca como «verified» más abajo. El whole-system mode (experimental) tiene su propia matriz más abajo.

## Contenido

- [Matriz de verificación](#matriz-de-verificación)
- [Verificar las descargas](#verificar-las-descargas)
- [Notas por plataforma](#notas-por-plataforma)
- [Sin interfaz / Docker / systemd](#sin-interfaz--docker--systemd)
- [Ubicación de los datos](#ubicación-de-los-datos)
- [Desinstalación](#desinstalación)

## Matriz de verificación

«Verified» significa que el flujo de publicación produjo una compilación, que se instaló en hardware real o en una VM limpia de esa plataforma y que se ejecutaron los escenarios básicos (iniciar el daemon/la aplicación, crear un endpoint, pasar una petición por el proxy con el backend mock o real, detenerse de forma limpia). Ningún **paquete de instalación** se ha verificado en ninguna plataforma. Aparte de los paquetes, se ejecutaron compilaciones desde el código fuente en macOS (Apple Silicon): el daemon, la CLI, ambos backends de Tor contra la red real y una compilación de depuración de escritorio.

| Plataforma | Arquitectura | Paquete | Estado |
|---|---|---|---|
| Windows 10/11 | x86_64 | NSIS, MSI | untested |
| Windows 11 | ARM64 | NSIS, MSI | untested |
| macOS | Apple Silicon | DMG | compilado sin interfaz; DMG montado, aplicación iniciada desde una copia, el motor llegó a Ready, cierre limpio; solo con firma ad hoc (consulta [macos-verification.md](../../macos-verification.md)); no se comprobó un endpoint a través del proxy en la aplicación empaquetada |
| macOS | Intel | DMG | untested |
| Linux | x86_64 | AppImage, DEB, RPM | compilados e instalados en contenedores amd64 limpios bajo emulación (Debian 12, Ubuntu 24.04, Fedora; AppImage extraído), la aplicación arrancó bajo Xvfb y Arti hizo el bootstrap; **sin hardware x86_64 real, sin sesión de escritorio real** ([linux-verification.md](../../linux-verification.md)) |
| Linux | ARM64 | AppImage, DEB, RPM | DEB compilado (contenedor Debian 12 arm64, 15,7 MiB) y el binario al estilo instalado arrancó bajo Xvfb; AppImage/RPM sin probar |
| Linux | x86_64 | Binario del daemon sin interfaz | compilado de forma cruzada desde macOS y compilado en un contenedor amd64; se ejecutó con Arti en vivo en contenedores limpios (`IsTor:true` a través de dos endpoints); no en hardware real |
| Linux | ARM64 | Binario del daemon sin interfaz | compilación desde código fuente, CLI, motor mock y ejecución con Arti en vivo verificados en un contenedor Debian 12 (como root y como usuario sin privilegios); sin paquete |
| Docker | linux/arm64 y linux/amd64 | Imagen | compilada, healthy e iniciada en ambas (amd64 bajo emulación); `--read-only` necesita `--tmpfs /tmp`; tráfico de Tor real a través de un contenedor sin probar |

### Qué contienen los paquetes de Linux

Los **DEB y RPM contienen solo el binario de escritorio** (`/usr/bin/cirquora-desktop`, iconos, el archivo desktop y un plugin de GStreamer). **No** contienen la CLI `cirquora`, el `cirquora-daemon` ni el helper del whole-system (`cirquora-netd`, `cirquora-restore`). Con ellos instalados, `cirquora` no está en tu PATH: compila la CLI y el daemon desde el código fuente (`cargo build --release --locked -p cirquora-daemon -p cirquora-cli`) o usa los binarios de `scripts/build.sh`. La aplicación de escritorio incorpora su propio manager, así que funciona sin el daemon; la CLI necesita un daemon, así que usa el modo de ejecución Background con un `cirquora-daemon` instalado por separado ([getting-started.md](getting-started.md)). El campo de mantenedor del paquete es un marcador de posición.

### Matriz del whole-system mode (experimental)

El helper todavía no forma parte de ningún paquete; consulta [system-mode-install.md](../../system-mode-install.md) y [system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources).

| Plataforma | Backend | Estado |
|---|---|---|
| Linux | nftables, enrutamiento por políticas, `ip tuntap` | Verificado ejecutándolo en un laboratorio de fugas con Docker (Debian 12, oráculo de captura de paquetes); scripts del instalador comprobados en contenedores; **nunca en una máquina o tarjeta de red real** ([system-mode-linux.md](../../system-mode-linux.md)) |
| macOS | pf, utun, `networksetup` | Solo compilado, con pruebas dry-run y unitarias; **nunca ejecutado contra un sistema real** ([system-mode-macos.md](../../system-mode-macos.md)) |
| Windows | WFP, Wintun | Solo compilado, con pruebas con fixtures y dry-run; **nunca ejecutado** ([system-mode-windows.md](../../system-mode-windows.md)) |

## Verificar las descargas

Cada versión incluirá `SHA256SUMS` y SBOM en CycloneDX (Rust y npm).

```sh
sha256sum -c SHA256SUMS --ignore-missing      # Linux
shasum -a 256 -c SHA256SUMS --ignore-missing  # macOS
Get-FileHash .\Cirquora_x64-setup.exe -Algorithm SHA256   # Windows PowerShell
```

Las sumas de verificación publicadas junto a los archivos protegen frente a la corrupción, no frente a una página de versiones comprometida. Las firmas de código (Authenticode de Windows, notarización de Apple) solo se mencionarán en las notas de la versión cuando realmente se hayan usado las credenciales correspondientes.

## Notas por plataforma

- **Windows**: la aplicación Tauri depende del runtime WebView2. Las compilaciones sin firmar provocan avisos de SmartScreen.
- **macOS**: las compilaciones sin firmar o sin notarizar las bloquea Gatekeeper hasta que se permitan explícitamente.
- **Linux**: AppImage necesita FUSE (o extracción); DEB/RPM requieren los paquetes de runtime de WebKitGTK 4.1 (el DEB declara `libwebkit2gtk-4.1-0`, `libgtk-3-0`, `libayatana-appindicator3-1`). Sin un bus de sesión D-Bus, la aplicación registra una advertencia y arranca sin protección de instancia única; sin un Secret Service (GNOME Keyring/KWallet/KeePassXC), guardar las credenciales del proxy en el llavero falla con un mensaje accionable, usa `CIRQUORA_SECRET_<REF>`. El socket IPC recurre a `/tmp/cirquora-<uid>/` cuando `XDG_RUNTIME_DIR` no está definido.

## Sin interfaz / Docker / systemd

Los ejemplos están en `deploy/` (`cirquora.service`, `docker-compose.example.yml`). La imagen de Docker se compiló en arm64 y amd64 y se inició (el motor Arti hizo el bootstrap); un contenedor con `--read-only` necesita `--tmpfs /tmp`. Las unidades de systemd superan `systemd-analyze verify` y se ejecutaron en un contenedor Debian 12 con systemd (arm64; amd64 emulado con un drop-in de Rosetta), pero no se han ejecutado en un host systemd real. Una unidad a nivel de usuario es `deploy/cirquora.user.service`; un instalador de LaunchAgent para macOS es `scripts/macos/install-service.sh` (verificado); consulta [service-install.md](../../service-install.md). Notas:

- Contenedores: el loopback dentro de un contenedor no es accesible desde el host; publicar puertos en el host expone los endpoints más allá del loopback y requiere la activación explícita del acceso externo con autenticación (consulta [design-notes.md](../../design-notes.md#security-boundaries)). Enlaza el puerto publicado a `127.0.0.1` en el host.
- Ejecútalo como un usuario sin privilegios; la unidad de systemd aplica opciones de sandboxing.

## Ubicación de los datos

Se resuelve en tiempo de ejecución según la convención de cada plataforma (Application Support en macOS, `%APPDATA%` en Windows, directorios XDG en Linux). `CIRQUORA_DATA_DIR` lo sobrescribe. `cirquora config path` imprime la vista que tiene la CLI de las rutas (consulta [getting-started.md](getting-started.md#dónde-se-guardan-los-datos)).

## Desinstalación

Elimina la aplicación y su directorio de datos. Los secretos almacenados en el llavero del sistema operativo con el nombre de servicio de Cirquora deben eliminarse por separado. Si instalaste el helper del whole-system, desconecta primero (o `cirquora system restore`) y luego ejecuta el desinstalador del helper (`scripts/system/uninstall-linux.sh`, `uninstall-macos.sh` o el script de Windows), que restaura la red antes de eliminar nada ([system-mode-install.md](../../system-mode-install.md)).
