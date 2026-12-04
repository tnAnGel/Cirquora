# Установка Cirquora

> Перевод с английского оригинала: [INSTALL.md](../../../INSTALL.md). При расхождениях приоритет у английской версии.

Есть два способа: скачать готовый файл со страницы Releases (проще всего) или собрать программу самостоятельно из исходного кода. Выберите один.

> Cirquora находится в бете (0.9.8). Установщики не подписаны, поэтому при первом запуске macOS и Windows покажут предупреждение. Так и должно быть, а как его обойти, описано в шаге 3 первого способа.

## Содержание

- [Способ 1: скачать готовый релиз](#способ-1-скачать-готовый-релиз)
- [Способ 2: собрать из исходников](#способ-2-собрать-из-исходников)
  - [macOS](#macos)
  - [Linux](#linux)
  - [Windows](#windows)
- [Запуск и проверка работы](#запуск-и-проверка-работы)
- [Только командная строка (без окна)](#только-командная-строка-без-окна)
- [Что-то пошло не так](#что-то-пошло-не-так)
- [Удаление](#удаление)

## Способ 1: скачать готовый релиз

1. Откройте [страницу Releases](https://github.com/tnAnGel/Cirquora/releases) и возьмите самую новую версию. Если страница пуста, релиза пока нет: используйте [способ 2](#способ-2-собрать-из-исходников).
2. В разделе **Assets** скачайте файл для вашей системы:

   | Система | Файл |
   |---|---|
   | macOS, Apple Silicon (M1 и новее) | `cirquora-<version>-macos-arm64.dmg` |
   | macOS, Intel | `cirquora-<version>-macos-x86_64.dmg` |
   | Windows 10/11 | `cirquora-<version>-windows-x86_64-setup.exe` |
   | Linux, Debian/Ubuntu | `cirquora-<version>-linux-x86_64.deb` (ARM: `linux-arm64`) |
   | Linux, Fedora/openSUSE | `cirquora-<version>-linux-x86_64.rpm` |
   | Linux, любой | `cirquora-<version>-linux-x86_64.AppImage` |

   Не знаете, какой у вас Mac? Меню Apple → **Об этом Mac**: «Apple M1/M2/M3…» означает arm64, «Intel» означает x86_64.
3. Установите программу. Файл не подписан, поэтому система один раз попросит подтверждение:
   - **macOS:** откройте DMG, перетащите Cirquora в «Программы» и попробуйте запустить. Когда macOS откажет, зайдите в **Системные настройки → Конфиденциальность и безопасность**, прокрутите вниз и нажмите **Всё равно открыть**. Если система пишет, что приложение «повреждено», выполните один раз в Терминале эту команду и откройте приложение снова:
     ```sh
     xattr -dr com.apple.quarantine /Applications/Cirquora.app
     ```
   - **Windows:** запустите установочный файл. Когда появится «Windows защитила ваш компьютер», нажмите **Подробнее → Выполнить в любом случае**.
   - **Linux:** для `.deb` выполните `sudo apt install ./cirquora-<version>-linux-x86_64.deb`. Для `.rpm` выполните `sudo dnf install ./cirquora-<version>-linux-x86_64.rpm`. AppImage нужно сделать исполняемым и запустить:
     ```sh
     chmod +x cirquora-<version>-linux-x86_64.AppImage
     ./cirquora-<version>-linux-x86_64.AppImage
     ```
4. По желанию проверьте загрузку. Положите `SHA256SUMS` из того же релиза рядом с файлом и выполните `shasum -a 256 -c SHA256SUMS --ignore-missing` (macOS) или `sha256sum -c SHA256SUMS --ignore-missing` (Linux). Подробности и способ для Windows есть в [docs/installing.md](../../installing.md).

## Способ 2: собрать из исходников

Понадобится терминал. В macOS это **Терминал** (Программы → Утилиты), в Windows **Командная строка** или PowerShell, в Linux любой, какой есть. Копируйте команды по одной; строки, начинающиеся с `#`, это комментарии.

### Что нужно заранее

| Инструмент | Версия | Как получить |
|---|---|---|
| Git | любая | macOS: идёт вместе с Command Line Tools ниже. Linux: `sudo apt install git`. Windows: `winget install Git.Git`. |
| Rust | 1.94 или новее | [rustup.rs](https://rustup.rs): запустите показанный там однострочный установщик, затем откройте новый терминал. Проверка: `rustc --version`. |
| Node.js | 20.19 или новее, либо 22 LTS | [nodejs.org](https://nodejs.org) (кнопка LTS). Проверка: `node --version`. Node 18 не подходит. Нужен только для десктопного приложения. |

Дальше системные компоненты для вашей ОС.

### macOS

```sh
xcode-select --install            # компиляторы и git; пропустите, если сказано, что уже установлено
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
scripts/build.sh --yes
```

`--yes` разрешает скрипту самому доустановить недостающие вспомогательные инструменты сборки (инструмент Tauri и веб-зависимости). Первая сборка идёт долго, потому что всё компилируется с нуля (15–30 минут нормально). Вместо вывода сборки скрипт показывает индикатор прогресса; полный лог каждого шага лежит в `dist/logs/`.

Результат: в `dist/<version>/macos-<arch>/` будут приложение (`Cirquora.app` и `.dmg`), консольная утилита `cirquora` и `cirquora-daemon`. Откройте приложение двойным щелчком или из терминала:

```sh
open dist/*/macos-*/Cirquora.app
```

### Linux

Сначала установите пакеты для сборки (Debian/Ubuntu; для других дистрибутивов см. [docs/building.md](../../building.md)):

```sh
sudo apt update
sudo apt install -y git curl build-essential pkg-config libwebkit2gtk-4.1-dev \
  libayatana-appindicator3-dev librsvg2-dev libgtk-3-dev libssl-dev libxdo-dev patchelf
```

Затем соберите:

```sh
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
scripts/build.sh --yes
```

Результат: в `dist/<version>/linux-<arch>/` будут `.deb`, `.AppImage` (и `.rpm`, если установлен `rpm`), `cirquora` и `cirquora-daemon`. Установите `.deb`, как в способе 1, или запустите AppImage.

Окно не нужно (например, на сервере)? Тогда пакеты GTK и Node не требуются. См. [Только командная строка](#только-командная-строка-без-окна).

### Windows

Windows пока не тестировалась, поэтому в этом способе могут понадобиться небольшие правки. Сообщайте обо всём, что не сработало.

1. Установите **Visual Studio Build Tools** с рабочей нагрузкой «Разработка классических приложений на C++»:
   ```bat
   winget install Microsoft.VisualStudio.2022.BuildTools
   ```
   В Windows 11 среда WebView2 уже есть; для Windows 10 её, возможно, придётся скачать у [Microsoft](https://developer.microsoft.com/microsoft-edge/webview2/).
2. Установите Rust (с набором инструментов MSVC, он выбран по умолчанию) и Node.js, как в таблице выше, и откройте **новую** командную строку.
3. Соберите:
   ```bat
   git clone https://github.com/tnAnGel/Cirquora.git
   cd Cirquora
   scripts\build.bat --yes
   ```
   Результат: в `dist\<version>\windows-<arch>\` будут установщик (`.exe`, `.msi`), `cirquora.exe` и `cirquora-daemon.exe`. В сборках для Windows нет режима «вся система», только пул прокси.

Если сборка останавливается с ошибкой «path too long» (слишком длинный путь), один раз включите длинные пути: `git config --global core.longpaths true`, и клонируйте в короткую папку, например `C:\src`.

### Другие варианты сборки

```sh
scripts/build.sh --list                          # что этот компьютер может собрать
scripts/build.sh --component daemon,cli          # только консольные части (без Node и пакетов GUI)
scripts/build.sh linux-x86_64 --component daemon,cli   # кросс-сборка для другой системы
scripts/build.sh check                           # форматирование, линтер и все тесты
```

Подробнее: [docs/building.md](../../building.md) и [docs/cross-compilation.md](../../cross-compilation.md).

## Запуск и проверка работы

1. Запустите приложение. В разделе **Proxies → New proxy** создайте прокси и запустите его (или нажмите **Connect** на **Home**). Дождитесь статуса *Running*, выходного IP и страны.
2. Скопируйте его адрес (например, `127.0.0.1:45801`) и проверьте из терминала:
   ```sh
   curl --proxy socks5h://127.0.0.1:45801 https://check.torproject.org/api/ip
   ```
   В ответе должно быть `"IsTor":true`. Буква `h` в `socks5h` важна: благодаря ей разрешение имён тоже идёт через Tor.
3. Чтобы использовать прокси в браузере или другой программе, укажите тот же адрес SOCKS5 в настройках прокси этой программы. См. [docs/using-with-other-software.md](../../using-with-other-software.md).

**Режим «вся система»** (весь трафик компьютера) экспериментальный и требует однократной установки помощника с паролем администратора. Сначала прочитайте [docs/system-mode.md](../../system-mode.md). Он проверен только в Linux; в macOS и Windows пока не рассчитывайте на него.

## Только командная строка (без окна)

Для сервера или быстрой проверки десктопное приложение не нужно:

```sh
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon &         # запускается в фоне этого терминала
target/release/cirquora status
```

Запуск как службы: [systemd и Docker в docs/getting-started.md](../../getting-started.md).

## Что-то пошло не так

| Симптом | Что делать |
|---|---|
| `command not found: cargo` или `rustc` | Откройте **новый** терминал после установки Rust или выполните `source ~/.cargo/env`. |
| `rustc` слишком старый, «requires rustc 1.94» | `rustup update stable` |
| Ошибки Node или Vite вроде `styleText is not a function` | Node слишком старый. Установите Node 20.19+ или 22 LTS. |
| Linux: `Package webkit2gtk-4.1 was not found` | Не установлены пакеты GTK/WebKit из шага для Linux. |
| macOS: приложение «повреждено» или «не удаётся открыть» | Команда `xattr` или **Всё равно открыть** из способа 1, шаг 3. |
| Сборка упала где-то посередине | Откройте лог, названный в ошибке, `dist/logs/<step>.log`; причина указана в последних строках. Запустите скрипт ещё раз: готовые части используются повторно. |
| Не хватает памяти при компоновке | Закройте другие программы; при объёме ОЗУ меньше 8 ГБ собирайте только `--component daemon,cli`. |

Подробнее: [docs/troubleshooting.md](../../troubleshooting.md). Если проблема не решается, откройте [issue](https://github.com/tnAnGel/Cirquora/issues), указав ОС, команду и последние строки лога.

## Удаление

Удалите приложение обычным способом (папка «Программы» в macOS, *Приложения* в Windows, `sudo apt remove cirquora` в Linux). Если вы устанавливали фоновую службу для режима «вся система», сначала удалите её в **Settings** приложения или выполните `cirquora system restore`; точные шаги есть в [docs/installing.md](../../installing.md#uninstalling). Ваши данные (прокси и статистика) хранятся в папке пользовательских данных, указанной там же; для полной очистки удалите её.
