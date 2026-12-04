> 영어 원문을 번역한 문서입니다. 내용이 다를 경우 영어 버전이 우선합니다.

<div align="center">

<img src="../../assets/logo.svg" alt="Cirquora 로고" width="120" height="120">

# Cirquora

**서로 다른 출구 IP를 가진 로컬 Tor 프록시 풀, 원클릭 "New IP", 프록시 엔드포인트별 국가 제어. 또는 킬 스위치와 함께 컴퓨터 전체를 Tor로 보낼 수도 있습니다(실험적).**
데스크톱 앱으로, 또는 헤드리스 서비스로 24시간 실행할 수 있습니다.

[![License: MIT](https://img.shields.io/badge/license-MIT-2ea44f.svg)](../../../LICENSE)
[![Rust](https://img.shields.io/badge/rust-stable%20%E2%89%A5%201.94-dea584.svg?logo=rust&logoColor=white)](../../building.md)
[![Tauri 2](https://img.shields.io/badge/desktop-Tauri%202-24c8db.svg?logo=tauri&logoColor=white)](../../../apps/desktop)
[![Status: pre-alpha](https://img.shields.io/badge/status-pre--alpha-orange.svg)](../../roadmap.md)
[![Verified on: macOS](https://img.shields.io/badge/proxy%20pool%20verified%20on-macOS%20(Apple%20Silicon)-lightgrey.svg?logo=apple&logoColor=white)](installing.md)
[![Whole-system mode: experimental](https://img.shields.io/badge/whole--system%20mode-experimental%2C%20Linux%20verified-orange.svg)](system-mode.md)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [Русский](../ru/README.md) · [Español](../es/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Français](../fr/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · **한국어**

</div>

<p align="center">
  <img src="../../assets/screenshot-proxies.png" alt="인스펙터가 열린 Cirquora Proxies 화면" width="900"><br>
  <sub>인스펙터가 열린 Proxies 화면입니다. 실제 Tor 네트워크가 아니라 <b>개발용 백엔드(샘플 데이터)</b>로 실행한 UI의 스크린샷입니다. 2026-12-04에 촬영했습니다.</sub>
</p>

> **베타(첫 공개 버전 0.9.8).** 프록시 풀 모드는 macOS(Apple Silicon)에서만 완전히 검증되었습니다. Linux에서는 명령줄 데몬과 CLI(arm64와 에뮬레이션된 x86_64)만 Debian 12 컨테이너의 실제 Tor로 실행했습니다. **전체 시스템 모드는 실험적입니다.** Linux 백엔드는 Docker 컨테이너에서 패킷 캡처 기반 누출 실험을 통과했지만(실제 데스크톱이나 실제 NIC에서는 한 번도 실행하지 않음), **macOS와 Windows 백엔드는 실제 시스템에서 한 번도 실행된 적이 없고**, Windows에서는 여기서 아무것도 테스트하지 않았습니다(크로스 컴파일만 함). 릴리스 파일은 버전 태그를 푸시하면 릴리스 워크플로가 만듭니다(첫 번째는 `0.9.8`, 서명되지 않은 설치 프로그램의 프리릴리스이며 [빠른 시작](#빠른-시작) 참조). 이 저장소의 릴리스 페이지에 아직 릴리스가 없으면 소스에서 빌드하십시오. 인터페이스는 아직 바뀔 수 있습니다. 플랫폼별·기능별 자세한 내용은 [상태](#상태와-검증)를 참조하십시오.

> **Tor Project의 공식 제품이 아닙니다.** Cirquora는 독립 프로젝트이며 Tor Project와 제휴, 승인 또는 후원 관계가 없습니다. "Tor"는 Tor Project, Inc.의 상표입니다.

## 개요

스크레이퍼, 테스트 하네스, 브라우저, 다운로드 관리자, 봇, QA 스위트 등 많은 도구가 프록시를 필요로 합니다. Cirquora는 **로컬 프록시 엔드포인트 풀**을 제공하며, 각 엔드포인트는 SOCKS5 또는 HTTP CONNECT 중 하나를 사용합니다(엔드포인트마다 선택). 예를 들어 `127.0.0.1:10801`, `127.0.0.1:10802`, ... 입니다. 각 엔드포인트는 트래픽을 Tor를 통해 전송하며 다른 엔드포인트와 격리되므로, 엔드포인트마다 서로 다른 회로(circuit)를 사용합니다. 또한 Cirquora는 **모든 엔드포인트의 출구 IP를 측정**하고, 두 엔드포인트가 같은 출구 IP에 도달하면 풀 전체의 출구 IP가 서로 달라질 때까지 둘 중 하나를 교체합니다.

이를 통해 다음을 할 수 있습니다.

- 어떤 소프트웨어든 원하는 엔드포인트에 연결할 수 있습니다(`socks5h://127.0.0.1:10801`). 또는 클릭 한 번으로 풀 전체를 목록으로 내보낼 수 있습니다.
- **New IP**를 눌러 엔드포인트 하나, 선택한 여러 개, 또는 풀 전체에 새 출구 IP를 받을 수 있으며, 나머지는 기존 IP를 유지합니다.
- 엔드포인트를 특정 출구 국가에 고정할 수 있습니다(허용 목록, 제외 목록, 엄격 모드 또는 최선 노력 모드).
- 데몬으로 무인 실행하면서 CLI로 제어하거나, 데스크톱 UI를 사용할 수 있습니다(systemd 유닛, macOS LaunchAgent 설치 스크립트, Docker 이미지가 제공되며, systemd 유닛은 실제 호스트에서 실행된 적이 없습니다).

모든 엔드포인트가 Tor 클라이언트(Tor client) 하나를 공유합니다. 엔드포인트 1000개로 이루어진 풀은 로컬 리스너 1000개이지 Tor 프로세스 1000개가 아닙니다.

**Whole-system mode(실험적).** 프로그램마다 엔드포인트를 지정하는 대신, **Home** 화면의 버튼 하나로 컴퓨터의 모든 TCP 트래픽을 Tor로 보내고, DNS를 Tor를 통해 처리하고, UDP와 IPv6를 차단하며, (기본적으로 켜져 있는 **IP 노출 보호(IP exposure protection)**와 함께) 직접 연결로 되돌아가는 일 없이 네트워크를 차단합니다. 작은 권한 있는 helper(`cirquora-netd`)가 필요하며 8~22개의 Tor 신원("lane")을 병렬로 실행합니다. 사용하기 전에 [docs/system-mode.md](system-mode.md)와 그 [한계](system-mode.md#한계-보호하지-않는-것)를 읽어 보십시오. macOS와 Windows에서는 검증되지 **않았습니다**.

## 기능

| | |
|---|---|
| **고유 출구 풀** | 엔드포인트별 출구 IP 측정, 중복 감지(`dup` 배지, `UNIQUE` 열), 충돌한 두 엔드포인트 중 나중 것을 자동 교체합니다. 최선 노력 방식입니다. [고유성이 보장되는 방식과 그 한계](#고유성이-보장되는-방식과-그-한계)를 참고하십시오. |
| **New IP** | 엔드포인트 단위, 선택 단위, 그룹 단위 또는 풀 전체에 대해 UI에서, CLI(`cirquora rotate`)에서, 그리고 선택적 HTTP API에서는 한 번에 엔드포인트 하나씩 실행합니다. 다른 엔드포인트는 회로를 유지합니다. |
| **자동 및 스티키 교체** | N초마다 New IP를 받거나(최소 30초), "스티키" 모드로 IP를 가능한 한 오래 유지합니다(스티키 엔드포인트는 고유성 교체에서도 제외됩니다). |
| **엔드포인트별 출구 국가** | 허용 및 제외 목록, 제한을 완화하지 않고 실패로 처리(fail closed)하는 엄격 모드를 지원합니다. 저장된 지역(geo) 프로필, 엔드포인트별 재정의가 가능한 그룹 기본값도 제공합니다. |
| **두 가지 Tor 백엔드** | Arti(순수 Rust, 기본값)와 C Tor 바이너리를 하나의 `TorEngine` 인터페이스 뒤에서 지원합니다. [비교](#arti-vs-c-tor)를 참고하십시오. |
| **SOCKS5 및 HTTP CONNECT** | 기본적으로 루프백에서만 수신하며, DNS는 출구 릴레이(exit relay)에서 해석합니다. 직접 연결로의 조용한 대체(fallback)는 없습니다. 루프백과 사설 목적지 주소는 거부됩니다. |
| **상태 점검과 복구** | 9단계 상태 머신, 능동적 출구 프로브, 서킷 브레이커가 포함된 제한적 백오프를 제공합니다. **자동 복구**(기본값 켜짐, 프록시 또는 그룹 단위)는 실패한 엔드포인트를 느리지만 포기하지 않는 주기로 다시 시작하며, 사용자가 직접 중지한 엔드포인트는 다시 시작하지 않습니다. 엔드포인트 하나가 실패해도 다른 엔드포인트에는 영향이 없습니다. |
| **데스크톱, 데몬, CLI** | Tauri 2 + React UI(다크, 라이트 또는 시스템 테마, 영어/러시아어, 국가별 국기), 헤드리스 `cirquora-daemon`, `--json`을 지원하는 스크립트 가능한 `cirquora` CLI. |
| **로컬 GeoIP** | 출구 국가와 네트워크(ASN)를 GeoLite 데이터로 사용자 컴퓨터에서 직접 확인합니다(도시는 옵트인 스위치이며 약 50 MB). 첫 실행 시 Tor를 통해 다운로드되고 자동으로 업데이트되며, 조회 서비스로는 아무것도 전송되지 않습니다. [design-notes.md](../../design-notes.md#geoip-database)를 참고하십시오. |
| **다른 소프트웨어용 내보내기** | `socks5://127.0.0.1:PORT` 또는 `host:port` 형식의 줄을 내보냅니다. UI가 curl, Firefox, Chrome, Python, Node, proxychains용 바로 복사할 수 있는 스니펫을 복사해 주며, Docker 사용 예시는 [가이드](using-with-other-software.md)에 있습니다. |
| **Whole-system mode**(실험적) | **Home**의 "Connect" 버튼 하나: 컴퓨터의 모든 TCP가 Tor를 거치고, DNS는 Tor를 통해 응답하며, UDP와 IPv6는 차단되고, LAN 예외는 선택 사항입니다. 자체 TUN 장치와 사용자 공간 TCP 스택을 사용하며 애플리케이션별 설정이 필요 없습니다. [가이드](system-mode.md). |
| **Lane** | 자체 회로를 가진 8~22개의 영구 Tor 신원. 새 연결은 이들에 분산되고(sticky 또는 round robin), 죽은 lane은 교체되며, 중복된 출구 IP는 표시됩니다. **Lanes** 화면과 `cirquora system lanes`. |
| **IP 노출 보호** | whole-system mode에서 기본적으로 켜져 있는 OS 방화벽의 킬 스위치(kill switch)입니다. Tor를 사용할 수 없으면 네트워크가 유출되는 대신 차단됩니다. 상태는 실제 규칙에서 다시 읽어 옵니다. 끄려면 명시적인 확인이 필요합니다. `cirquora system restore`는 데몬 없이도 네트워크를 되찾아 줍니다. |
| **통계** | 찾아내서 사용한 출구 IP, 시간별, 엔드포인트별, 출구별 트래픽, 신원 변경, 프로브 결과에 대한 로컬의 측정된 기록이며, SVG 차트 라이브러리(영역, 막대, 도넛, 히트맵, 히스토그램)와 JSON/CSV 내보내기를 제공합니다. 목적지나 클라이언트는 절대 기록하지 않습니다. [자세히](statistics.md). |
| **기본적으로 안전** | 소유자 전용 로컬 제어 소켓, 루프백 전용 리스너, OS 키체인에 저장되는 자격 증명(헤드리스 호스트에서는 환경 변수), 텔레메트리 없음. [보안 모델](#보안-모델)을 참고하십시오. |

## 스크린샷

<table>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-home.png" alt="Whole system이 연결된 Home 화면"></td>
    <td width="50%"><img src="../../assets/screenshot-lanes.png" alt="Lanes 화면"></td>
  </tr>
  <tr>
    <td align="center"><sub>Home: 버튼 하나, 모드 선택, IP 노출 보호</sub></td>
    <td align="center"><sub>Lanes: whole-system mode의 Tor 신원</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-stats.png" alt="Statistics 화면"></td>
    <td width="50%"><img src="../../assets/screenshot-overview.png" alt="Overview 화면"></td>
  </tr>
  <tr>
    <td align="center"><sub>Statistics(샘플 데이터는 앱에서 "Demo data"라고 표시됨)</sub></td>
    <td align="center"><sub>Overview</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-settings.png" alt="Settings 화면"></td>
    <td></td>
  </tr>
  <tr>
    <td align="center"><sub>Settings</sub></td>
    <td></td>
  </tr>
</table>

<sub>다크 테마이며, 2026-12-04에 UI의 **개발용 백엔드(시뮬레이션된 데이터와 시뮬레이션된 helper)**로 촬영했고 제목 표시줄에 "Dev backend"라고 표시됩니다. 표시된 IP 주소, lane, 숫자는 샘플 데이터이며 실제 Tor 네트워크도 실제 네트워크 변경도 아닙니다. Tor를 사용한 실제 실행 결과는 아래 명령줄 출력에 있습니다.</sub>

## 아키텍처

<p align="center">
  <img src="../../assets/architecture.svg" alt="Cirquora 아키텍처: 소프트웨어가 로컬 프록시 엔드포인트에 연결하고, 엔드포인트는 하나의 공유 TorEngine(Arti 또는 C Tor)으로 스트림을 열어 Tor 네트워크를 거쳐 대상 사이트에 도달합니다. Manager가 엔드포인트와 엔진을 제어하고, 데스크톱 앱, CLI, HTTP API는 IPC로 Manager를 제어합니다" width="100%">
</p>

Tor 클라이언트 하나, 여러 엔드포인트, 엔드포인트마다 격리 키 하나입니다. 자세한 내용은 [architecture.md](architecture.md)를 참고하십시오.

**Whole-system mode**는 같은 엔진에 두 번째 프런트엔드를 추가합니다. 운영체제의 트래픽이 TUN 장치로 들어오고, 사용자 공간 TCP 스택이 이를 스트림으로 바꾸며, 스트림은 공유 엔진 위의 8~22개 lane에 분산됩니다. 권한 있는 helper `cirquora-netd`(별도 프로세스)가 방화벽 킬 스위치, TUN 장치, 라우트, DNS 설정을 설치하며, 데몬 자체는 관리자 권한이 필요하지 않습니다.

<p align="center">
  <img src="../../assets/system-mode-path.svg" alt="Whole-system mode: 모든 애플리케이션이 TUN 장치로 들어오고, Cirquora 데몬의 사용자 공간 TCP 스택이 스트림을 공유 TorEngine 위의 lane에 분산하여 Tor 네트워크로 보냅니다. 권한 있는 helper cirquora-netd가 TUN 장치를 만들고 방화벽 킬 스위치를 설치하며, cirquora-restore는 데몬 없이 모든 것을 제거합니다" width="100%">
</p>

설계: [docs/system-mode-architecture.md](../../system-mode-architecture.md), [design-notes.md](../../design-notes.md#whole-system-mode), 위협 모델 [docs/system-mode-threat-model.md](../../system-mode-threat-model.md).

## 고유성이 보장되는 방식과 그 한계

Tor는 대역폭에 가중치를 두어 출구 릴레이를 선택하며, 서로 다른 두 회로가 서로 다른 출구를 얻는다고 **약속하지 않습니다**. 풀이 커지거나(생일 효과) 국가 정책 때문에 사용 가능한 출구가 적으면 충돌 가능성이 높아집니다. 그래서 Cirquora는 고유성을 가정하지 않고 측정하여 강제합니다.

1. 엔드포인트가 준비되면 Cirquora는 해당 엔드포인트 자체의 격리 키로 작은 평문 HTTP 요청을 보내고, 관측된 **출구 IP**를 기록합니다.
2. *서비스 중인* 엔드포인트에 대해 `출구 IP -> 엔드포인트` 레지스트리를 유지합니다. 새 출구 IP가 이미 사용 중이면, 나중에 준비된 엔드포인트가 **새 격리 키**(새 회로, 다른 엔드포인트는 그대로)를 받고 다시 프로브되며, 최대 8회까지 시도합니다.
3. 고유한 출구 IP를 얻지 못하면(예: 풀이 해당 국가 정책에서 사용 가능한 출구 수보다 큰 경우) 엔드포인트는 계속 동작하지만 명시적인 메시지와 함께 **degraded**로 표시됩니다. 고유한 척하지 않습니다.
4. 상태의 `exit_unique`는 항상 **측정된** 상태이며 unique, duplicate, unknown 중 하나입니다.

이것이 얼마나 잘 유지되는지는 풀 크기와 국가 정책에 달려 있습니다. 출구 릴레이가 적은 국가에 대한 엄격한 정책으로는 큰 풀에 서로 다른 IP를 줄 수 없습니다. 예상 충돌 비율, 국가별 상한, 실환경 점검은 [docs/uniqueness.md](../../uniqueness.md)에 있습니다.

다음은 이 기능이 **제공하지 않는** 것입니다.

- 보장이 없습니다. 고유성은 최선 노력이며 실패하거나 일시적으로 깨질 수 있습니다(예: Tor가 만료된 회로를 스스로 교체하는 경우).
- 엔드포인트를 교체해도 기존 연결은 이전 회로를 유지하며, 새 연결만 새 회로를 사용합니다.
- 서로 다른 두 IP가 같은 운영자나 같은 /16 네트워크에 속할 수 있습니다. "서로 다른 IP"가 "서로 다른 운영자"를 뜻하지는 않습니다.
- 데몬이 보고하는 IP는 프로브가 본 값이며 프로브는 평문 HTTP 요청이므로, 이를 전달하는 출구 릴레이가 거짓 IP를 보고할 수 있습니다. 실제 실행에서 SOCKS5 엔드포인트를 거친 `curl` 요청이 때때로 마지막 프로브 결과와 다른 IP에서 나갔습니다(아래 캡처 참조. 프로브와 요청 사이에 회로가 교체되었을 가능성이 높습니다). 보고된 출구는 관측값으로 취급하십시오. 풀 테스트의 측정 결과는 [docs/arti-backend-notes.md](../../arti-backend-notes.md)를 참고하십시오.
- 출구 국가는 GeoIP 데이터(로컬 GeoLite 데이터베이스이며, 다운로드되기 전에는 Tor 엔진 자체의 테이블)에서 가져오므로 틀릴 수 있습니다.
- 이 제품에는 MaxMind가 만든 GeoLite 데이터가 포함되어 있으며, <https://www.maxmind.com>에서 구할 수 있습니다. 데이터베이스는 런타임에 다운로드되며 이 저장소에 포함되어 있지 않습니다.

## 빠른 시작

> **처음이라면 [INSTALL.md](INSTALL.md)를 따라 하십시오.** macOS, Linux, Windows에서 릴리스를 내려받거나 소스에서 빌드하는 방법을 동작 확인까지 포함해 단계별로 설명합니다. 아래 섹션은 요약본입니다.

**릴리스 패키지**(macOS, Linux, Windows용 데스크톱 설치 파일과 CLI + 데몬 아카이브)는 `0.9.8`부터 각 버전 태그의 GitHub 프리릴리스에 첨부됩니다. 파일 이름, 체크섬 검증, 서명되지 않은 빌드를 위한 Gatekeeper/SmartScreen 절차는 [installing.md](installing.md)에 있습니다. 아직 릴리스가 없다면 소스에서 빌드하십시오. Rust stable(고정된 의존성이 요구하는 1.94 이상)과, 데스크톱 앱에는 Node.js 20.19+ 또는 22 LTS 및 [Tauri 2 사전 요구 사항](https://v2.tauri.app/start/prerequisites/)이 필요합니다. 자세한 내용은 [getting-started.md](getting-started.md)와 [docs/building.md](../../building.md)를 참고하십시오.

### 데스크톱 앱

```sh
git clone https://github.com/tnAnGel/Cirquora.git && cd Cirquora
cd apps/desktop/ui && npm ci && cd ../src-tauri
cargo install tauri-cli --version "^2" --locked
cargo tauri dev                      # 또는: cargo tauri build
```

**Proxies -> New proxy**에서 프록시를 만들고, 엔진을 시작하고(**Overview**), 프록시를 시작한 다음 엔드포인트를 복사합니다. 또는 *Proxy pool*을 선택한 상태에서 **Home**의 **Connect**를 누릅니다. 개발용 백엔드(`apps/desktop/ui`에서 `npm run dev`)에서는 UI가 샘플 데이터만 보여 주며 whole-system mode는 시뮬레이션됩니다("Dev backend"라고 표시됨).

### Whole-system mode(실험적)

권한 있는 helper를 한 번 설치한 뒤(앱이 첫 Connect 때 제안하며, 명령줄 절차는 [docs/system-mode-install.md](../../system-mode-install.md)에 있음) **Home**에서 *Whole system*을 선택하고 **Connect**를 누르거나, 다음을 실행합니다.

```sh
cirquora system connect            # lane 12개(저장된 개수), IP 노출 보호 ON
cirquora system status
cirquora system disconnect         # 또는, 무언가 막혀 있다면:
cirquora system restore            # 모든 규칙, 라우트, TUN 장치, DNS 재정의를 제거. 데몬 없이도 동작
```

먼저 [docs/system-mode.md](system-mode.md)를 읽으십시오. Linux 백엔드는 Docker 누출 랩과 systemd 및 실제 Tor가 있는 실제 Debian 12(arm64) VM 한 대에서 검증되었으며([linux-verification.md](../../linux-verification.md)), **macOS나 Windows에는 아직 의존하지 마십시오**(실제 시스템에서 실행된 적 없음). 패키지된 릴리스는 없으며, `scripts/build.sh`로 빌드한 데스크톱 번들에 helper 바이너리가 들어 있고 **Install background service** 버튼이 이를 설치합니다([docs/system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources)).

### 빌드 스크립트

`scripts/build.sh`(macOS, Linux)와 `scripts\build.bat`(Windows)은 하나 이상의 플랫폼용 UI, 데스크톱 앱, 데몬, CLI를 빌드하고 산출물과 `SHA256SUMS`를 `dist/<version>/<os>-<arch>/`에 기록합니다.

```sh
scripts/build.sh                      # 터미널에서는 대화형 메뉴, 그 외에는 호스트 플랫폼
scripts/build.sh --list               # 이 호스트가 네이티브 또는 크로스 컴파일로 빌드하는 플랫폼
scripts/build.sh linux-x86_64 --component daemon,cli
scripts/build.sh check                # fmt, clippy, 테스트, UI lint/typecheck/테스트
```

데스크톱 설치 프로그램은 각자의 OS에서만 네이티브로 빌드할 수 있으며, 다른 플랫폼은 크로스 컴파일로 명령줄 바이너리를 얻습니다(macOS에서 Linux와 Windows용은 zigbuild / xwin이 설치되어 있어야 함). CLI와 데몬의 다른 다섯 대상용 크로스 빌드는 macOS에서 생성했고 그중 Linux용 둘은 컨테이너에서 실행했으며, Windows와 macOS x86_64용은 실행한 적이 없습니다. macOS arm64 빌드만 처음부터 끝까지 실행했습니다. [docs/building.md](../../building.md)와 [docs/cross-compilation.md](../../cross-compilation.md)를 참고하십시오. 데스크톱 번들의 경우 이 스크립트가 `scripts/system/stage-helper-bins.sh`로 helper 바이너리(`cirquora-netd`, `cirquora-restore`, `cirquora-gateway`, `cirquora-daemon`)를 준비합니다([docs/system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources) 참고).

### 데몬과 CLI

```sh
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon &                 # 포그라운드에서 실행됩니다. 서비스로 쓰려면 systemd 또는 Docker를 사용하십시오
target/release/cirquora status
```

### Docker (헤드리스 데몬)

```sh
docker build -t cirquora-daemon .
docker run -d --name cirquora --read-only --tmpfs /tmp --cap-drop ALL \
  --tmpfs /run/cirquora:uid=10001,gid=10001,mode=0700 \
  -v cirquora-data:/var/lib/cirquora cirquora-daemon
docker exec cirquora cirquora --socket /run/cirquora/cirquora.sock status
```

2026-12-03에 확인했습니다(arm64, OrbStack). 이미지가 빌드되고, 데몬이 시작되며, Arti 엔진이 부트스트랩을 시작합니다. `--tmpfs /tmp`가 없으면 `--read-only` 컨테이너는 소켓 바인딩에 실패합니다. 컨테이너를 통한 엔드포인트 트래픽은 시험하지 않았으며 linux/amd64도 시험하지 않았습니다. 엔드포인트는 컨테이너 **내부**의 루프백에서 수신합니다. 호스트에서 접근하려면 인증을 포함한 명시적 외부 접근 옵트인이 필요합니다([getting-started.md](getting-started.md#docker) 및 [design-notes.md](../../design-notes.md#security-boundaries) 참고).

## CLI 실행 예시

**실제 Tor 네트워크**에서 엔드포인트 3개로 구성한 풀입니다(Arti 백엔드, macOS Apple Silicon, 2026-12-03에 1회 실행, 릴리스 빌드, 새 임시 데이터 디렉터리이며 캡처에는 포트 45801-45803을 사용). 출력은 원문 그대로이며, 다만 표시된 `list` 출력은 `start` 후 약 25초 뒤에 얻은 것입니다.

```console
$ cirquora config import pool.json
applied: 3 added, 0 updated, 0 removed
$ cirquora start --all
ok    pool-1 (127.0.0.1:45801) -> ready
ok    pool-2 (127.0.0.1:45802) -> ready
ok    pool-3 (127.0.0.1:45803) -> ready
$ cirquora list
ID  STATUS   NAME    GROUP  LOCAL            EXIT  EXIT IP        UNIQUE  LATENCY  UPTIME
p1  healthy  pool-1  -      127.0.0.1:45801  NL    192.42.116.19  unique  2372ms   27s
p2  healthy  pool-2  -      127.0.0.1:45802  US    23.129.64.174  unique  3847ms   27s
p3  healthy  pool-3  -      127.0.0.1:45803  LU    107.189.8.181  unique  2193ms   27s
$ curl --socks5-hostname 127.0.0.1:45801 https://check.torproject.org/api/ip
{"IsTor":true,"IP":"171.25.193.132"}
$ curl -x http://127.0.0.1:45803 https://check.torproject.org/api/ip
{"IsTor":true,"IP":"107.189.8.181"}
$ cirquora rotate pool-1
ok    pool-1: 192.42.116.19 -> 45.66.35.42 (unique, 1 attempt(s))
$ cirquora daemon stop
daemon stopped
```

첫 번째 `curl` 줄을 보십시오. 출구 IP(`171.25.193.132`)가 위에서 설명한 대로 같은 엔드포인트의 프로브 `192.42.116.19`와 다릅니다. HTTP CONNECT 엔드포인트(`pool-3`)는 프로브와 일치했습니다. `start` 직후에는 `list`가 엔드포인트를 아직 출구가 없는 `ready`로 보여 주며, 첫 출구 프로브 후에 `healthy`가 됩니다. 지연 시간 열은 Tor를 거친 출구 프로브의 왕복 시간이며 속도 테스트가 아닙니다.

Whole-system mode, 2026-12-04에 한 번 실행했습니다. 공개 Tor 네트워크 위의 **실제 Arti 엔진**을 사용했지만 helper는 **모의** helper였고(이 머신의 방화벽, 라우트, DNS 변경 없음) TUN 장치는 메모리 내에 있었습니다([docs/system-mode.md](system-mode.md#상태-검증된-것과-검증되지-않은-것)). 보호된 머신이 아니라 lane과 출구를 보여 줍니다.

```console
$ cirquora system status
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
Exit countries: AT, DE, FR, NL, SE, UA, US
Latency:      3046 ms (median of live lanes)
Blocked UDP:  0 packet(s) (Tor cannot carry UDP)
$ cirquora system lanes
LANE  STATE    EXIT IP          CC  LATENCY  FLOWS  IN     OUT   IP AGE  DUP
0     healthy  192.42.116.143   NL  3276 ms  0      888 B  56 B  15s     -
1     healthy  185.220.101.169  DE  3088 ms  0      0 B    0 B   15s     -
2     healthy  109.70.100.13    AT  2034 ms  0      0 B    0 B   16s     -
...
```

위에서 사용한 풀 파일(`pool.json`)은 프로필입니다(포트는 그저 비어 있는 포트입니다). 전체 CLI는 [cli.md](cli.md)에 있습니다.

```json
{"schema_version":1,"proxies":[
 {"id":"p1","name":"pool-1","listen_ip":"127.0.0.1","listen_port":45801,"protocol":"socks5"},
 {"id":"p2","name":"pool-2","listen_ip":"127.0.0.1","listen_port":45802,"protocol":"socks5"},
 {"id":"p3","name":"pool-3","listen_ip":"127.0.0.1","listen_port":45803,"protocol":"http_connect"}]}
```

## Arti vs C Tor

두 백엔드는 동일한 `TorEngine` 계약 뒤에 있으며 같은 매니저가 사용합니다. **Settings -> Tor Engine**에서, 또는 `cirquora config set engine arti|c_tor`로 선택합니다.

| | **Arti** (기본값) | **C Tor** |
|---|---|---|
| 구현 | Rust 라이브러리, 프로세스 내부 | 공식 `tor` 바이너리를 실행하고 제어 포트로 제어(엔진 전체에 프로세스 1개) |
| 설치 | 추가 설치 없음(빌드에 Rust 1.94+ 필요) | `tor` 0.4.7 이상이 설치되어 있어야 함(PATH 또는 `CIRQUORA_TOR_BIN`). 0.4.9.17로만 실환경 검증됨 |
| 엔드포인트별 출구 국가 | 스트림당 국가 1개. 허용 국가가 여러 개이면 하나를 골라 에뮬레이션하며, 제외 목록도 에뮬레이션 | 허용 및 제외 목록 기본 지원. 엄격 모드는 실제 출구 국가에 대해 검증되며 위반 시 연결 차단 |
| 엔드포인트별 새 ID | 새 격리 토큰 | 새 SOCKS ID와 컨트롤러가 구성한 회로 |
| 엔드포인트가 많을 때의 시작 비용 | 낮음 | 새 ID마다의 회로 구성이 엔진 단위로 직렬화됨 |
| 브리지, 플러그형 전송, 어니언 서비스 | 이 빌드에서는 활성화되지 않음 | Tor에서는 가능하지만 Cirquora에는 **연결되어 있지 않음** |
| 성숙도 | Arti는 0.x 버전이며 API가 매달 바뀜 | Tor는 성숙했지만 제어 연동은 여기서 새로 만든 것 |
| 검증 | macOS 실환경 실행(풀 20개, 엄격 DE, 교체) | macOS 실환경 1회 실행(출구 국가 52개, 엄격 DE, rotate)과 오프라인 테스트 |

세부 사항과 한계는 [docs/arti-backend-notes.md](../../arti-backend-notes.md)와 [docs/ctor-backend-notes.md](../../ctor-backend-notes.md)를 참고하십시오.

## 측정 수치

측정한 내용과 방법은 다음과 같습니다.

- **Cirquora 자체의 오버헤드**(모의 백엔드, 로컬 에코 서버, Apple M3 Max, 크기별 5회 실행): 엔드포인트 1000개가 약 27 ms 만에 시작되며, 유휴 상태에서 약 48 MiB RSS와 파일 디스크립터 1015개를 사용하고, 종료 후 디스크립터나 태스크 누수가 없습니다. 이 수치는 Tor 속도에 대해 **아무것도** 말해 주지 않습니다. 방법, 표, 주의 사항은 [docs/performance.md](../../performance.md)를 참고하십시오.
- **실제 Tor, Arti, 풀 20개**(1회 실행, macOS): 73초 후 엔드포인트 20개 모두가 서로 다른 출구 IP를 가졌습니다(14초 후 19개). 엔드포인트 하나의 "New IP"에 1.9초가 걸렸고, 30초 자동 교체는 3번의 주기 모두에서 IP를 바꿨으며, 엄격 `DE`의 엔드포인트 10개는 65초 후 고유 IP 10개로 수렴했습니다. 엔드포인트 10개가 240초 동안 keep-alive 트래픽을 유지했으며 리셋은 0회였습니다. 출처와 주의 사항은 [docs/arti-backend-notes.md](../../arti-backend-notes.md)를 참고하십시오.
- **용량 증가 시험과 미니 soak, 실제 Arti**(머신 한 대, 12~15분이며 24시간 결과가 **아님**): 엔드포인트 10개와 25개는 모두 12~18초 만에 서로 다른 출구로 healthy가 되었고, 50개에서는 엔드포인트 하나가 출구 시간 초과로 실패했으며 풀이 50개 중 49개의 고유 출구에 도달하는 데 약 10분이 걸렸고, 가벼운 요청의 약 96~100%가 성공했습니다. 24시간 실행은 수행하지 않았습니다. 발견 사항과 주의 사항은 [docs/soak-results.md](../../soak-results.md)를 참고하십시오.
- 강제하지 않을 때의 **예상 중복 출구**(실제 컨센서스로 만든 모델): 풀 25개에서 중복이 하나 이상 있을 확률은 약 52%, 50개에서는 94%입니다. 표, 국가별 상한, 실환경 점검은 [docs/uniqueness.md](../../uniqueness.md)에 있습니다.
- 공용 네트워크에서 1회 실행한 수치는 합의(consensus)에 따라 달라집니다. 보장값이 아닙니다.

## 보안 모델

- **기본적으로 로컬 전용.** 리스너는 `127.0.0.1`에 바인딩됩니다. 루프백이 아닌 주소에 바인딩하려면 엔드포인트별 명시적 옵트인 **그리고** 사용자 이름과 비밀번호가 필요합니다.
- **실패 시 차단(fail closed).** Tor가 준비되지 않았거나 엄격한 국가 정책을 충족할 수 없으면 연결이 실패하며, 직접 연결로의 대체는 없습니다. 호스트 이름은 로컬이 아니라 출구 릴레이에서 해석됩니다.
- **Whole-system mode**는 방화벽, 라우트, TUN, DNS를 변경할 수 있는 유일한 프로세스인 권한 있는 helper(`cirquora-netd`)를 추가합니다. helper는 소유자 전용 로컬 소켓으로 접근하고, 모든 계획을 검증하며, "먼저 차단하고 그다음 터널" 순서를 깨는 요청을 거부합니다. 킬 스위치는 커널에 존재하며 앱, 데몬, helper의 충돌에도 유지됩니다. 솔직한 한계와 누출 목록: [system-mode-threat-model.md](../../system-mode-threat-model.md).
- **로컬 제어**는 소유자 전용 권한의 Unix 소켓입니다(Windows에서는 제한된 ACL의 명명된 파이프이며, 컴파일되었지만 Windows에서 실행된 적은 없음). 선택 사항인 HTTP API는 `http-api` cargo 기능 뒤에 있고(기본 빌드에는 없음), 런타임에서는 기본적으로 꺼져 있고 루프백 전용이며 Bearer 토큰으로 보호됩니다. [docs/api.md](../../api.md)를 참고하십시오.
- **비밀 정보**(리스너 비밀번호)는 OS 키체인에, 헤드리스 호스트에서는 `CIRQUORA_SECRET_<REF>` 환경 변수에 저장되며, 내보내기, 로그, 진단 정보에는 포함되지 않습니다. **텔레메트리는 없습니다.** Cirquora가 스스로 보내는 요청은 GeoIP 데이터베이스 다운로드(기본적으로 Tor를 통해)와, 데스크톱 앱에서 서명 키가 설정되기 전까지는 동작하지 않는(요청이 전송되지 않는) 업데이트 확인뿐입니다([docs/updater.md](../../updater.md)). 데스크톱 UI는 엄격한 Content Security Policy 아래에서 실행됩니다([docs/csp.md](../../csp.md)). 통계는 사용자의 컴퓨터에만 머물며 목적지나 클라이언트를 절대 기록하지 않습니다([docs/statistics.md](statistics.md)).
- CI 워크플로는 `cargo deny`, `cargo audit`, `npm audit`(야간)를 실행하지만, **어떤 워크플로도 아직 GitHub에서 실행된 적이 없습니다**([docs/ci.md](../../ci.md)).취약점은 [SECURITY.md](../../../SECURITY.md)에 따라 신고하십시오.

**Cirquora가 하지 않는 것:**

- **프록시 풀 모드**에서는 VPN이 아닙니다. 엔드포인트로 지정한 소프트웨어만 Tor를 거치며 나머지는 일반 연결을 사용하고, 킬 스위치는 없습니다. **Whole-system mode**는 이를 바꾸지만, 실험적이고 Linux 컨테이너 랩과 Debian 12 VM 한 대에서만 검증되었으며 **Tor Browser가 아닙니다**. UDP(QUIC, VoIP)는 작동하지 않고, IPv6는 차단되며, 애플리케이션은 자신의 핑거프린트를 유지하고 계정은 IP와 상관없이 당신을 식별합니다. [한계](system-mode.md#한계-보호하지-않는-것)를 참고하십시오.
- Tor Browser가 아니며 브라우저 핑거프린트 방어를 제공하지 않습니다.
- 고유하거나 안정적인 출구 IP를 보장하지 않습니다.
- 암호화되지 않은 트래픽을 그것을 전달하는 출구 릴레이로부터 보호하지 않으며, Tor를 사용한다는 사실을 ISP에게 숨기지도 않습니다(Cirquora에는 브리지나 플러그형 전송이 없습니다). 출구 IP 프로브를 인증하지도 않습니다(위 참조).
- 프록시 풀 모드에서는 프록시 설정을 무시하는 애플리케이션의 유출을 막아 주지 않습니다. 보호가 켜진 whole-system mode가 그에 대한 해답이며, 위의 한계 안에서 그렇습니다.

전체 모델은 [docs/security.md](security.md)를 읽어 보십시오.

## 책임 있는 사용

Tor는 자원봉사자가 운영하는 공유 공공 자원입니다. [Tor Project의 가이드라인](https://community.torproject.org/)에 따라 Cirquora를 사용하십시오. 제3자 서비스를 남용하지 말고, 사이트에 과도한 요청을 보내지 말고, IP 주소를 수집하거나 스캔하지 말고, 연결하는 서비스의 이용 약관을 준수하십시오. 회로가 많은 풀은 네트워크에 대한 부하를 배가시키므로, 작업에 필요한 만큼만 작게 유지하십시오. Cirquora는 서비스가 사용자에게 건 제한을 우회하기 위한 도구가 아니며, 그 사용에 대한 책임은 사용자에게 있습니다.

## 상태와 검증

"Verified"는 여기서 실행했고 해당 행에 링크된 페이지가 그 방법을 설명한다는 뜻입니다. 그 밖의 모든 것은 컴파일되고 테스트로 다루어지는 코드이거나 추론만 한 것입니다. 아직 어떤 것도 릴리스, 서명, CI 실행이 이루어지지 않았습니다.

**플랫폼별**

| 플랫폼 | 프록시 풀, 데몬, CLI | 데스크톱 앱 | Whole-system mode |
|---|---|---|---|
| macOS (Apple Silicon) | **검증됨**(실제 Tor, 두 엔진 모두) | DMG를 빌드하고 실행했으며 정상 종료됨. ad hoc 서명([macos-verification.md](../../macos-verification.md)) | 백엔드는 컴파일, 드라이런, 단위 테스트만 수행. helper는 실제 시스템에 설치하거나 실행한 적 없음. **미검증**([system-mode-macos.md](../../system-mode-macos.md)) |
| Linux arm64 / x86_64 | 데몬과 CLI를 Debian 12 컨테이너에서 실제 Arti로 실행(x86_64는 에뮬레이션). systemd 유닛은 `systemd-analyze`로 검증했고 실제 호스트에서는 실행한 적 없음([linux-verification.md](../../linux-verification.md)) | deb, rpm, AppImage를 빌드함. 바이너리는 Xvfb에서 시작됨. **실제 데스크톱 세션은 없음** | **랩과 실제 VM 한 대**: nftables 킬 스위치, TUN, 라우트, DNS를 패킷 캡처 오라클이 있는 Docker 컨테이너에서 검증([system-mode-linux.md](../../system-mode-linux.md) 참고)했고, 설치된 전체 체인(helper, 게이트웨이, 엔진, 12개 레인, 실제 Tor, 강제 종료, 재부팅, 제거)을 Debian 12 arm64 VM 한 대에서 약 한 시간 동안 검증함. 장기 가동, 절전/재개, NetworkManager, 물리 NIC는 검증하지 않음 |
| Windows | 크로스 컴파일과 린트만 수행, **실행한 적 없음**([windows-build-notes.md](../../windows-build-notes.md)) | 여기서 빌드한 적 없음 | WFP 및 Wintun 백엔드는 컴파일, 픽스처 및 드라이런 테스트만 수행. **미검증**([system-mode-windows.md](../../system-mode-windows.md)) |

**기능별**

| 기능 | 상태 |
|---|---|
| 코어, 엔진 추상화, 프록시 리스너, 상태 점검, 메트릭, 스토리지 | 구현 및 테스트 완료 |
| Arti 백엔드 | macOS와 Linux 컨테이너에서 실환경 검증 |
| C Tor 백엔드 | Tor 0.4.9.17로 macOS에서 실환경 검증(1회 실행). whole-system 보호가 켜져 있으면 릴레이 목록이 불완전하여 **거부됨**([relay-allowlist.md](../../relay-allowlist.md)). Arti는 정확한 목록을 제공 |
| 고유 출구 풀, New IP, 자동 교체, 풀 내보내기 | 구현됨. 모의 테스트와 Arti 실환경 실행 |
| 용량 및 soak, 실제 Tor | 엔드포인트 10, 25, 50개, 12~15분 미니 soak. **24시간 실행 없음**([soak-results.md](../../soak-results.md)) |
| 데몬, IPC, CLI, 키체인, `daemon stop` | 구현됨. macOS와 Linux 컨테이너에서 테스트 |
| 로컬 GeoIP 데이터베이스 | 구현됨. Tor를 통한 다운로드, Country + ASN을 2026-12-03에 실환경 검증 |
| 통계(`cirquora stats`, Statistics 화면) | 구현됨. 데몬 및 UI 테스트. UI는 개발용 백엔드에서만 확인함([statistics.md](statistics.md)) |
| Whole-system mode: 오케스트레이션, lane, DNS, TCP 스택 | 구현됨. 모의 helper, 메모리 내 TUN, 모의 엔진으로 테스트. 모의 helper로 실제 Arti 실행 1회(lane 8개 중 8개, 스택을 거친 HTTP 200) |
| 권한 있는 helper `cirquora-netd`, `cirquora-restore` | Linux: 누출 랩과 실제 VM 한 대. macOS, Windows: 실제 시스템에서 **실행한 적 없음**. 릴리스용 helper 패키징은 완료되지 않음 |
| 데스크톱 UI와 Tauri 셸 | 화면 9개(Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings). 엄격한 CSP([csp.md](../../csp.md)). 크롬(chrome) 영역에 대한 접근성 점검([accessibility.md](../../accessibility.md)). 흐름은 컴포넌트 테스트로 검증했으며 모든 OS의 실제 창에서 구동하지는 않음 |
| 업데이터 | 코드와 테스트는 있음. 소유자가 서명 키와 첫 릴리스를 제공하기 전까지 **비활성**([updater.md](../../updater.md)) |
| 빌드 스크립트(`scripts/build.sh`) | macOS arm64는 처음부터 끝까지 실행. CLI와 데몬의 다른 다섯 대상용 크로스 빌드는 macOS에서 생성. `build.bat`은 Windows에서 실행한 적 없음 |
| 선택적 HTTP API(cargo 기능 `http-api`) | 부분 구현(status, proxies, groups, GeoIP, 통계, whole-system status). [docs/api.md](../../api.md) 참고 |
| Docker 이미지 | arm64와 amd64에서 빌드하고 시작함. `--read-only`에는 `--tmpfs /tmp`가 필요. 이를 통한 실제 Tor 트래픽은 시험하지 않음 |
| 번역(8개 언어) | 오류가 있을 수 있습니다. 영어 원문이 기준이며, 수정 제안을 환영합니다 |
| 릴리스, 서명된 설치 프로그램, 호스팅된 러너의 CI | 아직 없음 |

로드맵: [docs/roadmap.md](../../roadmap.md).

## 문서

전체 색인: [docs/README.md](index.md).

| 문서 | 내용 |
|---|---|
| [단계별 설치](INSTALL.md) | 초보자를 위한 운영체제별 다운로드 또는 빌드 방법 |
| [시작하기](getting-started.md) | 설치, 첫 풀, 첫 요청 |
| [사용자 가이드](user-guide.md) | 모든 화면(Home, Lanes, Statistics 등), 고유 IP와 교체, 지역 프로필, whole-system mode, 복구 |
| [Whole-system mode](system-mode.md) | 가이드, 보호 설명, 한계, 복구. [helper 설치](../../system-mode-install.md), [위협 모델](../../system-mode-threat-model.md), [아키텍처](../../system-mode-architecture.md) |
| [통계](statistics.md) | 기록하는 것, 절대 기록하지 않는 것, 트래픽이 귀속되는 방식 |
| [다른 소프트웨어와 함께 풀 사용하기](using-with-other-software.md) | curl, 브라우저, Python, Node, proxychains, Docker 앱 |
| [CLI 레퍼런스](cli.md) | 명령(`system`과 `stats` 포함), 플래그, 종료 코드 |
| [HTTP API](../../api.md) 및 [OpenAPI](../../openapi.yaml) | 선택적 로컬 API |
| [설정 레퍼런스](configuration.md) | 모든 설정(`system.*`와 `stats.*` 포함), 엔드포인트 및 그룹 필드, 환경 변수 |
| [문제 해결](troubleshooting.md) 및 [FAQ](faq.md) | 사용 중인 포트, 부트스트랩, EMFILE, 키체인, 트레이, helper 없음, 차단된 네트워크, 복구 |
| [아키텍처](architecture.md) | 구성 요소, 용어, 상태 머신 |
| [보안 모델](security.md) | 경계, 하드닝 체크리스트 |
| [개발 가이드](../../development.md) | 빌드, 테스트, 벤치마크, 실환경 테스트 스크립트. [building.md](../../building.md) |
| [릴리스 절차](../../release-process.md), [설치](installing.md) | 태깅, CI, 검증 매트릭스 |
| 근거: [soak](../../soak-results.md), [고유성](../../uniqueness.md), [성능](../../performance.md), [Arti](../../arti-backend-notes.md), [C Tor](../../ctor-backend-notes.md), [Linux](../../linux-verification.md), [macOS](../../macos-verification.md) | 측정된 사실과 한계 |
| [설계 노트](../../design-notes.md) | 무엇을 선택했고 왜 그랬는지 |
| [CONTRIBUTING](../../../CONTRIBUTING.md), [SECURITY](../../../SECURITY.md), [CODE_OF_CONDUCT](../../../CODE_OF_CONDUCT.md), [CHANGELOG](../../../CHANGELOG.md) | 프로젝트 정책 |

## 라이선스

[MIT](../../../LICENSE). Arti를 포함한 서드파티 라이브러리는 각자의 라이선스를 유지합니다. GeoLite 데이터는 MaxMind가 만든 것이며 MaxMind의 약관에 따라 런타임에 다운로드됩니다([design-notes.md](../../design-notes.md#geoip-database) 참고).

## 작성자

Maxim Belyakov · Telegram [@Namnes](https://t.me/Namnes) · 이메일: darkzeit00@gmail.com

서드파티 고지: MaxMind의 GeoLite 데이터, flag-icons(MIT)의 국기. [THIRD_PARTY_NOTICES.md](../../../apps/desktop/ui/THIRD_PARTY_NOTICES.md) 참고.
