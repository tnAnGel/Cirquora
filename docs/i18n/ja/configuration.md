> 英語の原文からの翻訳です。相違がある場合は英語版が優先されます。

# 設定リファレンス

設定できるすべてを説明します。アプリケーション設定、エンドポイントとグループのフィールド、プロファイル、環境変数、デーモンのフラグです。フィールド名は、プロファイル、`cirquora config get|set`、IPC と HTTP のインターフェースで使われる JSON/TOML の名前です。

## 目次

- [設定の保存場所](#設定の保存場所)
- [アプリケーション設定](#アプリケーション設定)
- [ホールシステムモードの設定](#ホールシステムモードの設定)
- [Statistics の設定](#statistics-の設定)
- [GeoIP データベース](#geoip-データベース)
- [リソース制限](#リソース制限)
- [エンドポイントのフィールド](#エンドポイントのフィールド)
- [グループの既定値と継承](#グループの既定値と継承)
- [ジオポリシーとジオプロファイル](#ジオポリシーとジオプロファイル)
- [ローテーションポリシー](#ローテーションポリシー)
- [復旧設定](#復旧設定)
- [プロファイル](#プロファイル)
- [アップデート（デスクトップアプリ）](#アップデートデスクトップアプリ)
- [シークレット](#シークレット)
- [環境変数](#環境変数)
- [デーモンのフラグ](#デーモンのフラグ)
- [検証ルール](#検証ルール)

## 設定の保存場所

設定、エンドポイント、グループ、ジオプロファイルは、データディレクトリ（[保存場所](getting-started.md#データの保存場所)）の SQLite データベース `cirquora.db` に保存されます。手で編集する設定ファイルはありません。UI、`cirquora config set`、またはプロファイルのインポートで変更します。デスクトップシェルは、シェル専用の設定を、同じディレクトリに別途保存します。`shell.json`（`{"close_to_tray": false}`。**Close to tray**、既定ではオフ）と、`update.json`（アップデートの設定。[アップデート](#アップデートデスクトップアプリ)を参照）です。これらは下の設定テーブルには含まれず、プロファイルと一緒にエクスポートされることもありません。

## アプリケーション設定

`cirquora config get [key]` で表示し、`config set <key> <value>` で 1 つを変更します（入れ子のキーはドットで指定します。例: `limits.max_endpoints`）。既定値は新規インストール時のものです。

| キー | 型 | 既定値 | 意味 |
|---|---|---|---|
| `language` | `"en"` \| `"ru"` | `"en"` | インターフェースの言語。 |
| `theme` | `"system"` \| `"light"` \| `"dark"` | `"system"` | インターフェースのテーマ。 |
| `run_mode` | `"desktop"` \| `"background"` | `"desktop"` | Desktop: アプリがマネージャーをホストし、アプリを閉じるとエンドポイントが停止します。Background: アプリが `cirquora-daemon` を起動して利用し、ウィンドウを閉じてもエンドポイントは維持されます。次回のアプリ起動時に反映されます。 |
| `engine` | `"arti"` \| `"c_tor"` \| `"mock"` | `"arti"` | Tor バックエンド。`c_tor` には別途インストールした `tor`（>= 0.4.7）が必要です。`mock` は開発用の偽エンジンで、`mock-engine` フィーチャー付きでコンパイルしたビルドでのみ利用できます。エンジンを（再）起動したときに反映されます。 |
| `default_exit_country` | ISO 3166-1 alpha-2 または `null` | `null` | **新しい**エンドポイントに独自のジオポリシーがなく、グループのジオ既定値もない場合、この国が非 strict の許可リストとして設定されます。 |
| `unique_exit_default` | bool | `true` | 新しいエンドポイントの `unique_exit` の既定値。 |
| `auto_reconnect` | bool | `true` | 保存され、Settings -> Health Monitoring に表示されます。エンドポイントの復旧は実際には[復旧設定](#復旧設定)によって制御されており、このフラグは現在のコードでは独立した効果を持ちません。 |
| `dns_via_tor` | bool | `true` | 透明性のために表示されています。プロキシエンドポイントは常に出口リレー（exit relay）で名前を解決し、ローカルで解決するコードパスは存在しません。オフにしないでください。 |
| `health_interval_secs` | integer | `60` | 各エンドポイントの能動的な出口プローブの間隔（秒）。有効範囲は 5-86400（UI では 5-3600）。 |
| `notifications` | bool | `true` | エンジンとエンドポイントの障害に関するデスクトップ通知。 |
| `start_minimized` | bool | `false` | デスクトップアプリを非表示（トレイ／タスクバー）で起動します。 |
| `limits` | object | 下記を参照 | [リソース制限](#リソース制限)。 |
| `api_enabled` | bool | `false` | 任意の [HTTP API](../../api.md) を起動します（`http-api` フィーチャー付きでビルドしたデーモンのみ）。 |
| `api_port` | integer | `17650` | HTTP API のループバックポート。1024 以上。 |
| `telemetry` | bool | `false` | 常に false です。`true` は拒否されます。Cirquora にテレメトリはありません。 |
| `geoip_auto_update` | bool | `true` | [GeoIP データベース](#geoip-データベース)を自動的に最新に保ちます（起動時に確認し、その後は毎日）。 |
| `geoip_update_via` | `"tor"` \| `"direct"` | `"tor"` | GeoIP データベースのダウンロード経路。`direct` はお使いの IP アドレスを GitHub に明かします。インポートされたプロファイルからは決して取り込まれません。 |
| `geoip_asn` | bool | `true` | ASN データベース（約 9 MB）も保持します。 |
| `geoip_city` | bool | `false` | City データベース（約 50 MB）も保持します。 |
| `system` | object | 下記を参照 | [ホールシステムモードの設定](#ホールシステムモードの設定)（`system.mode`、`system.lanes` など）。 |
| `stats` | object | 下記を参照 | [Statistics の設定](#statistics-の設定)（`stats.enabled`、`stats.retention_days`）。 |

`config set` は、値が JSON として解釈できる場合は JSON として保存します。そのため `config set unique_exit_default false` は真偽値に、`config set engine c_tor` は文字列になります。

## ホールシステムモードの設定

設定の `system` ブロックです（[ガイド](system-mode.md)）。`cirquora config get system` で表示し、`cirquora config set system.<field> <value>` で 1 つのフィールドを変更するか、Settings -> Whole-system mode を使います。インポートされたプロファイルがこれらを変更することはありません（インポーターはブロック全体を無視します）。すべては UI、CLI、IPC、デスクトップシェルで同一に検証されます。範囲外の値は `invalid_config` で拒否され、何も保存されません。

| キー | 型 | 既定値 | 有効範囲 | 意味 |
|---|---|---|---|---|
| `system.mode` | `"proxy_pool"` \| `"whole_system"` | `"proxy_pool"` | | 最後に接続したモード。Home のボタン、`auto_connect`、モードなしの `system_connect` が再利用します。`cirquora system connect` が保存します。 |
| `system.ip_protection` | bool | `true` | | キルスイッチ。オフにするには、接続中に設定を編集するのではなく（拒否されます）、`cirquora system protection off`（確認が必要）を使ってください。オフの間は、Tor が落ちると実際の IP が露出します。 |
| `system.lanes` | integer | `12` | **8-22** | レーン（Tor アイデンティティ）の数。接続中でもその場で適用されます（新しいプールが隙間なく入れ替わります）。`connect --lanes N` が保存します。 |
| `system.dispatch` | `"sticky"` \| `"round_robin"` | `"sticky"` | | 新しい TCP 接続がレーンを選ぶ方法（sticky: 同じ宛先は同じレーンを維持）。その場で適用されます。 |
| `system.lane_rotation_secs` | integer または `null` | `null` | 60 以上 | この間隔ごとにすべてのレーンのアイデンティティを置き換えます。その場で適用されます。 |
| `system.lan_exempt` | bool | `true` | | プライベートアドレス範囲は Tor とブロックを迂回します（プリンター、NAS、ルーター）。次回の接続から。 |
| `system.ipv6` | `"block"` \| `"route"` | `"block"` | | IPv6 をブロックするか、トンネルにルーティングします。次回の接続から。`route` は、どのプラットフォームでも実機で実行されていません。 |
| `system.udp` | `"block"` | `"block"` | `block` のみ | Tor は UDP を運べません。UDP は破棄され、数えられます。 |
| `system.exit_countries` | ISO コードのリスト | `[]` | 最大 64 | すべてのレーンの出口の国の許可リスト。次回の接続から。 |
| `system.auto_connect` | bool | `false` | | 最後に接続したモードがホールシステムモードだった場合、デーモンの起動時にそれを再接続します。`--accept-incomplete-relay-list` は決して使いません。 |

ヘルパーの場所: `CIRQUORA_NETD_SOCKET`（環境変数）はヘルパーの既定のソケット（Linux では `/run/cirquora-netd/netd.sock`、macOS では `/var/run/cirquora-netd/netd.sock`、Windows では `\\.\pipe\cirquora-netd`）を上書きします。`CIRQUORA_NETD_STATE_DIR` はヘルパーの状態ディレクトリ（Linux、既定は `/var/lib/cirquora-netd`）を上書きします。ヘルパーは、root が所有する独自のファイル `netd.json`（インストーラーが書き込みます: `reconcile_secs`、`engine_uids` など）を読みます。これはアプリケーション設定の一部ではなく、エクスポートもされません（[system-mode-install.md](../../system-mode-install.md)）。

## Statistics の設定

`stats` ブロックです（[statistics](statistics.md)）。変更は即座に反映されます。

| キー | 型 | 既定値 | 有効範囲 | 意味 |
|---|---|---|---|---|
| `stats.enabled` | bool | `true` | | 統計をローカルに記録します。オフにすると記録は直ちに止まります。既存のデータは、クリアするまで残ります（`cirquora stats reset --yes`、または Statistics 画面の下部にある設定ブロック）。 |
| `stats.retention_days` | integer | `365` | 7-3650 | データを保持する期間。それより古い行は、起動時、1 日 1 回、期間を短くした直後に削除されます。 |

統計は同じ `cirquora.db` に保存されます。宛先、ポート、クライアントのアドレスを含むことはありません。

## GeoIP データベース

出口IPは、MaxMind の GeoLite2 データベースを使って、国、ネットワーク（ASN）、都市に**ローカルで**解決されます。検索サービスには一切接続しません。管理は不要です。初回起動時にダウンロードされ、自動的に更新されます（[design-notes.md](../../design-notes.md#geoip-database)）。

* 保存場所: `<data dir>/geoip/`。`GeoLite2-Country.mmdb`、任意の `GeoLite2-ASN.mmdb` と `GeoLite2-City.mmdb`、各ファイルの 1 つ前のコピーである `.prev`（フォールバック）、`meta.json`（ファイルごとの ETag、ビルド日、最終確認、最終更新、ソース）が入ります。ディレクトリを削除すると、クリーンな再ダウンロードを強制できます。
* ソース: `https://raw.githubusercontent.com/P3TERX/GeoLite.mmdb/download/<file>`（MaxMind GeoLite2 のミラー）。バージョン確認は条件付きリクエスト（保存済みの ETag を付けた `If-None-Match`）で、`304` なら数百バイトで済みます。
* スケジュール: 最初の確認は起動の約 5 秒後（Tor クライアントの準備が整うまで待ちます。クライアントは、ユーザーが停止していない限りオンデマンドで起動されます）。その後は、ジッター付きで 24 時間ごとです。失敗した場合はバックオフ（5 分から最大 6 時間）で再試行します。`cirquora geoip update` または Settings の **Check now** で、すぐに確認できます。
* 経路: 既定では Tor クライアント経由です（分離キー `sys:geoip`）。`geoip_update_via: direct` はこのコンピューターから直接ダウンロードし、GitHub にお使いの IP アドレスを見せます。
* 安全性: すべてのファイルはサイズが制限され、検証され（本物の mmdb であること、正しいエディション、妥当なビルド日、完全な整合性チェック、インストール済みのものより古くないこと）、アトミックに入れ替えられます。不正なダウンロードが正常なデータベースを置き換えることはありません。
* 帰属表示: This product includes GeoLite2 data created by MaxMind, available from <https://www.maxmind.com>（GeoLite2 EULA、CC BY-SA 4.0）。データベースは同梱されておらず、実行時にダウンロードされます。

## リソース制限

マネージャーとプロキシ層によって強制されます。`cirquora config set limits.<name> <n>` で設定します。

| キー | 既定値 | 有効範囲 | 意味 |
|---|---|---|---|
| `max_endpoints` | 1000 | 1-10000 | これを超える作成は `limit_exceeded` で失敗します。 |
| `max_connections_total` | 8192 | >= 1 | すべてのエンドポイントにわたる同時クライアント接続数。超えると新しい接続は拒否されます。 |
| `max_connections_per_endpoint` | 512 | >= 1 | エンドポイントごとの同時接続数。 |
| `max_parallel_health_checks` | 4 | >= 1 | 同時に実行する出口プローブの数。 |
| `max_parallel_starts` | 16 | >= 1 | 同時に起動するエンドポイントの数（`start --all`）。 |
| `event_queue_capacity` | 1024 | 16-1000000 | 上限付きのイベントキュー。あふれた分は、購読者に lagged イベントとして通知されます。 |
| `log_retention_rows` | 10000 | 100-1000000 | データベースに保持されるアクティビティログの行数。 |

オペレーティングシステムのオープンファイル数の上限も、プールの規模を制限します。[トラブルシューティング](troubleshooting.md#大規模プールでの-too-many-open-files-emfile)を参照してください。

## エンドポイントのフィールド

プロファイルの `proxies` の 1 エントリ（`ProxyConfig`）です。

| フィールド | 型 | 既定値 | 意味 |
|---|---|---|---|
| `id` | string | （プロファイルでは必須） | 安定した識別子。一意であれば任意の文字列（UI は UUID を生成します）。CLI コマンドは、id、一意な id の接頭辞、または名前を受け付けます。 |
| `name` | string | （必須） | 1-64 文字の表示可能な文字。制御文字は不可。 |
| `group` | グループ id または `null` | `null` | エンドポイントが属するグループ。 |
| `listen_ip` | IP アドレス | UI では `127.0.0.1` | リッスンアドレス。`allow_external` でない限りループバック。 |
| `listen_port` | integer | （必須） | 1024-65535。アドレスごとに一意でなければなりません。ワイルドカードアドレスは、そのポートのすべてのアドレスと競合します。 |
| `protocol` | `"socks5"` \| `"http_connect"` | （必須） | SOCKS5（CONNECT のみ。UDP も BIND もなし）または HTTP CONNECT。 |
| `overrides` | object | `{}` | グループの既定値に対するエンドポイントごとの上書き: `geo`、`recovery`、`rotation`、`unique_exit`。[継承](#グループの既定値と継承)を参照。 |
| `allow_external` | bool | `false` | ループバック以外の `listen_ip` に対する明示的なオプトイン。`auth` が必要です。 |
| `auth` | `{username, secret_ref}` または `null` | `null` | リスナーのユーザー名/パスワード。保存されるのはパスワードへの**参照**だけです。[シークレット](#シークレット)を参照。 |
| `auto_start` | bool | `false` | エンジンと同時に起動します。 |
| `unique_exit` | bool | `true` | このエンドポイントに対して、ベストエフォートで一意な出口IPを強制します。 |
| `rotation` | ローテーションポリシーまたは `null` | `null` | 自動または sticky のローテーション。`null` はグループの既定値を継承します（なければオンデマンドのみ）。 |

## グループの既定値と継承

グループ（プロファイルの `groups`）は `id`、`name`（1-64 文字）、`defaults`（`geo`、`recovery`、`rotation`、`unique_exit`）を持ちます。エンドポイントの有効な値は、エンドポイント自身の値があればそれ、なければグループの値、なければアプリケーションの既定値（地理的制限なし、既定の復旧設定、オンデマンドのローテーション）です。グループの `unique_exit` は、UI で新しいエンドポイントを事前入力するための**提案**にすぎません。実際に効くのは各エンドポイントのフラグです。`cirquora inspect` は解決後の値を表示します。

## ジオポリシーとジオプロファイル

| フィールド | 意味 |
|---|---|
| `allow` | 許可する出口の国（ISO alpha-2。大文字で保存）。空 = 任意。 |
| `exclude` | 除外する出口の国。 |
| `strict` | `true`: 一致する出口がない場合は失敗し（`no_exit_for_policy`）、条件を緩めません。`false`: エンジンは別の出口を使うことがあり、警告をログに記録します。 |

1 つの国を両方のリストに入れることはできません。**ジオプロファイル**（プロファイルの `geo_profiles`）は `{id, name, policy}` で、UI がエンドポイントやグループにコピーする、保存済みのポリシーです。バックエンドごとにサポートが異なります（README の[比較](README.md#arti-と-c-tor)）。

## ローテーションポリシー

| フィールド | 意味 |
|---|---|
| `interval_secs` | N 秒ごとに自動で New IP。30-604800。`null` = オンデマンド。 |
| `sticky` | 自動ではローテーションせず、一意性の衝突でも譲りません。`interval_secs` とは併用できません。 |

## 復旧設定

| フィールド | 既定値 | 意味 |
|---|---|---|
| `enabled` | `true` | degraded または failed のエンドポイントの自動復旧。 |
| `max_attempts` | 5 | エンドポイントが `failed` のままになるまでの連続試行回数（サーキットブレーカー）。UI: 1-100。 |
| `base_backoff_ms` | 1000 | 指数バックオフの初期値（ジッター付き）。UI: 100 以上。 |
| `max_backoff_ms` | 60000 | バックオフの上限。初期値以上。 |

## プロファイル

プロファイルは、バックアップと一括作成のための、持ち運べるバージョン付きのドキュメントです。形式は JSON または TOML です。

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

- `schema_version` は必須です。古いバージョンはインポート時にマイグレーションされます。
- エクスポート: `cirquora config export [--format json|toml] [-o file]`、または Settings -> Advanced。エクスポートに**シークレットは含まれません**。
- インポート: `cirquora config validate <file>`、`config import <file> [--dry-run] [--replace]`、または Settings -> Advanced -> Import（UI では 8 MB まで）。検証はすべてのエントリを対象とし、1 つでも無効なものがあれば何も適用されません。マージでは id の衝突が報告されます。`--replace` はすべてのエンドポイント、グループ、ジオプロファイルを置き換えます。
- インポートしたファイル内の、セキュリティに関わる**設定**（`engine`、`api_enabled`、`api_port`、`run_mode`、`limits`、`dns_via_tor`、`telemetry`、`system`）は適用されません。インポーターがそれらを一覧表示します。ループバック外にバインドする、または自動起動するインポート済みエンドポイントは、警告になります。
- 例の `settings` はプレースホルダーです。このキーを省略するか、完全な設定オブジェクトを指定してください（形式は `cirquora config export` で確認できます）。示した形のエンドポイントとグループは、実行中のデーモンにインポートして動作を確認しました。

## アップデート（デスクトップアプリ）

デスクトップシェルには署名付きアップデーターがあります（Settings -> About -> Updates: 現在のバージョン、**Check now**、**Check for updates automatically**、**Update channel** の Stable または Beta）。設定は `update.json`（`auto_check`、既定は `true`。`channel`、既定は `stable`）に保存されます。起動の 45 秒後に確認し、その後は 24 時間ごとに確認します。厳密に新しいバージョンだけを提示し（stable チャンネルはプレリリースを提示しません）、アプリに組み込まれた公開鍵に対して minisign の署名を検証し、**Install update** を押した後にのみインストールします（その前にデータベースが `cirquora.db.pre-update-<version>` としてバックアップされます）。**ステータス:** コードはツリーにありますが、署名鍵と最初のリリースはまだ存在しないため、本物の公開鍵がないビルドは「Updates are not available in this build」と報告し、ネットワークへのリクエストを行いません。署名鍵を設定するまでは無効で、最初のリリースとともに予定されています（[updater.md](../../updater.md)）。デーモンと CLI がアップデートを確認することは決してありません。

## シークレット

エンドポイントのパスワード（`auth` 用）は、データベース、プロファイル、ログ、診断情報には決して書き込まれません。`auth.secret_ref` は、パスワードを検索するための名前です。

1. **OS のキーチェーン**。サービス名は `dev.cirquora.app`、アカウントは `secret_ref`（macOS Keychain、Windows Credential Manager、Linux の Secret Service）。認証情報付きでエンドポイントを保存すると、デスクトップアプリが書き込みます。
2. ヘッドレスのデーモン向けの**環境変数** `CIRQUORA_SECRET_<REF>`。`<REF>` は `secret_ref` を大文字にし、英数字以外の文字をすべて `_` に置き換えたものです（`pool-1` は `CIRQUORA_SECRET_POOL_1` になります）。デーモンはまずキーチェーンを、次に環境変数を試します。

Secret Service がない Linux（ヘッドレスサーバー、最小構成のデスクトップ）では、キーチェーンは利用できません。環境変数を使ってください。[トラブルシューティング](troubleshooting.md#linux-でのキーチェーンエラー)を参照してください。

## 環境変数

| 変数 | 使用するもの | 意味 |
|---|---|---|
| `CIRQUORA_DATA_DIR` | デーモン、CLI、デスクトップ | データディレクトリ（OS ごとの既定値）。 |
| `CIRQUORA_SOCKET` | デーモン、CLI、デスクトップ（`--socket` フラグが優先） | IPC ソケットのパス、または Windows のパイプ名。ディレクトリは自分が所有し、モードが 0700 でなければなりません。パスは OS のソケットパスの上限（macOS で約 104 文字、Linux で 108 文字）より短くする必要があります。 |
| `CIRQUORA_ENGINE` | デスクトップシェル | 開発用の上書き: `arti`、`ctor`、または `mock`（`mock` には `mock-engine` フィーチャー付きのビルドが必要）。 |
| `CIRQUORA_TRAY` | デスクトップシェル | Linux で **Close to tray** が使う「トレイアイコンが表示される」という前提を、`1` または `0` で強制します（指定しなければ `XDG_CURRENT_DESKTOP` から推測されます）。 |
| `CIRQUORA_DAEMON_BIN` | デスクトップシェル | Background モードで起動する `cirquora-daemon` バイナリのパス。 |
| `CIRQUORA_TOR_BIN` | C Tor バックエンド | `tor` バイナリのパス（なければ `PATH`）。誰でも書き込める状態ではない実行ファイルへの絶対パスでなければなりません。 |
| `CIRQUORA_API_TOKEN` | `http-api` 付きのデーモン | `<data_dir>/api-token` の代わりに使う Bearer トークン（16 文字以上）。それより短い値は黙って無視され、トークンファイルが使われます。 |
| `CIRQUORA_UPDATE_ENDPOINT` | デスクトップシェル | アップデートのマニフェスト URL を上書きします（https のみ）。[アップデート](#アップデートデスクトップアプリ)を参照。 |
| `CIRQUORA_NETD_SOCKET` | デーモン、CLI、デスクトップシェル | 権限を持つヘルパー `cirquora-netd` のソケット（Windows ではパイプ）。[ホールシステムの設定](#ホールシステムモードの設定)を参照。 |
| `CIRQUORA_NETD_STATE_DIR` | ヘルパー（Linux） | ヘルパーの状態ディレクトリ（プラン、エポック、マーカー）。 |
| `CIRQUORA_SECRET_<REF>` | デーモン | リスナーのパスワード。[シークレット](#シークレット)を参照。 |
| `RUST_LOG` | デーモン | ログフィルター（`--log` より優先）。 |
| `NO_COLOR` | CLI | 色を無効にします。 |

## デーモンのフラグ

`cirquora-daemon [run] [--data-dir <dir>] [--engine <arti|ctor>] [--tor-bin <path>] [--socket <path>] [--log <filter>]`（`--log` は RUST_LOG 構文で、既定は `info`）。`--engine` を指定しない場合、デーモンは保存された設定のエンジンを使います。綴りに注意してください。フラグの値は `ctor` で、保存される設定の値は `c_tor` です。`--engine mock` は、`mock-engine` フィーチャー付きのビルドにのみ存在します。`--tor-bin`（または `CIRQUORA_TOR_BIN`、その次に `PATH`）は C Tor 用の `tor` バイナリを指定します。これは意図的に、保存される設定にはなっていません。デーモンはフォアグラウンドで動作し、`cirquora daemon stop`、SIGTERM、または Ctrl-C で停止します。Unix では起動時にオープンファイル数のソフトリミットをハードリミットまで（65535 を上限として）引き上げ、`limits.max_endpoints` が収まらない場合は、分かりやすいメッセージとともに起動を拒否します。

## 検証ルール

すべての境界（UI、CLI、IPC、インポート、API）で同一に適用されます。

- 名前: 1-64 文字の表示可能な文字。
- ポート: 1024-65535（特権ポートは拒否）。同じアドレスとポートに 2 つのエンドポイントを置くことはできません。
- ループバック以外の `listen_ip` には、`allow_external: true` と `auth` が必要です。
- ローテーション間隔は 30-604800 秒で、`sticky` とは併用できません。
- 国コードは ASCII 2 文字です。1 つの国を許可と除外の両方に指定することはできません。
- ホールシステムの設定: レーンは 8-22、ローテーションは 60 秒以上、出口の国は最大 64 か国、`udp` は `block` のみ。
- Statistics: `stats.retention_days` は 7-3650。
- 設定: `language` は `en` または `ru`、`health_interval_secs` は 5-86400、`api_port` は 1024 以上、`telemetry` は false でなければならず、制限は上記の範囲内でなければなりません。
