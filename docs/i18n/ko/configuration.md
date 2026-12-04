> 영어 원문을 번역한 문서입니다. 내용이 다를 경우 영어 버전이 우선합니다.

# 설정 레퍼런스

구성할 수 있는 모든 항목, 즉 애플리케이션 설정, 엔드포인트 및 그룹 필드, 프로필, 환경 변수, 데몬 플래그를 다룹니다. 필드 이름은 프로필, `cirquora config get|set`, IPC 및 HTTP 인터페이스에서 사용하는 JSON/TOML 이름입니다.

## 목차

- [설정이 저장되는 위치](#설정이-저장되는-위치)
- [애플리케이션 설정](#애플리케이션-설정)
- [Whole-system mode 설정](#whole-system-mode-설정)
- [통계 설정](#통계-설정)
- [GeoIP 데이터베이스](#geoip-데이터베이스)
- [리소스 제한](#리소스-제한)
- [엔드포인트 필드](#엔드포인트-필드)
- [그룹 기본값과 상속](#그룹-기본값과-상속)
- [지역 정책과 지역 프로필](#지역-정책과-지역-프로필)
- [교체 정책](#교체-정책)
- [복구 설정](#복구-설정)
- [프로필](#프로필)
- [업데이트 (데스크톱 앱)](#업데이트-데스크톱-앱)
- [비밀 정보](#비밀-정보)
- [환경 변수](#환경-변수)
- [데몬 플래그](#데몬-플래그)
- [검증 규칙](#검증-규칙)

## 설정이 저장되는 위치

설정, 엔드포인트, 그룹, 지역 프로필은 데이터 디렉터리의 SQLite 데이터베이스 `cirquora.db`에 저장됩니다([위치](getting-started.md#데이터-위치)). 직접 편집하는 설정 파일은 없습니다. UI에서, `cirquora config set`으로, 또는 프로필을 가져와서 변경하십시오. 데스크톱 셸은 셸 전용 환경설정을 같은 디렉터리에 별도로 보관합니다. `shell.json`(`{"close_to_tray": false}`; **Close to tray**, 기본값은 꺼짐)과 `update.json`(업데이트 환경설정, [업데이트](#업데이트-데스크톱-앱) 참고)입니다. 이들은 아래의 설정 표에 포함되지 않으며 프로필과 함께 내보내지지 않습니다.

## 애플리케이션 설정

`cirquora config get [key]`는 설정을 출력하고, `config set <key> <value>`는 하나를 변경합니다(중첩된 키는 점으로 구분. 예: `limits.max_endpoints`). 기본값은 새로 설치한 상태의 값입니다.

| 키 | 타입 | 기본값 | 의미 |
|---|---|---|---|
| `language` | `"en"` \| `"ru"` | `"en"` | 인터페이스 언어. |
| `theme` | `"system"` \| `"light"` \| `"dark"` | `"system"` | 인터페이스 테마. |
| `run_mode` | `"desktop"` \| `"background"` | `"desktop"` | Desktop: 앱이 매니저를 호스팅하며 앱을 닫으면 엔드포인트가 중지됩니다. Background: 앱이 `cirquora-daemon`을 시작하여 사용하며, 창을 닫아도 엔드포인트가 유지됩니다. 다음 앱 시작 때 적용됩니다. |
| `engine` | `"arti"` \| `"c_tor"` \| `"mock"` | `"arti"` | Tor 백엔드. `c_tor`는 별도로 설치된 `tor`(0.4.7 이상)가 필요합니다. `mock`은 개발용 가짜 엔진이며 `mock-engine` 기능으로 컴파일된 빌드에서만 사용할 수 있습니다. 엔진을 (재)시작할 때 적용됩니다. |
| `default_exit_country` | ISO 3166-1 alpha-2 또는 `null` | `null` | **새** 엔드포인트에 자체 지역 정책도 그룹 지역 기본값도 없으면, 이 국가가 엄격하지 않은 허용 목록으로 설정됩니다. |
| `unique_exit_default` | bool | `true` | 새 엔드포인트의 `unique_exit` 기본값. |
| `auto_reconnect` | bool | `true` | 저장되며 Settings -> Health Monitoring에 표시됩니다. 엔드포인트 복구는 실제로는 [복구 설정](#복구-설정)이 좌우하며, 이 플래그는 현재 코드에서 별도의 효과가 없습니다. |
| `dns_via_tor` | bool | `true` | 투명성을 위해 노출됩니다. 프록시 엔드포인트는 항상 출구 릴레이에서 이름을 해석하며, 로컬에서 해석하는 코드 경로는 없습니다. 끄지 마십시오. |
| `health_interval_secs` | integer | `60` | 각 엔드포인트의 능동적 출구 프로브 사이의 시간(초). 유효 범위 5-86400(UI는 5-3600 제공). |
| `notifications` | bool | `true` | 엔진 및 엔드포인트 장애에 대한 데스크톱 알림. |
| `start_minimized` | bool | `false` | 데스크톱 앱이 숨겨진 상태(트레이/작업 표시줄)로 시작됩니다. |
| `limits` | object | 아래 참고 | [리소스 제한](#리소스-제한). |
| `api_enabled` | bool | `false` | 선택적 [HTTP API](../../api.md)를 시작합니다(`http-api` 기능으로 빌드된 데몬에서만). |
| `api_port` | integer | `17650` | HTTP API의 루프백 포트. 1024 이상. |
| `telemetry` | bool | `false` | 항상 false이며 `true`는 거부됩니다. Cirquora에는 텔레메트리가 없습니다. |
| `geoip_auto_update` | bool | `true` | [GeoIP 데이터베이스](#geoip-데이터베이스)를 자동으로 최신 상태로 유지합니다(시작 시 확인 후 매일). |
| `geoip_update_via` | `"tor"` \| `"direct"` | `"tor"` | GeoIP 데이터베이스의 다운로드 경로. `direct`는 GitHub에 사용자의 IP 주소를 노출하며, 가져온 프로필에서는 절대 적용되지 않습니다. |
| `geoip_asn` | bool | `true` | ASN 데이터베이스(약 9 MB)도 함께 유지합니다. |
| `geoip_city` | bool | `false` | City 데이터베이스(약 50 MB)도 함께 유지합니다. |
| `system` | object | 아래 참고 | [Whole-system mode 설정](#whole-system-mode-설정)(`system.mode`, `system.lanes` 등). |
| `stats` | object | 아래 참고 | [통계 설정](#통계-설정)(`stats.enabled`, `stats.retention_days`). |

`config set`은 값이 JSON으로 파싱되면 JSON으로 저장하므로, `config set unique_exit_default false`는 불리언이고 `config set engine c_tor`는 문자열입니다.

## Whole-system mode 설정

설정의 `system` 블록입니다([가이드](system-mode.md)). `cirquora config get system`으로 출력하고, `cirquora config set system.<field> <value>`로 필드 하나를 변경하거나, Settings -> Whole-system mode를 사용하십시오. 가져온 프로필은 이 값을 절대 변경하지 않습니다(가져오기 도구가 블록 전체를 무시함). 모든 값은 UI, CLI, IPC, 데스크톱 셸에서 동일하게 검증되며, 범위를 벗어난 값은 `invalid_config`로 거부되고 아무것도 저장되지 않습니다.

| 키 | 타입 | 기본값 | 유효 범위 | 의미 |
|---|---|---|---|---|
| `system.mode` | `"proxy_pool"` \| `"whole_system"` | `"proxy_pool"` | | 마지막으로 연결한 모드. Home 버튼, `auto_connect`, 모드 없는 `system_connect`가 이를 재사용합니다. `cirquora system connect`가 이를 저장합니다. |
| `system.ip_protection` | bool | `true` | | 킬 스위치. 연결된 동안 설정을 편집해서 끄는 것(거부됨)이 아니라 `cirquora system protection off`(확인 필요)로 끄십시오. 꺼져 있으면 Tor가 중단될 때마다 실제 IP가 노출됩니다. |
| `system.lanes` | integer | `12` | **8-22** | lane(Tor 신원)의 수. 연결된 동안 즉시 적용됩니다(새 풀이 공백 없이 교체됨). `connect --lanes N`이 이를 저장합니다. |
| `system.dispatch` | `"sticky"` \| `"round_robin"` | `"sticky"` | | 새 TCP 연결이 lane을 선택하는 방식(sticky: 같은 목적지는 같은 lane을 유지). 즉시 적용. |
| `system.lane_rotation_secs` | integer 또는 `null` | `null` | 최소 60 | 모든 lane의 신원을 이 간격마다 교체. 즉시 적용. |
| `system.lan_exempt` | bool | `true` | | 사설 주소 대역은 Tor와 차단을 우회(프린터, NAS, 라우터). 다음 connect에 적용. |
| `system.ipv6` | `"block"` \| `"route"` | `"block"` | | IPv6를 차단하거나 터널로 라우팅. 다음 connect에 적용. `route`는 어떤 플랫폼에서도 실환경에서 실행된 적이 없습니다. |
| `system.udp` | `"block"` | `"block"` | `block`만 가능 | Tor는 UDP를 전달할 수 없으며, UDP는 폐기되고 집계됩니다. |
| `system.exit_countries` | ISO 코드 목록 | `[]` | 최대 64개 | 모든 lane에 대한 출구 국가 허용 목록. 다음 connect에 적용. |
| `system.auto_connect` | bool | `false` | | 마지막으로 연결한 모드가 whole-system mode였다면 데몬이 시작될 때 다시 연결합니다. `--accept-incomplete-relay-list`는 절대 사용하지 않습니다. |

helper 위치: `CIRQUORA_NETD_SOCKET`(환경 변수)은 helper의 기본 소켓(Linux에서 `/run/cirquora-netd/netd.sock`, macOS에서 `/var/run/cirquora-netd/netd.sock`, Windows에서 `\\.\pipe\cirquora-netd`)을 재정의하고, `CIRQUORA_NETD_STATE_DIR`은 helper의 상태 디렉터리(Linux, 기본값 `/var/lib/cirquora-netd`)를 재정의합니다. helper는 root 소유의 자체 파일 `netd.json`(설치 프로그램이 기록: `reconcile_secs`, `engine_uids` 등)을 읽으며, 이 파일은 애플리케이션 설정이 아니고 내보내지 않습니다([system-mode-install.md](../../system-mode-install.md)).

## 통계 설정

`stats` 블록입니다([통계](statistics.md)). 변경은 즉시 적용됩니다.

| 키 | 타입 | 기본값 | 유효 범위 | 의미 |
|---|---|---|---|---|
| `stats.enabled` | bool | `true` | | 통계를 로컬에 기록합니다. 끄면 기록이 즉시 중단되며, 기존 데이터는 지울 때까지 남아 있습니다(`cirquora stats reset --yes` 또는 Statistics 화면 하단의 설정 블록). |
| `stats.retention_days` | integer | `365` | 7-3650 | 데이터를 보관하는 기간. 이보다 오래된 행은 시작 시, 하루에 한 번, 기간을 줄이면 즉시 삭제됩니다. |

통계는 같은 `cirquora.db`에 저장됩니다. 목적지, 포트, 클라이언트 주소는 절대 포함하지 않습니다.

## GeoIP 데이터베이스

출구 IP는 MaxMind GeoLite2 데이터베이스로 국가, 네트워크(ASN), 도시로 **로컬에서** 확인되며, 조회 서비스에는 접속하지 않습니다. 직접 관리할 필요는 없습니다. 첫 실행 시 다운로드되고 자동으로 업데이트됩니다([design-notes.md](../../design-notes.md#geoip-database)).

* 위치: `<data dir>/geoip/`에 `GeoLite2-Country.mmdb`, 선택적인 `GeoLite2-ASN.mmdb`와 `GeoLite2-City.mmdb`, 각 파일의 이전 버전 복사본 `.prev`(대체용), 그리고 `meta.json`(파일별 ETag, 빌드 날짜, 마지막 확인, 마지막 업데이트, 소스)이 있습니다. 디렉터리를 삭제하면 처음부터 다시 다운로드합니다.
* 소스: `https://raw.githubusercontent.com/P3TERX/GeoLite.mmdb/download/<file>`(MaxMind GeoLite2의 미러). 버전 확인은 조건부 요청(저장된 ETag를 사용한 `If-None-Match`)이며, `304`는 수백 바이트면 충분합니다.
* 일정: 시작 후 약 5초 뒤 첫 확인(Tor 클라이언트가 준비될 때까지 대기하며, 직접 중지하지 않았다면 클라이언트는 필요할 때 시작됨), 이후 지터를 두고 24시간마다 확인합니다. 실패하면 백오프로 재시도합니다(5분에서 최대 6시간). `cirquora geoip update` 또는 Settings의 **Check now**는 즉시 확인합니다.
* 경로: 기본적으로 Tor 클라이언트를 통합니다(격리 키 `sys:geoip`). `geoip_update_via: direct`는 이 컴퓨터에서 직접 다운로드하며 GitHub에 사용자의 IP 주소가 보입니다.
* 안전성: 모든 파일은 크기가 제한되고, 검증(실제 mmdb인지, 올바른 에디션인지, 그럴듯한 빌드 날짜인지, 전체 무결성 순회, 설치된 것보다 오래되지 않았는지)을 거쳐 원자적으로 교체됩니다. 잘못된 다운로드가 정상적인 데이터베이스를 대체하는 일은 없습니다.
* 저작자 표시: 이 제품에는 MaxMind가 만든 GeoLite2 데이터가 포함되어 있으며, <https://www.maxmind.com>에서 구할 수 있습니다(GeoLite2 EULA, CC BY-SA 4.0). 데이터베이스는 번들로 포함되지 않으며 런타임에 다운로드됩니다.

## 리소스 제한

매니저와 프록시 계층이 강제합니다. `cirquora config set limits.<name> <n>`.

| 키 | 기본값 | 유효 범위 | 의미 |
|---|---|---|---|
| `max_endpoints` | 1000 | 1-10000 | 이보다 많이 생성하면 `limit_exceeded`로 실패합니다. |
| `max_connections_total` | 8192 | >= 1 | 모든 엔드포인트에 걸친 동시 클라이언트 연결 수. 초과하면 새 연결이 거부됩니다. |
| `max_connections_per_endpoint` | 512 | >= 1 | 엔드포인트당 동시 연결 수. |
| `max_parallel_health_checks` | 4 | >= 1 | 동시 출구 프로브 수. |
| `max_parallel_starts` | 16 | >= 1 | 동시에 시작하는 엔드포인트 수(`start --all`). |
| `event_queue_capacity` | 1024 | 16-1000000 | 크기가 제한된 이벤트 큐. 오버플로는 구독자에게 lagged 이벤트로 보고됩니다. |
| `log_retention_rows` | 10000 | 100-1000000 | 데이터베이스에 보관하는 활동 로그 행 수. |

운영 체제의 열린 파일 제한도 풀 크기를 제한합니다. [문제 해결](troubleshooting.md#큰-풀에서-발생하는-too-many-open-files-emfile)을 참고하십시오.

## 엔드포인트 필드

프로필의 `proxies` 항목 하나(`ProxyConfig`)입니다.

| 필드 | 타입 | 기본값 | 의미 |
|---|---|---|---|
| `id` | string | (프로필에서 필수) | 안정적인 식별자. 고유한 문자열이면 무엇이든 가능합니다(UI는 UUID를 생성). CLI 명령은 id, 고유한 id 접두사 또는 이름을 받습니다. |
| `name` | string | (필수) | 출력 가능한 문자 1-64자, 제어 문자 불가. |
| `group` | 그룹 id 또는 `null` | `null` | 엔드포인트가 속한 그룹. |
| `listen_ip` | IP 주소 | UI에서는 `127.0.0.1` | 수신 주소. `allow_external`이 아니면 루프백이어야 합니다. |
| `listen_port` | integer | (필수) | 1024-65535. 주소별로 고유해야 하며, 와일드카드 주소는 해당 포트의 모든 주소와 충돌합니다. |
| `protocol` | `"socks5"` \| `"http_connect"` | (필수) | SOCKS5(CONNECT만 지원. UDP 및 BIND 없음) 또는 HTTP CONNECT. |
| `overrides` | object | `{}` | 그룹 기본값에 대한 엔드포인트별 재정의: `geo`, `recovery`, `rotation`, `unique_exit`. [상속](#그룹-기본값과-상속)을 참고하십시오. |
| `allow_external` | bool | `false` | 루프백이 아닌 `listen_ip`를 위한 명시적 옵트인. `auth`가 필요합니다. |
| `auth` | `{username, secret_ref}` 또는 `null` | `null` | 리스너의 사용자 이름/비밀번호. 비밀번호에 대한 **참조**만 저장됩니다. [비밀 정보](#비밀-정보)를 참고하십시오. |
| `auto_start` | bool | `false` | 엔진과 함께 시작합니다. |
| `unique_exit` | bool | `true` | 이 엔드포인트에 대해 최선 노력으로 고유 출구 IP를 강제합니다. |
| `rotation` | 교체 정책 또는 `null` | `null` | 자동 또는 스티키 교체. `null`은 그룹 기본값을 상속합니다(없으면 요청 시에만 교체). |

## 그룹 기본값과 상속

그룹(프로필의 `groups`)은 `id`, `name`(1-64자), `defaults`(`geo`, `recovery`, `rotation`, `unique_exit`)를 가집니다. 엔드포인트의 유효 값은 엔드포인트 자체 값이 설정되어 있으면 그 값, 아니면 그룹의 값, 아니면 애플리케이션 기본값(지역 제한 없음, 기본 복구 설정, 요청 시 교체)입니다. 그룹의 `unique_exit`는 UI에서 새 엔드포인트를 미리 채우는 데 쓰이는 **권장값**일 뿐이며, 실제로 적용되는 플래그는 각 엔드포인트의 것입니다. `cirquora inspect`는 확정된 값을 보여 줍니다.

## 지역 정책과 지역 프로필

| 필드 | 의미 |
|---|---|
| `allow` | 허용되는 출구 국가(ISO alpha-2, 대문자로 저장). 비어 있으면 모두 허용. |
| `exclude` | 제외되는 출구 국가. |
| `strict` | `true`: 일치하는 출구가 없으면 실패(`no_exit_for_policy`)하며 제한을 완화하지 않습니다. `false`: 엔진이 다른 출구를 사용할 수 있으며 경고를 기록합니다. |

한 국가를 두 목록에 동시에 넣을 수 없습니다. **지역 프로필(geo profile)**(프로필의 `geo_profiles`)은 `{id, name, policy}`이며, UI가 엔드포인트나 그룹에 복사하는 저장된 정책입니다. 백엔드별 지원이 다릅니다(README [비교](README.md#arti-vs-c-tor)).

## 교체 정책

| 필드 | 의미 |
|---|---|
| `interval_secs` | N초마다 자동으로 새 IP를 받습니다. 30-604800. `null` = 요청 시. |
| `sticky` | 자동으로 교체하지 않으며 고유성 충돌에서도 양보하지 않습니다. `interval_secs`와 함께 사용할 수 없습니다. |

## 복구 설정

| 필드 | 기본값 | 의미 |
|---|---|---|
| `enabled` | `true` | degraded 또는 failed 상태인 엔드포인트의 자동 복구. |
| `max_attempts` | 5 | 엔드포인트가 `failed`로 남기 전까지의 연속 시도 횟수(서킷 브레이커). UI: 1-100. |
| `base_backoff_ms` | 1000 | 초기 지수 백오프(지터 포함). UI: 100 이상. |
| `max_backoff_ms` | 60000 | 백오프 상한. 초기값 이상이어야 합니다. |

## 프로필

프로필은 백업과 일괄 생성에 쓰이는, 이식 가능하고 버전이 있는 문서입니다. 형식은 JSON 또는 TOML입니다.

```json
{
  "schema_version": 1,
  "settings": { "...": "optional; only the safe subset is applied on import" },
  "groups": [
    {"id": "g-de", "name": "germany", "defaults": {"geo": {"allow": ["DE"], "strict": true}}}
  ],
  "proxies": [
    {"id": "p1", "name": "pool-1", "listen_ip": "127.0.0.1", "listen_port": 10801,
     "protocol": "socks5", "auto_start": true, "group": "g-de"}
  ],
  "geo_profiles": [
    {"id": "gp1", "name": "EU", "policy": {"allow": ["DE", "NL", "SE"], "exclude": [], "strict": false}}
  ]
}
```

- `schema_version`은 필수이며, 이전 버전은 가져올 때 마이그레이션됩니다.
- 내보내기: `cirquora config export [--format json|toml] [-o file]` 또는 Settings -> Advanced. 내보낸 파일에는 **비밀 정보가 없습니다**.
- 가져오기: `cirquora config validate <file>`, `config import <file> [--dry-run] [--replace]` 또는 Settings -> Advanced -> Import(UI에서는 8 MB 제한). 검증은 모든 항목을 대상으로 하며, 하나라도 유효하지 않으면 아무것도 적용되지 않습니다. 병합 시 id 충돌이 보고되며, `--replace`는 모든 엔드포인트, 그룹, 지역 프로필을 교체합니다.
- 가져온 파일 안의 보안 관련 **설정**(`engine`, `api_enabled`, `api_port`, `run_mode`, `limits`, `dns_via_tor`, `telemetry`, `system`)은 절대 적용되지 않으며, 가져오기 도구가 해당 목록을 알려 줍니다. 루프백 밖에 바인딩하거나 자동 시작하는 가져온 엔드포인트는 경고를 발생시킵니다.
- 예제의 `settings`는 자리 표시자입니다. 이 키를 생략하거나 완전한 설정 객체를 지정하십시오(`cirquora config export`가 형태를 보여 줍니다). 예제에 나온 형태의 엔드포인트와 그룹은 실행 중인 데몬에 가져와 검증했습니다.

## 업데이트 (데스크톱 앱)

데스크톱 셸에는 서명된 업데이터가 포함되어 있습니다(Settings -> About -> Updates: 현재 버전, **Check now**, **Check for updates automatically**, **Update channel** Stable 또는 Beta). 환경설정은 `update.json`(`auto_check`, 기본값 `true`; `channel`, 기본값 `stable`)에 저장됩니다. 시작 45초 후에 확인하고 이후 24시간마다 확인하며, 엄밀히 더 새로운 버전만 제안하고(stable 채널은 프리릴리스를 절대 제안하지 않음), 앱에 내장된 공개 키로 minisign 서명을 검증하며, **Install update**를 누른 뒤에만 설치합니다(먼저 데이터베이스를 `cirquora.db.pre-update-<version>`으로 백업함). **상태:** 코드는 트리에 있지만 서명 키와 첫 릴리스는 아직 없으므로, 실제 공개 키가 없는 빌드는 "Updates are not available in this build"라고 보고하고 네트워크 요청을 하지 않습니다. 서명 키가 설정되기 전까지 비활성이며 첫 릴리스와 함께 계획되어 있습니다([updater.md](../../updater.md)). 데몬과 CLI는 업데이트를 확인하지 않습니다.

## 비밀 정보

엔드포인트 비밀번호(`auth`용)는 데이터베이스, 프로필, 로그, 진단 정보에 절대 기록되지 않습니다. `auth.secret_ref`는 비밀번호를 조회하는 데 쓰는 이름입니다.

1. **OS 키체인**: 서비스 이름 `dev.cirquora.app`, 계정 = `secret_ref`(macOS Keychain, Windows Credential Manager, Linux의 Secret Service). 자격 증명이 있는 엔드포인트를 저장하면 데스크톱 앱이 기록합니다.
2. 헤드리스 데몬을 위한 **환경 변수** `CIRQUORA_SECRET_<REF>`: `<REF>`는 `secret_ref`를 대문자로 바꾸고 영숫자가 아닌 모든 문자를 `_`로 치환한 것입니다(`pool-1`은 `CIRQUORA_SECRET_POOL_1`이 됩니다). 데몬은 키체인을 먼저 시도한 뒤 환경 변수를 시도합니다.

Secret Service가 없는 Linux(헤드리스 서버, 최소 데스크톱)에서는 키체인을 사용할 수 없으므로 환경 변수를 사용하십시오. [문제 해결](troubleshooting.md#linux에서-발생하는-키체인-오류)을 참고하십시오.

## 환경 변수

| 변수 | 사용 대상 | 의미 |
|---|---|---|
| `CIRQUORA_DATA_DIR` | 데몬, CLI, 데스크톱 | 데이터 디렉터리(OS별 기본값). |
| `CIRQUORA_SOCKET` | 데몬, CLI, 데스크톱(`--socket` 플래그가 우선) | IPC 소켓 경로 또는 Windows 파이프 이름. 디렉터리는 사용자 소유이며 모드 0700이어야 하고, 경로는 OS의 소켓 경로 길이 제한(macOS 약 104자, Linux 108자)보다 짧아야 합니다. |
| `CIRQUORA_ENGINE` | 데스크톱 셸 | 개발용 재정의: `arti`, `ctor` 또는 `mock`(`mock`에는 `mock-engine` 기능이 있는 빌드가 필요). |
| `CIRQUORA_TRAY` | 데스크톱 셸 | `1` 또는 `0`은 Linux에서 **Close to tray**가 사용하는 "트레이 아이콘이 보인다"는 가정을 강제합니다(그렇지 않으면 `XDG_CURRENT_DESKTOP`로 추측). |
| `CIRQUORA_DAEMON_BIN` | 데스크톱 셸 | Background 모드에서 실행할 `cirquora-daemon` 바이너리의 경로. |
| `CIRQUORA_TOR_BIN` | C Tor 백엔드 | `tor` 바이너리의 경로(없으면 `PATH`). 모든 사용자가 쓸 수 없는 실행 파일에 대한 절대 경로여야 합니다. |
| `CIRQUORA_API_TOKEN` | `http-api` 데몬 | `<data_dir>/api-token` 대신 사용하는 Bearer 토큰(16자 이상). 더 짧은 값은 조용히 무시되고 토큰 파일이 사용됩니다. |
| `CIRQUORA_UPDATE_ENDPOINT` | 데스크톱 셸 | 업데이트 매니페스트 URL을 재정의(https만 가능). [업데이트](#업데이트-데스크톱-앱) 참고. |
| `CIRQUORA_NETD_SOCKET` | 데몬, CLI, 데스크톱 셸 | 권한 있는 helper `cirquora-netd`의 소켓(Windows: 파이프). [whole-system 설정](#whole-system-mode-설정) 참고. |
| `CIRQUORA_NETD_STATE_DIR` | helper(Linux) | helper의 상태 디렉터리(계획, epoch, 마커). |
| `CIRQUORA_SECRET_<REF>` | 데몬 | 리스너 비밀번호. [비밀 정보](#비밀-정보)를 참고하십시오. |
| `RUST_LOG` | 데몬 | 로그 필터(`--log`보다 우선). |
| `NO_COLOR` | CLI | 색상을 끕니다. |

## 데몬 플래그

`cirquora-daemon [run] [--data-dir <dir>] [--engine <arti|ctor>] [--tor-bin <path>] [--socket <path>] [--log <filter>]`(`--log`는 RUST_LOG 문법을 받으며 기본값은 `info`). `--engine`이 없으면 데몬은 저장된 설정의 엔진을 사용합니다. 표기에 유의하십시오. 플래그 값은 `ctor`이고 저장된 설정 값은 `c_tor`입니다. `--engine mock`은 `mock-engine` 기능이 있는 빌드에만 존재합니다. `--tor-bin`(또는 `CIRQUORA_TOR_BIN`, 그다음 `PATH`)은 C Tor용 `tor` 바이너리를 지정하며, 의도적으로 저장되는 설정이 아닙니다. 데몬은 포그라운드에서 실행되며, `cirquora daemon stop`, SIGTERM 또는 Ctrl-C로 중지합니다. Unix에서는 시작할 때 열린 파일 소프트 제한을 하드 제한 쪽으로 올리며(상한 65535), `limits.max_endpoints`가 들어갈 수 없으면 명확한 메시지와 함께 시작을 거부합니다.

## 검증 규칙

모든 경계(UI, CLI, IPC, 가져오기, API)에서 동일하게 적용됩니다.

- 이름: 출력 가능한 문자 1-64자.
- 포트: 1024-65535(특권 포트는 거부), 같은 주소와 포트에 엔드포인트가 둘 이상 있을 수 없음.
- 루프백이 아닌 `listen_ip`에는 `allow_external: true`와 `auth`가 필요합니다.
- 교체 간격 30-604800초이며 `sticky`와 함께 사용할 수 없습니다.
- 국가 코드는 ASCII 문자 두 개이며, 한 국가를 허용과 제외에 동시에 둘 수 없습니다.
- Whole-system 설정: lane 8-22, 교체 간격 최소 60초, 출구 국가 최대 64개, `udp`는 `block`만 가능.
- 통계: `stats.retention_days` 7-3650.
- 설정: `language`는 `en` 또는 `ru`, `health_interval_secs`는 5-86400, `api_port`는 1024 이상, `telemetry`는 false여야 하며, 제한은 위의 범위 안이어야 합니다.
