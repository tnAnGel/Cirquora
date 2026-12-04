# Instalar Cirquora

> Traducido del original en inglés: [INSTALL.md](../../../INSTALL.md). Si hay discrepancias, prevalece la versión en inglés.

Hay dos opciones: descargar un archivo ya preparado desde la página de Releases (lo más fácil) o compilarlo tú mismo a partir del código fuente. Elige una.

> Cirquora está en beta (0.9.8). Los instaladores no están firmados, así que macOS y Windows mostrarán una advertencia la primera vez que lo inicies. Es lo esperado, y el paso 3 de la primera opción explica cómo continuar.

## Contenido

- [Opción 1: descargar una versión](#opción-1-descargar-una-versión)
- [Opción 2: compilar desde el código fuente](#opción-2-compilar-desde-el-código-fuente)
  - [macOS](#macos)
  - [Linux](#linux)
  - [Windows](#windows)
- [Ejecutarlo y comprobar que funciona](#ejecutarlo-y-comprobar-que-funciona)
- [Solo línea de comandos (sin ventana)](#solo-línea-de-comandos-sin-ventana)
- [Algo ha salido mal](#algo-ha-salido-mal)
- [Desinstalar](#desinstalar)

## Opción 1: descargar una versión

1. Abre la [página de Releases](https://github.com/tnAnGel/Cirquora/releases) y elige la versión más reciente. Si la página está vacía, todavía no hay ninguna versión: usa la [opción 2](#opción-2-compilar-desde-el-código-fuente).
2. En **Assets**, descarga el archivo para tu sistema:

   | Sistema | Archivo |
   |---|---|
   | macOS, Apple Silicon (M1 y posteriores) | `cirquora-<version>-macos-arm64.dmg` |
   | macOS, Intel | `cirquora-<version>-macos-x86_64.dmg` |
   | Windows 10/11 | `cirquora-<version>-windows-x86_64-setup.exe` |
   | Linux, Debian/Ubuntu | `cirquora-<version>-linux-x86_64.deb` (ARM: `linux-arm64`) |
   | Linux, Fedora/openSUSE | `cirquora-<version>-linux-x86_64.rpm` |
   | Linux, cualquiera | `cirquora-<version>-linux-x86_64.AppImage` |

   ¿No sabes qué Mac tienes? Menú Apple → **Acerca de este Mac**: «Apple M1/M2/M3…» significa arm64, «Intel» significa x86_64.
3. Instálalo. Como el archivo no está firmado, el sistema te pedirá confirmación una vez:
   - **macOS:** abre el DMG, arrastra Cirquora a Aplicaciones e intenta abrirlo. Cuando macOS lo rechace, ve a **Ajustes del Sistema → Privacidad y seguridad**, desplázate hacia abajo y pulsa **Abrir igualmente**. Si dice que la app está «dañada», ejecuta esto una vez en Terminal y ábrela de nuevo:
     ```sh
     xattr -dr com.apple.quarantine /Applications/Cirquora.app
     ```
   - **Windows:** ejecuta el archivo de instalación. Cuando aparezca «Windows protegió su PC», pulsa **Más información → Ejecutar de todas formas**.
   - **Linux:** para un `.deb`, ejecuta `sudo apt install ./cirquora-<version>-linux-x86_64.deb`. Para un `.rpm`, ejecuta `sudo dnf install ./cirquora-<version>-linux-x86_64.rpm`. Un AppImage hay que hacerlo ejecutable e iniciarlo:
     ```sh
     chmod +x cirquora-<version>-linux-x86_64.AppImage
     ./cirquora-<version>-linux-x86_64.AppImage
     ```
4. Opcional: comprueba la descarga. Pon `SHA256SUMS` de la misma versión junto al archivo y ejecuta `shasum -a 256 -c SHA256SUMS --ignore-missing` (macOS) o `sha256sum -c SHA256SUMS --ignore-missing` (Linux). Los detalles y el método para Windows están en [docs/installing.md](../../installing.md).

## Opción 2: compilar desde el código fuente

Usarás una terminal. En macOS es **Terminal** (Aplicaciones → Utilidades), en Windows **Símbolo del sistema** o PowerShell, en Linux la que tengas. Copia los comandos uno a uno; las líneas que empiezan por `#` son comentarios.

### Lo que necesitas primero

| Herramienta | Versión | Cómo conseguirla |
|---|---|---|
| Git | cualquiera | macOS: viene con las Command Line Tools de abajo. Linux: `sudo apt install git`. Windows: `winget install Git.Git`. |
| Rust | 1.94 o posterior | [rustup.rs](https://rustup.rs): ejecuta el instalador de una línea que se muestra allí y abre una terminal nueva. Comprueba con `rustc --version`. |
| Node.js | 20.19 o posterior, o 22 LTS | [nodejs.org](https://nodejs.org) (el botón LTS). Comprueba con `node --version`. Node 18 no funciona. Solo lo necesita la aplicación de escritorio. |

Después, las partes del sistema, según el sistema operativo.

### macOS

```sh
xcode-select --install            # compiladores y git; sáltalo si dice que ya está instalado
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
scripts/build.sh --yes
```

`--yes` permite que el script instale por sí mismo las herramientas de compilación que falten (la herramienta de Tauri y las dependencias web). La primera compilación tarda, porque todo se compila desde cero (es normal que lleve de 15 a 30 minutos). El script muestra una barra de progreso en lugar de la salida de la compilación; el registro completo de cada paso está en `dist/logs/`.

Resultado: `dist/<version>/macos-<arch>/` contiene la app (`Cirquora.app` y un `.dmg`), la herramienta de línea de comandos `cirquora` y `cirquora-daemon`. Abre la app con doble clic o desde la terminal:

```sh
open dist/*/macos-*/Cirquora.app
```

### Linux

Instala primero los paquetes de compilación (Debian/Ubuntu; para otras distribuciones consulta [docs/building.md](../../building.md)):

```sh
sudo apt update
sudo apt install -y git curl build-essential pkg-config libwebkit2gtk-4.1-dev \
  libayatana-appindicator3-dev librsvg2-dev libgtk-3-dev libssl-dev libxdo-dev patchelf
```

Después compila:

```sh
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
scripts/build.sh --yes
```

Resultado: `dist/<version>/linux-<arch>/` contiene `.deb`, `.AppImage` (y `.rpm` si `rpm` está instalado), `cirquora` y `cirquora-daemon`. Instala el `.deb` como en la opción 1, o ejecuta el AppImage.

¿No necesitas ventana (un servidor, por ejemplo)? Entonces no hacen falta los paquetes de GTK ni Node. Consulta [Solo línea de comandos](#solo-línea-de-comandos-sin-ventana).

### Windows

Windows todavía no se ha probado, así que este camino puede necesitar pequeños arreglos. Por favor, informa de cualquier fallo.

1. Instala las **Visual Studio Build Tools** con la carga de trabajo «Desarrollo para el escritorio con C++»:
   ```bat
   winget install Microsoft.VisualStudio.2022.BuildTools
   ```
   Windows 11 ya incluye el runtime de WebView2; en Windows 10 puede que tengas que descargarlo de [Microsoft](https://developer.microsoft.com/microsoft-edge/webview2/).
2. Instala Rust (con la cadena de herramientas MSVC, que es la predeterminada) y Node.js como en la tabla de arriba, y abre un Símbolo del sistema **nuevo**.
3. Compila:
   ```bat
   git clone https://github.com/tnAnGel/Cirquora.git
   cd Cirquora
   scripts\build.bat --yes
   ```
   Resultado: `dist\<version>\windows-<arch>\` con el instalador (`.exe`, `.msi`), `cirquora.exe` y `cirquora-daemon.exe`. Las compilaciones para Windows no tienen modo de todo el sistema, solo el pool de proxies.

Si la compilación se detiene con un error «path too long» (ruta demasiado larga), activa las rutas largas una sola vez: `git config --global core.longpaths true`, y clona en una carpeta corta como `C:\src`.

### Otras opciones de compilación

```sh
scripts/build.sh --list                          # qué puede compilar este equipo
scripts/build.sh --component daemon,cli          # solo las partes de línea de comandos (sin Node ni paquetes de GUI)
scripts/build.sh linux-x86_64 --component daemon,cli   # compilación cruzada para otro sistema
scripts/build.sh check                           # formato, lint y todas las pruebas
```

Más información: [docs/building.md](../../building.md) y [docs/cross-compilation.md](../../cross-compilation.md).

## Ejecutarlo y comprobar que funciona

1. Inicia la app. En **Proxies → New proxy**, crea un proxy e inícialo (o pulsa **Connect** en **Home**). Espera a que su estado sea *Running* y muestre una IP de salida y un país.
2. Copia su dirección (por ejemplo, `127.0.0.1:45801`) y pruébala desde una terminal:
   ```sh
   curl --proxy socks5h://127.0.0.1:45801 https://check.torproject.org/api/ip
   ```
   La respuesta debería contener `"IsTor":true`. La `h` de `socks5h` importa: hace que la resolución de nombres también pase por Tor.
3. Para usarlo en un navegador o en cualquier otro programa, configura la misma dirección SOCKS5 en los ajustes de proxy de ese programa. Consulta [docs/using-with-other-software.md](../../using-with-other-software.md).

El **modo de todo el sistema** (todo el tráfico del equipo) es experimental y requiere instalar una sola vez un helper con contraseña de administrador. Lee antes [docs/system-mode.md](../../system-mode.md). Solo se ha verificado en Linux; todavía no cuentes con él en macOS ni en Windows.

## Solo línea de comandos (sin ventana)

Para un servidor o una prueba rápida no necesitas la aplicación de escritorio:

```sh
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon &         # arranca en segundo plano en esta terminal
target/release/cirquora status
```

Ejecutarlo como servicio: [systemd y Docker en docs/getting-started.md](../../getting-started.md).

## Algo ha salido mal

| Síntoma | Solución |
|---|---|
| `command not found: cargo` o `rustc` | Abre una terminal **nueva** después de instalar Rust, o ejecuta `source ~/.cargo/env`. |
| `rustc` demasiado antiguo, «requires rustc 1.94» | `rustup update stable` |
| Errores de Node o Vite como `styleText is not a function` | Node es demasiado antiguo. Instala Node 20.19+ o 22 LTS. |
| Linux: `Package webkit2gtk-4.1 was not found` | Faltan los paquetes de GTK/WebKit del paso de Linux. |
| macOS: la app «está dañada» o «no se puede abrir» | El comando `xattr` o **Abrir igualmente** de la opción 1, paso 3. |
| La compilación falló a mitad | Abre el registro que indica el error, `dist/logs/<step>.log`; las últimas líneas muestran el motivo. Vuelve a ejecutar el script: las partes terminadas se reutilizan. |
| Sin memoria al enlazar | Cierra otros programas; con menos de 8 GB de RAM, compila solo `--component daemon,cli`. |

Más información: [docs/troubleshooting.md](../../troubleshooting.md). Si sigues atascado, abre un [issue](https://github.com/tnAnGel/Cirquora/issues) con el sistema operativo, el comando y las últimas líneas del registro.

## Desinstalar

Elimina la app de la forma habitual (Aplicaciones en macOS, *Aplicaciones* en Windows, `sudo apt remove cirquora` en Linux). Si instalaste el servicio en segundo plano para el modo de todo el sistema, quítalo antes desde **Settings** en la app, o ejecuta `cirquora system restore`; los pasos exactos están en [docs/installing.md](../../installing.md#uninstalling). Tus datos (proxies y estadísticas) se guardan en la carpeta de datos de usuario indicada allí; bórrala para una limpieza completa.
