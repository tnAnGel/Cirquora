> 英語の原文からの翻訳です。相違がある場合は英語版が優先されます。

# Cirquora ドキュメント

Cirquora は、出口IPがそれぞれ異なるローカル Tor プロキシ（SOCKS5 と HTTP CONNECT）のプールを管理する、クロスプラットフォームのオーケストレーターです。ワンクリックの「New IP」と、プロキシエンドポイントごとの出口国の指定に対応し、さらにキルスイッチ付きの実験的なホールシステムモード（whole-system mode）も備えます。プレアルファ版で、プロキシプールは macOS（およびヘッドレスで Linux コンテナー）で動作確認済みです。ホールシステムモードは実験的で、Linux のコンテナーラボでのみ検証されています。概要、アーキテクチャ図、正直な限界については、まず[プロジェクトの README](README.md) を読んでください。

> このファイルは英語版の `docs/README.md` の翻訳です。`docs/i18n/ja/README.md` はプロジェクトのルート README の翻訳に使われているため、本ドキュメントは `index.md` という名前になっています。

## 読む順序

| 目的 | 読むもの |
|---|---|
| 初めてビルドして実行する | [はじめに](getting-started.md) |
| すべての画面（Home、Lanes、Overview、Proxies、Groups、Locations、Statistics、Activity、Settings）、一意な IP、ローテーション、ジオプロファイルを知る | [ユーザーガイド](user-guide.md) |
| コンピューター全体を Tor 経由にする（実験的）、保護を理解する、ネットワークを元に戻す | [ホールシステムモード](system-mode.md)、[ヘルパーのインストール](../../system-mode-install.md)、[デスクトップアプリ](../../system-mode-desktop.md) |
| Cirquora があなたの利用について何を記録するか（そして何を決して記録しないか）を見る | [Statistics](statistics.md) |
| プールを curl、ブラウザー、Python、Node、proxychains、Docker アプリで使う | [他のソフトウェアでプールを使う](using-with-other-software.md) |
| スクリプトから操作する | [CLI リファレンス](cli.md)、[HTTP API](../../api.md)、[OpenAPI](../../openapi.yaml) |
| 設定やプロファイルのフィールドを調べる | [設定リファレンス](configuration.md) |
| 問題を解決する | [トラブルシューティング](troubleshooting.md) |
| 素早く答えを知る（一意性、制限、バックエンド、プライバシー、アップデート、ホールシステムモード） | [FAQ](faq.md) |
| 仕組みを理解する | [アーキテクチャ](architecture.md)、[ホールシステムモードのアーキテクチャ](../../system-mode-architecture.md)、[design-notes.md](../../design-notes.md) |
| セキュリティを評価する | [セキュリティモデル](security.md)、[ホールシステムモードの脅威モデル](../../system-mode-threat-model.md)、[SECURITY.md](../../../SECURITY.md) |
| コントリビュートする | [開発ガイド](../../development.md)、[ビルド](../../building.md)、[クロスコンパイル](../../cross-compilation.md)、[ファジング](../../fuzzing.md)、[CONTRIBUTING](../../../CONTRIBUTING.md) |
| リリースを出す | [リリースプロセス](../../release-process.md)、[インストールと検証マトリクス](installing.md)、[CI](../../ci.md)、[アップデーター](../../updater.md)、[Windows のビルドノート](../../windows-build-notes.md) |
| 完了したことと残りを見る | [ロードマップ](../../roadmap.md) |

## ホールシステムモード（実験的）

