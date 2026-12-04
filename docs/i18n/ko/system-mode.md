> 영어 원문을 번역한 문서입니다. 내용이 다를 경우 영어 버전이 우선합니다.

# Whole-system mode (사용자 가이드)

Whole-system mode(시스템 전체 모드)는 **이 컴퓨터의 모든 TCP 트래픽**을 Tor로 보내고, DNS도 Tor를 통해 처리하며,
**IP 노출 보호(IP exposure protection)**를 켜면 직접 연결로 되돌아가는 일 없이 네트워크를 차단합니다.
애플리케이션이 직접 선택해서 사용하는 로컬 프록시 엔드포인트인 기존 **프록시 풀(proxy pool)** 모드와 나란히 존재합니다.

설계: [system-mode-architecture.md](../../system-mode-architecture.md).
여전히 누출될 수 있는 것: [system-mode-threat-model.md](../../system-mode-threat-model.md). helper 설치:
[system-mode-install.md](../../system-mode-install.md).

## 목차

- [상태: 검증된 것과 검증되지 않은 것](#상태-검증된-것과-검증되지-않은-것)
- [동작 방식](#동작-방식)
- [활성화하기](#활성화하기)
- [IP 노출 보호 설명](#ip-노출-보호-설명)
- [Lane](#lane)
- [설정](#설정)
- [명령줄과 API](#명령줄과-api)
- [한계: 보호하지 않는 것](#한계-보호하지-않는-것)
- [문제 해결](#문제-해결)
- [복구: 네트워크 되찾기](#복구-네트워크-되찾기)

## 상태: 검증된 것과 검증되지 않은 것

| 부분 | 실행으로 검증됨 | 검증되지 않음 |
|---|---|---|
| 데몬, IPC, CLI 통합(connect, lane, `lane:N` 소스가 있는 통계, 차단/복구, restore, 설정 검증, `helper_missing`, 종료, auto-connect) | 예: **모의(mock)** helper 백엔드, 메모리 내 TUN, 모의 Tor 엔진을 사용한 데몬 테스트(실제 네트워크 변경 없음) | - |
| 모의 helper와 메모리 내 TUN을 사용해 오케스트레이터를 거치는 실제 Tor(Arti) | 예, 부담 없는 1회 실행(개발 노트 참조) | 장시간 soak |
| Linux 방화벽/라우팅/DNS(nftables, 정책 라우팅) | 예, 컨테이너 랩에서([system-mode-linux.md](../../system-mode-linux.md) 참조) | 모든 누출 경로에 대한 패킷 캡처 증명; 부팅/업데이트 경합 |
| macOS(pf, utun, `networksetup`) 및 Windows(WFP, Wintun) 백엔드 | 컴파일, 드라이런, 단위 테스트만 수행 | **실제 시스템에서는 한 번도 실행하지 않음**. 아직 의존하지 마십시오 |
| helper에서 데몬으로 TUN 장치 넘기기 | 예(unix): 데몬 테스트가 모의 백엔드가 있는 helper 서버를 상대로 실제 unix 소켓 위에서 실제 `NetdClient`를 사용합니다. 디스크립터가 `SCM_RIGHTS`로 도착해 채택되고, helper가 TUN을 다시 만든 뒤 다시 받아옵니다 | 실제 머신에서 실제 권한 있는 helper와 함께 동작하는 데몬(실행한 적 없음); Windows 데이터 파이프 공급자(`HelperPipeProvider`)는 컴파일만 되고 실행한 적 없음 |

실제 실행 1회(RUN, 2026-12-04): 공개 Tor 네트워크 위의 실제 Arti 엔진, netd **모의** helper(머신의 방화벽, 라우트, DNS 변경 없음),
메모리 내 TUN, 프로세스 내 데몬을 상대로 한 `cirquora` CLI
(`cargo run -p cirquora-daemon --example live_system_cli`). connect 명령 후 약 16초 만에 lane 8개가 모두 살아 있었고,
상태는 `degraded (2/8)`를 거쳐 `connected`가 되었으며, TUN -> 스택 -> lane -> Tor를 거쳐 가져온 HTTP 요청 하나가 `HTTP/1.1 200 OK`로 응답했고,
`disconnect` 후 모의 helper는 깨끗했습니다. 실행이 끝난 시점의 CLI 출력입니다(출구 IP는 실제 Tor 출구입니다).

```console
$ cirquora system status
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
Exit countries: AT, DE, FR, NL, SE, UA, US
Latency:      3046 ms (median of live lanes)
Flows:        0 active
Traffic:      in 888 B, out 56 B
Blocked UDP:  0 packet(s) (Tor cannot carry UDP)
$ cirquora system lanes
LANE  STATE    EXIT IP          CC  LATENCY  FLOWS  IN     OUT   IP AGE  DUP
0     healthy  192.42.116.143   NL  3276 ms  0      888 B  56 B  15s     -
1     healthy  185.220.101.169  DE  3088 ms  0      0 B    0 B   15s     -
2     healthy  109.70.100.13    AT  2034 ms  0      0 B    0 B   16s     -
3     healthy  203.55.81.1      FR  2324 ms  0      0 B    0 B   16s     -
4     healthy  204.8.96.168     US  3005 ms  0      0 B    0 B   16s     -
5     healthy  193.218.118.128  UA  3460 ms  0      0 B    0 B   12s     -
6     healthy  171.25.193.132   SE  4768 ms  0      0 B    0 B   15s     -
7     healthy  45.66.35.40      NL  1671 ms  0      0 B    0 B   14s     -
```

"지원됨"은 테스트 보고서가 그것을 증명한다는 뜻입니다. 이 글을 쓰는 시점에 일상적인 사용이 증명된 플랫폼은 없습니다.
whole-system mode는 **실험적**인 기능으로 취급하십시오.

## 동작 방식

```
 applications ──TCP──▶ TUN device ──▶ userspace TCP stack ──▶ lane (one of 8-22 Tor identities) ──▶ Tor ──▶ exit
      │                                   │
      └──DNS (port 53)─────────────────▶ answered by Cirquora through Tor (the exit resolves names)
```

* **데몬(daemon)**은 관리자 권한 없이 실행됩니다. 모든 네트워크 변경(방화벽 규칙, TUN, 라우트, 리졸버)은
  그럴 수 있는 유일한 프로세스인 작은 권한 있는 **helper** `cirquora-netd`가 수행합니다. 데몬은 로컬 소켓으로 helper에 접근합니다
  (기본값은 Linux에서 `/run/cirquora-netd/netd.sock`, macOS에서 `/var/run/cirquora-netd/netd.sock`,
  Windows에서 `\\.\pipe\cirquora-netd`이며, 환경 변수 `CIRQUORA_NETD_SOCKET`으로 재정의할 수 있습니다).
* **순서는 불변 조건입니다**. 차단 규칙을 먼저 설치하고, 그다음 TUN과 라우트를 설치하며, 그 후에야
  트래픽이 Tor를 통해 흐릅니다. 연결 해제는 그 반대 순서입니다. 그 사이에 직접 트래픽이 허용되는 순간은
  없습니다.
* UDP는 Tor가 전달할 수 없으므로 차단됩니다(상태의 "Blocked UDP" 카운터가 그 양을 보여 줍니다). IPv6는
  기본적으로 차단됩니다.
* 출구는 IP 주소가 아니라 이름을 봅니다. 애플리케이션이 Cirquora를 통해 이름을 확인했다면, 연결은 출구에서
  그 **이름**으로 이루어집니다.

## 활성화하기

1. **helper를 한 번 설치합니다**(관리자 권한이 필요하며, 앱이 첫 connect 때 이를 안내합니다).
   [system-mode-install.md](../../system-mode-install.md)를 참조하십시오. 설치하지 않으면 모든 시스템 명령이 오류
   `helper_missing`으로 실패하며 **아무것도 변경되지 않습니다**.
2. 데몬(`cirquora-daemon` 또는 데몬을 내장한 데스크톱 앱)을 시작합니다.
3. 연결합니다.

   ```console
   $ cirquora system connect              # whole-system, 12 lanes (or the saved count), protection ON
   $ cirquora system connect --lanes 16
   $ cirquora system status
   ```

   `connect`는 규칙과 TUN이 설치되고 **측정된** 뒤에 반환하며, 이후 lane을 기다립니다. 데스크톱 앱의 Home
   화면은 큰 버튼 하나로 같은 일을 합니다.
4. 선택 사항: `auto_connect`(설정 `system.auto_connect`)는 whole-system이 마지막으로 연결한 모드였다면 데몬이
   시작될 때 whole-system mode를 복원합니다.

저장된 모드(`system.mode`)는 마지막으로 연결한 모드입니다(데스크톱 버튼과 `auto_connect`가 이를 재사용하며, 모드 없이 보내는 IPC 명령 `system_connect`도 마찬가지입니다). `cirquora system connect --mode proxy-pool`은 대신 엔진과 설정된 모든 프록시 엔드포인트를 시작합니다(helper 불필요).

## IP 노출 보호 설명

이 보호는 운영체제 방화벽에 있는 **킬 스위치(kill switch)**입니다. whole-system mode가 켜져 있고 보호가 **켜져** 있는 동안(기본값):

* 머신에서 직접 나갈 수 있는 유일한 트래픽은 루프백, TUN 장치, 로컬 네트워크(`lan_exempt`인 경우), 그리고 Cirquora가
  Tor 릴레이로 보내는 자체 연결입니다.
* Tor를 사용할 수 없을 때(시작 중, 충돌, 모든 lane 사망) helper는 **터널도 차단합니다**. 그러면 애플리케이션에는
  그냥 네트워크가 없습니다("Blocked"). 이것은 버그가 아니라 보호가 작동하는 것입니다. 실제 IP 주소는
  누구에게도 보이지 않습니다.
* 상태는 가정이 아니라 실제 규칙으로부터 **측정**됩니다. 규칙을 설치하거나 검증할 수 없으면 연결은
  실패하며 성공했다고 주장하지 않습니다.
* 규칙은 운영체제 커널에 존재합니다. 규칙은 **앱, 데몬, helper의 충돌에도 유지되며**, (설계상) 연결된 상태에서의
  정상적인 데몬 종료 후에도 유지됩니다. 다시 연결하거나, 연결을 해제하거나, `cirquora system restore`를 실행할 때까지
  머신은 차단된 상태로 남습니다. 데몬은 종료될 때 이를 기록하고, 상태에는 보호가 `blocking`으로 표시됩니다.

보호를 **끄면**: Tor 장애가 아무것도 차단하지 않습니다. 경고가 표시되고, 유예 시간이 지나면 터널이
내려가 직접 트래픽이 작동합니다. **그러면 Tor가 중단될 때마다 실제 IP 주소가 노출됩니다.** 끄려면 항상
명시적인 확인(CLI에서는 `--yes`, 앱에서는 대화 상자)이 필요하며, Tor가 비정상이어서 네트워크가
차단된 동안에는 거부됩니다(대신 네트워크를 복구하십시오).

연결된 상태에서의 변경은 공백 없이 적용됩니다. 보호를 켜면 규칙을 먼저 무장하고, 끄면 터널이 여전히
트래픽을 전달하는 상태에서 규칙을 제거합니다.

## Lane

**lane**은 이 모드의 영구적인 Tor 신원(identity)입니다. 자체 회로를 가지며, Tor가 허용하는 한 자체 출구 IP를 가집니다.
**8~22개**의 lane을 선택할 수 있으며(기본값 12), 범위를 벗어난 값은 어디서나(설정, IPC, CLI, UI) 거부됩니다. 새 TCP
연결은 살아 있는 lane들에 분산됩니다(`sticky`: 같은 목적지는 같은 lane을 유지, 또는 `round_robin`). 죽은
lane은 지수적으로 늘어나는 대기 후 새 신원으로 교체됩니다. lane은 능동 프로브로 감시되며, 표시되는 모든 필드
(출구 IP, 국가, 지연 시간)는 측정값입니다.

상태: **Connected** = 모든 lane이 살아 있음, **Degraded** = 일부가 살아 있음, **Blocked** = 하나도 없음(보호가 차단함).
`cirquora system refresh [lane...]`("New IP")는 선택한 lane 또는 모든 lane에 새 신원을 부여합니다. 두 lane이 여전히
같은 출구 IP를 갖게 될 수 있으며 이는 `DUP`로 표시됩니다(출구는 Tor가 결정하므로 고유성은 최선 노력입니다).

## 설정

`cirquora config get system` / `cirquora config set system.<field> <value>`(또는 Settings 화면). 가져온 프로필은
이 값을 절대 변경하지 않습니다.

| 필드 | 기본값 | 의미 |
|---|---|---|
| `mode` | `proxy_pool` | 마지막으로 선택한 모드 |
| `ip_protection` | `true` | 킬 스위치 |
| `lanes` | 12 | 8-22 |
| `dispatch` | `sticky` | `sticky` 또는 `round_robin` |
| `lane_rotation_secs` | 없음 | 각 lane의 신원을 이 간격마다 교체(최소 60) |
| `lan_exempt` | `true` | 사설 대역은 Tor와 차단을 우회 |
| `ipv6` | `block` | `block` 또는 `route` |
| `udp` | `block` | `block`만 가능 |
| `exit_countries` | 비어 있음 | 모든 lane에 대한 출구 국가 허용 목록 |
| `auto_connect` | `false` | 데몬 시작 시 연결 |

연결된 동안 **즉시** 적용되는 항목: `lanes`, `dispatch`, `lane_rotation_secs`(새 풀이 시작되어 서비스를 시작하면
교체되며, 공백이 없습니다). **다음 connect**에 적용되는 항목: `ipv6`, `udp`, `lan_exempt`, `exit_countries`. `ip_protection`은
`system protection on|off`로 변경합니다(연결된 동안 이를 끄게 되는 설정 편집은 거부됩니다).

### 데몬의 그 밖의 네트워크 사용

데몬이 네트워크에서 하는 다른 모든 일도 이 모드에서는 Tor를 거칩니다. 한 가지 예외는 `geoip_update_via`를 직접 `direct`로
설정했을 때의 GeoIP 데이터베이스 업데이트입니다. 이는 **직접** 연결하여(helper가 데몬 자체 트래픽을 허용합니다) GeoIP 호스트에
실제 IP를 보여 줍니다. 따라서 보호가 **켜져** 있으면 데몬은 **거부합니다**. `connect`가 `direct_egress_feature`로
실패하고(아무것도 설치되지 않음), 연결된 동안 설정을 바꾸면 상태에 같은 오류가 표시되며, 업데이터 자체의 다이얼도 거부됩니다. 보호가
**꺼져** 있으면 매 connect와 매번의 업데이트 때 활동 로그에 경고만 남깁니다. 기본값 `tor`로 두십시오.

### 불완전한 릴레이 목록을 가진 Tor 엔진(C Tor)

킬 스위치는 프로세스 신원과, 엔진이 알려 주는 릴레이 주소 목록으로 Tor 자체 연결을 허용합니다
([relay-allowlist.md](../../relay-allowlist.md)). Arti 엔진은 다이얼하기 전에 모든 주소를 알립니다(정확한 목록). C Tor 엔진은
그럴 수 없으며 목록은 최선 노력입니다. 보호가 켜져 있으면 이런 엔진으로의 connect는 **거부됩니다**(`relay_list_incomplete`).
`cirquora system connect --accept-incomplete-relay-list`(또는 IPC 명령 `system_connect`의 `accept_incomplete_relay_list`)는
그 한 번의 connect에 한해 이를 수락합니다. **이는 킬 스위치를 약화시킵니다**(목록에 없는 릴레이로의 Tor 연결은
방화벽이 차단하므로 가용성이 떨어지며, 플랫폼이 신원으로 엔진을 매칭할 수 없는 곳에서는 허용이
목적지 기준만 적용됩니다). 이 설정은 저장되지 않고 경고로 기록되며, `auto_connect`는 절대 사용하지 않습니다.

## 명령줄과 API

```console
cirquora system connect [--mode whole-system|proxy-pool] [--lanes N] [--no-protection] [--accept-incomplete-relay-list] [--no-wait] [--yes]
cirquora system disconnect [--restore-network]
cirquora system status [--json]
cirquora system lanes [--json]
cirquora system refresh [<lane-id>...]
cirquora system restore [--dry-run] [--platform linux|macos|windows] [--yes]
cirquora system protection on|off [--yes]
```

전체 레퍼런스: [cli.md](cli.md#cirquora-system). 로컬 IPC 명령: `system_status`, `system_connect{mode?, accept_incomplete_relay_list?}`,
`system_disconnect{restore_network?}`, `system_restore`, `system_set_protection{enabled, confirmed?}`,
`system_refresh_lanes{ids?}`; 이벤트(토픽 `system`): `system`(전체 `SystemStatus`, 초당 최대 4회) 및
`system_blocked`. 오류 코드: `helper_missing`, `protection_unavailable`, `confirmation_required`, `wrong_state`,
`netd_failed`, `unsupported`, `relay_list_incomplete`, `direct_egress_feature`, 그리고 일반적인 `invalid_config`. 선택적인 루프백 HTTP API에는 읽기 전용 경로가 하나 있습니다.
`GET /v1/system/status`([api.md](../../api.md)). connect와 보호 스위치는 의도적으로 HTTP로 노출하지 않습니다.

### TUN 인계와 드리프트

helper가 TUN 인터페이스를 만들고(`prepare`), 이후 데몬은 netd 요청 `tun_handoff`로 helper에서 패킷 장치를 받습니다(unix: 파일 디스크립터가
전용 연결에서 `SCM_RIGHTS`로 전달되며, macOS는 `Utun` 프레이밍, Linux는 `Raw`입니다. `crates/cirquora-daemon/src/system.rs`의 `HelperFdSource`).
Windows에서는 helper가 Wintun 세션을 유지하고 인증된 데이터 파이프를 제공하며, 데몬은 `HelperPipeProvider`(`into_pipe`, 컴파일 확인만 되었고
Windows에서 실행한 적 없음)로 이를 채택합니다. 메모리 내 테스트는 이를 `MemTun`으로 대체하며, 데몬 테스트 하나는 helper 서버(모의 백엔드)를 상대로
실제 unix 소켓 위에서 실제 클라이언트도 구동합니다.

helper가 TUN이 다시 만들어졌다고 보고할 때마다 디스크립터를 다시 요청합니다. 컨트롤러는 helper의 `reconcile`을
주기적으로(`Timing::reconcile_interval`, 30초), 절전 해제 후(시계 점프) 그리고 `Manager::system_network_changed()`(데스크톱 셸 같은
플랫폼 네트워크 감시자용)에서 실행하여 라우트, DNS, 킬 스위치를 복구하고, `tun_recreated` 후에는 스택을 멈추고 새 디스크립터를 받습니다. helper는
추가로 자체 루프(`netd.json`의 `reconcile_secs`, 설치 프로그램이 10초로 기록하며 `engine_uids`가 엔진 계정을 고정)를 실행합니다. macOS에서는
데몬이 계획에서 장치 이름을 `utun9`로 지정합니다(utun 장치의 이름은 커널이 정하며, helper는 이름이 없는 `utun`을 거부합니다). 런타임에 변경한
보호 스위치는 helper가 기억하므로, 이후의 복구는 보호가 꺼진 상태에서도 동작합니다.

## 한계: 보호하지 않는 것

짧은 요약입니다. 전체 목록은 [system-mode-threat-model.md](../../system-mode-threat-model.md#9-honest-limits-what-whole-system-mode-does-not-do)에 있습니다.

* **Tor Browser가 아닙니다.** 애플리케이션은 자신의 핑거프린트(user agent, 글꼴, canvas, TLS, 시간대, 언어)를 유지합니다.
  WebRTC는 여전히 페이지에 로컬 인터페이스 주소를 알릴 수 있습니다. 로그인한 계정과 쿠키는 IP와 상관없이 당신을 식별합니다.
* **출구 릴레이는 목적지와 암호화되지 않은 트래픽을 봅니다.** HTTPS 또는 다른 종단 간 암호화를 사용하십시오.
* 양쪽 끝을 모두 관찰하는 공격자의 **트래픽 상관 분석**은 방어하지 않으며, lane을 늘려도 달라지지 않습니다.
* **UDP는 작동하지 않으며**(QUIC/HTTP3, VoIP, 게임, LAN 밖의 NTP) **IPv6는 기본적으로 차단됩니다.** Tor 출구를 차단하는
  서비스는 당신도 차단합니다.
* **보호되지 않는 것:** 브리지(bridged) 가상 머신, 다른 장치(이 컴퓨터에 테더링한 휴대폰, 라우터), 그리고
  이 컴퓨터의 패킷 경로를 사용하지 않는 모든 것. 로컬 관리자나 엔진 계정으로 실행되는 프로세스는
  보호를 우회할 수 있습니다.
* 인터넷 제공자는 당신이 Tor를 사용한다는 사실을 볼 수 있습니다(브리지가 도움이 되지만 완전히 숨기지는 못합니다).

## 문제 해결

| 증상 | 원인과 조치 |
|---|---|
| `helper_missing` / 종료 코드 11 | 네트워크 helper가 설치되지 않았거나 실행 중이 아니거나, 소켓 경로가 다릅니다. 설치하거나([system-mode-install.md](../../system-mode-install.md)) `CIRQUORA_NETD_SOCKET`을 설정하십시오. 아무것도 변경되지 않았습니다. |
| `relay_list_incomplete` | 엔진(C Tor)이 다이얼하는 모든 릴레이를 나열할 수 없고 보호가 켜져 있습니다. Arti 엔진을 사용하거나, `--accept-incomplete-relay-list`로 한 번의 connect에 한해 더 약한 허용을 수락하십시오. |
| `direct_egress_feature` | 어떤 설정이 데몬 자체 트래픽을 Tor 밖으로 보내려 합니다(`geoip_update_via=direct`). `tor`로 되돌리거나 보호를 끄십시오. 아무것도 변경되지 않았습니다. |
| `protection_unavailable` / 종료 코드 12 | helper가 여기서 킬 스위치를 설치하거나 검증할 수 없습니다(권한, `nft`/`pfctl` 누락, 지원되지 않는 플랫폼). 연결은 의도적으로 거부되며, 메시지에 원인이 명시됩니다. |
| connect 시 `tun: ...` 오류 | helper로부터 TUN 장치를 받을 수 없었습니다(디스크립터 인계 실패). 보호가 켜져 있으면 네트워크는 차단된 상태로 남습니다. `cirquora system restore`를 실행하거나 helper를 고친 뒤 다시 연결하십시오. |
| 상태가 `BLOCKED`이고 애플리케이션에 네트워크 없음 | Tor를 사용할 수 없습니다(살아 있는 lane 없음). 이것이 보호입니다. 복구를 기다리고(몇 초간 안정적인 Tor), `cirquora system refresh`를 시도하고, `cirquora logs --component system`을 확인하십시오. 네트워크가 바뀌면(새 Wi-Fi) 잠시 걸릴 수 있습니다. |
| 상태가 `connecting (0/N lanes up)`에 머무름 | Tor 클라이언트가 부트스트랩 중이거나 네트워크가 없습니다. 차단된 네트워크에는 브리지가 필요할 수 있습니다(이 모드는 아직 다루지 않습니다). |
| `wrong_state` / 종료 코드 13 | 명령이 현재 상태와 맞지 않습니다(연결된 상태에서 connect, 연결 해제 상태에서 refresh, 보호가 바뀌는 중에 보호 전환). |
| Tor 클라이언트를 멈출 수 없음 | whole-system mode가 연결된 동안에는 `engine stop`이 거부됩니다. 먼저 `cirquora system disconnect`를 실행하십시오. |
| 데몬을 멈춘 뒤 인터넷이 안 됨 | 설계상 그렇습니다. 보호가 켜져 있으면 정상 종료 후에도 킬 스위치가 유지됩니다. 데몬을 시작하고 connect하거나 `cirquora system restore`를 실행하십시오. |
| LAN 프린터/NAS에 접근 불가 | `system.lan_exempt`가 꺼져 있거나, 장치가 사설 대역 밖에 있습니다. |
| VPN이 실행 중 | 두 개의 터널 제품을 함께 사용하지 마십시오. 위협 모델 V8을 참조하십시오. |

로그: `cirquora logs --component system`. 데몬을 포그라운드로 실행할 때는 `RUST_LOG=debug`를 설정하십시오.

## 복구: 네트워크 되찾기

우선순위 순서:

1. `cirquora system disconnect`(일반적인 방법; 역순이며 안전합니다).
2. `cirquora system restore`(비상): 모든 Cirquora 규칙, 라우트, TUN 장치, DNS 재정의를 제거합니다. 언제든 반복해서 실행해도 안전합니다.
   **이후에는 실제 IP가 모든 애플리케이션에 노출됩니다.** 확인을 요구합니다(건너뛰려면 `--yes`).
   **데몬 없이도** 동작합니다. 데몬이 응답하지 않으면 이 명령은 독립 실행형 도구 `cirquora-restore`와 같은 코드를 직접 실행하고
   그 사실을 알립니다(이 경우 관리자 권한이 필요합니다). `--dry-run`은 제거될 항목을 출력하고 아무것도 변경하지 않으며, 어디에도
   접속하지 않습니다(`--platform`은 다른 플랫폼의 명령을 보여 줍니다).
3. 독립 실행형 `cirquora-restore` 바이너리(데몬도 helper 상태도 필요 없음. [system-mode-install.md](../../system-mode-install.md#5-the-emergency-binary-cirquora-restore) 참조).
4. 데스크톱 앱: 차단 배너와 트레이 메뉴의 **Restore network** 버튼.
5. 최후의 수단으로, 머신이 도구를 전혀 시작할 수 없는 경우: 복구 바이너리와 함께 제공되는 `RESTORE.txt`의 안전 모드 안내.

앱과 helper를 제거하면 모든 규칙, 라우트, 드라이버도 함께 제거됩니다.
