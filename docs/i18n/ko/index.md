> 영어 원문을 번역한 문서입니다. 내용이 다를 경우 영어 버전이 우선합니다.

# Cirquora 문서

Cirquora는 서로 다른 출구 IP를 가진 로컬 Tor 프록시(SOCKS5 및 HTTP CONNECT) 풀, 원클릭 "New IP", 프록시 엔드포인트별 출구 국가 제어를 제공하며, 킬 스위치(kill switch)를 갖춘 실험적 whole-system mode(시스템 전체 모드)도 포함하는 크로스 플랫폼 오케스트레이터입니다. 프리알파 단계이며 프록시 풀은 macOS(그리고 헤드리스 방식으로 Linux 컨테이너)에서 검증되었고, whole-system mode는 실험적이며 Linux 컨테이너 랩에서만 검증되었습니다. 개요, 아키텍처 다이어그램, 솔직한 한계는 [프로젝트 README](README.md)에서 시작하십시오.

> 참고: 영어 원문의 `docs/README.md`(이 문서)는 번역본에서 프로젝트 README와 파일 이름이 겹치므로 `index.md`로 저장했습니다.

## 읽는 순서

| 하고 싶은 일 | 읽을 문서 |
|---|---|
| 처음으로 빌드하고 실행하기 | [시작하기](getting-started.md) |
| 모든 화면(Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings), 고유 IP, 교체, 지역 프로필 알아보기 | [사용자 가이드](user-guide.md) |
| 컴퓨터 전체를 Tor로 보내기(실험적), 보호 방식 이해하기, 네트워크 복구하기 | [Whole-system mode](system-mode.md), [helper 설치](../../system-mode-install.md), [데스크톱 앱](../../system-mode-desktop.md) |
| Cirquora가 사용 내역에 대해 무엇을 기록하는지(그리고 절대 기록하지 않는 것) 확인하기 | [통계](statistics.md) |
| 풀을 curl, 브라우저, Python, Node, proxychains, Docker 앱에 연결하기 | [다른 소프트웨어와 함께 풀 사용하기](using-with-other-software.md) |
| 스크립트로 제어하기 | [CLI 레퍼런스](cli.md), [HTTP API](../../api.md), [OpenAPI](../../openapi.yaml) |
| 설정이나 프로필 필드 찾아보기 | [설정 레퍼런스](configuration.md) |
| 문제 해결하기 | [문제 해결](troubleshooting.md) |
| 빠른 답변 얻기(고유성, 한계, 백엔드, 개인정보, 업데이트, whole-system mode) | [FAQ](faq.md) |
| 동작 방식 이해하기 | [아키텍처](architecture.md), [시스템 모드 아키텍처](../../system-mode-architecture.md), [design-notes.md](../../design-notes.md) |
| 보안 평가하기 | [보안 모델](security.md), [시스템 모드 위협 모델](../../system-mode-threat-model.md), [SECURITY.md](../../../SECURITY.md) |
| 기여하기 | [개발 가이드](../../development.md), [빌드](../../building.md), [크로스 컴파일](../../cross-compilation.md), [퍼징](../../fuzzing.md), [CONTRIBUTING](../../../CONTRIBUTING.md) |
| 릴리스 배포하기 | [릴리스 절차](../../release-process.md), [설치 및 검증 매트릭스](installing.md), [CI](../../ci.md), [업데이터](../../updater.md), [Windows 빌드 노트](../../windows-build-notes.md) |
| 완료된 것과 남은 것 확인하기 | [로드맵](../../roadmap.md) |

## Whole-system mode(실험적)