| ドキュメント | 内容 |
|---|---|
| [system-mode.md](system-mode.md) | ユーザーガイド：仕組み、有効化、保護、レーン、設定、制限、復旧。何が検証済みで何が未検証かから始まります |
| [system-mode-install.md](../../system-mode-install.md) | 各 OS でのヘルパーのインストール、権限、起動時の再武装、緊急用ツール `cirquora-restore` |
| [system-mode-desktop.md](../../system-mode-desktop.md) | Home 画面、トレイ、通知、終了のルール、ヘルパーのパッケージ化 |
| [system-mode-architecture.md](../../system-mode-architecture.md) | オーケストレーター：ステートマシン、接続の順序、リレー許可リストのループ、ドリフトの処理、不変条件 |
| [system-mode-threat-model.md](../../system-mode-threat-model.md) | リークの一覧、不変条件、正直な限界 |
| [system-mode-linux.md](../../system-mode-linux.md) | Linux バックエンドと Docker のリークラボ（実行して検証された唯一のプラットフォーム） |
| [system-mode-macos.md](../../system-mode-macos.md)、[system-mode-windows.md](../../system-mode-windows.md) | macOS（pf、utun）と Windows（WFP、Wintun）のバックエンド：コンパイルとドライランのみ。受け入れチェックリスト |
| [relay-allowlist.md](../../relay-allowlist.md) | エンジンがファイアウォールに伝えるリレー（Arti は正確、C Tor は部分的） |

## リファレンスと根拠資料

| ドキュメント | 内容 |
|---|---|
| [Arti バックエンドノート](../../arti-backend-notes.md) | 機能、制限、実機テスト結果、一意な出口プールの計測 |
| [C Tor バックエンドノート](../../ctor-backend-notes.md) | プロセスモデル、エンドポイントごとの出口選択、制限、実機検証 |
| [ソークの結果](../../soak-results.md) | 実際の Tor での容量の段階的増加（10、25、50 本のエンドポイント）と 12〜15 分のミニソーク。見つかったバグ。24 時間の結果なし |
| [一意性](../../uniqueness.md) | 「異なる出口IP」がどこまで成り立つかのモデルと計測 |
| [パフォーマンス](../../performance.md) | ベンチマークの方法論とモックバックエンドの結果（Tor の性能ではありません） |
| [Statistics](statistics.md) | Statistics 機能の説明 |
| [Linux の検証](../../linux-verification.md) | x86_64（エミュレーション）のビルド、パッケージ、クリーンなコンテナーでのインストール、Docker イメージ、systemd |
| [macOS の検証](../../macos-verification.md) | DMG、署名、単一インスタンス |
| [Windows のビルドノート](../../windows-build-notes.md) | Windows はクロスコンパイルのみで、一度も実行していません |
| [アクセシビリティ](../../accessibility.md) | デスクトップ UI の WCAG 2.2 AA チェックと未解決の課題 |
| [CSP](../../csp.md) | デスクトップ UI の Content Security Policy |
| [アップデーター](../../updater.md) | 署名付き自動更新の設計。鍵を設定するまで無効 |
| [ロードマップ](../../roadmap.md) | フェーズ、完了したこと、残っていること |
| [変更履歴](../../../CHANGELOG.md) | 変更点 |



## 用語

次の用語は、Cirquora のコード、UI、ドキュメントのいずれでも決して混同して使われません。**プロキシエンドポイント**（ローカルのリスナー）、**Tor クライアント**（共有されるエンジンのインスタンス）、**サーキット**（Tor リレーを通る経路）、**ストリーム**（プロキシされる 1 本の接続）、**出口リレー**（最後のリレー）、**出口IP**（接続先から見えるアドレス。観測値）。[architecture.md](architecture.md#用語)を参照してください。

## 翻訳

英語が原文です。翻訳は `zh-CN`、`ru`、`es`、`pt-BR`、`fr`、`de`、`ja`、`ko` について、このツリーを `docs/i18n/<code>/` の下に写したものです。英語版より遅れることがあり、相違がある場合は英語版が優先されます。`docs/assets/` のスクリーンショットは共有されます。

## 表記規則

- 計測された事実には、何を、どこで、どのように計測したかを明記します。未検証のプラットフォームはその旨を記載します。
- スクリーンショットは UI の開発用バックエンドから取得したもので、キャプションに特記がない限りサンプルデータを表示しています。
- Tor Project の公式製品ではありません。「Tor」は Tor Project, Inc. の商標です。
