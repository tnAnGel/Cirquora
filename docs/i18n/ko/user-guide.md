> 영어 원문을 번역한 문서입니다. 내용이 다를 경우 영어 버전이 우선합니다.

# 사용자 가이드

이 가이드는 데스크톱 앱을 화면별로 안내하고, 서로 다른 출구 IP를 가진 프록시 풀의 개념과 실험적인 whole-system mode를 설명합니다. 같은 작업을 [CLI](cli.md)로도 수행할 수 있습니다. 스크린샷은 UI의 개발용 백엔드(시뮬레이션된 데이터와 시뮬레이션된 helper)에서 가져온 것이며 그렇게 표시되어 있습니다.

## 목차

- [1분 만에 보는 개념](#1분-만에-보는-개념)
- [레이아웃, 단축키, 명령 팔레트](#레이아웃-단축키-명령-팔레트)
- [Home](#home)
- [Lanes](#lanes)
- [Overview](#overview)
- [Proxies](#proxies)
- [풀 만들기](#풀-만들기)
- [고유 출구 IP와 교체](#고유-출구-ip와-교체)
- [Groups](#groups)
- [Locations와 지역 프로필](#locations와-지역-프로필)
- [Statistics](#statistics)
- [Activity](#activity)
- [Settings](#settings)
- [Whole-system mode, 보호, 복구](#whole-system-mode-보호-복구)
- [풀 내보내기](#풀-내보내기)
- [실행 모드: 데스크톱과 백그라운드](#실행-모드-데스크톱과-백그라운드)

## 1분 만에 보는 개념

| 용어 | 의미 |
|---|---|
| **프록시 엔드포인트(proxy endpoint)** | 소프트웨어가 연결하는 로컬 리스너(`127.0.0.1:PORT`, SOCKS5 또는 HTTP CONNECT)입니다. UI에서는 "proxy"라고 부릅니다. |
| **Tor 클라이언트(Tor client) / 엔진** | 모든 엔드포인트가 공유하는 Tor 구현체 인스턴스 하나(Arti 또는 C Tor)입니다. **Overview**에서 시작하고 중지합니다. |
| **회로(circuit)** | 엔진이 구성하는, Tor 릴레이 3개를 거치는 경로입니다. 엔드포인트별로 표시되지 않습니다. |
| **스트림(stream)** | 회로를 통해 전달되는, 프록시된 TCP 연결 하나입니다. |
| **출구 릴레이(exit relay)** | 회로의 마지막 릴레이이며 목적지에 연결합니다. |
| **출구 IP(exit IP)** | 목적지가 보는 주소입니다. Cirquora는 작은 프로브로 이를 측정하며, 이는 관측값이지 약속이 아닙니다. |
| **격리 키(isolation key)** | 엔드포인트별 값입니다. 키가 다른 스트림은 회로를 공유하지 않습니다. "New IP"는 엔드포인트에 새 키를 부여합니다. |

엔드포인트는 엔진이 **Ready**일 때만 트래픽을 처리할 수 있습니다. 엔드포인트 상태는 Stopped, Starting, Bootstrapping, Ready, Healthy, Degraded, Recovering, Failed, Stopping입니다. "서비스 중(serving)"은 Ready, Healthy 또는 Degraded를 의미합니다.

## 레이아웃, 단축키, 명령 팔레트

화면 9개(Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings)가 있는 사이드바, 상태 표시줄(엔진 상태, 실행 중/전체 엔드포인트, 문제, 연결, 처리량), 그리고 명령 팔레트, 단축키 목록, 테마, 언어 전환기가 있는 제목 표시줄로 구성됩니다. 제목 표시줄의 노란색 "Dev backend" 태그는 UI가 시뮬레이션된 데이터로 실행 중임을 뜻합니다.

| 단축키(macOS는 Cmd, 그 외는 Ctrl) | 동작 |
|---|---|
| `Mod+1` ... `Mod+9` | Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings |
| `Mod+K` | 명령 팔레트(이동, 전체 시작/중지, New IP, 풀 내보내기, 테마, 언어, 엔진 동작) |
| `?` | 단축키 목록 |
| `Mod+N` | New proxy |
| `Mod+B` | 사이드바 접기 또는 펼치기 |

인터페이스는 영어와 러시아어로 제공됩니다(처음 시작할 때는 OS 언어를 따르며, Settings -> General 또는 제목 표시줄에서 변경). 테마는 시스템, 라이트, 다크 중에서 선택합니다.

## Home

<img src="../../assets/screenshot-home.png" alt="Home" width="720">

*개발용 백엔드의 스크린샷: 시뮬레이션된 데이터와 시뮬레이션된 helper.*

첫 화면입니다. "내 트래픽이 Tor를 거치고 있는가, 그리고 어떻게 켜고 끄는가?"라는 하나의 질문에 답합니다.

- **무엇을 연결할지.** 카드 두 장: **Whole system**(이 컴퓨터의 모든 TCP 트래픽이 Tor를 거치고, DNS는 Tor를 통해 해석되며, UDP와 IPv6는 차단됩니다. 권한 있는 helper가 필요함)과 **Proxy pool**(로컬 프록시 엔드포인트를 시작합니다. 프록시로 지정한 프로그램만 Tor를 사용하며 그 밖의 것은 변하지 않음). 선택은 저장되어 버튼, 트레이, `auto_connect`가 재사용합니다. 연결된 동안은 잠기며, 변경하려면 연결을 해제하십시오.
- **버튼.** 큰 **Connect** / **Disconnect** 버튼 하나와 그 아래의 상태: Disconnected, Connecting(올라온 lane 수 표시), Connected, Degraded(일부 lane이 중단), Blocked(아래 참고), Failed. **Options**는 Settings -> Whole-system mode(lane, 보호, 그 밖의 [설정](configuration.md#whole-system-mode-설정))를 엽니다. **Refresh circuits**는 회로에 새 신원을 부여합니다(연결된 동안 사용 가능).
- **카드 세 장.** 실행 중인 프록시(또는 활성 lane), 출구 국가, 중앙값 지연 시간. 모든 값은 측정값입니다.
- **IP 노출 보호.** 설명이 있는 스위치(기본값은 On). **Off**는 확인을 요청하고 무엇이 노출되는지 알려 줍니다. whole-system mode에만 적용되며, 프록시 풀 모드는 네트워크를 절대 변경하지 않습니다.
- **helper 없이 처음 Connect할 때.** 작은 권한 있는 helper를 설치해야 한다고 설명하는 대화 상자가 나타나고, 운영체제에 관리자 권한을 요청하며("Install helper and connect"), 동의하기 전에는 아무것도 하지 않습니다. [helper 설치](../../system-mode-install.md)를 참조하십시오. 개발용 백엔드에서는 이것이 시뮬레이션됩니다.
- **Blocked 배너.** 네트워크가 차단되면(보호가 켜져 있고 Tor를 사용할 수 없거나, 충돌로 규칙이 남은 경우) 배너가 이를 알리며 **Retry**와 **Restore network**를 제공합니다. [복구](#복구-네트워크-되찾기)를 참조하십시오.

창을 닫아도 whole-system mode의 연결은 해제되지 않습니다. 보호가 무장된 상태에서 종료하면, 연결을 해제하거나 복구할 때까지 킬 스위치가 시스템에 남아 있기 때문에 경고와 함께 한 번 거부됩니다.

## Lanes

<img src="../../assets/screenshot-lanes.png" alt="Lanes" width="720">

*개발용 백엔드의 스크린샷: 시뮬레이션된 lane.*

**Lanes** 화면은 whole-system mode를 내부에서 보여 줍니다. **lane**은 이 모드의 영구적인 Tor 신원으로, 자체 회로를 가지며 Tor가 허용하는 한 자체 출구 IP를 가집니다. 새 TCP 연결은 살아 있는 lane들에 분산됩니다(**sticky**: 같은 목적지는 같은 lane을 유지, 또는 **round robin**). 카드 다섯 장: 전체 중 살아 있는 lane, 출구 국가, 중앙값 지연 시간, 차단된 UDP 패킷(Tor는 UDP를 전달할 수 없음), 그리고 방화벽 규칙에서 읽은 보호 상태. 표에는 lane마다 한 행이 있으며 상태(Healthy, Starting, Recovering, Failed, Stopped), 출구 IP, 국가, 지연 시간, 활성 흐름, 입출력 바이트, 마지막 프로브가 성공한 시점, 출구 IP를 유지한 시간, 마지막 오류, 해당 lane의 **New IP** 버튼을 보여 줍니다. 필터: All, Live, Starting, Failed, Stopped, 그리고 lane 번호, IP, 국가 검색. **Refresh all**(및 lane별 **New IP**)은 lane에 새 신원을 부여합니다. **새로 고친 lane의 연결은 닫히며** 다시 연결해야 하고, 모든 lane을 교체하기 전에 앱이 확인을 요청합니다. 다른 살아 있는 lane과 출구 IP를 공유하는 lane은 중복으로 표시됩니다. 출구는 Tor가 선택하므로 여기서도 고유성은 최선 노력입니다. whole-system mode가 연결되어 있지 않으면 화면은 (안내와 함께) 비어 있습니다. 같은 데이터가 `cirquora system lanes`에 있습니다.

## Overview

<img src="../../assets/screenshot-overview.png" alt="Overview" width="720">

*샘플 데이터가 있는 개발용 백엔드의 스크린샷입니다.*

타일 5개가 있습니다. 엔진 상태(부트스트랩 퍼센트 포함), 전체 중 실행 중인 엔드포인트, 문제가 있는 엔드포인트, 활성 연결, 처리량(다운로드와 업로드)입니다. 그 아래에는 **Start engine / Stop engine**과 **Refresh circuits**(새 연결을 위한 새 회로. 기존 연결은 계속 실행됨), 짧은 트래픽 차트, 그룹 상태, 그리고 Activity로 연결되는 링크가 있는 최근 주요 이벤트가 있습니다.

엔진을 중지하면 모든 엔드포인트가 먼저 중지됩니다.

## Proxies

<img src="../../assets/screenshot-proxies.png" alt="인스펙터가 열린 Proxies" width="720">

*샘플 데이터가 있는 개발용 백엔드의 스크린샷입니다.*

메인 테이블입니다(가상화되어 있어 큰 풀에서도 반응성을 유지합니다). 열은 상태, 이름, 그룹, 국가, 로컬 엔드포인트, 출구 IP, 지연 시간, 가동 시간, 행 동작입니다. **Columns** 메뉴에서 프로토콜, 연결, 트래픽, 마지막 확인을 추가할 수 있습니다. 출구 IP 옆의 **dup** 배지는 현재 서비스 중인 다른 엔드포인트가 같은 출구 IP를 가지고 있음(측정됨)을 의미하며, 체크 표시는 고유함을 의미합니다.

- **검색**은 이름, 포트 또는 IP와 일치합니다. 필터는 상태(전체 / 실행 중 / 문제 / 중지됨), 국가, 그룹입니다.
- **행 동작**: 시작 또는 중지, **New IP**, 메뉴(재시작, 편집, 엔드포인트 복사, 출구 IP 복사, 삭제).
- 체크박스 또는 Space로 행을 **선택**합니다. **Actions** 메뉴는 선택 항목에 대해 시작, 중지, 재시작, **New IP for selected**, 삭제, **Export selected as list**를 수행하며, 풀 전체에 대해서는 **Start all**, **Stop all**, **New IP for all running**, **Export pool as list**를 수행합니다.
- **인스펙터**(행 클릭): 연결 세부 정보, 지연 시간, 가동 시간, 활성 연결, 트래픽, 출구 국가와 IP, 출구 IP의 고유 여부, 마지막 변경 시각, 지역 정책(자체 또는 상속), 프로토콜, 그룹, 바인딩, 자동 시작, 고유 출구 및 교체 설정, 이 엔드포인트의 최근 이벤트, 그리고 Stop / Restart / New IP / Edit / Delete.
- 키보드: 화살표로 이동, Space로 선택, Enter로 편집.

편집 대화 상자 필드: 이름, 프로토콜, 로컬 포트(**Suggest free port** 포함), 그룹, 수신 주소, 출구 국가(허용, 제외, 엄격), 자동 시작, 고유 출구 IP, IP 교체, 그리고 **Allow external access**([보안 모델](security.md) 참고. 자격 증명과 명시적 확인이 필요).

## 풀 만들기

**하나씩 만들기.** Proxies -> **New proxy**(`Mod+N`. 분할 버튼의 주 부분은 프록시 하나를 만들고, 화살표는 **New proxy...**와 **New group of proxies...**를 엽니다). 매번 **Suggest free port**를 사용하십시오. 포트는 1024-65535 범위이며 고유해야 합니다.

**그룹 전체를 한 번에 만들기.** **New proxy** 옆의 화살표(또는 명령 팔레트) -> **New group of proxies...**를 사용하거나 대화 상자를 **Multiple**로 전환하십시오. 개수(1-200, 엔드포인트 제한 이내), 이름 접두사, 첫 포트(포트는 순서대로 할당되며 사용 중인 포트는 건너뜀), 프로토콜, 출구 및 교체 설정, 그리고 선택적으로 그룹(없음, 기존, 또는 새 그룹)을 선택합니다. 일괄 생성된 엔드포인트는 항상 `127.0.0.1`에 만들어집니다(외부 접근에는 단일 프록시를 사용하십시오). 생성은 진행 상황과 함께 하나씩 실행되며 중지할 수 있습니다. 무언가 실패하면 몇 개가 만들어졌고 이유가 무엇인지 알려 주며, 그대로 유지하거나 **Delete the created ones**를 선택할 수 있습니다.

**파일로 한꺼번에 만들기.** N개의 엔드포인트가 담긴 [프로필](configuration.md#프로필)을 작성하여 가져오십시오. Settings -> Advanced -> **Import...** 또는 `cirquora config import pool.json`을 사용합니다. 연속된 포트 20개를 생성하는 스크립트는 다음과 같습니다.

```sh
python3 - > pool.json <<'EOF'
import json
print(json.dumps({"schema_version": 1, "proxies": [
    {"id": f"p{i}", "name": f"pool-{i}", "listen_ip": "127.0.0.1",
     "listen_port": 10800 + i, "protocol": "socks5", "auto_start": True}
    for i in range(1, 21)]}))
EOF
cirquora config import pool.json --dry-run && cirquora config import pool.json && cirquora start --all
```

가져오기는 먼저 검증하며, 오류가 있으면 아무것도 변경하지 않습니다. 가져온 파일은 보안과 관련된 설정(엔진, API, 제한, 실행 모드)을 절대 변경하지 않으며, 루프백 밖에 바인딩하거나 자동 시작하는 항목은 경고를 발생시킵니다.

그런 다음 **Start all**(Actions 메뉴) 또는 `cirquora start --all`을 실행합니다. 엔드포인트는 출구 프로브가 성공하면 Healthy가 됩니다. **고유 출구 IP**가 켜져 있으면(기본값) 풀은 이후 몇 초에서 1분 정도에 걸쳐 서로 다른 출구 IP로 수렴합니다. 실환경 테스트에서 풀 20개는 최대 73초가 걸렸습니다([측정 결과](../../arti-backend-notes.md)).

실무적인 규모 설정: 모든 엔드포인트는 Tor 네트워크에 실제 회로 부하를 줍니다. 1000개가 아니라 필요한 만큼으로 시작하십시오. 국가 정책에서 사용 가능한 출구보다 많은 엔드포인트가 필요하면 고유성을 유지할 수 없습니다(아래 참고).

## 고유 출구 IP와 교체

**고유 출구 IP**(엔드포인트별, 기본값 켜짐. 새 엔드포인트의 기본값은 Settings -> Network에 있음). 켜져 있으면 Cirquora는 엔드포인트의 출구 IP를 측정하고, 서비스 중인 다른 엔드포인트가 같은 IP를 쓰고 있으면 이 엔드포인트에 새 격리 키를 부여하여 다시 프로브합니다(최대 8회). 고유한 IP를 얻지 못하면 엔드포인트는 계속 동작하지만 "could not obtain a unique exit IP (pool larger than available exits for policy?)"라는 메시지와 함께 **Degraded**가 됩니다.

이것은 **최선 노력** 방식입니다. Tor는 서로 다른 출구를 보장하지 않습니다. 한계는 [README](README.md#고유성이-보장되는-방식과-그-한계)를 참고하십시오.

**New IP.** 행, 인스펙터, 일괄 동작, 명령 팔레트, CLI(`cirquora rotate <name|id>|--group|--all`), HTTP API에서 사용할 수 있습니다. 엔드포인트에 새 ID를 부여하고 출구를 프로브하며, 고유 출구가 켜져 있으면 새 IP가 서비스 중인 다른 모든 엔드포인트의 IP(그리고 최선 노력으로 이전 IP)와 달라질 때까지 반복합니다. 최대 약 1분을 기다리며, 수렴하지 않은 엔드포인트는 *pending*으로 보고되고 백그라운드에서 계속 진행됩니다. 선택한 엔드포인트만 바뀌고 나머지는 회로를 유지합니다. 교체된 엔드포인트를 통한 기존 연결은 이전 회로에서 계속되며, **새** 연결은 새 회로를 사용합니다.

**IP 교체 정책**(엔드포인트별 또는 그룹 기본값):

| 모드 | 동작 |
|---|---|
| On demand (기본값) | New IP를 눌렀을 때(또는 Tor가 만료된 회로를 스스로 교체할 때)만 변경됩니다. |
| Every N seconds | 타이머로 자동 New IP를 실행합니다. 최소 30초, 최대 1주일입니다. |
| Sticky | 현재 IP를 가능한 한 오래 유지합니다. Cirquora가 스스로 교체하지 않으며 고유성 충돌에서도 양보하지 않습니다. Tor가 만료된 회로를 교체하는 것은 여전히 가능합니다. Sticky 엔드포인트에는 간격을 함께 지정할 수 없습니다. |

## Groups

그룹은 엔드포인트 간에 기본값을 공유합니다. **지역 정책**, **복구 설정**, **교체 정책**, 그리고 새 엔드포인트를 미리 채우는 데 쓰이는 *고유 출구* 권장값입니다. 엔드포인트 자체의 설정이 그룹의 설정보다 우선합니다(UI가 재정의를 표시합니다). 각 그룹은 소속 엔드포인트 중 실행 중이거나 문제가 있는 수를 보여 주며, 그룹 단위의 **Start all**과 **Stop all**이 있습니다. 기존 엔드포인트를 그룹에 추가하거나, 이동하거나, 제거할 수 있고, 그룹 이름을 바꾸거나 삭제할 수 있습니다. 그룹을 삭제하면 소속 엔드포인트의 그룹이 해제되며(자체 설정은 유지하고 계속 실행되지만 그룹 기본값은 잃습니다).

복구 설정: 자동 복구 켜기/끄기, 최대 시도 횟수(1-100), 초기 백오프(100 ms 이상), 최대 백오프(초기값 이상). 최대 시도 횟수에 도달하면 엔드포인트는 직접 재시작할 때까지 **Failed** 상태로 유지됩니다(서킷 브레이커).

## Locations와 지역 프로필

**Locations**는 출구 국가를 나열하며, 엔진이 현재 보고하는 출구 릴레이 수와 해당 국가로 나가는 사용자 엔드포인트 수를 함께 보여 줍니다. 사용 가능 여부는 엔진에서 가져오며 추측하지 않습니다. 엔진이 준비되지 않았으면 화면에 사용 가능 여부를 알 수 없다고 표시됩니다.

**지역 정책(geo policy)**은 허용 목록, 제외 목록, **strict** 플래그로 구성됩니다.

- 허용 목록이 비어 있으면 모든 국가(제외된 국가 제외)를 의미합니다.
- **Strict**: 일치하는 출구가 없으면 제한을 완화하지 않고 엔드포인트가 실패합니다(오류 코드 `no_exit_for_policy`, CLI 종료 코드 8). 조용히 대체하지 않습니다.
- Non-strict: 엔진이 다른 출구를 사용할 수 있으며 경고를 기록합니다.

**지역 프로필(geo profile)**은 이름을 붙여 저장한 정책입니다. 처음부터 만들거나 선택한 국가로 만든 다음, 선택한 엔드포인트에 **Apply**하거나 그룹 기본값으로 적용합니다(정책이 복사되므로, 이후 프로필을 수정해도 이미 사용 중인 엔드포인트는 바뀌지 않습니다).

여기서는 백엔드 간 차이가 중요합니다. Arti는 스트림당 국가 하나를 지원하고(허용 국가가 여러 개이면 하나를 골라 에뮬레이션하므로 엔드포인트 하나는 한 국가에 머무름) 제외 목록을 에뮬레이션합니다. C Tor는 허용 및 제외 목록을 기본 지원합니다. [README](README.md#arti-vs-c-tor)를 참고하십시오.

**팁.** 엄격한 단일 국가 정책에서는 서로 다른 출구 IP의 수가 해당 국가에서 사용 가능한 출구 수로 제한됩니다. 엄격 `DE`의 엔드포인트 10개로 한 실환경 테스트는 고유 IP 10개로 수렴했습니다(엄격 `DE`, 1회 실행). 선택한 국가의 출구 수보다 큰 풀은 고유할 수 없으며, 초과한 엔드포인트는 degraded 상태로 남습니다.

## Statistics

<img src="../../assets/screenshot-stats.png" alt="Statistics" width="720">

*개발용 백엔드의 스크린샷: 샘플 데이터이며 앱에서 "Demo data"라고 표시됩니다.*

Tor를 어떻게 사용했는지에 대한 로컬의 측정된 기록입니다(자세한 내용과 정확한 규칙: [statistics.md](statistics.md)). 어떤 것도 컴퓨터 밖으로 나가지 않으며, 목적지와 클라이언트 주소는 절대 기록되지 않습니다.

- **범위:** 24 hours, 7 days, 30 days, Year, All time.
- **카드**(일부는 작은 추세 표시 포함): 입출력 트래픽, 찾은 출구 IP(프로브가 측정한 서로 다른 IP이며 엔진이 알려 줄 수 있으면 현재 컨센서스의 릴레이와 출구 릴레이 함께 표시), 국가, 네트워크(ASN), 연결, 신원 변경(엔드포인트나 lane이 새 출구를 얻을 때마다), Tor 클라이언트 가동 시간, 프로브 성공률, 현재 살아 있는 출구 IP.
- **차트**(SVG이며 마우스를 올리면 세부 정보가 표시되고 모든 차트에 **View as table** 대체 보기가 있음): 시간에 따른 트래픽(시간, 일 또는 주 버킷), 출구 국가별 및 네트워크(ASN)별 트래픽, 상위 출구 IP, 엔드포인트와 lane별 트래픽, 프로브의 지연 시간 분포, IP 고유성(고유하게 끝난 신원 변경 대 중복이 남은 경우), 현지 시간 기준 요일과 시간별 활동 히트맵, 기간별 출구 IP.
- **출구 IP 표**(수집을 시작한 이후의 모든 출구 IP): 트래픽, 사용 횟수, 유지 시간 또는 마지막 관측 기준으로 정렬하고, IP 접두사, 국가, ASN 또는 조직으로 검색하고, IP를 복사하고, JSON 또는 CSV로 내보냅니다.
- **설정과 지우기**는 Statistics 화면 하단의 블록입니다: 통계 수집 켜기 또는 끄기, 일 단위 보관 기간(7~3650), **Clear statistics**.

출구 IP별 트래픽은 근사값입니다. Tor는 각 연결이 어떤 출구를 사용했는지 알려 주지 않으므로, 엔드포인트의 바이트는 마지막으로 성공한 프로브에서 가졌던 출구 IP에 귀속됩니다. 총계는 정확합니다. 같은 데이터: `cirquora stats`, `cirquora stats exits`, `cirquora stats export`.

## Activity

Cirquora 이벤트(엔진, 프록시, 상태, 교체, 스토리지)의 실시간, 크기 제한 이벤트 로그입니다. 수준, 구성 요소, 메시지를 표시합니다. 검색, 수준 필터(전체, info 이상, 경고와 오류, 오류만), 구성 요소 필터, 일시 중지와 재개, 최신으로 이동, 이벤트 복사를 지원합니다. **Export diagnostics**는 버그 보고용으로 비밀 정보가 없는 번들(엔진 상태, 설정, 최근 이벤트)을 생성합니다. 공유하기 전에 내용을 확인하십시오. 로그에는 사용자의 트래픽, 목적지, 비밀번호가 절대 포함되지 않습니다. 보존되는 행 수는 `limits.log_retention_rows`입니다.

## Settings

섹션이 10개 있습니다. 모든 필드는 [설정 레퍼런스](configuration.md)에 문서화되어 있습니다.

| 섹션 | 내용 |
|---|---|
| General | 언어, 실행 모드, 최소화 상태로 시작, 알림, 트레이로 닫기(기본값은 꺼짐이며 설정 데이터베이스가 아니라 앱이 저장), 백그라운드 서비스 중지 |
| Appearance | 테마, 사이드바 접기(즉시 적용) |
| Network | 기본 출구 국가, 기본적으로 고유 출구 IP 사용, Tor를 통한 DNS(아래 경고 참고), 로컬 바인딩 정보, **GeoIP database**(상태, Check now, 자동 업데이트, 다운로드 경로, ASN 및 City) |
| Whole-system mode | lane(8-22), 디스패치, lane 교체, IP 노출 보호, LAN 예외, IPv6, 출구 국가, 자동 연결, **Restore network**([설정 레퍼런스](configuration.md#whole-system-mode-설정)) |
| Tor Engine | Arti, Tor (C) 또는 Mock, 엔진 상태, 선택한 엔진이 지원하는 기능 |
| Health Monitoring | 점검 간격, 자동 재연결 |
| Privacy & Security | 텔레메트리(영구적으로 꺼짐), 비밀 정보, 보안 모델과 그 한계 |
| Integrations | 선택적 로컬 HTTP API: 켜기/끄기와 포트 |
| Advanced | 리소스 제한, 프로필 내보내기(JSON 또는 TOML)와 가져오기 |
| About | 버전, **Updates**(지금 확인, 자동 확인, Stable 또는 Beta 채널. 첫 서명된 릴리스 전까지 비활성, [설정 레퍼런스](configuration.md#업데이트-데스크톱-앱) 참고), 라이선스, 책임 있는 사용, 비공식 제품 고지, GeoLite2 저작자 표시 |

대부분의 섹션에서 변경 사항은 임시 저장 상태로 대기합니다. 하단의 **Save changes**, **Discard changes**, **Reset to defaults**를 사용하십시오. Appearance와 언어는 즉시 적용됩니다.

### GeoIP 데이터베이스

각 출구 IP의 국가, 네트워크, (선택적으로) 도시는 사용자 컴퓨터에 저장된 MaxMind GeoLite2 데이터베이스에서 가져오며, 온라인으로 조회하지 않습니다. **아무것도 하지 않아도 됩니다.** 첫 실행 시 앱이 데이터베이스를 다운로드하고(상태 표시줄에 "Downloading GeoIP database…"가 표시되며 Locations에도 같은 문구가 나옴), 이후 매번 시작할 때와 하루에 한 번 더 새로운 버전이 있는지 확인하여 백그라운드에서 설치하고, 작은 알림으로 한 번 알려 줍니다("GeoIP database updated automatically". 알림이 켜져 있으면 시스템 알림도 표시). Settings -> Network -> GeoIP database에서 빌드 날짜, 마지막 확인, **Check now** 버튼을 볼 수 있습니다. 기본적으로 다운로드는 Tor를 통해 이루어지므로 GitHub에 사용자의 IP 주소가 보이지 않으며, **Direct**는 IP 주소가 보이는 옵트인입니다(화면에 경고가 표시됨). 다운로드가 실패하면 앱은 이유와 함께 알리고, 기존 데이터베이스를 유지하며, 스스로 재시도합니다. 그동안 출구 국가는 Tor 엔진에서 가져옵니다. GeoIP 데이터는 통계적이며, 특히 도시는 틀릴 수 있습니다.

## Whole-system mode, 보호, 복구

Whole-system mode(실험적)는 프로그램별 설정 없이 **이 컴퓨터의 모든 TCP 트래픽**을 Tor로 보냅니다. 전체 가이드: [system-mode.md](system-mode.md). 핵심은 다음과 같습니다.

1. **helper를 한 번 설치합니다.** 네트워크를 변경하는 모든 것(방화벽 규칙, TUN 장치, 라우트, 리졸버)은 작은 권한 있는 helper `cirquora-netd`가 수행하며, 앱과 데몬은 관리자 권한 없이 실행됩니다. **Home**에서의 첫 Connect가 설치를 제안합니다. 설치하지 않으면 Connect는 `helper_missing`으로 실패하고 아무것도 변경되지 않습니다. helper 패키지는 아직 어떤 릴리스에도 포함되어 있지 않습니다. [system-mode-install.md](../../system-mode-install.md)를 참조하십시오.
2. **Home에서 Connect**(*Whole system* 선택) 또는 `cirquora system connect`. 규칙이 먼저 설치되고 측정되며, 그다음 터널이 시작되고, 그다음 앱이 lane을 기다립니다. 상태: *connected*(모든 lane이 살아 있음), *degraded*(일부), *blocked*(없음, 보호가 네트워크를 차단).
3. **IP 노출 보호**(기본값은 켜짐)는 운영체제 방화벽의 킬 스위치입니다. Tor가 작동을 멈추면 애플리케이션이 조용히 실제 연결을 사용하는 대신 **네트워크가 없어집니다**. 이것은 버그가 아니라 보호가 작동하는 것입니다. 규칙은 커널에 존재하여 앱, 데몬, helper의 충돌에도 유지되며, 연결된 상태에서의 정상적인 데몬 종료는 다시 연결하거나, 연결을 해제하거나, 복구할 때까지 머신을 차단된 상태로 둡니다. 보호가 **꺼져** 있으면 Tor 장애가 실제 IP 주소를 노출하며, 앱은 매번 확인을 요청합니다.
4. **여전히 작동하지 않는 것.** UDP(QUIC, VoIP, 게임, LAN 밖의 NTP)는 차단되고, IPv6는 기본적으로 차단되며, Tor 출구를 차단하는 서비스는 당신도 차단하고, 애플리케이션은 자신의 핑거프린트를 유지하고 로그인한 계정은 IP와 상관없이 당신을 식별하며, 다른 장치와 브리지 가상 머신은 다루지 않습니다. [한계](system-mode.md#한계-보호하지-않는-것)를 참조하십시오.
5. **플랫폼.** Linux 컨테이너 랩에서만 실행으로 검증되었습니다. macOS와 Windows 백엔드는 존재하지만 **실제 시스템에서 한 번도 실행된 적이 없으므로** 의존하지 마십시오.
6. **C Tor.** 보호가 켜져 있으면 C Tor 엔진으로의 connect는 거부됩니다(`relay_list_incomplete`). 다이얼하는 모든 릴레이를 나열할 수 없기 때문입니다. Arti를 사용하거나, 명령줄에서 한 번의 connect에 한해 더 약한 방화벽 허용을 수락하십시오([이유](../../relay-allowlist.md)).

### 복구: 네트워크 되찾기

우선순위 순서:

1. Home에서 **Disconnect**(역순이며 안전).
2. **Restore network**: Home의 차단 배너, Settings -> Whole-system mode, 트레이 메뉴의 버튼 또는 `cirquora system restore`. Cirquora가 설치한 모든 규칙, 라우트, TUN 장치, DNS 재정의를 제거하며, 확인을 요청하고, 반복해도 안전하며, **데몬 없이도 동작합니다**(이 경우 명령이 독립 실행형 `cirquora-restore` 코드를 직접 실행하며 관리자 권한이 필요). 이후에는 실제 IP가 모든 애플리케이션에 노출됩니다. `cirquora system restore --dry-run`은 제거될 항목을 출력하고 아무것도 변경하지 않습니다.
3. 독립 실행형 `cirquora-restore` 도구와 함께 제공되는 안전 모드 안내 `RESTORE.txt`([system-mode-install.md](../../system-mode-install.md#5-the-emergency-binary-cirquora-restore)).

앱과 helper를 제거하면 규칙, 라우트, 드라이버도 함께 제거됩니다. 증상과 해결 방법: [문제 해결](troubleshooting.md#whole-system-mode).

## 풀 내보내기

Proxies -> Actions -> **Export pool as list...**(또는 명령 팔레트, 혹은 **Export selected as list...**)를 사용합니다. **URL**(`socks5://127.0.0.1:10801`. HTTP CONNECT 엔드포인트는 `http://127.0.0.1:10803`으로 나열됨), **host:port**(`127.0.0.1:10801`) 또는 **For apps**를 선택한 다음 복사하거나 **Save as file**을 누릅니다. 행은 포트 순서로 정렬됩니다. **For apps**는 가장 낮은 포트의 엔드포인트로 만든 curl, Python requests, Node.js, Firefox, Chrome / Edge, proxychains용 바로 복사할 수 있는 스니펫을 보여 줍니다(다른 포트를 쓰려면 포트를 바꾸십시오). 사용자 이름과 비밀번호가 필요한 엔드포인트는 자격 증명 없이 나열되며, 대화 상자가 그 개수를 알려 주고 스니펫에는 `USER:PASS` 자리 표시자가 들어갑니다. 목록을 사용하는 방법은 [using-with-other-software.md](using-with-other-software.md)에 있습니다.

## 실행 모드: 데스크톱과 백그라운드

| 모드 | 매니저가 실행되는 곳 | 창을 닫을 때 |
|---|---|---|
| Desktop | 앱 내부 | 엔드포인트가 중지됩니다 |
| Background | 앱이 시작한 `cirquora-daemon` | 엔드포인트가 계속 실행됩니다. Settings -> General에 **Stop background service**가 있습니다 |

헤드리스 사용은 앱 없이 데몬과 CLI를 쓰는 것입니다. 실행 모드 변경은 앱을 다음에 시작할 때 적용됩니다. **Close to tray**는 종료하는 대신 창을 숨기며, Linux/GNOME에서는 트레이가 보이지 않을 수 있습니다. [문제 해결](troubleshooting.md#창이-사라져서-다시-불러올-수-없습니다-linux-gnome)을 참고하십시오.
