> 영어 원문을 번역한 문서입니다. 내용이 다를 경우 영어 버전이 우선합니다.

# 문제 해결

증상을 먼저 나열하고(증상이 아니라 질문이라면 [FAQ](faq.md)) 그다음 가능한 원인을 설명합니다. *(테스트되지 않은 플랫폼)*으로 표시된 항목은 해당 플랫폼에서 실행한 결과가 아니라 코드나 플랫폼 문서를 읽고 작성한 것이며, 검증된 것은 macOS뿐입니다.

## 목차

- [먼저 확인할 것](#먼저-확인할-것)
- [CLI가 데몬이 실행 중이 아니라고 알립니다 (종료 코드 3)](#cli가-데몬이-실행-중이-아니라고-알립니다-종료-코드-3)
- [사용 중인 포트](#사용-중인-포트)
- [엔진이 부트스트랩 중 멈추거나 실패했습니다](#엔진이-부트스트랩-중-멈추거나-실패했습니다)
- [C Tor: tor 바이너리를 찾을 수 없음](#c-tor-tor-바이너리를-찾을-수-없음)
- [특정 국가의 출구가 없음](#특정-국가의-출구가-없음)
- [GeoIP 데이터베이스가 없거나 업데이트되지 않음](#geoip-데이터베이스가-없거나-업데이트되지-않음)
- [풀 안의 중복](#풀-안의-중복)
- [내가 보는 IP가 Cirquora가 보고하는 IP와 다릅니다](#내가-보는-ip가-cirquora가-보고하는-ip와-다릅니다)
- [연결이 느리거나 시간 초과됩니다](#연결이-느리거나-시간-초과됩니다)
- [큰 풀에서 발생하는 Too many open files (EMFILE)](#큰-풀에서-발생하는-too-many-open-files-emfile)
- [Linux에서 발생하는 키체인 오류](#linux에서-발생하는-키체인-오류)
- [창이 사라져서 다시 불러올 수 없습니다 (Linux, GNOME)](#창이-사라져서-다시-불러올-수-없습니다-linux-gnome)
- [HTTP API가 401, 403으로 응답하거나 응답하지 않습니다](#http-api가-401-403으로-응답하거나-응답하지-않습니다)
- [Docker: `--read-only` 컨테이너가 시작되지 않습니다](#docker---read-only-컨테이너가-시작되지-않습니다)
- [Whole-system mode](#whole-system-mode)
- [통계](#통계)
- [플랫폼별 참고 사항](#플랫폼별-참고-사항)
- [FAQ](#faq)
- [버그 신고하기](#버그-신고하기)

## 먼저 확인할 것

```sh
cirquora version            # 클라이언트와 데몬 버전, 엔진
cirquora status             # 엔진 상태와 엔드포인트 수
cirquora list               # 엔드포인트별 상태, 출구, UNIQUE 열
cirquora logs -n 50 --level warn
```

UI에서는 Activity(수준별 필터)와 인스펙터의 *Last error*를 확인하십시오. 엔드포인트는 **엔진이 Ready**일 때만 서비스합니다.

## CLI가 데몬이 실행 중이 아니라고 알립니다 (종료 코드 3)

- 소켓에서 수신 중인 것이 없습니다. `cirquora-daemon`을 시작하십시오. 데스크톱 모드에서는 내장 매니저에 소켓이 없다는 점에 유의하십시오. CLI는 데몬과 통신하므로 Background 실행 모드를 사용하거나 데몬을 직접 실행하십시오.
- 소켓이 다릅니다. 데몬, CLI, 앱이 같은 소켓을 사용해야 합니다. 양쪽에 `--socket PATH`를 전달하거나 `CIRQUORA_SOCKET`을 설정하십시오.
- `insecure socket location: directory ... must be owned by you with mode 0700`: 소켓 디렉터리는 사용자 소유이며 비공개여야 합니다(예: `chmod 700 /tmp/mydir`). `/tmp` 자체와 같은 공유 디렉터리는 거부됩니다.
- `CIRQUORA_SOCKET`은 데몬, CLI, 데스크톱 앱이 모두 읽습니다. 모든 곳에서의 우선순위: `--socket` 플래그, 그다음 `CIRQUORA_SOCKET`, 그다음 사용자별 기본값.
- `path must be shorter than SUN_LEN`: Unix 소켓 경로는 약 104자(macOS) 또는 108자(Linux)로 제한됩니다. 더 짧은 경로를 사용하십시오.
- 비정상 종료된 데몬이 남긴 오래된 소켓은 다음 시작 때 정리됩니다. 같은 소켓에 대해 다른 데몬이 살아 있으면 새 데몬은 시작을 거부합니다.

## 사용 중인 포트

오류 코드 `port_in_use`, CLI 종료 코드 6("local port conflict")입니다.

- 다른 Cirquora 엔드포인트가 해당 포트를 사용합니다. 포트는 주소별로 고유합니다.
- 다른 프로그램이 점유하고 있습니다: `lsof -nP -iTCP:10801 -sTCP:LISTEN`(macOS, Linux) 또는 `netstat -ano | findstr 10801`(Windows).
- 엔드포인트 대화 상자의 **Suggest free port**(IPC `suggest_port`)를 사용하십시오. 10800부터 위로 검색합니다.
- 1024 미만의 포트는 설계상 거부됩니다.
- Windows *(테스트되지 않은 플랫폼)*: Hyper-V/WSL이 포트 범위를 예약할 수 있습니다(`netsh int ipv4 show excludedportrange protocol=tcp`). 그 범위 안에 바인딩하면 어떤 프로그램도 사용하지 않는데도 실패하며, Cirquora는 이를 충돌로 보고합니다.

## 엔진이 부트스트랩 중 멈추거나 실패했습니다

Overview에 *Bootstrapping NN%* 또는 *Failed: reason*이 표시되며, `cirquora status`도 같은 내용을 보여 줍니다.

- 첫 시작에서는 디렉터리 정보를 내려받습니다. 몇 초에서 1분이 정상입니다(저희 실행에서는 콜드 스타트 6-8초). Arti의 부트스트랩 제한 시간은 180초입니다.
- Tor 네트워크로의 연결을 확인하십시오. 많은 기업 네트워크와 일부 국가의 네트워크는 Tor를 차단합니다. Cirquora에는 **브리지나 플러그형 전송이 없으므로** 이를 우회할 수 없습니다.
- 시계 오차는 Tor 합의(consensus) 검증을 깨뜨립니다. 시스템 시간을 확인하십시오.
- Arti는 상태를 `<data_dir>/arti`에 보관하며, 상태 디렉터리 하나는 한 번에 하나의 클라이언트만 사용할 수 있습니다. 같은 데이터 디렉터리에서 데몬 두 개를 실행하면 충돌합니다(`LocalResourceAlreadyInUse`).
- `cirquora logs --component engine`을 읽어 보고, 더 자세한 정보가 필요하면 `--log debug`로 데몬을 실행하십시오.
- 최후의 수단: 데몬을 중지하고 `<data_dir>/arti`(또는 `ctor`)를 옆으로 옮긴 뒤 다시 시작하십시오. 이렇게 해도 Tor의 캐시된 디렉터리 상태만 사라지며 엔드포인트는 유지됩니다.

## C Tor: tor 바이너리를 찾을 수 없음

C Tor 백엔드에는 `tor` 실행 파일(0.4.7 이상)이 필요합니다. 설치하고(Homebrew `brew install tor`, 사용 중인 배포판의 패키지) `PATH` 또는 `CIRQUORA_TOR_BIN=/absolute/path/to/tor`로 찾을 수 있게 하십시오. 없으면 엔진은 조치 방법이 담긴 메시지와 함께 *Failed* 상태가 되며, 문제를 해결한 뒤 엔진을 다시 시작하십시오. Cirquora는 일반 실행 파일이 아니거나 모든 사용자가 쓸 수 있는 `tor`를 거부합니다. `cirquora config set engine arti`로 되돌릴 수 있습니다.

## 특정 국가의 출구가 없음

`no exit relay available for geo policy`(코드 `no_exit_for_policy`, CLI 종료 코드 8)가 표시되며, 엔드포인트는 중지 또는 실패 상태로 남고 리스너는 열리지 않습니다.

- 해당 국가에 지금 사용할 수 있는 출구 릴레이가 없을 수 있습니다. Locations는 엔진에서 가져온 사용 가능 여부를 보여 줍니다. 일부 코드는 단순히 출구가 없습니다(`ZZ`, `VA`는 실환경 테스트에서 이렇게 실패했으며, 의도된 fail-closed 동작입니다).
- 작은 국가는 출구가 적습니다. 엄격한 정책은 여유가 거의 없으며 고유성 확보도 더 어려워집니다.
- **strict**를 해제하여 엔진이 다른 출구로 대체하게 하거나(경고를 기록함), 허용 목록을 넓히십시오.
- Arti는 여러 국가를 허용하더라도 엔드포인트당 한 국가를 사용하며, C Tor는 목록을 기본 지원합니다.
- 엔진이 Ready여야 합니다. 그 전에는 사용 가능 여부가 비어 있는 것이 아니라 알 수 없는 상태입니다.

## GeoIP 데이터베이스가 없거나 업데이트되지 않음

데이터베이스는 자동으로 다운로드되고 업데이트됩니다. `cirquora geoip status` 또는 Settings -> Network -> GeoIP database에서 확인하십시오.

- "waiting for Tor": 첫 다운로드는 Tor를 통해 진행되며 Tor 클라이언트가 준비되는 즉시 시작됩니다(**Stop engine**으로 중지하지 않았다면 필요할 때 시작됨). 엔진을 시작하거나 부트스트랩을 기다리십시오.
- 네트워크 메시지와 함께 `error`: GitHub(`raw.githubusercontent.com`)가 사용 중인 Tor 출구에서 접근되지 않거나 차단되었을 수 있습니다. 스스로 재시도합니다(5분에서 시작해 최대 6시간까지 증가). Tor로 며칠 동안 접근할 수 없다면 **Download path**를 Direct로 바꿀 수 있으나, 이 경우 GitHub에 사용자의 IP 주소가 보인다는 점을 알아 두십시오.
- "not a valid GeoIP database" / "older than the installed one": 서버가 쓸 수 없는 데이터를 보냈으며, 현재 데이터베이스는 그대로 유지됩니다.
- 처음부터 다시 시작하려면 앱을 종료하고 `<data dir>/geoip/`를 삭제하십시오.
- 데이터베이스가 생기기 전까지 출구 국가는 Tor 엔진 자체 테이블에서 가져오며, 도시와 ASN은 비어 있습니다.

## 풀 안의 중복

`dup` 배지(`cirquora list`에서는 `DUP`)는 서비스 중인 다른 엔드포인트가 같은 출구 IP를 측정했다는 뜻입니다.

- 시작 직후나 Tor 회로가 바뀐 직후 몇 초 동안은 정상입니다. `unique_exit`가 켜져 있으면(기본값) Cirquora가 나중 엔드포인트를 자동으로 교체합니다.
- `degraded`와 *could not obtain a unique exit IP*가 계속되는 중복: 풀이 엔드포인트의 국가 정책에서 사용 가능한 출구보다 큽니다. 풀을 줄이거나, 정책을 넓히거나, 공유를 받아들이십시오.
- 해당 엔드포인트의 `unique_exit`가 꺼져 있거나(인스펙터에 *Unique exit IP: Off*로 표시), 엔드포인트가 **sticky**입니다(sticky 엔드포인트는 양보하지 않습니다).
- 고유성은 최선 노력입니다. README의 [한계](README.md#고유성이-보장되는-방식과-그-한계)를 참고하십시오. **New IP**를 눌러 다시 시도하도록 할 수 있습니다.
- 같은 /16 안의 서로 다른 IP는 Cirquora에게는 중복이 아닙니다. 서로 다른 네트워크가 필요하다면 이는 Cirquora가 측정하는 범위 밖입니다.

## 내가 보는 IP가 Cirquora가 보고하는 IP와 다릅니다

Cirquora가 보고하는 출구 IP는 엔드포인트 자체의 격리 키로 보내는 작은 요청인 프로브에서 얻은 값입니다. 애플리케이션의 연결은 다른 회로를 사용할 수 있습니다. Tor는 회로를 주기적으로 교체하며, 교체(rotation)는 새 연결에만 영향을 줍니다. 한 번의 실환경 실행에서 Arti 엔드포인트를 거친 `curl`은 마지막 프로브 결과와 다른 IP로 나갔고 HTTP CONNECT 엔드포인트는 일치했습니다. 보고된 IP는 관측값으로 취급하고, `curl --socks5-hostname 127.0.0.1:PORT https://check.torproject.org/api/ip`로 확인하십시오. 새 프로브는 `health_interval_secs`마다 수행됩니다.

## 연결이 느리거나 시간 초과됩니다

Tor는 직접 연결보다 느리고 회로마다 편차가 있습니다(한 번의 실환경 실행에서 프로브 지연 시간이 0.7초에서 10초 가까이까지 나왔으며, 벤치마크가 아닙니다). 느린 엔드포인트에서 **New IP**를 시도하고, 출구 국가를 확인하고, 동시성을 낮추십시오. 이름을 로컬에서 해석하는 `socks5`(`socks5h`가 아닌) 클라이언트는 Tor만 해석할 수 있는 이름에서 실패할 수 있으므로 `socks5h`를 사용하십시오. 연결 상한(`max_connections_per_endpoint` 512, `max_connections_total` 8192)을 넘는 연결은 거부됩니다. UDP는 프록시되지 않습니다.

## 큰 풀에서 발생하는 Too many open files (EMFILE)

엔드포인트마다 리스닝 소켓이 하나씩 필요하고, 연결마다 디스크립터를 더 사용합니다. 일부 시스템에서는 기본 소프트 제한이 낮아서(macOS 셸과 GUI 앱은 흔히 256, 많은 Linux 시스템은 1024에서 시작) 엔드포인트가 수백 개인 풀은 `EMFILE`/"Too many open files"로 실패할 수 있습니다. accept 루프는 백오프하지만 엔드포인트가 시작되지 못할 수 있습니다.

- Unix에서 데몬은 시작할 때 소프트 제한을 하드 제한 쪽으로 올리며(상한 65535), `limits.max_endpoints`가 들어갈 수 없으면 명확한 메시지와 함께 시작을 거부합니다. 하드 제한이 낮으면 올리십시오. 데몬을 시작하는 셸에서 `ulimit -n 65536`, systemd 유닛에서 `LimitNOFILE=`(예제 유닛은 65536으로 설정), Docker에서 `--ulimit nofile=65536:65536`을 사용합니다.
- macOS는 프로세스당 디스크립터를 `kern.maxfilesperproc`로 제한합니다. 매우 큰 풀에는 `launchctl limit maxfiles`가 필요할 수 있습니다.
- Windows에는 소켓용 디스크립터 제한이 없습니다 *(테스트되지 않은 플랫폼)*.
- 측정: 모의 엔드포인트 1000개가 유휴 상태에서 디스크립터 1015개를 사용했습니다([performance.md](../../performance.md)). 실제 트래픽은 더 많이 사용합니다.

## Linux에서 발생하는 키체인 오류

실행 중인 Secret Service가 없는 시스템(헤드리스 서버, 컨테이너, gnome-keyring이나 KWallet이 없는 최소 윈도 매니저)에서는 비밀번호가 있는 엔드포인트를 저장할 때 키체인/Secret Service 오류로 실패합니다 *(테스트되지 않은 플랫폼)*.

- Secret Service 제공자(gnome-keyring, Secret Service 연동이 있는 KeePassXC, KWallet)를 설치하고 잠금을 해제하십시오.
- 헤드리스 데몬에는 대신 환경 변수를 사용하십시오. 데몬을 시작하기 전에 `CIRQUORA_SECRET_<REF>`를 설정합니다. [설정 레퍼런스](configuration.md#비밀-정보)를 참고하십시오.
- 인증이 없는 루프백 엔드포인트에는 비밀 정보가 전혀 필요하지 않습니다.

macOS Keychain과 Windows Credential Manager는 별도 설정 없이 동작합니다(Windows는 테스트되지 않음).

## 창이 사라져서 다시 불러올 수 없습니다 (Linux, GNOME)

**Close to tray**가 켜져 있으면 창을 닫을 때 창이 숨겨집니다. 기본 GNOME은 AppIndicator 확장 없이는 트레이 아이콘을 표시하지 않으므로 클릭할 대상이 없을 수 있습니다 *(테스트되지 않은 플랫폼)*. "AppIndicator and KStatusNotifierItem Support" 확장을 설치하거나 **Close to tray**를 끄십시오(기본값은 꺼짐). Linux에서 libappindicator를 사용하면 트레이 왼쪽 클릭 이벤트가 발생하지 않으므로, 트레이 메뉴(Show / Hide, Start all, Stop all, Quit)를 사용하십시오.

## HTTP API가 401, 403으로 응답하거나 응답하지 않습니다

[HTTP API](../../api.md)는 `http-api` 기능으로 빌드된 데몬에만 존재하며 `api_enabled`가 true일 때만 실행됩니다(`cirquora config set api_enabled true` 뒤에 데몬을 재시작하십시오). 그러면 로그에 `local HTTP API enabled`가 표시됩니다. `127.0.0.1`(IPv4)의 `api_port`(기본값 17650)에서 수신합니다.

- **401** `unauthorized`: `Authorization: Bearer <token>`이 없거나 잘못되었습니다. 토큰은 `<data_dir>/api-token` 또는 `CIRQUORA_API_TOKEN`입니다(16자보다 짧은 값은 무시되고 파일이 사용됩니다).
- **403** `unexpected Host header`: `Host`는 포트를 포함한 `127.0.0.1:<port>`, `localhost:<port>` 또는 `[::1]:<port>`여야 합니다. 이를 재작성하는 리버스 프록시와 포트 포워딩은 의도적으로 거부됩니다.
- OpenAPI 파일에 있는 경로에서 **404**: 해당 작업은 아직 계획 단계입니다(`x-status: planned`).
- **연결 거부**: 기능이 컴파일되어 있지 않거나, `api_enabled`가 꺼져 있거나, 포트가 다르거나, `[::1]`을 사용했습니다.

## Docker: `--read-only` 컨테이너가 시작되지 않습니다

`cannot bind IPC endpoint: Read-only file system`. IPC 계층은 임시 디렉터리에 작은 파일을 만들어 자신의 사용자 id를 알아내므로, `--read-only` 루트 파일 시스템에는 쓰기 가능한 `/tmp`가 필요합니다. `docker run` 명령에 `--tmpfs /tmp`(또는 `/run/cirquora` tmpfs와 함께 `-e TMPDIR=/run/cirquora`)를 추가하십시오. compose 파일에서는 `tmpfs:`에 `/tmp`를 추가합니다. [getting-started.md](getting-started.md#docker)의 명령은 이미 그렇게 되어 있습니다. linux/amd64와 linux/arm64에서 확인되었습니다([linux-verification.md](../../linux-verification.md)). 호스트에서 엔드포인트에 접근하는 것은 별개의 문제입니다. 엔드포인트는 컨테이너 내부의 루프백에서 수신합니다.

## Whole-system mode

가이드와 전체 표: [system-mode.md](system-mode.md#문제-해결). Whole-system mode는 실험적이며 Linux 컨테이너 랩에서만 검증되었습니다. 가장 흔한 상황:

| 증상 | 원인과 조치 |
|---|---|
| **helper 없음**: `helper_missing`, CLI 종료 코드 11, "the network helper (cirquora-netd) is not reachable" | 권한 있는 helper가 설치되지 않았거나, 실행 중이 아니거나, 소켓 경로가 다릅니다. 아무것도 변경되지 않았습니다. 설치하거나([system-mode-install.md](../../system-mode-install.md). Home 화면에서도 안내함) 서비스를 시작하거나 `CIRQUORA_NETD_SOCKET`이 올바른 소켓을 가리키게 하십시오. helper는 아직 어떤 패키지에도 포함되어 있지 않으므로, 소스 빌드에서는 `cirquora-netd`와 `cirquora-restore`를 직접 마련해야 합니다. |
| **네트워크 차단됨**: Home에 Blocked가 표시되고 애플리케이션에 네트워크 없음 | 보호가 켜져 있고 Tor를 사용할 수 없거나(살아 있는 lane 없음), 충돌이나 연결된 상태에서 멈춘 데몬이 규칙을 남겼습니다. 이는 버그가 아니라 킬 스위치가 작동하는 것입니다. lane이 복구되도록 몇 초 기다리고, **Refresh circuits** / `cirquora system refresh`를 시도하고, `cirquora logs --component system`을 읽어 보십시오. 단지 네트워크를 되찾고 싶다면 **Restore network**(Home 배너, Settings, 트레이) 또는 `cirquora system restore`를 사용하십시오. |
| **복구 후** | 다시 연결할 때까지 실제 IP가 모든 애플리케이션에 노출됩니다. 다른 무언가가 여전히 트래픽을 차단하면 `cirquora system restore --dry-run`으로 무엇이 제거될지 확인하고, 규칙을 다시 추가하는 VPN이나 방화벽 관리자가 없는지 확인하십시오. |
| **데몬 없이 복구** | `cirquora system restore`는 데몬이 응답하지 않는 것을 감지하고 독립 실행형 복구 코드를 직접 실행합니다(관리자 권한 필요: Linux와 macOS에서는 `sudo cirquora system restore --yes`, Windows에서는 상승된 프롬프트). 독립 실행형 `cirquora-restore` 바이너리도 같은 일을 합니다. 둘 다 시작할 수 없으면 복구 도구와 함께 제공되는 `RESTORE.txt`를 참조하십시오. |
| **C Tor: 불완전한 릴레이 목록**: `relay_list_incomplete` | 킬 스위치는 엔진이 알리는 목록으로 Tor가 릴레이에 접근하도록 허용합니다. Arti는 다이얼하기 전에 모든 릴레이를 알리지만(정확함), C Tor는 그럴 수 없으므로 보호가 켜져 있으면 connect가 거부됩니다. Arti를 사용하거나(`cirquora config set engine arti`), `cirquora system connect --accept-incomplete-relay-list`로 한 번의 connect에 한해 더 약한 허용을 수락하십시오(목록에 없는 릴레이는 차단되므로 가용성이 떨어집니다). [relay-allowlist.md](../../relay-allowlist.md)를 참조하십시오. |
| `direct_egress_feature` | 어떤 설정이 데몬 자체 트래픽을 Tor 밖으로 보내려 합니다(`geoip_update_via=direct`). `tor`로 되돌리십시오. |
| `protection_unavailable` (종료 코드 12) | helper가 킬 스위치를 설치하거나 검증할 수 없습니다(`nft` 또는 `pfctl` 누락, 권한, 지원되지 않는 플랫폼). 연결은 의도적으로 거부됩니다. |
| 데몬이나 앱을 멈춘 뒤 인터넷이 안 됨 | 보호가 켜져 있을 때의 의도된 동작입니다. 연결된 상태에서의 정상 종료는 커널에 킬 스위치를 남겨 둡니다. 데몬을 시작하고 connect하거나 복구하십시오. |
| `engine stop` 거부됨 | Whole-system mode가 연결되어 있습니다. 먼저 `cirquora system disconnect`를 실행하십시오. |
| 아무것도 안 되는데 보호는 Armed로 표시됨 | Tor는 동작하지만 목적지가 UDP(QUIC, VoIP)나 IPv6를 사용하거나 Tor 출구를 차단합니다. UDP와 IPv6는 설계상 차단됩니다. 다른 애플리케이션에서 HTTPS로 해당 사이트를 시도해 보십시오. |
| LAN 프린터나 NAS에 접근 불가 | `system.lan_exempt`가 꺼져 있거나, 장치가 사설 대역 밖에 있습니다. |
| macOS 또는 Windows | 해당 백엔드는 실제 시스템에서 실행된 적이 없습니다. 그곳의 모든 문제는 예상된 것으로 취급하고 복구 도구를 사용하십시오. 본 내용을 보고해 주십시오. |

## 통계

- Statistics 화면에 수집이 꺼져 있다고 표시됨: `cirquora config set stats.enabled true`(또는 Statistics 화면 하단의 설정 블록).
- 빈 카드: 출구 IP는 프로브가 측정한 뒤에 나타납니다. 처음 시작한 뒤 몇 분 기다리십시오.
- "Tor network now: no data": 엔진이 컨센서스 정보를 보고하지 않았습니다(모의 엔진과 아직 부트스트랩되지 않은 클라이언트는 보고하지 않음).
- 출구 IP별 트래픽의 합이 총계와 맞지 않음: 측정된 출구가 없는 엔드포인트의 바이트는 총계에만 계산됩니다([트래픽 귀속 방식](statistics.md#트래픽이-출구-ip에-귀속되는-방식)).

## 플랫폼별 참고 사항

- **macOS**: 서명되지 않았거나 공증되지 않은 빌드는 허용하기 전까지 Gatekeeper가 차단합니다(System Settings -> Privacy & Security). 아직 서명된 릴리스는 없습니다.
- **Windows** *(여기서 실행된 적 없음)*: 데스크톱 앱에는 WebView2 런타임이 필요하며, SmartScreen이 서명되지 않은 빌드에 대해 경고합니다. IPC 파이프는 보호된 ACL(현재 사용자와 SYSTEM)을 사용하며, 컴파일만 확인했습니다.
- **Linux** *(데몬과 CLI는 컨테이너에서 실행됨. 실제 데스크톱 세션은 없음)*: 데스크톱 빌드에는 WebKitGTK 4.1과 appindicator 라이브러리가 필요하며, AppImage에는 FUSE(또는 압축 해제)가 필요합니다.

## FAQ

[faq.md](faq.md)로 이동했습니다. Cirquora란 무엇인지, 고유성 보장, 한계, 백엔드, 보안과 개인정보, 플랫폼과 업데이트를 다룹니다.

## 버그 신고하기

OS와 버전, `cirquora version` 출력, 엔진(Arti 또는 C Tor), 수행한 작업, 그리고 `cirquora logs` 또는 **Export diagnostics** 번들의 관련 줄을 포함하여 이슈를 등록하십시오(먼저 내용을 확인하십시오. 엔진 상태, 설정, 최근 이벤트는 포함하지만 트래픽이나 비밀번호는 포함하지 않습니다). 보안 문제는 [SECURITY.md](../../../SECURITY.md)를 따르고 공개 이슈로 등록하지 마십시오.
