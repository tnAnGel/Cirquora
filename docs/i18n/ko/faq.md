> 영어 원문을 번역한 문서입니다. 내용이 다를 경우 영어 버전이 우선합니다.

# 자주 묻는 질문

짧은 답변과 자세한 내용이 있는 페이지로의 안내입니다. 증상과 해결 방법은 [문제 해결](troubleshooting.md)을 참조하십시오. Cirquora는 프리알파 단계이며 macOS에서만 검증되었습니다.

## 목차

- [Cirquora란](#cirquora란)
- [출구 IP와 교체](#출구-ip와-교체)
- [풀과 한계](#풀과-한계)
- [백엔드: Arti와 C Tor](#백엔드-arti와-c-tor)
- [보안과 개인정보](#보안과-개인정보)
- [Whole-system mode와 통계](#whole-system-mode와-통계)
- [사용하기](#사용하기)
- [플랫폼과 업데이트](#플랫폼과-업데이트)

## Cirquora란

**Cirquora는 무엇을 합니까?** `127.0.0.1:PORT`에서 트래픽을 Tor로 보내는 로컬 프록시 엔드포인트(SOCKS5 또는 HTTP CONNECT) 풀을 실행하고, 각 엔드포인트에 서로 다른 출구 IP를 부여하려고 시도하며, 클릭 한 번이나 명령 하나로 엔드포인트 하나의 새 IP를 받을 수 있게 합니다. [README](README.md)를 참조하십시오.

**VPN입니까?** 기본 프록시 풀 모드에서는 아닙니다. 엔드포인트를 지정한 프로그램만 Tor를 사용하며, 그 밖의 것은 건드리지 않고 킬 스위치도 없습니다. 실험적인 **whole-system mode**는 킬 스위치와 함께 컴퓨터의 모든 TCP 트래픽을 Tor로 보내지만, Linux 컨테이너 랩에서만 검증되었고 macOS나 Windows에서는 검증된 적이 없으며 Tor Browser도 아닙니다([system-mode.md](system-mode.md), [보안 모델](security.md)).

**Tor Browser입니까?** 아닙니다. 브라우저 핑거프린트 저항 기능이 없으며, 프로그램을 위한 프록시 풀입니다. [다른 소프트웨어와 함께 사용하기](using-with-other-software.md)를 참조하십시오.

**Tor Project의 공식 제품입니까?** 아닙니다. "Tor"는 Tor Project, Inc.의 상표입니다.

## 출구 IP와 교체

**출구 IP가 고유하다고 보장됩니까?** 아닙니다. Tor는 서로 다른 출구를 보장하지 않습니다. **unique exit**가 켜져 있으면(기본값) Cirquora는 각 엔드포인트의 출구 IP를 측정하고, 서비스 중인 다른 엔드포인트가 같은 IP를 공유하면 해당 엔드포인트를 교체합니다(최대 8회 시도). 성공하지 못하면 엔드포인트는 **Degraded**로 표시되고 그렇게 알립니다. [사용자 가이드](user-guide.md#고유-출구-ip와-교체)를 참조하십시오.

**새 IP는 어떻게 받습니까?** 행의 **New IP**, 인스펙터, 일괄 Actions 메뉴 또는 명령 팔레트; `cirquora rotate <name|id>`, `--group <g>` 또는 `--all`; [HTTP API](../../api.md)의 `POST /v1/proxies/{id}/rotate`. 선택한 엔드포인트만 바뀝니다. 기존 연결은 이전 회로를 유지하고, 새 연결은 새 회로를 사용합니다.

**엔드포인트가 스스로 교체될 수 있습니까?** 예. 엔드포인트나 그룹에 **IP rotation** 간격(30초~1주)을 설정하십시오. **Sticky** 엔드포인트는 스스로 교체되지 않으며 고유성 충돌에서도 양보하지 않습니다.

**내 프로그램이 보는 IP가 Cirquora가 표시하는 IP와 다릅니다.** 표시되는 IP는 엔드포인트의 격리 키를 통한 Cirquora 자체 프로브의 결과이며, Tor가 당신의 연결에는 다른 회로를 사용할 수 있습니다. [문제 해결](troubleshooting.md#내가-보는-ip가-cirquora가-보고하는-ip와-다릅니다)을 참조하십시오.

**출구 국가를 선택할 수 있습니까?** 예, 엔드포인트나 그룹별로 가능합니다(허용 목록, 제외 목록, **strict**). Arti는 엔드포인트당 하나의 국가를 사용하고, C Tor는 목록을 기본으로 지원합니다. [지역 정책](configuration.md#지역-정책과-지역-프로필)을 참조하십시오.

**국가, 도시, ASN은 어디서 가져옵니까?** Cirquora가 첫 실행 때 내려받고 기본적으로 Tor를 통해 스스로 최신 상태로 유지하는 MaxMind GeoLite2 데이터베이스에서 가져옵니다. 조회는 로컬에서 이루어지며 어떤 조회 서비스에도 접속하지 않습니다. [GeoIP 데이터베이스](configuration.md#geoip-데이터베이스)를 참조하십시오.

## 풀과 한계

**엔드포인트를 몇 개까지 실행할 수 있습니까?** 기본 한도는 1000개입니다(`limits.max_endpoints`, 1-10000). 트래픽이 있는 모든 엔드포인트는 공개 Tor 네트워크에서 회로를 사용하며 선택한 국가의 출구는 유한하므로, 필요한 만큼만 사용하십시오. 측정값: [performance.md](../../performance.md).

**엔드포인트를 많이 만들려면 어떻게 합니까?** 데스크톱: **New proxy** 옆의 화살표 -> **New group of proxies...**(한 번에 1-200개, 포트는 순서대로 할당). 헤드리스: [프로필](configuration.md#프로필)을 작성하고 `cirquora config import`를 실행합니다. [풀 만들기](user-guide.md#풀-만들기)를 참조하십시오.

**풀 전체를 다른 프로그램에 넘기려면 어떻게 합니까?** Proxies -> Actions -> **Export pool as list...**(URL 또는 `host:port` 줄, 복사하거나 파일로 저장). [다른 소프트웨어와 함께 사용하기](using-with-other-software.md#목록-가져오기)를 참조하십시오.

## 백엔드: Arti와 C Tor

**Arti와 C Tor 중 무엇을 써야 합니까?** Arti는 빌드에 포함되어 있고 아무것도 설치할 필요가 없으며 기본값입니다. C Tor는 별도로 설치된 `tor` 바이너리(0.4.7 이상)를 구동하며 여러 국가의 허용 및 제외 목록을 기본으로 지원합니다. 비교: README [Arti vs C Tor](README.md#arti-vs-c-tor).

**C Tor는 어떻게 사용합니까?** `tor`를 설치하고(`brew install tor`, 사용 중인 배포판의 패키지), `PATH`에서 찾을 수 있게 하거나 `CIRQUORA_TOR_BIN=/absolute/path/to/tor`(데몬 플래그 `--tor-bin`)를 설정한 다음, `cirquora config set engine c_tor`(또는 Settings -> Tor Engine)를 실행하고 엔진을 재시작합니다. [시작하기](getting-started.md#백엔드-선택하기)와 [문제 해결](troubleshooting.md#c-tor-tor-바이너리를-찾을-수-없음)을 참조하십시오.

**브리지나 obfs4를 사용할 수 있습니까?** 현재 Cirquora에서는 불가능합니다. **어니언 서비스(.onion)?** 이 빌드에서는 활성화되어 있지 않습니다.

## 보안과 개인정보

**내 트래픽을 기록합니까?** 아닙니다. 활동 로그에는 Cirquora 이벤트만 있으며 목적지나 내용은 절대 없고, 진단 내보내기에는 비밀 정보가 없습니다.

**외부로 정보를 보냅니까?** 텔레메트리도 분석도 없습니다. 네트워크 활동은 Tor 트래픽, 출구 프로브(Tor를 통해 IP 에코 서비스로 보내는 일반 HTTP 요청), GeoIP 데이터베이스 다운로드(기본적으로 Tor를 통해)입니다. 업데이터가 활성화되면([플랫폼과 업데이트](#플랫폼과-업데이트) 참조) 데스크톱 앱은 시작할 때와 매일 HTTPS로 작은 업데이트 매니페스트도 가져옵니다(Settings -> About에서 끄지 않은 경우). 데몬과 CLI는 절대 하지 않습니다.

**비밀번호는 어디에 저장됩니까?** 리스너 비밀번호는 데이터베이스, 프로필, 로그에 절대 기록되지 않습니다. OS 키체인(서비스 `dev.cirquora.app`)에 있거나, 헤드리스 데몬의 경우 `CIRQUORA_SECRET_<REF>` 환경 변수에 있습니다. [비밀 정보](configuration.md#비밀-정보)를 참조하십시오.

**다른 머신에서 엔드포인트에 접근할 수 있습니까?** 사용자 이름과 비밀번호와 함께 명시적인 **Allow external access** 옵트인을 한 경우에만 가능하며, 방화벽 규칙도 추가해야 합니다. 기본값은 루프백 전용입니다.

**HTTP API가 켜져 있습니까?** 아닙니다. 기본적으로 꺼져 있으며 `http-api` 기능으로 빌드된 데몬에만 존재합니다. [api.md](../../api.md)를 참조하십시오.

## Whole-system mode와 통계

**whole-system mode란 무엇입니까?** 프로그램마다 설정하지 않고도 Home의 버튼 하나로 컴퓨터의 모든 TCP 트래픽을 Tor로 보내고, DNS를 Tor를 통해 처리하며, UDP와 IPv6를 차단하는 기능입니다. 8~22개의 Tor 신원("lane")을 실행하며 권한 있는 작은 helper가 필요합니다. 실험적입니다. [가이드](system-mode.md).

**IP 노출 보호(IP exposure protection)란 무엇입니까?** 운영체제 방화벽의 킬 스위치이며 기본적으로 켜져 있습니다. Tor가 작동을 멈추면 실제 연결 대신 애플리케이션에 네트워크가 없어집니다. 실제 규칙으로부터 측정되고, 충돌에도 유지되며, 끄려면 확인이 필요합니다. [자세히](system-mode.md#ip-노출-보호-설명).

**인터넷이 끊겼습니다.** 아마 보호 때문일 것입니다. Tor를 사용할 수 없거나, 연결된 상태에서 데몬이 멈췄습니다. **Restore network**(또는 데몬 없이도 동작하는 `cirquora system restore`)를 누르십시오. [복구](system-mode.md#복구-네트워크-되찾기).

**C Tor와 함께 사용할 수 있습니까?** 보호가 켜져 있으면 C Tor의 릴레이 목록이 불완전하므로 C Tor로의 connect는 거부됩니다. Arti를 사용하거나 한 번의 connect에 한해 더 약한 허용을 수락하십시오([relay-allowlist.md](../../relay-allowlist.md)).

**macOS나 Windows에서 사용해도 안전합니까?** 아직은 아닙니다. 해당 백엔드는 컴파일되고 픽스처 테스트를 통과하지만 실제 시스템에서 실행된 적이 없습니다.

**Statistics는 무엇을 기록합니까?** 엔드포인트와 lane이 사용한 출구 IP, 시간별 및 출구별 트래픽, 신원 변경, 프로브 결과를 로컬에 기록합니다. 목적지, 포트, 클라이언트 주소는 절대 기록하지 않습니다. 끄거나, 보관 기간을 줄이거나, 내보내거나, 지울 수 있습니다([statistics.md](statistics.md)).

## 사용하기

**왜 `socks5`가 아니라 `socks5h`입니까?** `socks5h`는 호스트 이름을 프록시로 보내므로 DNS가 출구 릴레이에서 해석됩니다. [중요한 규칙](using-with-other-software.md#중요한-규칙)을 참조하십시오.

**UDP가 작동합니까?** 아닙니다. 엔드포인트는 TCP만 프록시합니다(SOCKS5 CONNECT; UDP ASSOCIATE나 BIND 없음). whole-system mode에서는 UDP(QUIC, VoIP, 게임)가 차단되고 IPv6도 기본적으로 차단됩니다.

**창을 닫으면 어떻게 됩니까?** **Desktop** 실행 모드에서는 모든 엔드포인트가 중지됩니다. **Background** 모드에서는 데몬이 계속 실행하며, Settings -> General에 **Stop background service**가 있습니다. **Close to tray**(기본값은 꺼짐)는 종료하는 대신 창을 숨깁니다. [실행 모드](user-guide.md#실행-모드-데스크톱과-백그라운드)를 참조하십시오.

**스크립트로 제어할 수 있습니까?** 예. [CLI](cli.md)(모든 명령에 `--json`)와 선택적으로 [HTTP API](../../api.md)를 사용합니다.

## 플랫폼과 업데이트

**어떤 플랫폼에서 작동합니까?** macOS(Apple Silicon)는 프록시 풀에 대해 완전히 검증되었습니다. Linux에서는 데몬과 CLI가 컨테이너(arm64와 에뮬레이션된 x86_64)에서 실행되었고 데스크톱 앱은 Xvfb에서 시작되었으며, 실제 데스크톱 테스트는 없습니다. Windows는 크로스 컴파일만 했으며 실행한 적이 없습니다. Whole-system mode: Linux 컨테이너 랩만 해당하며, macOS와 Windows 백엔드는 실제 시스템에서 실행된 적이 없습니다. 보고를 환영합니다. [CONTRIBUTING.md](../../../CONTRIBUTING.md)를 참조하십시오.

**업데이트는 어떻게 제공됩니까?** 현재는 소스에서 다시 빌드합니다. 배포된 릴리스는 없습니다. 데스크톱 앱에는 서명된 업데이터가 포함되어 있으며(Settings -> About -> Updates: **Check now**, 자동 확인, Stable 또는 Beta 채널) 당신의 확인 없이는 절대 설치하지 않고 앱에 내장된 키로 서명을 검증합니다. 첫 서명된 릴리스 전까지는 비활성 상태이므로("Updates are not available in this build"라고 표시됨) **1.0과 함께 제공될 예정**으로 간주하십시오. 데몬과 CLI는 업데이트를 확인하지 않습니다. 자세한 내용: [설정](configuration.md#업데이트-데스크톱-앱), [installing.md](installing.md), [변경 로그](../../../CHANGELOG.md).
