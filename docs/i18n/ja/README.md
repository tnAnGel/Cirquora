> 英語の原文からの翻訳です。相違がある場合は英語版が優先されます。

<div align="center">

<img src="../../assets/logo.svg" alt="Cirquora のロゴ" width="120" height="120">

# Cirquora

**出口IPがそれぞれ異なるローカル Tor プロキシのプール。ワンクリックの「New IP」と、プロキシエンドポイントごとの国指定に対応。あるいは、キルスイッチ付きでコンピューター全体を Tor 経由にできます（実験的）。**
デスクトップアプリとして、またはヘッドレスサービスとして 24 時間 365 日稼働させられます。

[![License: MIT](https://img.shields.io/badge/license-MIT-2ea44f.svg)](../../../LICENSE)
[![Rust](https://img.shields.io/badge/rust-stable%20%E2%89%A5%201.94-dea584.svg?logo=rust&logoColor=white)](../../building.md)
[![Tauri 2](https://img.shields.io/badge/desktop-Tauri%202-24c8db.svg?logo=tauri&logoColor=white)](../../../apps/desktop)
[![Status: pre-alpha](https://img.shields.io/badge/status-pre--alpha-orange.svg)](../../roadmap.md)
[![Verified on: macOS](https://img.shields.io/badge/proxy%20pool%20verified%20on-macOS%20(Apple%20Silicon)-lightgrey.svg?logo=apple&logoColor=white)](installing.md)
[![Whole-system mode: experimental](https://img.shields.io/badge/whole--system%20mode-experimental%2C%20Linux%20verified-orange.svg)](system-mode.md)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [Русский](../ru/README.md) · [Español](../es/README.md) · [Português (Brasil)](../pt-BR/README.md) · [Français](../fr/README.md) · [Deutsch](../de/README.md) · **日本語** · [한국어](../ko/README.md)

</div>

<p align="center">
  <img src="../../assets/screenshot-proxies.png" alt="インスペクターを開いた Cirquora の Proxies 画面" width="900"><br>
  <sub>インスペクターを表示した Proxies 画面。実際の Tor ネットワークではなく、<b>開発用バックエンド（サンプルデータ）</b>で動作する UI のスクリーンショットです。2026-12-04 に撮影。</sub>
</p>

> **ベータ版（最初の公開バージョン 0.9.8）です。** プロキシプールモードの動作確認が完全に済んでいるのは macOS（Apple Silicon）のみで、Linux ではコマンドラインのデーモンと CLI（arm64 と、エミュレーションの x86_64）を Debian 12 コンテナ内の実際の Tor で動かしただけです。**「システム全体」モードは実験的です。** その Linux バックエンドは Docker コンテナ内でパケットキャプチャ付きのリーク検証を通過しましたが（実際のデスクトップや実際の NIC では未実施）、**macOS と Windows のバックエンドは実際のシステムで一度も動かしておらず**、Windows ではここで何もテストしていません（クロスコンパイルのみ）。リリースファイルは、バージョンタグをプッシュするとリリースワークフローが作成します（最初は `0.9.8`、署名なしインストーラーのプレリリース。[クイックスタート](#クイックスタート)参照）。このリポジトリのリリースページにまだ何もない場合は、ソースからビルドしてください。インターフェースは今後変わる可能性があります。プラットフォーム別・機能別の詳細は[ステータス](#ステータスと検証)を参照してください。

> **Tor Project の公式製品ではありません。** Cirquora は独立したプロジェクトであり、Tor Project の提携、承認、後援を受けていません。「Tor」は Tor Project, Inc. の商標です。

## 概要

スクレイパー、テストハーネス、ブラウザー、ダウンロードマネージャー、ボット、QA スイートなど、プロキシを必要とするツールは数多くあります。Cirquora は、**ローカルの SOCKS5 / HTTP CONNECT プロキシエンドポイント（proxy endpoint）のプール**（`127.0.0.1:10801`、`127.0.0.1:10802`、...）を提供します。各エンドポイントは通信を Tor 経由で送り、互いに分離されているため、エンドポイントごとに異なるサーキット（circuit）を使います。さらに Cirquora は**各エンドポイントの出口IP（exit IP）を計測**し、2 つのエンドポイントが同じ出口IPになった場合は、プール内の出口IPが重複しなくなるまで一方をローテーションします。

できること:

- 任意のソフトウェアを任意のエンドポイントに向ける（`socks5h://127.0.0.1:10801`）。プール全体をワンクリックでリストとして書き出すこともできます。
- **New IP** を押して、1 つのエンドポイント、選択したエンドポイント、またはプール全体の出口IPを新しくする。残りのエンドポイントは現在の出口IPを維持します。
- エンドポイントを出口の国に固定する（許可リスト、除外リスト、strict またはベストエフォート）。
- デーモンとして無人運用し（systemd ユニット、macOS の LaunchAgent インストーラー、Docker イメージを用意。systemd ユニットは実際のホストでは実行していません）、CLI から操作する。もちろんデスクトップ UI も使えます。

Tor クライアント（Tor client）はすべてのエンドポイントで 1 つを共有します。1000 エンドポイントのプールは、1000 個のローカルリスナーであり、1000 個の Tor プロセスではありません。

**ホールシステムモード（実験的）。** 各プログラムをエンドポイントに向ける代わりに、**Home** 画面のボタン 1 つで、コンピューターのすべての TCP 通信を Tor 経由にし、DNS を Tor 経由で応答し、UDP と IPv6 をブロックします。さらに（既定でオンの**IP 露出保護（IP-exposure protection）**により）直接接続にフォールバックするくらいなら、ネットワークを遮断します。権限を持つ小さなヘルパー（helper、`cirquora-netd`）が必要で、8〜22 個の Tor アイデンティティ（レーン、lane）を並列で動かします。使う前に [docs/system-mode.md](system-mode.md) とその[制限](system-mode.md#制限何を保護しないか)を必ずお読みください。macOS と Windows では**未検証**です。
## 機能

| | |
|---|---|
| **一意な出口のプール** | エンドポイントごとの出口IP計測、重複検出（`dup` バッジ、`UNIQUE` 列）、衝突した 2 つのうち新しい方の自動ローテーション。ベストエフォートです。[一意性の仕組みとその限界](#一意性の仕組みとその限界)を参照。 |
| **New IP** | エンドポイント単位、選択、グループ、プール全体に対して、UI、CLI（`cirquora rotate`）から実行できます。任意の HTTP API からはエンドポイントを 1 つずつ実行できます。他のエンドポイントのサーキットは維持されます。 |
| **自動・固定ローテーション** | N 秒ごと（最小 30 秒）の New IP、または IP をできるだけ長く維持する「sticky」（sticky のエンドポイントは一意性のためのローテーションの対象外にもなります）。 |
| **エンドポイントごとの出口の国** | 許可リストと除外リスト、条件を緩めずフェイルクローズする strict モード。保存可能なジオプロファイル、グループの既定値とエンドポイントごとの上書き。 |
| **2 つの Tor バックエンド** | Arti（純 Rust、既定）と C Tor バイナリを、単一の `TorEngine` インターフェースの背後で利用。[比較](#arti-と-c-tor)を参照。 |
| **SOCKS5 と HTTP CONNECT** | 既定ではループバックのみ。DNS は出口リレー（exit relay）で解決されます。直接接続への暗黙のフォールバックはありません。ループバックとプライベートの宛先アドレスは拒否されます。 |
| **ヘルスと復旧** | 9 状態のヘルスステートマシン、能動的な出口プローブ、サーキットブレーカー付きの上限あるバックオフ。**自動復旧**（デフォルトで有効、プロキシまたはグループ単位）は、失敗したエンドポイントをゆっくりとした、決して諦めない間隔で再起動し、ご自身で停止したものは再起動しません。1 つのエンドポイントが失敗しても他には影響しません。 |
| **デスクトップ、デーモン、CLI** | Tauri 2 + React の UI（ダーク、ライト、またはシステムのテーマ。英語とロシア語。国旗表示）、ヘッドレスの `cirquora-daemon`、`--json` 付きでスクリプト化できる `cirquora` CLI。 |
| **ローカル GeoIP** | 出口の国とネットワーク（ASN）を GeoLite データを使ってお使いのコンピューター上で解決します（都市はオプトインのスイッチで、約 50 MB）。初回起動時に Tor 経由でダウンロードされ、自動的に更新されます。検索サービスには何も送信されません。[design-notes.md](../../design-notes.md#geoip-database) を参照。 |
| **他のソフトウェア向けの書き出し** | `socks5://127.0.0.1:PORT` または `host:port` 形式の行。UI は curl、Firefox、Chrome、Python、Node、proxychains 向けのスニペットをそのままコピーでき、Docker のレシピは[ガイド](using-with-other-software.md)にあります。 |
| **ホールシステムモード**（実験的） | **Home** の「Connect」ボタン 1 つで、コンピューターのすべての TCP を Tor 経由にし、DNS を Tor 経由で応答し、UDP と IPv6 をブロックします。LAN の除外も任意で設定できます。独自の TUN デバイスとユーザー空間 TCP スタックを使い、アプリごとの設定は不要です。[ガイド](system-mode.md)。 |
| **レーン（Lanes）** | 独自のサーキットを持つ 8〜22 個の永続的な Tor アイデンティティ。新しい接続はレーンに分散され（sticky またはラウンドロビン）、停止したレーンは置き換えられ、重複した出口IPにはフラグが付きます。**Lanes** 画面と `cirquora system lanes`。 |
| **IP 露出保護** | OS のファイアウォール内のキルスイッチ（kill switch）で、ホールシステムモードでは既定でオンです。Tor が使えない場合、ネットワークは漏洩せず遮断されます。状態は実際のルールから読み戻されます。オフにするには明示的な確認が必要です。`cirquora system restore` は、デーモンがなくてもネットワークを元に戻します。 |
| **Statistics** | 見つかって使われた出口IP、1 時間あたりのトラフィック、エンドポイントと出口ごとの内訳、アイデンティティの変更、プローブ結果の、ローカルで計測された記録です。SVG のチャートライブラリ（エリア、棒、ドーナツ、ヒートマップ、ヒストグラム）と JSON/CSV の書き出しを備えます。宛先やクライアントは記録しません。[詳細](statistics.md)。 |
| **既定で安全** | 所有者のみがアクセスできるローカル制御ソケット、ループバック限定のリスナー、OS キーチェーンに保存される認証情報（ヘッドレスのホストでは環境変数）、テレメトリなし。[セキュリティモデル](#セキュリティモデル)を参照。 |

## スクリーンショット

<table>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-home.png" alt="ホールシステムが接続された Home 画面"></td>
    <td width="50%"><img src="../../assets/screenshot-lanes.png" alt="Lanes 画面"></td>
  </tr>
  <tr>
    <td align="center"><sub>Home: ボタン 1 つ、モードの選択、IP 露出保護</sub></td>
    <td align="center"><sub>Lanes: ホールシステムモードの Tor アイデンティティ</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-stats.png" alt="Statistics 画面"></td>
    <td width="50%"><img src="../../assets/screenshot-overview.png" alt="Overview 画面"></td>
  </tr>
  <tr>
    <td align="center"><sub>Statistics（サンプルデータはアプリ内で「Demo data」と表示されます）</sub></td>
    <td align="center"><sub>Overview</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-settings.png" alt="Settings 画面"></td>
    <td></td>
  </tr>
  <tr>
    <td align="center"><sub>Settings</sub></td>
    <td></td>
  </tr>
</table>

<sub>ダークテーマ。2026-12-04 に、UI の<b>開発用バックエンド（シミュレートされたデータとシミュレートされたヘルパー）</b>で撮影しました。タイトルバーには「Dev backend」と表示されます。表示されている IP アドレス、レーン、数値はサンプルデータであり、実際の Tor ネットワークでも実際のネットワーク変更でもありません。実際の Tor を使った実行結果は、以下のコマンドライン出力にあります。</sub>

## アーキテクチャ

<p align="center">
  <img src="../../assets/architecture.svg" alt="Cirquora のアーキテクチャ：ソフトウェアはローカルのプロキシエンドポイントに接続し、エンドポイントは共有の TorEngine（Arti または C Tor）を通じてストリームを開き、Tor ネットワークから宛先サイトへ到達します。Manager がエンドポイントとエンジンを制御し、デスクトップアプリ、CLI、HTTP API は IPC で Manager を制御します" width="100%">
</p>

Tor クライアントは 1 つ、エンドポイントは多数、分離キー（isolation key）はエンドポイントごとに 1 つです。詳細は[アーキテクチャ](architecture.md)を参照してください。

**ホールシステムモード**は、同じエンジンに 2 つ目のフロントエンドを追加します。OS の通信は TUN デバイスに入り、ユーザー空間 TCP スタックがそれをストリームに変換し、ストリームは共有エンジン上の 8〜22 個のレーンに分散されます。権限を持つヘルパー `cirquora-netd`（別プロセス）が、ファイアウォールのキルスイッチ、TUN デバイス、ルート、DNS 設定をインストールします。デーモン自体は管理者権限を必要としません。

<p align="center">
  <img src="../../assets/system-mode-path.svg" alt="ホールシステムモード：すべてのアプリケーションが TUN デバイスに入り、Cirquora デーモン内のユーザー空間 TCP スタックが、共有 TorEngine 上のレーンにストリームを分散して Tor ネットワークへ送ります。権限を持つヘルパー cirquora-netd が TUN デバイスを作成してファイアウォールのキルスイッチをインストールし、cirquora-restore はデーモンなしですべてを削除します" width="100%">
</p>

設計: [docs/system-mode-architecture.md](../../system-mode-architecture.md)、[design-notes.md](../../design-notes.md#whole-system-mode)、脅威モデル [docs/system-mode-threat-model.md](../../system-mode-threat-model.md)。

## 一意性の仕組みとその限界

Tor は帯域幅で重み付けして出口リレーを選び、2 つのサーキットが異なる出口を得ることを**保証しません**。プールが大きくなる（誕生日効果）場合や、国のポリシーで使える出口が少なくなる場合は、衝突が起こりやすくなります。そのため Cirquora は一意性を前提とせず、計測して強制します。

1. エンドポイントが ready になった後、Cirquora はそのエンドポイント自身の分離キーを使って小さな平文 HTTP リクエストを送り、観測された**出口IP**を記録します。
2. *サービス提供中（serving）*のエンドポイントについて、`出口IP -> エンドポイント` のレジストリを保持します。新しい出口IPがすでに使われている場合、新しい方のエンドポイントに**新しい分離キー**（新しいサーキット。他のエンドポイントには影響なし）が割り当てられ、再度プローブされます。最大 8 回まで試行します。
3. 一意な出口IPを得られない場合（たとえば、プールが国ポリシーで利用可能な出口の数より大きい場合）、エンドポイントは稼働を続けますが、明示的なメッセージとともに **degraded** としてマークされます。一意であるかのように装うことはありません。
4. ステータスの `exit_unique` は常に**計測された**状態（unique、duplicate、unknown のいずれか）です。

これがどこまで成り立つかは、プールの大きさと国ポリシーに左右されます。出口リレーの少ない国に対する strict なポリシーでは、大きなプールに異なる IP を与えることはできません。想定される衝突率、国ごとの上限、実機での確認は [docs/uniqueness.md](../../uniqueness.md) にあります。

これが提供**しない**もの:

- 保証はありません。一意性はベストエフォートであり、失敗したり一時的に崩れたりすることがあります（たとえば Tor が期限切れのサーキットを自動的に置き換えたとき）。
- エンドポイントをローテーションしても既存の接続は古いサーキットを使い続けます。新しいサーキットを使うのは新しい接続だけです。
- 異なる 2 つの IP が同じ運営者や同じ /16 ネットワークに属することがあります。「異なる IP」は「異なる運営者」ではありません。
- デーモンが報告する IP は、プローブが観測したものです。プローブは平文の HTTP リクエストなので、それを運ぶ出口リレーが偽の IP を報告する可能性があります。実際の実行では、エンドポイント経由の `curl` リクエストが、直前のプローブ結果とは異なる IP から出ていくことがありました（プローブとリクエストの間にサーキットが置き換わったと考えられます）。以下のキャプチャを参照してください。HTTP CONNECT エンドポイントでは一致しました。報告された出口は観測値として扱ってください。プールテストの計測結果は [docs/arti-backend-notes.md](../../arti-backend-notes.md) にあります。
- 出口の国は GeoIP データ（ローカルの GeoLite データベース。ダウンロードされるまでは Tor 自身のテーブル）に由来し、誤っていることがあります。
- This product includes GeoLite Data created by MaxMind, available from <https://www.maxmind.com>. データベースは実行時にダウンロードされ、このリポジトリには含まれません。

## クイックスタート

> **初めての方は [INSTALL.md](INSTALL.md) を読んでください。** macOS、Linux、Windows でのリリースのダウンロードまたはソースからのビルドを、動作確認まで含めて順を追って説明しています。以下のセクションは簡易版です。

**リリースパッケージ**（macOS、Linux、Windows 向けのデスクトップインストーラーと、CLI + デーモンのアーカイブ）は、バージョンタグ `0.9.8` 以降の各 GitHub プレリリースに添付されます。ファイル名、チェックサムの検証、署名のないビルドに対する Gatekeeper/SmartScreen の手順は [installing.md](installing.md) にあります。まだリリースがない場合は、ソースからビルドしてください。Rust stable（1.94 以上。ロックされた依存関係が必要とします）と、デスクトップアプリには Node.js 20.19+ または 22 LTS と [Tauri 2 の前提条件](https://v2.tauri.app/start/prerequisites/)が必要です。詳細は [getting-started.md](getting-started.md) と [docs/building.md](../../building.md) を参照してください。

### デスクトップアプリ

```sh
git clone https://github.com/tnAnGel/Cirquora.git && cd Cirquora
cd apps/desktop/ui && npm ci && cd ../src-tauri
cargo install tauri-cli --version "^2" --locked
cargo tauri dev                      # or: cargo tauri build
```

**Proxies -> New proxy** でプロキシを作成し、エンジンを起動（**Overview**）してから、プロキシを起動し、そのエンドポイントをコピーします。または、**Home** で *Proxy pool* を選択して **Connect** を押します。開発用バックエンド（`apps/desktop/ui` で `npm run dev`）では、UI はサンプルデータのみを表示し、ホールシステムモードはシミュレートされます（「Dev backend」と表示）。

### ホールシステムモード（実験的）

権限を持つヘルパーを一度インストールします（アプリは最初の Connect で案内します。コマンドラインでの手順は [docs/system-mode-install.md](../../system-mode-install.md) にあります）。その後、**Home** で *Whole system* を選択して **Connect** を押すか、次を実行します。

```sh
cirquora system connect            # 12 lanes (the saved count), IP exposure protection ON
cirquora system status
cirquora system disconnect         # or, if anything is stuck:
cirquora system restore            # removes every rule, route, TUN device and DNS override; works without the daemon
```

まず [docs/system-mode.md](system-mode.md) をお読みください。Linux バックエンドは Docker のリークラボと、systemd と実際の Tor を備えた実機の Debian 12（arm64）VM 1 台で検証されています（[linux-verification.md](../../linux-verification.md)）。**macOS と Windows にはまだ頼らないでください**（実際のシステムで一度も実行されていません）。パッケージ化されたリリースはなく、`scripts/build.sh` でビルドしたデスクトップバンドルにはヘルパーのバイナリが含まれ、**Install background service** ボタンでそれらをインストールします（[docs/system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources)）。

### ビルドスクリプト

`scripts/build.sh`（macOS、Linux）と `scripts\build.bat`（Windows）は、UI、デスクトップアプリ、デーモン、CLI を 1 つ以上のプラットフォーム向けにビルドし、成果物と `SHA256SUMS` を `dist/<version>/<os>-<arch>/` に書き出します。

```sh
scripts/build.sh                      # on a terminal: interactive menu; otherwise the host platform
scripts/build.sh --list               # which platforms this host builds natively or by cross-compiling
scripts/build.sh linux-x86_64 --component daemon,cli
scripts/build.sh check                # fmt, clippy, tests, UI lint/typecheck/tests
```

デスクトップインストーラーは、それぞれの OS 上でのネイティブビルドしかできません。他のプラットフォームでは、クロスコンパイルでコマンドラインのバイナリを得ます（macOS では、Linux と Windows 向けに zigbuild / xwin のインストールが必要です）。CLI とデーモンの、他の 5 ターゲット向けクロスビルドは macOS から生成され、2 つの Linux 向けはコンテナーで実行されました。Windows と macOS x86_64 向けは一度も実行されていません。エンドツーエンドで実行したのは macOS arm64 のビルドだけです。詳細は [docs/building.md](../../building.md) と [docs/cross-compilation.md](../../cross-compilation.md) を参照してください。デスクトップバンドルでは、このスクリプトが `scripts/system/stage-helper-bins.sh` でヘルパーのバイナリ（`cirquora-netd`、`cirquora-restore`、`cirquora-gateway`、`cirquora-daemon`）を配置します（[docs/system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources) を参照）。

### デーモンと CLI

```sh
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon &                 # runs in the foreground; use systemd or Docker for a service
target/release/cirquora status
```

### Docker (ヘッドレスデーモン)

```sh
docker build -t cirquora-daemon .
docker run -d --name cirquora --read-only --tmpfs /tmp --cap-drop ALL \
  --tmpfs /run/cirquora:uid=10001,gid=10001,mode=0700 \
  -v cirquora-data:/var/lib/cirquora cirquora-daemon
docker exec cirquora cirquora --socket /run/cirquora/cirquora.sock status
```

2026-12-03 に確認しました（arm64、OrbStack）。イメージはビルドでき、デーモンが起動して Arti エンジンのブートストラップが始まります。`--tmpfs /tmp` がないと、`--read-only` のコンテナーはソケットをバインドできません。コンテナー経由のエンドポイント通信は、linux/amd64 と同様にテストしていません。エンドポイントはコンテナーの**内側**のループバックで待ち受けます。ホストから到達するには、認証付きの明示的な外部アクセスのオプトインが必要です（[getting-started.md](getting-started.md#docker) と [design-notes.md](../../design-notes.md#security-boundaries) を参照）。

## CLI の実行例

**実際の Tor ネットワーク**上の 3 エンドポイントのプール（Arti バックエンド、macOS Apple Silicon、2026-12-03 の 1 回の実行、リリースビルド、新規の一時データディレクトリ。キャプチャにはポート 45801-45803 を使用）。出力は原文のままですが、表示している `list` の出力は `start` の約 25 秒後に取得したものです。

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

最初の `curl` の行に注目してください。同じエンドポイントなのに、出口IP（`171.25.193.132`）は、上で述べたとおり、プローブの `192.42.116.19` とは異なっています。HTTP CONNECT エンドポイント（`pool-3`）はプローブと一致しました。`start` の直後は、`list` はエンドポイントを出口なしの `ready` と表示し、最初の出口プローブの後に `healthy` になります。レイテンシ列は Tor を経由した出口プローブの往復時間であり、速度テストではありません。

ホールシステムモードについて、2026-12-04 に**公開 Tor ネットワーク上の実際の Arti エンジン**で 1 回実行した結果です。ただしヘルパーは**モック**（このマシンのファイアウォール、ルート、DNS は一切変更されません）で、TUN デバイスはメモリ内でした（[docs/system-mode.md](system-mode.md#ステータス何が検証済みで何が未検証か)）。示しているのはレーンと出口であり、保護されたマシンではありません。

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

上で使ったプールファイル（`pool.json`）はプロファイルです（ポートは空いているものを使っただけです）。CLI の全体は [docs/cli.md](cli.md) にあります。

```json
{"schema_version":1,"proxies":[
 {"id":"p1","name":"pool-1","listen_ip":"127.0.0.1","listen_port":45801,"protocol":"socks5"},
 {"id":"p2","name":"pool-2","listen_ip":"127.0.0.1","listen_port":45802,"protocol":"socks5"},
 {"id":"p3","name":"pool-3","listen_ip":"127.0.0.1","listen_port":45803,"protocol":"http_connect"}]}
```

## Arti と C Tor

どちらのバックエンドも同じ `TorEngine` 契約の背後にあり、同じマネージャーから使われます。**Settings -> Tor Engine** または `cirquora config set engine arti|c_tor` で選択します。

| | **Arti**（既定） | **C Tor** |
|---|---|---|
| 実装 | Rust ライブラリ（プロセス内） | 公式の `tor` バイナリ。起動し、コントロールポート経由で制御（エンジン全体で 1 プロセス） |
| インストール | 追加不要（ビルドには Rust 1.94+ が必要） | `tor` >= 0.4.7 が必要（PATH、または `CIRQUORA_TOR_BIN`）。0.4.9.17 でのみ実機検証済み |
| エンドポイントごとの出口の国 | ストリームごとに 1 か国。複数の許可国は 1 か国を選んで擬似的に実現し、除外リストも擬似的に実現 | 許可リストと除外リストをネイティブに対応。strict モードは実際の出口の国に対して検証され、違反は遮断 |
| エンドポイントごとの新しい ID | 新しい分離トークン | 新しい SOCKS ID と、コントローラーが構築するサーキット |
| 多数のエンドポイントでの起動コスト | 低い | 新しい ID ごとのサーキット構築がエンジン単位で直列化される |
| ブリッジ、プラガブルトランスポート、onion サービス | このビルドでは無効 | Tor では可能だが、Cirquora には**組み込まれていない** |
| 成熟度 | Arti は 0.x で、API は毎月変わる | 成熟した Tor だが、コントロール連携はここでは新しい |
| 検証状況 | macOS での実機実行（20 本のプール、strict DE、ローテーション） | macOS での実機実行 1 回（出口 52 か国、strict DE、rotate）とオフラインテスト |

詳細と制限は [docs/arti-backend-notes.md](../../arti-backend-notes.md) と [docs/ctor-backend-notes.md](../../ctor-backend-notes.md) を参照してください。

## 計測値

計測した内容と方法は次のとおりです。

- **Cirquora 自身のオーバーヘッド**（モックバックエンド、ローカルのエコーサーバー、Apple M3 Max、サイズごとに 5 回実行）: 1000 エンドポイントは約 27 ms で起動し、アイドル時は約 48 MiB の RSS と 1015 個のファイルディスクリプターで、シャットダウン後にディスクリプターやタスクのリークはありませんでした。これらの数値は Tor の速度については**何も**示しません。方法、表、注意点は [docs/performance.md](../../performance.md) にあります。
- **実際の Tor、Arti、20 本のプール**（1 回の実行、macOS）: 73 秒後に 20 本すべてのエンドポイントが異なる出口IPを持ちました（14 秒後で 19 本）。1 つのエンドポイントの「New IP」は 1.9 秒で完了し、30 秒の自動ローテーションでは毎サイクル IP が変わりました。strict `DE` の 10 本のエンドポイントは 65 秒後に 10 個の一意な IP に収束しました。10 本のエンドポイントが 240 秒間のキープアライブ通信を、リセット 0 回で維持しました。出典と注意点は [docs/arti-backend-notes.md](../../arti-backend-notes.md) にあります。
- **容量の段階的増加とミニソーク、実際の Arti**（1 台のマシン、12〜15 分。24 時間の結果では**ありません**）: 10 本と 25 本のエンドポイントは、すべて 12〜18 秒で異なる出口を持つ healthy になりました。50 本では 1 本が出口のタイムアウトで失敗し、プールが 50 本中 49 本の異なる出口に達するまで約 10 分かかりました。軽いリクエストの約 96〜100 % が成功しました。24 時間の実行は行っていません。結果と注意点は [docs/soak-results.md](../../soak-results.md) にあります。
- **強制しない場合に想定される出口の重複**（実際のコンセンサスから作ったモデル）: 25 本のプールで少なくとも 1 つ重複する確率は約 52 %、50 本では 94 % です。表、国ごとの上限、実機での確認は [docs/uniqueness.md](../../uniqueness.md) にあります。
- 公開ネットワークでの 1 回の実行から得た数値は、コンセンサスによって変動します。保証ではありません。

## セキュリティモデル

- **既定ではローカル限定。** リスナーは `127.0.0.1` にバインドします。ループバック以外へのバインドには、エンドポイントごとの明示的なオプトイン**と**ユーザー名・パスワードが必要です。
- **フェイルクローズ。** Tor の準備ができていない場合や、strict な国ポリシーを満たせない場合は、接続が失敗します。直接接続へのフォールバックはありません。ホスト名は出口リレーで解決され、ローカルでは解決されません。
- **ホールシステムモード**では、ファイアウォール、ルート、TUN、DNS を変更できる唯一のプロセスとして、権限を持つヘルパー（`cirquora-netd`）が加わります。ヘルパーは所有者のみのローカルソケット経由で到達され、すべてのプランを検証し、「まずブロックし、その後トンネルする」という順序を破るリクエストを拒否します。キルスイッチはカーネル内にあり、アプリ、デーモン、ヘルパーのクラッシュ後も維持されます。正直な限界とリークの一覧は [system-mode-threat-model.md](../../system-mode-threat-model.md) にあります。
- **ローカル制御**は、所有者のみの権限を持つ Unix ソケット（Windows では ACL を制限した名前付きパイプ。コンパイルのみで Windows では実行していません）で行います。任意の HTTP API は cargo フィーチャー `http-api` の背後にあり（既定のビルドには含まれません）、実行時も既定で無効で、ループバック限定かつベアラートークンで保護されます。[docs/api.md](../../api.md) を参照してください。
- **シークレット**（リスナーのパスワード）は OS のキーチェーンに保存されます。ヘッドレスのホストでは `CIRQUORA_SECRET_<REF>` 環境変数に置きます。エクスポート、ログ、診断情報には含まれません。**テレメトリはありません。** Cirquora が自分から行うリクエストは、GeoIP データベースのダウンロード（既定では Tor 経由）と、デスクトップアプリの更新確認だけです。更新確認は、署名鍵を設定するまでは無効です（リクエストは行われません。[docs/updater.md](../../updater.md)）。デスクトップ UI は厳格な Content Security Policy の下で動作します（[docs/csp.md](../../csp.md)）。Statistics はお使いのコンピューターに残り、宛先やクライアントを記録することはありません（[docs/statistics.md](statistics.md)）。
- CI ワークフローは `cargo deny`、`cargo audit`、`npm audit`（ナイトリー）を実行しますが、**どのワークフローも GitHub 上でまだ実行されていません**（[docs/ci.md](../../ci.md)）。脆弱性は [SECURITY.md](../../../SECURITY.md) に報告してください。

**Cirquora がしないこと:**

- **プロキシプールモード**では VPN ではありません。エンドポイントに向けたソフトウェアだけが Tor 経由になり、それ以外は通常の接続を使い、キルスイッチはありません。**ホールシステムモード**はこれを変えますが、実験的で、Linux のコンテナーラボと Debian 12 VM 1 台でのみ検証されており、**Tor Browser ではありません**。UDP（QUIC、VoIP）は動作せず、IPv6 はブロックされ、アプリケーションはフィンガープリントを保持し、IP が何であれアカウントはあなたを特定します。[制限](system-mode.md#制限何を保護しないか)を参照してください。
- Tor Browser ではなく、ブラウザーフィンガープリントへの耐性は提供しません。
- 一意または安定した出口IPは保証しません。
- 暗号化されていない通信を、それを運ぶ出口リレーから守ることはなく、Tor を使っていることを ISP から隠すこともありません（Cirquora にブリッジやプラガブルトランスポートはありません）。出口IPプローブの認証も行いません（上記参照）。
- プロキシプールモードでは、プロキシ設定を無視するアプリケーションからの漏洩は防げません。それに対する答えが、保護をオンにしたホールシステムモードです（上記の制限の範囲内で）。

完全なモデルは [docs/security.md](security.md) を参照してください。

## 責任ある利用

Tor はボランティアが運営する共有の公共リソースです。[Tor Project のガイドライン](https://community.torproject.org/)に沿って Cirquora を使ってください。第三者のサービスを悪用しない、サイトに過剰な負荷をかけない、IP アドレスを収集・スキャンしない、接続先サービスの利用規約を尊重する、といったことです。多数のサーキットを持つプールは、ネットワークへの負荷を何倍にもします。作業に必要な最小限の規模にとどめてください。Cirquora は、サービス側があなたに課した制限を回避するためのツールではなく、その利用に対する責任は利用者にあります。

## ステータスと検証

「検証済み」とは、ここで実行され、その行にリンクされたページに方法が書かれていることを意味します。それ以外は、コンパイルでき、テストで網羅されているコード、または推論のみのものです。リリース、署名、CI での実行はまだ何もありません。

**プラットフォーム別**

| プラットフォーム | プロキシプール、デーモン、CLI | デスクトップアプリ | ホールシステムモード |
|---|---|---|---|
| macOS（Apple Silicon） | **検証済み**（実際の Tor、両エンジン） | DMG をビルドし、起動し、正常終了。アドホック署名（[macos-verification.md](../../macos-verification.md)） | バックエンドはコンパイル、ドライランとユニットテストのみ。ヘルパーは実際のシステムにインストールも実行もされていません。**未検証**（[system-mode-macos.md](../../system-mode-macos.md)） |
| Linux arm64 / x86_64 | デーモンと CLI を Debian 12 コンテナーで実際の Arti により実行（x86_64 はエミュレーション）。systemd ユニットは `systemd-analyze` で検証し、実際のホストでは未実行（[linux-verification.md](../../linux-verification.md)） | deb、rpm、AppImage をビルド。バイナリは Xvfb 下で起動。**実際のデスクトップセッションはなし** | **ラボと実機 VM 1 台**: nftables のキルスイッチ、TUN、ルート、DNS を、パケットキャプチャのオラクル付きの Docker コンテナーで検証（[system-mode-linux.md](../../system-mode-linux.md) を参照）。さらに、インストール済みの全チェーン（ヘルパー、ゲートウェイ、エンジン、12 レーン、実際の Tor、強制終了、再起動、アンインストール）を Debian 12 arm64 VM 1 台で約 1 時間検証。長時間の連続稼働、スリープ/復帰、NetworkManager、物理 NIC は未検証 |
| Windows | クロスコンパイルと lint のみ、**一度も実行していません**（[windows-build-notes.md](../../windows-build-notes.md)） | ここではビルドしていません | WFP と Wintun のバックエンドはコンパイルのみ、フィクスチャとドライランのテストのみ。**未検証**（[system-mode-windows.md](../../system-mode-windows.md)） |

**機能別**

| 機能 | ステータス |
|---|---|
| コア、エンジン抽象化、プロキシリスナー、ヘルス、メトリクス、ストレージ | 実装済み・テスト済み |
| Arti バックエンド | macOS と Linux コンテナーで実機検証済み |
| C Tor バックエンド | macOS で Tor 0.4.9.17 により実機検証済み（1 回の実行）。ホールシステムの保護をオンにした状態では、リレーリストが不完全なため**拒否されます**（[relay-allowlist.md](../../relay-allowlist.md)）。Arti は正確なリストを与えます |
| 一意な出口のプール、New IP、自動ローテーション、プールの書き出し | 実装済み。モックテストと Arti での実機実行 |
| 容量とソーク、実際の Tor | 10、25、50 本のエンドポイント、12〜15 分のミニソーク。**24 時間の実行なし**（[soak-results.md](../../soak-results.md)） |
| デーモン、IPC、CLI、キーチェーン、`daemon stop` | 実装済み。macOS と Linux コンテナーでテスト済み |
| ローカル GeoIP データベース | 実装済み。Tor 経由のダウンロード、Country + ASN を 2026-12-03 に実機検証 |
| Statistics（`cirquora stats`、Statistics 画面） | 実装済み。デーモンと UI のテスト。UI は開発用バックエンドでのみ確認（[statistics.md](statistics.md)） |
| ホールシステムモード: オーケストレーション、レーン、DNS、TCP スタック | 実装済み。モックのヘルパー、メモリ内の TUN、モックのエンジンでテスト。モックのヘルパーで実際の Arti を 1 回実行（8 本中 8 本のレーン、スタックを通した HTTP 200） |
| 権限を持つヘルパー `cirquora-netd`、`cirquora-restore` | Linux: リークラボと実機 VM 1 台。macOS、Windows: 実際のシステムでは**一度も実行していません**。リリース向けのヘルパーのパッケージ化は未完了 |
| デスクトップ UI と Tauri シェル | 9 画面（Home、Lanes、Overview、Proxies、Groups、Locations、Statistics、Activity、Settings）。厳格な CSP（[csp.md](../../csp.md)）。クローム部分のアクセシビリティチェック（[accessibility.md](../../accessibility.md)）。フローはコンポーネントテストで網羅し、すべての OS の実際のウィンドウで操作したわけではありません |
| アップデーター | コードとテストはあります。所有者が署名鍵と最初のリリースを用意するまで**無効**（[updater.md](../../updater.md)） |
| ビルドスクリプト（`scripts/build.sh`） | macOS arm64 でエンドツーエンド。CLI とデーモンの、他の 5 ターゲット向けクロスビルドを macOS から生成。`build.bat` は Windows で未実行 |
| 任意の HTTP API（cargo フィーチャー `http-api`） | 一部対応（status、proxies、groups、GeoIP、statistics、ホールシステムのステータス）。[docs/api.md](../../api.md) を参照 |
| Docker イメージ | arm64 と amd64 でビルドし起動。`--read-only` には `--tmpfs /tmp` が必要。実際の Tor の通信は未テスト |
| 翻訳（8 言語） | 誤りを含む場合があります。英語版が正です。修正のご提案を歓迎します |
| リリース、署名済みインストーラー、ホスト型ランナーでの CI | まだなし |

ロードマップ: [docs/roadmap.md](../../roadmap.md)。

## ドキュメント

全体の索引: [index.md](index.md)。

| ドキュメント | 内容 |
|---|---|
| [ステップごとのインストール](INSTALL.md) | 初心者向けに、OS ごとのダウンロードまたはビルドの手順 |
| [はじめに](getting-started.md) | インストール、最初のプール、最初のリクエスト |
| [ユーザーガイド](user-guide.md) | 各画面（Home、Lanes、Statistics など）、一意な IP とローテーション、ジオプロファイル、ホールシステムモード、リストア |
| [ホールシステムモード](system-mode.md) | ガイド、保護の説明、制限、復旧。[ヘルパーのインストール](../../system-mode-install.md)、[脅威モデル](../../system-mode-threat-model.md)、[アーキテクチャ](../../system-mode-architecture.md) |
| [Statistics](statistics.md) | 何を記録し、何を決して記録しないか、トラフィックの帰属のしかた |
| [他のソフトウェアでプールを使う](using-with-other-software.md) | curl、ブラウザー、Python、Node、proxychains、Docker アプリ |
| [CLI リファレンス](cli.md) | コマンド（`system` と `stats` を含む）、フラグ、終了コード |
| [HTTP API](../../api.md) と [OpenAPI](../../openapi.yaml) | 任意のローカル API |
| [設定リファレンス](configuration.md) | すべての設定（`system.*` と `stats.*` を含む）、エンドポイントとグループのフィールド、環境変数 |
| [トラブルシューティング](troubleshooting.md)と [FAQ](faq.md) | ポート使用中、ブートストラップ、EMFILE、キーチェーン、トレイ、ヘルパーが見つからない、ネットワークの遮断、リストア |
| [アーキテクチャ](architecture.md) | コンポーネント、用語、ヘルスマシン |
| [セキュリティモデル](security.md) | 境界、堅牢化チェックリスト |
| [開発ガイド](../../development.md) | ビルド、テスト、ベンチマーク、実機テストスクリプト。[building.md](../../building.md) |
| [リリースプロセス](../../release-process.md)、[インストール](installing.md) | タグ付け、CI、検証マトリクス |
| 根拠資料: [ソーク](../../soak-results.md)、[一意性](../../uniqueness.md)、[パフォーマンス](../../performance.md)、[Arti](../../arti-backend-notes.md)、[C Tor](../../ctor-backend-notes.md)、[Linux](../../linux-verification.md)、[macOS](../../macos-verification.md) | 計測された事実と制限 |
| [設計ノート](../../design-notes.md) | 何を選び、なぜそうしたか |
| [CONTRIBUTING](../../../CONTRIBUTING.md)、[SECURITY](../../../SECURITY.md)、[CODE_OF_CONDUCT](../../../CODE_OF_CONDUCT.md)、[CHANGELOG](../../../CHANGELOG.md) | プロジェクトのポリシー |

## ライセンス

[MIT](../../../LICENSE)。Arti を含むサードパーティのライブラリは、それぞれ独自のライセンスを維持します。GeoLite Data は MaxMind によって作成され、MaxMind の規約に基づいて実行時にダウンロードされます（[design-notes.md](../../design-notes.md#geoip-database) を参照）。

## 作者

Maxim Belyakov · Telegram [@Namnes](https://t.me/Namnes) · メール: darkzeit00@gmail.com

サードパーティの帰属表示: MaxMind の GeoLite データ、flag-icons(MIT)の国旗。[THIRD_PARTY_NOTICES.md](../../../apps/desktop/ui/THIRD_PARTY_NOTICES.md) を参照。
