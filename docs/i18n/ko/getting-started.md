> 영어 원문을 번역한 문서입니다. 내용이 다를 경우 영어 버전이 우선합니다.

# 시작하기

Cirquora는 **프리알파 단계이며 아직 릴리스가 없으므로** 소스에서 직접 빌드해야 합니다. 이 문서는 새로 체크아웃한 상태에서 동작하는 로컬 프록시까지의 과정을 안내합니다. 데스크톱 앱이 검증된 환경은 macOS(Apple Silicon)뿐이며 데몬과 CLI는 Linux 컨테이너에서도 실행해 보았고, 다른 시스템의 절차는 빌드 도구가 문서화한 내용이고 테스트되지 않았음을 표시했습니다.

## 목차

- [필요한 것](#필요한-것)
- [운영 체제별 설치](#운영-체제별-설치)
- [경로 1: 데스크톱 앱](#경로-1-데스크톱-앱)
- [경로 2: 데몬과 CLI](#경로-2-데몬과-cli)
- [Docker](#docker)
- [서비스로 실행하기 (systemd)](#서비스로-실행하기-systemd)
- [첫 요청 보내기](#첫-요청-보내기)
- [데이터 위치](#데이터-위치)
- [제거하기](#제거하기)
- [다음 단계](#다음-단계)

## 필요한 것

| 도구 | 버전 | 용도 |
|---|---|---|
| Rust | stable(`rust-toolchain.toml` 참고), MSRV 1.94 | 전체 |
| Node.js | 현재 LTS | 데스크톱 UI |
| Tauri CLI | `^2` (`cargo install tauri-cli --version "^2" --locked`) | 데스크톱 앱 |
| `tor` 바이너리, 0.4.7 이상 | 선택 사항 | C Tor 백엔드를 선택하는 경우에만 필요 |
| `curl` | 아무 버전 | 프록시 시험 |

기본 백엔드는 **Arti**이며 빌드에 포함되어 있으므로 Tor를 따로 설치할 필요가 없습니다.

## 운영 체제별 설치

| OS | 상태 | 비고 |
|---|---|---|
| macOS (Apple Silicon) | **검증됨**(개발 플랫폼) | Xcode Command Line Tools가 필요합니다. 데몬, CLI, 디버그 데스크톱 빌드를 실행해 보았습니다. Intel macOS는 테스트되지 않았습니다. |
| Linux (x86_64, ARM64) | 데몬과 CLI는 Debian 12 컨테이너에서 실행(실제 Arti, x86_64는 에뮬레이션); 데스크톱 앱은 Xvfb에서 시작; **실제 데스크톱 세션은 없음** | C 툴체인과 `pkg-config`가 필요하며, 데스크톱 앱에는 WebKitGTK 4.1, libsoup 3, librsvg, appindicator 개발 패키지도 필요합니다([Tauri 2 사전 요구 사항](https://v2.tauri.app/start/prerequisites/) 참고). 데몬과 CLI에는 GUI 패키지가 필요하지 않습니다. |
| Windows 10/11 (x86_64, ARM64) | 크로스 컴파일만 했으며 **실행한 적 없음** | 데스크톱 앱에는 MSVC Build Tools와 WebView2 런타임이 필요합니다. IPC 명명된 파이프 전송은 Windows에서 실행된 적이 없습니다. |

미리 빌드된 설치 프로그램(DMG, NSIS, MSI, AppImage, DEB, RPM)은 릴리스 워크플로의 목표이지만 **게시된 릴리스는 없습니다**. 검증 매트릭스는 [installing.md](installing.md)와 [release-process.md](../../release-process.md)를 참고하십시오.

소스를 받습니다.

```sh
git clone <repository-url> Cirquora
cd Cirquora
```

## 경로 1: 데스크톱 앱

```sh
cd apps/desktop/ui && npm ci          # 최초 1회
cd ../src-tauri
cargo install tauri-cli --version "^2" --locked   # 최초 1회
cargo tauri dev                       # 개발용 창
cargo tauri build                     # 플랫폼 번들 (docs/building.md 참고)
```

0. 선택 사항: 첫 화면은 **Home**입니다. *Proxy pool*을 선택하고 **Connect**를 누르면 엔진과 프록시가 한 번에 시작됩니다. *Whole system*에는 권한 있는 helper가 필요하며 실험적입니다([system-mode.md](system-mode.md)).
1. **Overview**를 열고 **Start engine**을 누릅니다. 첫 실행 시 Arti 부트스트랩은 몇 초에서 1분 이내가 걸립니다.
2. **Proxies -> New proxy**를 열어 이름을 입력하고 **Suggest free port**를 누른 다음 생성합니다. 풀 전체를 만들려면 **New proxy** 옆의 화살표 -> **New group of proxies...**를 사용하여 한 번에 최대 200개를 생성하십시오([풀 만들기](user-guide.md#풀-만들기) 참고).
3. 해당 행의 재생 아이콘을 누릅니다. 상태가 Starting, Ready, Healthy 순으로 바뀌며, 첫 프로브 이후 출구 IP와 국가가 표시됩니다.
4. 행 메뉴나 인스펙터에서 엔드포인트(`127.0.0.1:PORT`)를 복사하여 SOCKS5 또는 HTTP 프록시로 사용합니다.

실행 모드(Settings -> General): **Desktop**은 창을 닫으면 모든 엔드포인트를 중지합니다. **Background**는 엔드포인트를 계속 실행하는 데몬을 시작하며, 이후 창은 IPC로 데몬과 통신합니다. 변경 사항은 다음 시작 때 적용됩니다. 전체 안내는 [사용자 가이드](user-guide.md)를 참고하십시오.

## 경로 2: 데몬과 CLI

```sh
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon          # 포그라운드 실행. 중지하려면 Ctrl-C 또는 `cirquora daemon stop`
```

다른 터미널에서 다음을 실행합니다.

```sh
alias cirquora=target/release/cirquora
cirquora status
cirquora config import pool.json        # 프로필로 엔드포인트 생성 (아래 참고)
cirquora start --all                    # Tor 엔진이 중지되어 있으면 함께 시작
cirquora list
```

`start --all`은 엔드포인트마다 한 줄을 출력합니다(`ok    pool-1 (127.0.0.1:10801) -> ready`). 몇 초 후 `list`는 이들을 출구 국가, 출구 IP, `unique`와 함께 `healthy`로 표시합니다. `cirquora rotate pool-1`로 하나를 교체할 수 있습니다. 이 절과 [CLI 레퍼런스](cli.md)의 명령은 실제 데몬(모의 엔진, 가짜 출구 IP)을 상대로 실행했습니다.

CLI에는 "엔드포인트 생성" 명령이 없습니다. 엔드포인트는 UI에서 만들거나 프로필을 가져와서 생성합니다. 엔드포인트 3개로 구성한 최소 프로필은 다음과 같습니다.

```json
{"schema_version":1,"proxies":[
 {"id":"p1","name":"pool-1","listen_ip":"127.0.0.1","listen_port":10801,"protocol":"socks5"},
 {"id":"p2","name":"pool-2","listen_ip":"127.0.0.1","listen_port":10802,"protocol":"socks5"},
 {"id":"p3","name":"pool-3","listen_ip":"127.0.0.1","listen_port":10803,"protocol":"http_connect"}]}
```

먼저 `cirquora config validate pool.json` 또는 `config import pool.json --dry-run`으로 검증하십시오. 프로필 필드는 [설정 레퍼런스](configuration.md)에 있습니다. 포트는 1024 이상이어야 합니다.

데몬 플래그는 `--data-dir`, `--engine`, `--tor-bin`, `--socket`, `--log`(RUST_LOG 문법)입니다. 데몬, CLI, 데스크톱 앱은 모두 `CIRQUORA_SOCKET`을 따르므로(우선순위: `--socket` 플래그, 그다음 환경 변수, 그다음 사용자별 기본값), 환경 변수 하나만 내보내면 모두 일치합니다. 엔진은 기본적으로 설정에 저장된 값을 따르며, 새로 설치한 경우 Arti입니다. C Tor 백엔드를 사용하려면 [백엔드 선택하기](#백엔드-선택하기)를 참고하십시오.

### 백엔드 선택하기

```sh
cirquora config set engine c_tor     # 또는: arti
```

C Tor에는 별도로 설치된 `tor` 바이너리(0.4.7 이상; `brew install tor`, `apt install tor` 등)가 필요합니다. Cirquora는 다음 순서로 찾습니다. `cirquora-daemon --tor-bin PATH`(`--engine ctor`와 함께 사용하며, 엔진 이름을 밑줄 없이 표기합니다), 환경 변수 `CIRQUORA_TOR_BIN`(누구나 쓸 수 있지 않은 실행 파일의 절대 경로), 그다음 `PATH`입니다. 없으면 엔진은 시작할 때 *Failed* 상태가 되며, 예를 들어 `engine error: tor binary /nonexistent/tor: No such file or directory`와 같이 표시되고 `cirquora status`에도 나타납니다. 문제를 고치고 엔진을 다시 시작할 때까지 엔드포인트는 중지된 상태로 남습니다. 변경한 뒤에는 엔진을 중지했다가 다시 시작하거나 데몬을 재시작하십시오. C Tor는 상태를 `<data_dir>/ctor`에 보관합니다. 차이점은 README의 [비교](README.md#arti-vs-c-tor)에 있습니다.

## Docker

```sh
docker build -t cirquora-daemon .
docker run -d --name cirquora --read-only --cap-drop ALL \
  --tmpfs /run/cirquora:uid=10001,gid=10001,mode=0700 \
  --tmpfs /tmp \
  -v cirquora-data:/var/lib/cirquora cirquora-daemon
docker exec cirquora cirquora --socket /run/cirquora/cirquora.sock status
```

이미지는 uid 10001로 실행되며, 데이터 디렉터리로 `/var/lib/cirquora`를, 소켓으로 `/run/cirquora/cirquora.sock`을 사용하고, `cirquora status`를 실행하는 `HEALTHCHECK`가 있습니다. Compose 예제 파일은 [`deploy/docker-compose.example.yml`](../../../deploy/docker-compose.example.yml)입니다.

**호스트에서 엔드포인트에 접근하기.** 엔드포인트는 *컨테이너 내부*의 `127.0.0.1`에서 수신하므로 호스트에서는 접근할 수 없습니다. 호스트에서 사용하려면 엔드포인트에 `allow_external: true`와 `auth` 항목을 지정한 루프백이 아닌 수신 주소를 부여하고(비밀번호는 키체인 또는 `CIRQUORA_SECRET_<REF>`에서 읽으며, [설정 레퍼런스](configuration.md#비밀-정보) 참고), 포트를 게시하고, **게시된 포트를 호스트의 루프백에 바인딩**해야 합니다(`-p 127.0.0.1:10801:10801`). 프록시 포트를 모든 인터페이스에 게시하지 마십시오. Docker 이미지는 (현재는 개발 전용인) 모의 엔진으로 한 번 빌드하고 스모크 테스트를 했으며, 컨테이너에서 실제 Tor로 실행하는 것은 여기서 검증되지 않았습니다.

## 서비스로 실행하기 (systemd)

[`deploy/cirquora.service`](../../../deploy/cirquora.service)는 강화된 예제 유닛입니다. 전용 `cirquora` 사용자, `StateDirectory`, 소켓용 `RuntimeDirectory`, 샌드박싱 옵션을 갖추고 있습니다. **실제 systemd 호스트에서 실행된 적은 없습니다.** 내용을 검토하고, `ExecStart`에 사용된 경로에 바이너리를 설치한 뒤 필요에 맞게 조정하십시오.

## 첫 요청 보내기

`socks5h`를 사용하십시오(`h`는 curl이 호스트 이름을 프록시로 보내도록 하므로 DNS가 출구 릴레이에서 해석됩니다).

```sh
curl --socks5-hostname 127.0.0.1:10801 https://check.torproject.org/api/ip
# {"IsTor":true,"IP":"..."}
```

HTTP CONNECT 엔드포인트의 경우: `curl -x http://127.0.0.1:10803 https://api.ipify.org`. 더 많은 사용 예시(브라우저, Python, Node, proxychains, 컨테이너)는 [using-with-other-software.md](using-with-other-software.md)에 있습니다.

## 데이터 위치

| OS | 기본 데이터 디렉터리 |
|---|---|
| macOS | `~/Library/Application Support/Cirquora` |
| Linux | `$XDG_DATA_HOME/cirquora` (보통 `~/.local/share/cirquora`) |
| Windows | `%APPDATA%\Cirquora` |

`CIRQUORA_DATA_DIR` 또는 데몬의 `--data-dir`로 변경할 수 있습니다. 이 디렉터리에는 `cirquora.db`(설정, 엔드포인트, 그룹, 크기가 제한된 활동 로그), 엔진 상태(`arti/` 또는 `ctor/`), `api-token`(API가 활성화된 경우에만), 그리고 데스크톱 앱의 경우 `shell.json`이 들어 있습니다. IPC 소켓은 사용자별 런타임 위치(또는 `--socket`)에 있습니다. `cirquora config path`는 CLI가 보는 이 경로들을 출력합니다. 단, 사용자 지정 `--data-dir`로 시작한 데몬은 알지 못한다는 점에 유의하십시오.

## 제거하기

데몬을 중지하고(`cirquora daemon stop`) 애플리케이션과 데이터 디렉터리를 삭제합니다. OS 키체인에 저장된 리스너 비밀번호는 서비스 이름 `dev.cirquora.app`을 사용하므로, 해당 항목은 별도로 삭제하십시오.

## 다음 단계

- [사용자 가이드](user-guide.md): 모든 화면(Home, Lanes, Statistics 등), 고유 출구 IP와 교체, 지역 프로필.
- [Whole-system mode](system-mode.md)(실험적): 킬 스위치와 함께 컴퓨터 전체를 Tor로 보냅니다. 권한 있는 helper가 필요하며, Linux 컨테이너 랩에서만 검증되었고 macOS나 Windows에서는 검증된 적이 없습니다.
- [다른 소프트웨어와 함께 풀 사용하기](using-with-other-software.md).
- [문제 해결 및 FAQ](troubleshooting.md).
