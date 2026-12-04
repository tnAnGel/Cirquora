> 영어 원문을 번역한 문서입니다. 내용이 다를 경우 영어 버전이 우선합니다.

# 설치

상태: **아직 릴리스가 없습니다.** Cirquora는 프리알파이므로 소스에서 빌드해야 합니다([getting-started.md](getting-started.md)와 [building.md](../../building.md) 참고). 이 문서는 게시될 산출물, 검증 방법, 플랫폼 검증 매트릭스를 정의합니다. 아래에 "verified"로 표시되기 전까지는 어떤 플랫폼도 지원되는 것으로 간주하지 마십시오. Whole-system mode(실험적)에는 아래에 별도의 매트릭스가 있습니다.

## 목차

- [검증 매트릭스](#검증-매트릭스)
- [다운로드 검증하기](#다운로드-검증하기)
- [플랫폼별 참고 사항](#플랫폼별-참고-사항)
- [헤드리스 / Docker / systemd](#헤드리스--docker--systemd)
- [데이터 위치](#데이터-위치)
- [제거하기](#제거하기)

## 검증 매트릭스

"Verified"는 릴리스 워크플로가 빌드를 생성하고, 해당 플랫폼의 실제 하드웨어나 깨끗한 VM에 설치하여, 핵심 시나리오(데몬/앱 시작, 엔드포인트 생성, 모의 또는 실제 백엔드를 통한 요청 프록시, 정상 종료)를 실행했다는 뜻입니다. 어떤 플랫폼에서도 **설치 패키지**는 검증되지 않았습니다. 패키지와는 별개로, macOS(Apple Silicon)에서는 소스 빌드로 데몬, CLI, 실제 네트워크에 대한 두 Tor 백엔드, 디버그 데스크톱 빌드를 실행했습니다.

| 플랫폼 | 아키텍처 | 패키지 | 상태 |
|---|---|---|---|
| Windows 10/11 | x86_64 | NSIS, MSI | 테스트되지 않음 |
| Windows 11 | ARM64 | NSIS, MSI | 테스트되지 않음 |
| macOS | Apple Silicon | DMG | 헤드리스로 빌드; DMG를 마운트하고, 복사본에서 앱을 실행했으며, 엔진이 Ready에 도달하고, 정상 종료됨; ad hoc 서명만 됨([macos-verification.md](../../macos-verification.md) 참고); 패키지된 앱에서 엔드포인트를 통한 프록시는 확인하지 않음 |
| macOS | Intel | DMG | 테스트되지 않음 |
| Linux | x86_64 | AppImage, DEB, RPM | 에뮬레이션 환경의 깨끗한 amd64 컨테이너(Debian 12, Ubuntu 24.04, Fedora; AppImage는 압축 해제)에서 빌드 및 설치했고, 앱이 Xvfb에서 시작되어 Arti를 부트스트랩함; **실제 x86_64 하드웨어도, 실제 데스크톱 세션도 없음**([linux-verification.md](../../linux-verification.md)) |
| Linux | ARM64 | AppImage, DEB, RPM | DEB를 빌드했고(Debian 12 arm64 컨테이너, 15.7 MiB) 설치된 형태의 바이너리가 Xvfb에서 시작됨; AppImage/RPM은 테스트되지 않음 |
| Linux | x86_64 | 헤드리스 데몬 바이너리 | macOS에서 크로스 빌드하고 amd64 컨테이너에서 빌드; 깨끗한 컨테이너에서 실제 Arti로 실행됨(엔드포인트 두 개를 통해 `IsTor:true`); 실제 하드웨어에서는 아님 |
| Linux | ARM64 | 헤드리스 데몬 바이너리 | Debian 12 컨테이너(root와 권한 없는 사용자 모두)에서 소스 빌드, CLI, 모의 엔진, 실제 Arti 실행 검증됨; 패키지 없음 |
| Docker | linux/arm64 및 linux/amd64 | 이미지 | 양쪽 모두에서 빌드, 정상 상태 확인, 시작됨(amd64는 에뮬레이션); `--read-only`에는 `--tmpfs /tmp`가 필요; 컨테이너를 통한 실제 Tor 트래픽은 테스트되지 않음 |

### Linux 패키지의 내용

**DEB와 RPM에는 데스크톱 바이너리만** 들어 있습니다(`/usr/bin/cirquora-desktop`, 아이콘, 데스크톱 파일, GStreamer 플러그인). `cirquora` CLI, `cirquora-daemon`, whole-system helper(`cirquora-netd`, `cirquora-restore`)는 **포함되어 있지 않습니다**. 이들을 설치해도 `cirquora`는 PATH에 없으므로, CLI와 데몬을 소스에서 빌드하거나(`cargo build --release --locked -p cirquora-daemon -p cirquora-cli`) `scripts/build.sh`의 바이너리를 사용하십시오. 데스크톱 앱은 자체 매니저를 내장하고 있어 데몬 없이도 동작하지만, CLI에는 데몬이 필요하므로 별도로 설치한 `cirquora-daemon`과 함께 Background 실행 모드를 사용하십시오([getting-started.md](getting-started.md)). 패키지 관리자(maintainer) 필드는 자리 표시자입니다.

### Whole-system mode 매트릭스(실험적)

helper는 아직 어떤 패키지에도 포함되어 있지 않습니다. [system-mode-install.md](../../system-mode-install.md)와 [system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources)를 참고하십시오.

| 플랫폼 | 백엔드 | 상태 |
|---|---|---|
| Linux | nftables, 정책 라우팅, `ip tuntap` | Docker 누출 랩(Debian 12, 패킷 캡처 오라클)에서 실행으로 검증됨; 설치 스크립트는 컨테이너에서 확인됨; **실제 머신이나 NIC에서는 한 번도 실행하지 않음**([system-mode-linux.md](../../system-mode-linux.md)) |
| macOS | pf, utun, `networksetup` | 컴파일, 드라이런, 단위 테스트만 수행; **실제 시스템에서는 한 번도 실행하지 않음**([system-mode-macos.md](../../system-mode-macos.md)) |
| Windows | WFP, Wintun | 컴파일, 픽스처 및 드라이런 테스트만 수행; **실행한 적 없음**([system-mode-windows.md](../../system-mode-windows.md)) |

## 다운로드 검증하기

각 릴리스에는 `SHA256SUMS`와 CycloneDX SBOM(Rust 및 npm)이 포함됩니다.

```sh
sha256sum -c SHA256SUMS --ignore-missing      # Linux
shasum -a 256 -c SHA256SUMS --ignore-missing  # macOS
Get-FileHash .\Cirquora_x64-setup.exe -Algorithm SHA256   # Windows PowerShell
```

파일 옆에 게시된 체크섬은 손상으로부터 보호할 뿐, 침해된 릴리스 페이지로부터는 보호하지 못합니다. 코드 서명(Windows Authenticode, Apple 공증)은 해당 자격 증명이 실제로 사용되었을 때에만 릴리스 노트에 언급됩니다.

## 플랫폼별 참고 사항

- **Windows**: Tauri 앱은 WebView2 런타임에 의존합니다. 서명되지 않은 빌드는 SmartScreen 경고를 발생시킵니다.
- **macOS**: 서명되지 않았거나 공증되지 않은 빌드는 명시적으로 허용하기 전까지 Gatekeeper가 차단합니다.
- **Linux**: AppImage에는 FUSE(또는 압축 해제)가 필요하며, DEB/RPM에는 WebKitGTK 4.1 런타임 패키지가 필요합니다(DEB는 `libwebkit2gtk-4.1-0`, `libgtk-3-0`, `libayatana-appindicator3-1`을 선언합니다). D-Bus 세션 버스가 없으면 앱은 경고를 기록하고 단일 인스턴스 보호 없이 시작하며, Secret Service(GNOME Keyring/KWallet/KeePassXC)가 없으면 프록시 자격 증명을 키체인에 저장하는 데 실패하고 조치 방법이 포함된 메시지를 표시하므로 `CIRQUORA_SECRET_<REF>`를 사용하십시오. `XDG_RUNTIME_DIR`가 설정되지 않은 경우 IPC 소켓은 `/tmp/cirquora-<uid>/`로 대체됩니다.

## 헤드리스 / Docker / systemd

예제는 `deploy/`(`cirquora.service`, `docker-compose.example.yml`)에 있습니다. Docker 이미지는 arm64와 amd64에서 빌드되어 시작되었으며(Arti 엔진이 부트스트랩됨), `--read-only` 컨테이너에는 `--tmpfs /tmp`가 필요합니다. systemd 유닛은 `systemd-analyze verify`를 통과했고 systemd가 있는 Debian 12 컨테이너에서 실행되었지만(arm64이며, 에뮬레이션된 amd64는 Rosetta drop-in 사용), 실제 systemd 호스트에서는 실행된 적이 없습니다. 사용자 수준 유닛은 `deploy/cirquora.user.service`이고, macOS LaunchAgent 설치 스크립트는 `scripts/macos/install-service.sh`(검증됨)이며, [service-install.md](../../service-install.md)를 참고하십시오. 참고 사항:

- 컨테이너: 컨테이너 내부의 루프백은 호스트에서 접근할 수 없습니다. 포트를 호스트에 게시하면 엔드포인트가 루프백 밖으로 노출되므로 인증을 포함한 명시적 외부 접근 옵트인이 필요합니다([design-notes.md](../../design-notes.md#security-boundaries) 참고). 게시된 포트는 호스트의 `127.0.0.1`에 바인딩하십시오.
- 권한이 없는 사용자로 실행하십시오. systemd 유닛은 샌드박싱 옵션을 적용합니다.

## 데이터 위치

플랫폼 관례에 따라 런타임에 결정됩니다(macOS는 Application Support, Windows는 `%APPDATA%`, Linux는 XDG 디렉터리). `CIRQUORA_DATA_DIR`로 재정의할 수 있습니다. `cirquora config path`는 CLI가 보는 경로를 출력합니다([getting-started.md](getting-started.md#데이터-위치) 참고).

## 제거하기

애플리케이션과 데이터 디렉터리를 삭제하십시오. OS 키체인에 Cirquora 서비스 이름으로 저장된 비밀 정보는 별도로 삭제해야 합니다. whole-system helper를 설치했다면 먼저 연결을 해제하고(또는 `cirquora system restore`), 그다음 helper의 제거 스크립트(`scripts/system/uninstall-linux.sh`, `uninstall-macos.sh` 또는 Windows 스크립트)를 실행하십시오. 이 스크립트는 무엇이든 제거하기 전에 네트워크를 복구합니다([system-mode-install.md](../../system-mode-install.md)).
