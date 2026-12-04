> 영어 원문을 번역한 문서입니다. 내용이 다를 경우 영어 버전이 우선합니다.

# 아키텍처

상태: 프리알파. 프록시 풀은 macOS에서(그리고 Linux 컨테이너에서 헤드리스로) 검증되었고, whole-system mode는 실험적이며 Linux 컨테이너 랩에서만 검증되었습니다([system-mode.md](system-mode.md#상태-검증된-것과-검증되지-않은-것)). 구현 및 테스트된 항목: 코어, 엔진 추상화, Arti 백엔드(실환경 검증), C Tor 백엔드(Tor 0.4.9.17로 1회 실환경 검증), 프록시 리스너, 상태 점검과 메트릭, SQLite 스토리지, 매니저와 데몬, IPC(Unix 소켓. Windows 파이프는 테스트되지 않음), CLI, 교체 기능이 있는 고유 출구 풀, 선택적 HTTP API(cargo 기능 `http-api`, 부분 구현), OS 키체인 비밀 정보 해석기, 데스크톱 UI와 Tauri 셸(서명 키가 설정되기 전까지 비활성인 서명된 업데이터 포함), 사용 통계, whole-system mode(lane, 사용자 공간 TCP 스택을 갖춘 TUN, Tor를 통한 DNS, 권한 있는 helper, 킬 스위치). [roadmap.md](../../roadmap.md), 백엔드 노트([Arti](../../arti-backend-notes.md), [C Tor](../../ctor-backend-notes.md)), [설계 노트](../../design-notes.md)를 참고하십시오.

## 목차

- [구성 요소](#구성-요소)
- [용어](#용어)
- [데이터 흐름](#데이터-흐름)
- [Whole-system mode](#whole-system-mode)
- [통계](#통계)
- [상태 머신](#상태-머신)
- [프로세스 모델](#프로세스-모델)
- [위협 모델과 보안 경계](#위협-모델과-보안-경계)

## 구성 요소

<p align="center">
  <img src="../../assets/components.svg" alt="Cirquora 구성 요소: 클라이언트는 IPC로 데몬에 연결하거나 데스크톱 앱이 Manager를 내장합니다. Manager는 프록시 리스너, 상태 모니터, 메트릭을 제어하며 SQLite 저장소, 로컬 GeoIP 데이터베이스, cirquora-core를 사용합니다. 리스너는 TorEngine 트레이트(Arti, C Tor 또는 테스트 전용 mock)를 호출해 Tor 네트워크로 연결합니다" width="100%">
</p>

크레이트 경계와 병합(예: 매니저 내부의 풀, 엔진에서 가져오는 지역 데이터)은 [design-notes.md](../../design-notes.md#workspace-layout)에 있습니다.

### 크레이트

| 크레이트 | 역할 |
|---|---|
| `cirquora-core` | 도메인 모델, 설정, 검증, 오류 코드, 상태 및 엔진 상태 열거형 |
| `cirquora-engine` | `TorEngine` trait, 격리 및 지역 정책 스트림 옵션, 모의 엔진(개발 전용) |
| `cirquora-engine-arti` | Arti 백엔드 |
| `cirquora-engine-ctor` | C Tor 백엔드(`tor` 자식 프로세스 1개, 제어 포트 연결기) |
| `cirquora-proxy` | SOCKS5 및 HTTP CONNECT 리스너, 릴레이, 연결 제한 |
| `cirquora-health` | 엔드포인트별 상태 머신과 감독자 |
| `cirquora-metrics` | 집계된 메트릭과 속도가 제한된 상태 배치 |
| `cirquora-storage` | SQLite 스토리지, 마이그레이션, 프로필 가져오기 및 내보내기 |
| `cirquora-geo` | 로컬 GeoIP: 핫스왑 가능한 GeoLite2 리더(`maxminddb`), 검증 후 원자적으로 교체하는 업데이터, 자체 실행 업데이트 서비스([design-notes.md](../../design-notes.md#geoip-database)) |
| `cirquora-ipc` | 버전이 있는 줄바꿈 구분 JSON 프로토콜, Unix 소켓 / 명명된 파이프 전송, 클라이언트와 서버 |
| `cirquora-lanes` | Whole-system mode: 8~22개 lane의 풀(프로브가 있는 영구 Tor 신원, 백오프를 둔 교체, 중복 출구 표시)과 디스패처(sticky 또는 round robin) |
| `cirquora-tunstack` | Whole-system mode: TUN 장치 위의 사용자 공간 TCP/IP 스택. 각 TCP 흐름은 흐름 핸들러(lane과 엔진)로, 53번 포트의 DNS는 DNS 핸들러로 가며, 나머지는 정책에 따름(UDP와 IPv6 차단) |
| `cirquora-dns` | Whole-system mode: 시스템 리졸버가 아니라 Tor 엔진(`TorEngine::resolve`)을 통해 해석하여 원시 DNS 메시지에 응답. UDP와 TCP 모두 지원 |
| `cirquora-netd` | 권한 있는 helper `cirquora-netd`, 독립 실행형 `cirquora-restore`, 순서를 강제하는 계획 엔진, 와이어 프로토콜, 클라이언트, 그리고 Linux(nftables, 정책 라우팅), macOS(pf, utun), Windows(WFP, Wintun) 백엔드 |
| `cirquora-system` | Whole-system 오케스트레이터(`SystemController`): 상태 머신, 연결 순서, Tor 중단 처리, 릴레이 허용 목록 루프, 드리프트 복구, 통계 훅 |
| `cirquora-stats` | 일괄 처리되며 개인정보를 보호하는 통계 기록(시간별 및 일별 집계)과 크기가 제한된 보고서 쿼리 |
| `cirquora-daemon` | 매니저 라이브러리와 헤드리스 `cirquora-daemon` 바이너리. 선택적 루프백 HTTP API(기능 `http-api`: Bearer 토큰, `Host` 확인, [api.md](../../api.md)). 엔진 팩토리(기능에 따라 `arti`, `ctor`, `mock`). 키체인 / 환경 변수 비밀 정보 해석기. 고유 출구 및 교체 로직. GeoIP 서비스 연결. 시스템 컨트롤러와 통계 기록기 호스팅 |
| `cirquora-cli` | `cirquora` 명령 |
| `apps/desktop` | Tauri 2 셸(`src-tauri`: 내장형 또는 백그라운드 데몬 백엔드, 트레이, close-to-tray, 키체인 기록기, 서명된 업데이터(키가 생기기 전까지 비활성), helper 설치 명령, 트레이)과 React UI(`ui`: 화면 9개와 SVG 차트 라이브러리) |

### GeoIP 데이터베이스

매니저는 잠금 없이 핫스왑 가능한 `GeoDb`와 `GeoService`를 소유합니다. 모든 소비자에게 전달되는 엔진은 래핑되어 있어, 프로브된 각 출구에 국가(엔진이 국가를 보고하지 않은 경우에만), 도시, ASN을 로컬에서 채워 넣습니다. 서비스는 Tor 클라이언트(격리 키 `sys:geoip`)를 통해, 또는 명시적으로 옵트인한 경우 직접 GeoLite2 파일을 다운로드하고 업데이트합니다. 버전 확인, 검증, 원자적 교체, 라이선스 참고 사항은 [design-notes.md](../../design-notes.md#geoip-database)를 참고하십시오.

## 용어

이 용어들은 코드, UI, 문서에서 서로 바꿔 쓸 수 없습니다.

| 용어 | Cirquora에서의 의미 | 담당 |
|---|---|---|
| **프록시 엔드포인트(proxy endpoint)** | SOCKS5 또는 HTTP CONNECT 클라이언트를 받는 로컬 리스너(`ProxyConfig`: IP, 포트, 프로토콜). "논리적 엔드포인트"입니다. | `cirquora-proxy` / 매니저 |
| **Tor 클라이언트(Tor client)** | 엔진 인스턴스 하나(`TorEngine`). 부트스트랩하고, 디렉터리/가드 상태를 유지하며, 회로를 구성합니다. 모든 엔드포인트가 공유합니다. | 엔진 백엔드 |
| **회로(circuit)** | 클라이언트가 구성하는 Tor 릴레이를 거치는 경로입니다. 엔진 내부 개념이며 엔드포인트별로 노출되지 않습니다. | 엔진 백엔드 |
| **스트림(stream)** | 회로를 통해 전달되는, 프록시된 TCP 연결 하나입니다. `TorEngine::connect`를 통해 열립니다. | 엔진 백엔드 |
| **격리 키(isolation key)** | 엔드포인트별 값입니다. 키가 다른 스트림은 회로를 공유해서는 안 됩니다. | 매니저 / 엔진 |
| **출구 릴레이(exit relay)** | 회로의 마지막 릴레이이며 목적지에 연결합니다. | Tor 네트워크 |
| **출구 IP(exit IP)** | 목적지가 보는 주소입니다. `probe_exit`에서 얻은 관측값이며, Tor는 이것이 고유하거나 안정적이라고 약속하지 않습니다. Cirquora는 풀 안에서 최선 노력으로 고유성을 강제하며(아래 참고) 이를 가정하지 않습니다. | `ExitInfo` |

논리적 엔드포인트 1000개는 독립적인 회로 1000개나 고유 IP 1000개가 아닙니다.

### 고유 출구와 교체 (최선 노력)

Tor는 대역폭에 가중치를 두어 출구를 선택하며 격리 키 두 개가 같은 출구를 얻는 것을 피하지 않으므로, 충돌은 풀 크기(생일 효과)와 제한적인 지역 정책에 따라 늘어납니다. 그래서 매니저는 *서비스 중인* 엔드포인트의 `출구 IP -> 엔드포인트` 레지스트리를 크기를 제한하여 유지하며, 이는 측정된 프로브로만 채워집니다(프로브는 엔드포인트 트래픽과 같은 격리 키를 사용). `unique_exit`가 있는 엔드포인트가 준비되거나, 출구가 바뀌거나, 출구를 공유하는 두 엔드포인트 중 나중 것이면, 매니저는 `TorEngine::rotate_isolation(key)`를 호출하고(해당 엔드포인트만의 새 격리 토큰. 다른 엔드포인트는 회로를 유지), 다시 프로브하며, 전역 동시성 상한(4) 아래에서 약간의 지터가 있는 지연을 두고 최대 8회 반복합니다. 수렴하지 못하면 엔드포인트는 명확한 `last_error`와 함께 `Degraded` 상태로 유지됩니다. `ProxyStatus`의 `exit_unique`는 항상 측정된 상태입니다. Sticky 엔드포인트는 양보하지 않으며 자동으로 교체되지 않습니다. 타이머는 `rotation.interval_secs`(최소 30초)가 설정된 엔드포인트를 교체합니다.

## 데이터 흐름

<p align="center">
  <img src="../../assets/data-flow.svg" alt="7단계 데이터 흐름: 애플리케이션, 프록시 리스너, TorEngine connect, 양방향으로 바이트를 복사하는 Tor 회로와 스트림, 이어서 상태·메트릭·저장소 갱신. 직접 연결 폴백은 없습니다" width="100%">
</p>

1. 애플리케이션이 `127.0.0.1:<port>`에 연결하여 SOCKS5 또는 HTTP CONNECT를 사용합니다.
2. 프록시 리스너는 제한(엔드포인트별 및 전역 연결 상한)을 확인한 다음 요청을 파싱합니다. 도메인 이름은 해석되지 않은 채로 유지됩니다.
3. `engine.connect(target, StreamOptions { isolation, geo })`를 호출합니다. 엔진은 격리 키와 지역 정책에 맞는 회로를 선택하거나 구성하며, 그럴 수 없으면 실패합니다.
4. 성공하면 바이트가 양방향으로 복사되고, 바이트 및 연결 카운터가 메트릭 집계기에 반영됩니다. 실패하면 클라이언트는 프로토콜에 적합한 오류를 받습니다. 직접 연결로의 대체는 없습니다.
5. 수동적 오류 횟수와 낮은 빈도의 능동적 프로브(`probe_exit`)가 상태 머신에 입력되어 엔드포인트 상태를 갱신합니다.
6. 메트릭 집계기는 속도가 제한된 스냅샷을 게시하며, UI/CLI/API는 집계값과 상태 변경만 받고 연결별 이벤트는 절대 받지 않습니다.
7. 스토리지는 설정 변경, 크기가 제한된 활동 로그 항목, 집계된 통계를 받습니다.

## Whole-system mode

동일한 `TorEngine`에 대한 두 번째 프런트엔드입니다. 엔드포인트마다 로컬 리스너를 두는 대신 운영체제의 트래픽이 TUN 장치로 들어오고, `cirquora-tunstack`의 스택이 각 TCP 흐름을 종료하여 lane에 넘기며, DNS는 `cirquora-dns`가 Tor를 통해 응답하고, UDP와 IPv6는 차단됩니다. 데몬은 관리자 권한 없이 실행됩니다. 권한이 있는 유일한 프로세스는 helper `cirquora-netd`이며, 킬 스위치를 먼저 설치하고, 그다음 TUN 장치, 라우트, 리졸버를 설치하며, 로컬 소켓을 통해 데몬에 TUN 디스크립터를 넘깁니다. "먼저 차단하고 그다음 터널" 순서는 관례가 아니라 helper의 계획 엔진이 강제합니다.

<p align="center">
  <img src="../../assets/system-mode-path.svg" alt="Whole-system mode 경로: 애플리케이션, TUN 장치, 사용자 공간 TCP 스택, lane, 공유 TorEngine, Tor 네트워크. 권한 있는 helper cirquora-netd가 TUN 장치와 방화벽 킬 스위치를 만들고, cirquora-restore는 데몬 없이 모든 것을 제거합니다" width="100%">
</p>

자세한 내용: [system-mode-architecture.md](../../system-mode-architecture.md)(상태 머신, 연결 순서, 릴레이 허용 목록 루프, 드리프트 복구, 불변 조건), [system-mode-sequence.svg](../../assets/system-mode-sequence.svg)와 [system-mode-states.svg](../../assets/system-mode-states.svg), 결정 기록 [design-notes.md](../../design-notes.md#whole-system-mode), 누출 목록 [system-mode-threat-model.md](../../system-mode-threat-model.md). 프록시 풀과 whole-system mode는 **Home**에서 선택할 수 있으며, 하나의 엔진 위에서 서로 분리된 모드(`system.mode`)입니다. 검증: Linux 컨테이너 랩에서만 수행했으며, macOS와 Windows 백엔드는 실제 시스템에서 실행된 적이 없습니다.

## 통계

데몬은 하나의 기록기(`Manager::stats_recorder()`)를 소유하며, 출처는 엔드포인트 id이고 whole-system mode에서는 `lane:N`입니다. 이벤트(출구 관측, 신원 변경, 프로브 결과, 트래픽 카운터)는 트래픽 경로를 건드리지 않고 SQLite의 시간별 및 일별 집계로 일괄 처리되며, 보관 기간과 엄격한 행 수 상한이 있습니다. 목적지와 클라이언트 주소를 위한 컬럼과 API는 없습니다. 보고서는 Statistics 화면, `cirquora stats`, 읽기 전용 HTTP 경로 두 개가 사용하는 크기가 제한된 쿼리(`stats_report`, `stats_overview`, `stats_exit_ips`)입니다. [statistics.md](statistics.md)를 참고하십시오.

## 상태 머신

상태는 9가지입니다(`cirquora-core`의 `HealthState`). 구현은 `cirquora-health`(`machine.rs`)에 있으며, 다이어그램은 이전의 설계 스케치가 아니라 그곳에 구현된 전이를 보여 줍니다. `Recovering`은 복구 타이머가 끝나면 `Starting`으로 돌아가고(시도가 소진되면 `Failed`로), `Failed`는 수동 `start`로만 벗어나며, 엔진 실패는 엔드포인트를 `Recovering`으로, 치명적 오류는 `Failed`로 옮기고, `stop`은 실행 중인 모든 상태에서 받아들여집니다.

<p align="center">
  <img src="../../assets/health-states.svg" alt="아홉 가지 상태를 가진 엔드포인트 상태 머신: Stopped, Starting, Bootstrapping, Ready, Healthy, Degraded, Recovering, Failed, Stopping 및 상태 간 전이" width="100%">
</p>

사양이 요구하는 속성: 제한된 재시도, 지터가 있는 지수 백오프, 재시작 루프를 방지하는 서킷 브레이커, 동시 프로브 수 상한, 격리(실패한 엔드포인트 하나가 다른 엔드포인트에 영향을 주어서는 안 됨). `is_serving()`은 Ready, Healthy, Degraded를 포함하고, `is_problem()`은 Degraded, Recovering, Failed를 포함합니다.

참고: 엔진 상태(`EngineState`: stopped, bootstrapping, ready, failed, stopping)는 엔드포인트별 `HealthState`와 별개입니다.

## 프로세스 모델

| 모드 | 매니저가 실행되는 곳 | GUI를 닫을 때 |
|---|---|---|
| Desktop | Tauri 프로세스에 내장 | 엔드포인트가 중지됨 |
| Background | `cirquora-daemon` | 엔드포인트가 계속 실행됨 |
| Headless / CLI | CLI가 제어하는 `cirquora-daemon` | 해당 없음 |

제어 채널: 소유자 전용 권한의 Unix 도메인 소켓(macOS에서 검증됨) 또는 Windows 명명된 파이프(구현되었으나 Windows에서 실행된 적 없음)이며, 줄바꿈으로 구분된 JSON 요청/응답을 사용합니다([design-notes.md](../../design-notes.md#ipc-and-daemon-model)). `shutdown` 명령은 데몬을 정상 종료합니다(`cirquora daemon stop`, 그리고 데스크톱의 "Stop background service").

리스너 비밀번호는 OS 키체인(서비스 `dev.cirquora.app`, 계정 = 엔드포인트의 `secret_ref`)에 저장됩니다. 데스크톱 셸이 이를 기록하고, 내장 매니저와 `cirquora-daemon`이 이를 읽습니다(데몬: 키체인, 그다음 `CIRQUORA_SECRET_<REF>` 환경 변수). 실행 모드 설정은 다음 앱 시작 때 적용되며 실시간으로 전환되지 않습니다.

## 위협 모델과 보안 경계

자산: 사용자의 실제 IP(목적지에 대해), 엔드포인트 설정, 리스너 자격 증명, 로컬 제어 채널.

| 위협 | 완화책 | 잔존 위험 |
|---|---|---|
| 다른 컴퓨터가 로컬 엔드포인트에 접근 | 기본적으로 루프백 바인딩. 외부 바인딩에는 옵트인, 인증, 경고가 필요 | 옵트인한 경우 잘못 구성된 방화벽 |
| 다른 로컬 사용자가 데몬을 제어 | 소유자 전용 소켓/파이프 | 같은 계정의 악성코드는 범위 밖 |
| 악성 웹 페이지가 로컬 프록시나 API와 통신 | API는 기본적으로 꺼짐, 루프백, 토큰 인증. 프록시는 명시적 프로토콜 핸드셰이크를 요구. CORS 허용 없음 | 루프백 서비스에 대한 브라우저 기반 공격은 알려진 유형임. [security.md](security.md) 참고 |
| 잘못된 형식의 설정/IPC 입력(인젝션, 경로 탐색) | 모든 경계에서 타입이 지정된 검증 | 버그. 보안 회귀 테스트로 대응(계획됨) |
| 비밀 정보 유출 | 키체인, 가려진 로그, 내보내기에 비밀 정보 없음 | 키체인 사용 가능 여부는 플랫폼마다 다름 |
| 조용한 직접 연결 | `TorEngine::connect` 계약: 실패 시 차단 | 프록시를 우회하는 애플리케이션은 Cirquora가 관리하지 않음 |
| 리소스 고갈 | 엔드포인트, 연결, 병렬 시작/프로브에 대한 제한. 크기가 제한된 큐 | 실제 용량은 측정되지 않음 |
| 취약한 의존성 | CI의 cargo-deny, cargo-audit, npm audit | 제로데이 |

프록시 풀 모드에서 범위 밖([design-notes.md](../../design-notes.md#security-boundaries) 참고. whole-system mode는 자체적으로 항목 1, 2, 7을 부분적으로 대체합니다. [design-notes.md](../../design-notes.md#whole-system-mode)과 그 [위협 모델](../../system-mode-threat-model.md) 참고): 시스템 전체 유출 방지, 프록시를 무시하는 앱, 애플리케이션 핑거프린팅, UDP, 보장된 고유 출구(고유성은 최선 노력으로만 강제됨), 암호화되지 않은 트래픽에 대한 출구 릴레이의 관찰로부터의 보호.
