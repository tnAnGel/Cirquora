# Cirquora 설치

영어 원문: [INSTALL.md](../../../INSTALL.md)

방법은 두 가지입니다. Releases 페이지에서 완성된 파일을 내려받거나(가장 쉬움), 소스 코드에서 직접 빌드하는 것입니다. 둘 중 하나만 고르면 됩니다.

> Cirquora는 베타(0.9.8)입니다. 설치 파일에는 서명이 없어서 macOS와 Windows가 처음 실행할 때 경고를 표시합니다. 정상적인 동작이며, 넘어가는 방법은 방법 1의 3단계에 있습니다.

## 목차

- [방법 1 릴리스 내려받기](#방법-1-릴리스-내려받기)
- [방법 2 소스에서 빌드하기](#방법-2-소스에서-빌드하기)
  - [macOS](#macos)
  - [Linux](#linux)
  - [Windows](#windows)
- [실행하고 동작 확인하기](#실행하고-동작-확인하기)
- [명령줄 전용 (창 없음)](#명령줄-전용-창-없음)
- [문제가 생겼을 때](#문제가-생겼을-때)
- [제거](#제거)

## 방법 1 릴리스 내려받기

1. [Releases 페이지](https://github.com/tnAnGel/Cirquora/releases)를 열고 가장 최신 버전을 선택합니다. 페이지가 비어 있으면 아직 릴리스가 없는 것이므로 [방법 2](#방법-2-소스에서-빌드하기)를 사용하십시오.
2. **Assets**에서 사용 중인 시스템에 맞는 파일을 내려받습니다.

   | 시스템 | 파일 |
   |---|---|
   | macOS, Apple Silicon (M1 이후) | `cirquora-<version>-macos-arm64.dmg` |
   | macOS, Intel | `cirquora-<version>-macos-x86_64.dmg` |
   | Windows 10/11 | `cirquora-<version>-windows-x86_64-setup.exe` |
   | Linux, Debian/Ubuntu | `cirquora-<version>-linux-x86_64.deb` (ARM: `linux-arm64`) |
   | Linux, Fedora/openSUSE | `cirquora-<version>-linux-x86_64.rpm` |
   | Linux, 공통 | `cirquora-<version>-linux-x86_64.AppImage` |

   Mac의 종류를 모르겠다면 Apple 메뉴 → **이 Mac에 관하여**를 엽니다. "Apple M1/M2/M3…"이면 arm64, "Intel"이면 x86_64입니다.
3. 설치합니다. 파일에 서명이 없으므로 시스템이 한 번 확인을 요구합니다.
   - **macOS:** DMG를 열어 Cirquora를 응용 프로그램으로 끌어다 놓고 실행해 봅니다. macOS가 거부하면 **시스템 설정 → 개인정보 보호 및 보안**으로 가서 아래로 스크롤한 뒤 **그래도 열기**를 클릭합니다. 앱이 "손상되었다"고 나오면 터미널에서 아래 명령을 한 번 실행하고 다시 여십시오.
     ```sh
     xattr -dr com.apple.quarantine /Applications/Cirquora.app
     ```
   - **Windows:** 설치 파일을 실행합니다. "Windows에서 PC를 보호했습니다"가 나타나면 **추가 정보 → 실행**을 클릭합니다.
   - **Linux:** `.deb`는 `sudo apt install ./cirquora-<version>-linux-x86_64.deb`를, `.rpm`은 `sudo dnf install ./cirquora-<version>-linux-x86_64.rpm`을 실행합니다. AppImage는 실행 권한을 주고 시작합니다.
     ```sh
     chmod +x cirquora-<version>-linux-x86_64.AppImage
     ./cirquora-<version>-linux-x86_64.AppImage
     ```
4. 선택 사항: 내려받은 파일을 확인합니다. 같은 릴리스의 `SHA256SUMS`를 파일 옆에 두고 `shasum -a 256 -c SHA256SUMS --ignore-missing`(macOS) 또는 `sha256sum -c SHA256SUMS --ignore-missing`(Linux)을 실행합니다. 자세한 내용과 Windows에서의 방법은 [docs/installing.md](../../installing.md)에 있습니다.

## 방법 2 소스에서 빌드하기

터미널을 사용합니다. macOS에서는 **터미널**(응용 프로그램 → 유틸리티), Windows에서는 **명령 프롬프트** 또는 PowerShell, Linux에서는 가지고 있는 터미널입니다. 명령은 한 줄씩 복사하십시오. `#`으로 시작하는 줄은 주석입니다.

### 먼저 필요한 것

| 도구 | 버전 | 구하는 방법 |
|---|---|---|
| Git | 아무 버전 | macOS: 아래의 Command Line Tools에 포함되어 있습니다. Linux: `sudo apt install git`. Windows: `winget install Git.Git`. |
| Rust | 1.94 이상 | [rustup.rs](https://rustup.rs): 그곳에 나온 한 줄짜리 설치 명령을 실행한 뒤 새 터미널을 엽니다. `rustc --version`으로 확인합니다. |
| Node.js | 20.19 이상 또는 22 LTS | [nodejs.org](https://nodejs.org)(LTS 버튼). `node --version`으로 확인합니다. Node 18은 동작하지 않습니다. 데스크톱 앱에만 필요합니다. |

그다음 OS별 시스템 구성 요소를 설치합니다.

### macOS

```sh
xcode-select --install            # 컴파일러와 git. 이미 설치되어 있다고 나오면 건너뜀
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
scripts/build.sh --yes
```

`--yes`를 주면 스크립트가 빠진 빌드 도구(Tauri 도구와 웹 의존성)를 직접 설치합니다. 첫 빌드는 모든 것을 처음부터 컴파일하므로 시간이 걸립니다(15~30분은 정상입니다). 스크립트는 빌드 로그 대신 진행 표시줄을 보여 주며, 각 단계의 전체 로그는 `dist/logs/`에 있습니다.

결과: `dist/<version>/macos-<arch>/`에 앱(`Cirquora.app`과 `.dmg`), 명령줄 도구 `cirquora`, `cirquora-daemon`이 들어 있습니다. 앱은 더블 클릭하거나 터미널에서 엽니다.

```sh
open dist/*/macos-*/Cirquora.app
```

### Linux

먼저 빌드용 패키지를 설치합니다(Debian/Ubuntu 기준. 다른 배포판은 [docs/building.md](../../building.md) 참고).

```sh
sudo apt update
sudo apt install -y git curl build-essential pkg-config libwebkit2gtk-4.1-dev \
  libayatana-appindicator3-dev librsvg2-dev libgtk-3-dev libssl-dev libxdo-dev patchelf
```

그다음 빌드합니다.

```sh
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
scripts/build.sh --yes
```

결과: `dist/<version>/linux-<arch>/`에 `.deb`, `.AppImage`(`rpm`이 설치되어 있으면 `.rpm`도), `cirquora`, `cirquora-daemon`이 들어 있습니다. `.deb`는 방법 1과 같이 설치하거나 AppImage를 실행하십시오.

창이 필요 없다면(예: 서버) GTK 패키지도 Node도 필요 없습니다. [명령줄 전용](#명령줄-전용-창-없음)을 참고하십시오.

### Windows

Windows는 아직 테스트하지 않았으므로 이 경로에는 작은 수정이 필요할 수 있습니다. 실패하는 부분이 있으면 알려 주십시오.

1. "C++를 사용한 데스크톱 개발" 워크로드와 함께 **Visual Studio Build Tools**를 설치합니다.
   ```bat
   winget install Microsoft.VisualStudio.2022.BuildTools
   ```
   Windows 11에는 WebView2 런타임이 이미 있습니다. Windows 10에서는 [Microsoft](https://developer.microsoft.com/microsoft-edge/webview2/)에서 받아야 할 수 있습니다.
2. 위 표대로 Rust(기본값인 MSVC 툴체인 사용)와 Node.js를 설치하고 **새** 명령 프롬프트를 엽니다.
3. 빌드합니다.
   ```bat
   git clone https://github.com/tnAnGel/Cirquora.git
   cd Cirquora
   scripts\build.bat --yes
   ```
   결과: `dist\<version>\windows-<arch>\`에 설치 프로그램(`.exe`, `.msi`), `cirquora.exe`, `cirquora-daemon.exe`가 들어 있습니다. Windows 빌드에는 whole-system 모드가 없고 프록시 풀만 있습니다.

빌드가 "경로가 너무 김" 오류로 멈추면 긴 경로를 한 번 활성화하십시오: `git config --global core.longpaths true`. 그리고 `C:\src`처럼 짧은 폴더에 클론하십시오.

### 그 밖의 빌드 옵션

```sh
scripts/build.sh --list                          # 이 컴퓨터에서 빌드할 수 있는 것
scripts/build.sh --component daemon,cli          # 명령줄 부분만 (Node도 GUI 패키지도 불필요)
scripts/build.sh linux-x86_64 --component daemon,cli   # 다른 시스템용 크로스 빌드
scripts/build.sh check                           # 서식, lint, 모든 테스트
```

자세한 내용: [docs/building.md](../../building.md), [docs/cross-compilation.md](../../cross-compilation.md).

## 실행하고 동작 확인하기

1. 앱을 시작합니다. **Proxies → New proxy**에서 프록시를 만들어 시작합니다(또는 **Home**에서 **Connect**를 누릅니다). 상태가 *Running*이 되고 출구 IP와 국가가 표시될 때까지 기다립니다.
2. 그 주소(예: `127.0.0.1:45801`)를 복사해 터미널에서 시험합니다.
   ```sh
   curl --proxy socks5h://127.0.0.1:45801 https://check.torproject.org/api/ip
   ```
   응답에 `"IsTor":true`가 들어 있어야 합니다. `socks5h`의 `h`가 중요합니다. 이름 조회도 Tor를 거치게 합니다.
3. 브라우저나 다른 프로그램에서 사용하려면 그 프로그램의 프록시 설정에 같은 SOCKS5 주소를 입력합니다. [docs/using-with-other-software.md](../../using-with-other-software.md)를 참고하십시오.

**Whole-system 모드**(컴퓨터의 모든 트래픽)는 실험적이며, 관리자 비밀번호로 helper를 한 번 설치해야 합니다. 먼저 [docs/system-mode.md](../../system-mode.md)를 읽으십시오. Linux에서만 검증되었으므로 macOS나 Windows에서는 아직 의존하지 마십시오.

## 명령줄 전용 (창 없음)

서버나 간단한 테스트에는 데스크톱 앱이 필요 없습니다.

```sh
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon &         # 이 터미널의 백그라운드에서 시작
target/release/cirquora status
```

서비스로 실행하기: [docs/getting-started.md의 systemd와 Docker](../../getting-started.md).

## 문제가 생겼을 때

| 증상 | 해결 |
|---|---|
| `command not found: cargo` 또는 `rustc` | Rust를 설치한 뒤 **새** 터미널을 열거나 `source ~/.cargo/env`를 실행합니다. |
| `rustc`가 너무 오래됨, "requires rustc 1.94" | `rustup update stable` |
| `styleText is not a function` 같은 Node 또는 Vite 오류 | Node가 너무 오래되었습니다. Node 20.19 이상 또는 22 LTS를 설치하십시오. |
| Linux: `Package webkit2gtk-4.1 was not found` | Linux 단계의 GTK/WebKit 패키지가 없습니다. |
| macOS: 앱이 "손상되었다" 또는 "열 수 없다"고 나옴 | 방법 1의 3단계에 있는 `xattr` 명령 또는 **그래도 열기**를 사용합니다. |
| 빌드가 중간에 실패함 | 오류에 적힌 로그 `dist/logs/<step>.log`를 엽니다. 마지막 몇 줄에 원인이 있습니다. 스크립트를 다시 실행하면 끝난 부분은 재사용됩니다. |
| 링크 중 메모리 부족 | 다른 프로그램을 닫으십시오. RAM이 8GB 미만이면 `--component daemon,cli`만 빌드하십시오. |

자세한 내용: [docs/troubleshooting.md](../../troubleshooting.md). 그래도 해결되지 않으면 OS, 실행한 명령, 로그의 마지막 몇 줄을 적어 [issue](https://github.com/tnAnGel/Cirquora/issues)를 열어 주십시오.

## 제거

앱은 평소 방식대로 삭제합니다(macOS는 응용 프로그램, Windows는 *앱*, Linux는 `sudo apt remove cirquora`). whole-system 모드용 백그라운드 서비스를 설치했다면 먼저 앱의 **Settings**에서 제거하거나 `cirquora system restore`를 실행하십시오. 정확한 절차는 [docs/installing.md](../../installing.md#uninstalling)를 참고하십시오. 데이터(프록시와 통계)는 그곳에 적힌 사용자 데이터 폴더에 보관됩니다. 완전히 정리하려면 그 폴더를 삭제하십시오.