| 문서 | 내용 |
|---|---|
| [system-mode.md](system-mode.md) | 사용자 가이드: 동작 방식, 활성화, 보호, lane, 설정, 한계, 복구. 무엇이 검증되었고 무엇이 아닌지부터 시작합니다 |
| [system-mode-install.md](../../system-mode-install.md) | OS별 helper 설치, 권한, 부팅 시 재무장, 비상 도구 `cirquora-restore` |
| [system-mode-desktop.md](../../system-mode-desktop.md) | Home 화면, 트레이, 알림, 종료 규칙, helper 패키징 |
| [system-mode-architecture.md](../../system-mode-architecture.md) | 오케스트레이터: 상태 머신, 연결 순서, 릴레이 허용 목록 루프, 드리프트 처리, 불변 조건 |
| [system-mode-threat-model.md](../../system-mode-threat-model.md) | 누출 목록, 불변 조건, 솔직한 한계 |
| [system-mode-linux.md](../../system-mode-linux.md) | Linux 백엔드와 Docker 누출 랩(실제 실행으로 검증된 유일한 플랫폼) |
| [system-mode-macos.md](../../system-mode-macos.md), [system-mode-windows.md](../../system-mode-windows.md) | macOS(pf, utun) 및 Windows(WFP, Wintun) 백엔드: 컴파일과 드라이런만 수행; 인수 체크리스트 |
| [relay-allowlist.md](../../relay-allowlist.md) | 엔진이 방화벽에 알려 주는 릴레이(Arti는 정확, C Tor는 부분적) |

## 레퍼런스와 근거

| 문서 | 내용 |
|---|---|
| [Arti 백엔드 노트](../../arti-backend-notes.md) | 기능, 한계, 실환경 테스트 결과, 고유 출구 풀 측정 |
| [C Tor 백엔드 노트](../../ctor-backend-notes.md) | 프로세스 모델, 엔드포인트별 출구 선택, 한계, 실환경 검증 |
| [Soak 결과](../../soak-results.md) | 실제 Tor 용량 증가 시험(엔드포인트 10, 25, 50개)과 12~15분 미니 soak; 발견된 버그. 24시간 결과는 없음 |
| [고유성](../../uniqueness.md) | "서로 다른 출구 IP"가 얼마나 유지되는지에 대한 모델과 측정 |
| [성능](../../performance.md) | 벤치마크 방법론과 모의 백엔드 결과(Tor 성능이 아님) |
| [통계](statistics.md) | 통계 기능 설명 |
| [Linux 검증](../../linux-verification.md) | x86_64(에뮬레이션) 빌드, 패키지, 깨끗한 컨테이너 설치, Docker 이미지, systemd |
| [macOS 검증](../../macos-verification.md) | DMG, 서명, 단일 인스턴스 |
| [Windows 빌드 노트](../../windows-build-notes.md) | Windows는 크로스 컴파일만 했으며 실행한 적이 없음 |
| [접근성](../../accessibility.md) | 데스크톱 UI의 WCAG 2.2 AA 점검과 미해결 문제 |
| [CSP](../../csp.md) | 데스크톱 UI의 Content Security Policy |
| [업데이터](../../updater.md) | 서명된 자동 업데이트 설계; 키가 설정되기 전까지 비활성 |
| [로드맵](../../roadmap.md) | 단계, 완료된 것, 남은 것 |
| [변경 로그](../../../CHANGELOG.md) | 변경 내역 |



## 용어

이 용어들은 Cirquora의 코드, UI, 문서에서 서로 바꿔 쓸 수 없습니다. **프록시 엔드포인트(proxy endpoint)**(로컬 리스너), **Tor 클라이언트(Tor client)**(공유 엔진 인스턴스), **회로(circuit)**(Tor 릴레이를 거치는 경로), **스트림(stream)**(프록시된 연결 하나), **출구 릴레이(exit relay)**(마지막 릴레이), **출구 IP(exit IP)**(목적지가 보는 주소이며 관측값). [architecture.md](architecture.md#용어)를 참고하십시오.

## 번역

영어가 원문입니다. 번역본은 `zh-CN`, `ru`, `es`, `pt-BR`, `fr`, `de`, `ja`, `ko`에 대해 `docs/i18n/<code>/` 아래에 이 구조를 그대로 따르며, 영어 텍스트보다 뒤처질 수 있고 차이가 있으면 영어가 우선합니다. `docs/assets/`의 스크린샷은 공유합니다.

## 규칙

- 측정된 사실에는 무엇을, 어디서, 어떻게 측정했는지 표시합니다. 테스트되지 않은 플랫폼은 그렇다고 명시합니다.
- 스크린샷은 캡션에 달리 명시하지 않는 한 UI의 개발용 백엔드에서 가져온 것이며 샘플 데이터를 보여 줍니다.
- Tor Project의 공식 제품이 아닙니다. "Tor"는 Tor Project, Inc.의 상표입니다.
