> 영어 원문을 번역한 문서입니다. 내용이 다를 경우 영어 버전이 우선합니다.

# CLI 레퍼런스

바이너리: `cirquora`(`crates/cirquora-cli`). 상태: 구현되었으며, Unix에서 데몬 라이브러리와 바이너리에 대한 통합 테스트로 검증됩니다(테스트 스위트는 Unix 전용이며 macOS에서 검증됨). 아래의 모든 명령은 모의 엔진(가짜 출구 IP)으로 빌드한 실제 데몬을 상대로 직접 실행해 보기도 했으며, 아래의 `rotate` 예제는 실제 Tor에서 얻은 것입니다. Windows 명명된 파이프 전송은 테스트되지 않았습니다. 첫 릴리스 전까지 플래그와 출력은 바뀔 수 있습니다.

CLI는 로컬 IPC를 통해 데몬에 접속하는 얇은 클라이언트이며([design-notes.md](../../design-notes.md#ipc-and-daemon-model)), 데스크톱 앱도 같은 명령을 사용합니다. 데몬을 시작하지 **않습니다**. 먼저 `cirquora-daemon`을 실행하십시오(종료 코드 3은 접속 가능한 데몬이 없다는 뜻입니다).

## 목차

- [전역 플래그](#전역-플래그) 및 [종료 코드](#종료-코드)
- [명령](#명령): status, list, start, stop, rotate, inspect, config, groups, logs, geoip, stats, system, daemon stop, version
- [예제](#예제)
- [안전 동작](#안전-동작)

개별 엔드포인트의 생성이나 삭제는 CLI 명령이 아닙니다. 엔드포인트는 데스크톱 UI에서(하나씩, 또는 **New group of proxies...**로 한 번에 N개) 만들거나 `cirquora config import`로 생성하십시오([설정 레퍼런스](configuration.md#프로필)와 [풀 만들기](user-guide.md#풀-만들기) 참고).

## 전역 플래그

| 플래그 | 의미 |
|---|---|
| `--json` | stdout에 기계가 읽을 수 있는 출력(명령당 JSON 문서 하나)을 합니다. 설정하면 오류도 JSON으로 stderr에 출력됩니다. |
| `--socket <path>` | 데몬 소켓/파이프 경로를 재정의합니다. 기본값: 사용자별 런타임 위치. `CIRQUORA_SOCKET` 환경 변수에서도 읽습니다. |
| `--timeout <secs>` | 요청 제한 시간(기본값 10. `start`는 240, `rotate`는 120. `geoip update`와 `daemon stop`에는 더 긴 고유 기본값이 있으며 아래 참고). |
| `--no-color` | ANSI 색상을 끕니다. `NO_COLOR`도 따릅니다. |
| `-q, --quiet` | 필수가 아닌 출력을 억제합니다. |
| `-v, --verbose` | 클라이언트 측 로그의 상세도를 높입니다(반복 가능). |

## 종료 코드

| 코드 | 의미 |
|---|---|
| 0 | 성공 |
| 1 | 일반 실패 |
| 2 | 사용법 오류(잘못된 인수) |
| 3 | 데몬이 실행 중이 아니거나 연결할 수 없음 |
| 4 | 찾을 수 없음(프록시, 그룹) |
| 5 | 잘못된 설정 |
| 6 | 포트 충돌 |
| 7 | 제한 초과 |
| 8 | 지역 정책에 맞는 출구 없음 |
| 9 | 시간 초과 |
| 10 | 작업이 부분적으로 완료됨(일괄 명령. 세부 내용은 출력에 표시) |
| 11 | `helper_missing`: 권한 있는 네트워크 helper가 설치되지 않았거나 접근할 수 없음(whole-system mode. 아무것도 변경되지 않음) |
| 12 | `protection_unavailable`: helper가 이 머신에서 킬 스위치를 설치하거나 검증할 수 없음 |
| 13 | `wrong_state`: 명령이 현재 상태와 맞지 않음(연결된 상태에서 connect, 연결 해제 상태에서 refresh 등) |
| 14 | `unsupported`: 이 데몬에는 whole-system mode가 컴파일되어 있지 않음 |

코드 4~9는 `CirquoraError::code()` 값(`not_found`, `invalid_config`, `port_in_use`, `limit_exceeded`, `no_exit_for_policy`, `timeout`)에 대응합니다.

## 명령

### `cirquora status`
데몬과 엔진 상태를 표시합니다. 엔진 종류, 엔진 상태(부트스트랩 퍼센트), 상태별 엔드포인트 수, 활성 연결, 전체 처리량을 보여 줍니다.
데몬이 응답하면(엔진이 실패했더라도) 종료 코드 0, 그렇지 않으면 3입니다. 텍스트 보기에서는 C Tor 엔진을 `c-tor`로 표시하며, JSON과 설정에서는 `c_tor`를 사용합니다. `--json`은 `daemon_version`, `engine`(`kind`, 그리고 `{"state":"ready"}` 같은 객체인 `state`), `endpoints`(상태별 개수와 `total`), `connections`, `traffic`을 가진 객체를 반환합니다.

### `cirquora list`
프록시 엔드포인트를 나열합니다.
플래그: `--group <name|id>`, `--state <state>`(9가지 상태 중 하나이며 알 수 없는 값은 종료 코드 2), `--country <cc>`, `--sort <field>`(`id`, `name`(기본값), `status`, `group`, `port`, `country`, `latency`, `uptime`), `--no-header`.
열: id, status, name, group, 로컬 엔드포인트, 출구 국가, 출구 IP, UNIQUE, 지연 시간, 가동 시간. 알 수 없는 값은 `-`로 출력하며, 임의의 대체 값은 출력하지 않습니다. 중지된 엔드포인트는 다시 프로브되기 전까지 마지막으로 관측된 출구를 계속 표시하며 UNIQUE는 `-`입니다.
`UNIQUE`는 **측정된** 값입니다. 서비스 중인 다른 엔드포인트가 현재 같은 출구 IP를 가지고 있지 않으면 `unique`, 하나 이상 있으면 `DUP`(터미널에서는 빨간색), 알 수 없으면 `-`입니다. stderr의 안내 문구가 중복 개수를 알려 줍니다. `--json` 출력에는 엔드포인트마다 `status.exit_unique`와 `status.ip_changed_at`이 포함됩니다.

### `cirquora start <target...>`
id, 고유한 id 접두사 또는 이름으로, 혹은 `--group <g>`나 `--all`로 엔드포인트를 시작하며, 이 중 어느 것도 없으면 명령은 종료 코드 2로 끝납니다. 엔진이 중지되어 있으면 먼저 시작합니다(헤드리스 데몬이 이렇게 가동됩니다). `--no-wait`가 없으면 엔드포인트가 Starting/Bootstrapping 상태를 벗어날 때까지 기다립니다. 출력은 엔드포인트마다 한 줄입니다(`ok    pool-1 (127.0.0.1:10801) -> ready`). 일부가 실패하면 종료 코드 10입니다.

### `cirquora stop <target...>`
엔드포인트를 중지합니다(같은 선택자). 기본은 정상 종료이며, `--force`는 활성 연결을 즉시 닫습니다(어느 경우든 드레이닝은 데몬이 제한합니다). `--all`은 확인을 요청하며, 터미널이 없으면 `-y/--yes`가 필요하고 없으면 종료 코드 2로 끝납니다.

### `cirquora rotate <target...>`
새 ID: 지정한 엔드포인트(id, 이름, `--group <g>` 또는 `--all`)에 새 출구 IP를 받게 하며, 다른 모든 엔드포인트는 회로를 유지합니다. 각 엔드포인트는 새 격리 ID를 받고 출구를 다시 프로브합니다. 엔드포인트에 `unique_exit`(기본값)가 있고 서비스 중인 다른 엔드포인트가 새 IP를 공유하면 최대 8회까지 다시 교체합니다. 새 IP는 이전 IP와도 달라지도록 시도합니다(최선 노력). 기존 연결은 이전 회로를 유지하고, 새 연결은 새 회로를 사용합니다.
`--all` / `--group`에서는 서비스 중인 엔드포인트만 교체되며, 중지된 엔드포인트를 지정하면 오류입니다. 플래그: `--no-wait`(교체는 데몬에서 계속되며 결과는 `pending`으로 보고됩니다).
출력: 엔드포인트마다 `ok    <name>: <old ip> -> <new ip> (unique|DUP, N attempt(s))`(`--no-wait`에서는 `..    <name>: rotating in the background`, 실패 시 `FAIL  <name>: <error>`). `--json`은 `{"results":[{"id","name","ok","old_ip","new_ip","attempts","unique","pending","error"}]}`를 출력합니다. 일부 엔드포인트가 실패하면 종료 코드 10이며, 엔드포인트 하나가 실패하면 해당 오류(예: `could not obtain a unique exit IP (pool larger than available exits for policy?)`)와 함께 종료 코드 1입니다.
고유성은 Cirquora가 최선 노력으로 강제합니다. Tor는 서로 다른 출구를 보장하지 않습니다([arti-backend-notes.md](../../arti-backend-notes.md) 참고).

### `cirquora inspect <target>`
엔드포인트 하나를 자세히 보여 줍니다. 설정(그룹 상속을 반영해 확정된 값), 상태, 마지막 오류, 마지막 점검 시각, 연결, 트래픽, 관측된 출구 정보(관측값으로 표시), 해당 출구가 풀에서 고유한지 여부, IP가 마지막으로 바뀐 시각, 유효한 교체 정책, 최근 이벤트입니다.
플래그: `--events <n>`(기본값 10).

### `cirquora config`
하위 명령:
- `config get [key]` / `config set <key> <value>`: 애플리케이션 설정입니다. 키는 [설정](configuration.md#애플리케이션-설정) 이름이며 중첩된 키는 점으로 구분합니다(`limits.max_endpoints`). 값은 가능하면 JSON으로 파싱하고 그렇지 않으면 문자열로 취급합니다. 엔진 값은 `arti`, `c_tor`, `mock`입니다. 엔진과 리스너에 영향을 주는 변경은 엔진 또는 데몬을 재시작한 뒤 적용됩니다.
- `config export [--format json|toml] [-o file]`: 버전이 있는 프로필 내보내기(비밀 정보 없음).
- `config import <file> [--dry-run] [--replace]`: 검증하고, `--dry-run`이 아니면 적용합니다. 이전 `schema_version`은 마이그레이션합니다. 기본적으로 병합하며(이미 있는 id의 항목은 충돌로 보고되며 아무것도 변경되지 않고 종료 코드는 5), `--replace`는 모든 엔드포인트, 그룹, 지역 프로필을 교체합니다. 가져온 파일 안의 보안 관련 설정은 적용되지 않고 stderr에 나열되며, 루프백이 아니거나 자동 시작하는 엔드포인트에 대해서는 경고가 출력됩니다.
- `config path`: 데이터 및 설정 디렉터리와 CLI가 사용할 소켓 경로를 출력합니다.
- `config validate <file>`.
잘못된 입력은 종료 코드 5로 끝나고 검증 오류를 출력합니다.

### `cirquora groups`
- `groups list`(id, name, endpoints, serving)
- `groups show <group>`
- `groups create <name>` / `groups delete <group> [--yes]`(삭제해도 엔드포인트는 그룹 없음 상태로 남으며, 터미널이 없으면 `--yes`가 필요)
- `groups start <group>` / `groups stop <group>`(그룹에 해당하는 엔드포인트가 없으면 `nothing to start` / `nothing to stop`)

### `cirquora logs`
크기가 제한된 활동 로그를 표시합니다.
플래그: `--level <error|warn|info|debug>`, `--component <name>`, `--since <duration|timestamp>`, `-n, --lines <n>`(기본값 50), `-f, --follow`, `--grep <text>`(대소문자 구분 없음). `--since`는 `30s`, `10m`, `2h`, `1d`, 유닉스 초 또는 RFC 3339 UTC 타임스탬프를 받습니다.
로그에는 사용자 트래픽, 목적지, 비밀 정보가 절대 포함되지 않습니다. `--follow`는 중단될 때까지 실행됩니다.

### `cirquora geoip`
로컬 GeoIP 데이터베이스입니다([설정 레퍼런스](configuration.md#geoip-데이터베이스) 참고).
- `geoip status`: 상태(`missing`, `downloading`, `ready`, `updating`, `error`), 빌드 날짜, 마지막 확인과 마지막 업데이트, 소스(`tor` 또는 `direct`), 설치된 에디션, 마지막 오류. `--json`은 `GeoipStatus` 객체를 출력합니다.
- `geoip update [--no-wait]`: 지금 더 새로운 데이터베이스가 있는지 확인하고 결과를 기다립니다(`--timeout`으로 제한, 기본값 600초). `--no-wait`는 확인만 시작합니다. `--timeout`으로 대기가 끊기면 명령은 종료 코드 1로 끝나지만("timed out waiting for the GeoIP check") 데몬은 계속 진행합니다. 앱이 이를 자동으로 수행하므로, 확인을 강제하거나 스크립트에서 사용할 때만 쓰십시오. 모의 엔진에는 네트워크가 없으므로 그곳에서는 상태가 `missing`으로 유지됩니다.

### `cirquora stats`
로컬 사용 통계입니다(측정값만 다루며 목적지나 클라이언트는 절대 포함하지 않음. [통계](statistics.md) 참고).
- `stats [--range day|week|month|year|all] [--json]`: 범위(기본값 `week`)의 요약입니다. 입출력 트래픽, 연결, 관측된 서로 다른 출구 IP와 현재 살아 있는 출구 IP, 국가와 네트워크, 신원 변경, 프로브 성공률, 고유성 비율, Tor 클라이언트 세션과 준비 시간, Tor 네트워크 정보("no data from the engine"일 수 있음), 트래픽 기준 상위 10개 출구 IP와 국가를 보여 줍니다. `--json`은 전체 `StatsReport`를 출력합니다.
- `stats exits [--sort traffic|used|time|last] [--limit N] [--offset N] [--search TEXT] [--json]`: 출구 IP 표입니다(IP, 국가, 네트워크, 사용 횟수, 유지 시간, 입력, 출력, 마지막 관측). `--limit`은 1-1000(기본값 20)이며, `--search`는 IP 접두사, 국가 코드, ASN 또는 조직과 일치합니다. `--json`은 `{"rows": [...], "total": n}`을 출력합니다.
- `stats export [--format json|csv] [--out FILE]`: 출구 IP 표를 JSON 또는 CSV로 stdout에, 또는 `FILE`(모드 0600)에 출력합니다. 데몬은 48 MiB를 넘는 내보내기를 거부합니다(`stats exits --limit/--offset` 사용).
- `stats reset [--yes]`: 모든 통계를 삭제합니다. 터미널에서는 확인을 요청하며, 터미널이 없으면 `--yes`가 필요합니다(종료 코드 2). 수집이 켜져 있으면 계속됩니다.

수집과 보관은 설정입니다. `cirquora config set stats.enabled false`, `cirquora config set stats.retention_days 90`(7-3650). 변경은 즉시 적용됩니다.

### `cirquora system`
Whole-system mode: IP 노출 보호(킬 스위치)와 함께 이 컴퓨터의 모든 TCP 트래픽을 Tor로 보냅니다. 가이드: [system-mode.md](system-mode.md). `status`, `lanes`, `restore --dry-run`을 제외한 모든 것에 권한 있는 helper `cirquora-netd`가 필요하며, 없으면 `connect`는 종료 코드 11로 끝나고 아무것도 변경하지 않습니다.

- `system connect [--mode whole-system|proxy-pool] [--lanes N] [--no-protection] [--accept-incomplete-relay-list] [--no-wait] [--yes]`: 모드를 연결합니다(기본값 `whole-system`. 선택한 모드는 `system.mode`로 저장되며 데스크톱 앱의 버튼 하나와 `auto_connect`가 이를 재사용합니다). `--lanes`는 8-22여야 합니다(범위를 벗어나거나 숫자가 아닌 값은 요청 전에 종료 코드 2로 끝나며, 데몬이 다시 검증하여 종료 코드 5). `--no-protection`은 킬 스위치 없이 연결합니다. Tor가 실패하면 실제 IP가 노출되며, 확인이 필요하고(`--yes`, 비대화형이면 종료 코드 2) `system protection on` 전까지 저장됩니다. `--lanes`와 `--no-protection`은 설정에 저장됩니다. `--accept-incomplete-relay-list`는 킬 스위치를 약화시킵니다(`--no-protection`처럼 확인이 필요). C Tor 엔진은 다이얼할 모든 릴레이를 나열할 수 없으므로, 기본적으로 이 엔진을 사용한 보호된 connect는 거부됩니다(`relay_list_incomplete`). 이 플래그는 이번 connect에 한해 Tor 연결에 대한 최선 노력 방화벽 허용을 수락합니다(저장되지 않음). `whole-system`에서는 상태가 `connected` 또는 `degraded`가 될 때까지(`--timeout`까지, 기본값 180초) 기다리며 진행 상황을 stderr에 출력하고, `--no-wait`는 규칙과 TUN이 설치되고 측정되면 반환합니다. 종료 코드 0은 connected/degraded, 9는 시간 초과 시점에도 아직 연결 중(네트워크는 보호된 상태로 유지됨), 11/12/13은 위의 표 참고, 1은 실패입니다. `--mode proxy-pool`은 엔진과 설정된 모든 엔드포인트를 시작합니다(helper는 관여하지 않음).
- `system disconnect [--restore-network]`: 차단, 해체, 무장 해제(역순). `--restore-network`는 상태 비저장 비상 복구도 실행합니다. 프록시 엔드포인트는 건드리지 않습니다(`stop --all` 사용).
- `system status [--json]`: 모드, 상태(`connected (12/12 lanes)`, `BLOCKED` 등), 보호(측정값: `on (armed)`, `on (BLOCKING since ...)`, `OFF`, `UNAVAILABLE`), 살아 있는 lane, 출구 국가, 중앙값 지연 시간, 흐름, 트래픽, 차단된 UDP 패킷, 마지막 오류. `--json`은 `SystemStatus` 객체를 출력합니다. 데몬이 응답하면 항상 종료 코드 0입니다.
- `system lanes [--json]`: lane마다 한 줄(LANE, STATE, EXIT IP, CC, LATENCY, FLOWS, IN, OUT, IP AGE, DUP). 모든 값은 측정값이며 알 수 없으면 `-`입니다. `DUP`는 다른 살아 있는 lane과 공유하는 출구 IP를 표시합니다. `--json`은 lane 객체 배열을 출력합니다. 연결되어 있지 않으면 비어 있습니다(안내 문구와 함께).
- `system refresh [<lane-id>...]`: 지정한 lane에 새 신원을 부여하며, 지정하지 않으면 모든 lane입니다. 연결되어 있지 않으면 종료 코드 13.
- `system restore [--dry-run] [--platform linux|macos|windows] [--yes]`: 비상 복구로, 모든 규칙, 라우트, TUN 장치, DNS 재정의를 제거하며 멱등입니다. 확인을 요청합니다(비대화형이고 `--yes`가 없으면 종료 코드 2). **데몬 없이도 동작합니다**: 데몬이 실행 중이 아니거나(또는 helper에 접근할 수 없으면) 이 명령은 `cirquora-restore` 바이너리와 같은 코드를 직접 실행하고 stderr에 그렇게 알립니다(관리자 권한 필요). `--dry-run`은 데몬에 접속하지 않으며 아무것도 변경하지 않고, 실행될 명령을 출력합니다(`--platform`은 다른 플랫폼의 명령을 보여 주며 `--dry-run`과 함께만 사용 가능).
- `system protection on|off [--yes]`: 런타임에 킬 스위치를 전환합니다. `off`에는 항상 확인이 필요하며(`--yes`, 비대화형이면 종료 코드 2) Tor가 비정상이어서 네트워크가 차단된 동안에는 거부됩니다(종료 코드 13. 네트워크가 필요하면 `system restore` 사용).

### `cirquora daemon stop`
데몬에 정상 종료를 요청합니다(IPC 명령 `shutdown`). 데몬은 모든 엔드포인트와 엔진을 중지하고, 포트를 해제하고, 소켓을 제거합니다. CLI는 소켓이 더 이상 연결을 받지 않을 때까지 기다립니다(`--timeout`으로 제한, 기본값 30초). 실행 중인 데몬이 없으면 종료 코드 3, 데몬이 요청을 수락했지만 여전히 실행 중이면 9입니다. 다른 모든 명령과 마찬가지로 권한 부여는 소켓의 소유자 전용 권한이 담당합니다. `--json`은 `{"stopped": true}`를 출력합니다.

### `cirquora version`
클라이언트 버전, (접속 가능하면) 데몬 버전, 엔진 백엔드와 버전, 빌드 대상을 출력합니다. `--json`을 지원합니다. 데몬 없이도 동작합니다(종료 코드 0. 데몬 필드는 없음).

## 예제

아래의 `rotate` 출력은 실제 Tor 네트워크(Arti)의 풀에서 얻은 실제 결과입니다. 나머지 출력은 모의 엔진(가짜 `198.18.x.x` 출구)을 사용하는 데몬이 만든 것이므로 지연 시간이 `0ms`입니다.

```console
$ cirquora status
Engine:       mock (ready)
Endpoints:    3 total, 3 serving, 0 with problems
              healthy 3
...
$ cirquora list --country DE
ID  STATUS   NAME    GROUP  LOCAL            EXIT  EXIT IP         UNIQUE  LATENCY  UPTIME
p1  healthy  pool-1  -      127.0.0.1:10801  DE    198.18.63.108   unique  0ms      7s
$ cirquora rotate pool-1
ok    pool-1: 204.8.96.81 -> 147.90.235.20 (unique, 1 attempt(s))
$ cirquora rotate --all --no-wait
..    pool-1: rotating in the background
$ cirquora inspect pool-1 --events 5
$ cirquora logs -f --level warn
$ cirquora --json list | jq '.[].status.exit'
{ "country": "DE", "ip": "198.18.96.38" }
$ cirquora config export --format toml -o backup.toml
exported to backup.toml
$ cirquora config set unique_exit_default false
unique_exit_default updated
$ cirquora config import pool.json --dry-run
would apply: 3 added, 0 updated, 0 removed
$ cirquora daemon stop
daemon stopped
```

Whole-system mode(테스트와 같이 모의 엔진과 모의 helper를 사용하는 데몬. 가짜 `198.18.x.x` 출구):

```console
$ cirquora system connect --lanes 8
connecting (0/8 lanes up)
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
$ cirquora system lanes
LANE  STATE    EXIT IP        CC  LATENCY  FLOWS  IN      OUT     IP AGE  DUP
0     healthy  198.18.40.17   DE  0 ms     0      0 B     0 B     -       -
...
$ cirquora system restore --dry-run --platform linux
DRY RUN: nothing was changed. Commands that would run:
...
```

스크립트 작성: `--json`을 써도 종료 코드는 여전히 오류 종류를 나타내므로 `cirquora rotate p1 || echo "rc=$?"`가 동작합니다(중지된 엔드포인트를 교체하면 `endpoint is not running`과 함께 종료 코드 1, 알 수 없는 이름은 종료 코드 4). 엔드포인트 여러 개를 시작할 때 일부만 시작되면 종료 코드 10을 반환합니다. `--json list` 객체의 형태는 `{config, effective, status}`이며, 수신 포트는 `.config.listen_port`입니다.

## 안전 동작

- 파괴적인 명령은 `--yes`가 없으면 확인을 요청하며, 비대화형 모드에서 `--yes` 없이 실행하면 종료 코드 2로 실패합니다.
- 루프백이 아닌 수신을 활성화하는 것은 플래그 하나로는 불가능합니다. 설정에 정의된 명시적 옵트인과 인증 필드가 필요하며 경고가 출력됩니다.
