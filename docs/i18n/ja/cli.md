> 英語の原文からの翻訳です。相違がある場合は英語版が優先されます。

# CLI リファレンス

バイナリ: `cirquora`（`crates/cirquora-cli`）。ステータス: 実装済みで、Unix 上のデーモンのライブラリとバイナリに対する統合テストで網羅されています（テストスイートは Unix に限定されており、macOS で検証済み）。以下のすべてのコマンドは、モックエンジン（偽の出口IP）で構築した実際のデーモンに対して手動でも実行しました。後述の `rotate` の例は実際の Tor で得たものです。Windows の名前付きパイプトランスポートは未検証です。フラグと出力は、最初のリリースまでに変わる可能性があります。

CLI は、ローカル IPC を介したデーモンの薄いクライアントです（[design-notes.md](../../design-notes.md#ipc-and-daemon-model)）。デスクトップアプリも同じコマンドを使います。デーモンを起動する機能は**ありません**。先に `cirquora-daemon` を実行してください（終了コード 3 は、到達できるデーモンがないことを意味します）。

## 目次

- [グローバルフラグ](#グローバルフラグ)と[終了コード](#終了コード)
- [コマンド](#コマンド): status、list、start、stop、rotate、inspect、config、groups、logs、geoip、stats、system、daemon stop、version
- [使用例](#使用例)
- [安全に関する動作](#安全に関する動作)

個々のエンドポイントの作成や削除は CLI のコマンドではありません。エンドポイントはデスクトップ UI で作成する（1 つずつ、または **New group of proxies...** で N 個まとめて）か、`cirquora config import` で作成します（[設定](configuration.md#プロファイル)と[プールの作成](user-guide.md#プールの作成)を参照）。

## グローバルフラグ

| フラグ | 意味 |
|---|---|
| `--json` | 標準出力に機械可読な出力（コマンドごとに 1 つの JSON ドキュメント）。指定時は、エラーも JSON として標準エラー出力に出ます。 |
| `--socket <path>` | デーモンのソケット/パイプのパスを上書きします。既定: ユーザーごとのランタイムの場所。環境変数 `CIRQUORA_SOCKET` からも読み取られます。 |
| `--timeout <secs>` | リクエストのタイムアウト（既定 10。`start` は 240、`rotate` は 120。`geoip update` と `daemon stop` には、それぞれより長い独自の既定値があります。後述）。 |
| `--no-color` | ANSI カラーを無効にします。`NO_COLOR` にも従います。 |
| `-q, --quiet` | 必須でない出力を抑制します。 |
| `-v, --verbose` | クライアント側のログの詳細度を上げます（繰り返し指定可）。 |

## 終了コード

| コード | 意味 |
|---|---|
| 0 | 成功 |
| 1 | 一般的な失敗 |
| 2 | 使い方のエラー（引数が不正） |
| 3 | デーモンが動作していない / 接続できない |
| 4 | 見つからない（proxy、group） |
| 5 | 設定が不正 |
| 6 | ポートの競合 |
| 7 | 上限超過 |
| 8 | ジオポリシーに合う出口がない |
| 9 | タイムアウト |
| 10 | 操作が部分的に完了（バッチコマンド。詳細は出力に表示） |
| 11 | `helper_missing`: 権限を持つネットワークヘルパーがインストールされていない、または到達できない（ホールシステムモード。何も変更されていません） |
| 12 | `protection_unavailable`: ヘルパーがこのマシンでキルスイッチをインストールまたは検証できない |
| 13 | `wrong_state`: コマンドが現在の状態に合わない（接続中の connect、切断中の refresh など） |
| 14 | `unsupported`: このデーモンにはホールシステムモードがコンパイルされていない |

コード 4 から 9 は、`CirquoraError::code()` の値（`not_found`、`invalid_config`、`port_in_use`、`limit_exceeded`、`no_exit_for_policy`、`timeout`）に対応します。

## コマンド

### `cirquora status`
デーモンとエンジンの状態を表示します。エンジンの種類、エンジンの状態（ブートストラップの進捗率）、ヘルス状態ごとのエンドポイント数、アクティブな接続数、集計したスループットです。
デーモンが応答すれば（エンジンが失敗していても）終了コードは 0、それ以外は 3 です。テキスト表示では C Tor エンジンを `c-tor` と表記しますが、JSON と設定では `c_tor` です。`--json` は `daemon_version`、`engine`（`kind` と、`{"state":"ready"}` のようなオブジェクトの `state`）、`endpoints`（ヘルス状態ごとの数と `total`）、`connections`、`traffic` を持つオブジェクトを返します。

### `cirquora list`
プロキシエンドポイントを一覧表示します。
フラグ: `--group <name|id>`、`--state <state>`（9 つのヘルス状態のいずれか。未知の値は終了コード 2）、`--country <cc>`、`--sort <field>`（`id`、`name`（既定）、`status`、`group`、`port`、`country`、`latency`、`uptime`）、`--no-header`。
列: id、status、name、group、local endpoint、exit country、exit IP、UNIQUE、latency、uptime。不明な値は `-` と表示し、代替の値は決して表示しません。停止中のエンドポイントは、再度プローブされるまで最後に観測した出口を表示し続け、UNIQUE は `-` になります。
`UNIQUE` は**計測値**です。同じ出口IPを持つ他の serving エンドポイントが現在なければ `unique`、1 つ以上あれば `DUP`（ターミナルでは赤）、不明なら `-` です。標準エラー出力の注記に重複の数が表示されます。`--json` の出力には、エンドポイントごとに `status.exit_unique` と `status.ip_changed_at` が含まれます。

### `cirquora start <target...>`
id、一意な id のプレフィックス、または名前、`--group <g>`、`--all` でエンドポイントを起動します。いずれも指定しない場合、コマンドは終了コード 2 で終了します。エンジンが停止していれば、先にエンジンが起動されます（ヘッドレスのデーモンはこのようにして動き出します）。`--no-wait` を付けない限り、エンドポイントが Starting/Bootstrapping を抜けるまで待ちます。出力はエンドポイントごとに 1 行です（`ok    pool-1 (127.0.0.1:10801) -> ready`）。一部が失敗した場合は終了コード 10 です。

### `cirquora stop <target...>`
エンドポイントを停止します（同じセレクター）。既定では穏やかに停止し、`--force` はアクティブな接続を即座に閉じます（いずれの場合も、ドレインはデーモンによって上限が設けられます）。`--all` は確認を求めます。ターミナルがない場合は `-y/--yes` が必要で、なければ終了コード 2 で終了します。

### `cirquora rotate <target...>`
新しい ID: 指定したエンドポイント（id、名前、`--group <g>`、`--all`）に新しい出口IPを与えます。他のすべてのエンドポイントはサーキットを維持します。各エンドポイントには新しい分離 ID が与えられ、出口が再度プローブされます。エンドポイントに `unique_exit`（既定）があり、別の serving エンドポイントが新しい IP を共有している場合は、最大 8 回まで再度ローテーションされます。新しい IP は、古い IP とも異なるようにされます（ベストエフォート）。既存の接続は古いサーキットを維持し、新しい接続が新しいサーキットを使います。
`--all` / `--group` では serving のエンドポイントだけがローテーションされます。停止中のエンドポイントを名指しするとエラーです。フラグ: `--no-wait`（ローテーションはデーモン内で続行され、結果は `pending` として報告されます）。
出力: エンドポイントごとに `ok    <name>: <old ip> -> <new ip> (unique|DUP, N attempt(s))`（`--no-wait` では `..    <name>: rotating in the background`、失敗時は `FAIL  <name>: <error>`）。`--json` は `{"results":[{"id","name","ok","old_ip","new_ip","attempts","unique","pending","error"}]}` を出力します。一部のエンドポイントが失敗した場合は終了コード 10 です。単一のエンドポイントが失敗した場合は、そのエラー（たとえば `could not obtain a unique exit IP (pool larger than available exits for policy?)`）とともに終了コード 1 で終了します。
一意性は Cirquora がベストエフォートで強制します。Tor は異なる出口を保証しません（[arti-backend-notes.md](../../arti-backend-notes.md) を参照）。

### `cirquora inspect <target>`
1 つのエンドポイントを詳しく表示します。設定（グループの継承を解決したもの）、状態、最後のエラー、最後のチェック時刻、接続数、トラフィック、観測された出口情報（観測値と明記）、その出口がプール内で一意かどうか、IP が最後に変わった時刻、有効なローテーションポリシー、最近のイベントです。
フラグ: `--events <n>`（既定 10）。

### `cirquora config`
サブコマンド:
- `config get [key]` / `config set <key> <value>`: アプリケーション設定。キーは[設定](configuration.md#アプリケーション設定)の名前で、入れ子はドットで指定します（`limits.max_endpoints`）。値は、可能であれば JSON として、そうでなければ文字列として解釈されます。エンジンの値は `arti`、`c_tor`、`mock` です。エンジンやリスナーに影響する変更は、エンジンまたはデーモンの再起動後に反映されます。
- `config export [--format json|toml] [-o file]`: バージョン付きのプロファイルのエクスポート（シークレットなし）。
- `config import <file> [--dry-run] [--replace]`: 検証し、`--dry-run` でなければ適用します。古い `schema_version` はマイグレーションされます。既定ではマージします（既存の id を持つエントリは衝突として報告され、何も変更されず、終了コードは 5 です）。`--replace` はすべてのエンドポイント、グループ、ジオプロファイルを置き換えます。インポートしたファイル内のセキュリティに関わる設定は適用されず、標準エラー出力に一覧表示されます。ループバック外や自動起動のエンドポイントには警告が表示されます。
- `config path`: データとコンフィグのディレクトリ、および CLI が使うソケットのパスを表示します。
- `config validate <file>`。
入力が不正な場合は終了コード 5 で、検証エラーを表示します。

### `cirquora groups`
- `groups list`（id、name、endpoints、serving）
- `groups show <group>`
- `groups create <name>` / `groups delete <group> [--yes]`（削除してもエンドポイントは残り、グループ解除されます。ターミナルがない場合は `--yes` が必要です）
- `groups start <group>` / `groups stop <group>`（グループに該当するエンドポイントがない場合は `nothing to start` / `nothing to stop`）

### `cirquora logs`
上限付きのアクティビティログを表示します。
フラグ: `--level <error|warn|info|debug>`、`--component <name>`、`--since <duration|timestamp>`、`-n, --lines <n>`（既定 50）、`-f, --follow`、`--grep <text>`（大文字と小文字を区別しません）。`--since` は `30s`、`10m`、`2h`、`1d`、unix 秒、または RFC 3339 の UTC タイムスタンプを受け付けます。
ログにはユーザーのトラフィック、接続先、シークレットは決して含まれません。`--follow` は中断されるまで動作します。

### `cirquora geoip`
ローカルの GeoIP データベース（[設定](configuration.md#geoip-データベース)を参照）。
- `geoip status`: 状態（`missing`、`downloading`、`ready`、`updating`、`error`）、ビルド日、最終確認と最終更新、ソース（`tor` または `direct`）、インストール済みのエディション、直近のエラー。`--json` は `GeoipStatus` オブジェクトを出力します。
- `geoip update [--no-wait]`: 新しいデータベースがないか今すぐ確認し、結果を待ちます（`--timeout` で上限、既定 600 秒）。`--no-wait` は確認を開始するだけです。待機が `--timeout` で打ち切られた場合、コマンドは終了コード 1（"timed out waiting for the GeoIP check"）で終了しますが、デーモンは処理を続けます。アプリはこれを自動で行います。確認を強制したい場合やスクリプトで使ってください。モックエンジンにはネットワークがないため、その場合は状態が `missing` のままです。

### `cirquora stats`
ローカルの利用統計です（計測値のみで、宛先やクライアントは決して含みません。[statistics](statistics.md) を参照）。
- `stats [--range day|week|month|year|all] [--json]`: 期間（既定は `week`）の要約。受信と送信のトラフィック、接続数、見つかった出口IPと現在稼働中の数、国とネットワーク、アイデンティティの変更、プローブの成功、一意性の割合、Tor クライアントのセッション数と ready 時間、Tor ネットワークの事実（または "no data from the engine"）、トラフィック上位 10 件の出口IPと国。`--json` は完全な `StatsReport` を出力します。
- `stats exits [--sort traffic|used|time|last] [--limit N] [--offset N] [--search TEXT] [--json]`: 出口IPのテーブル（IP、国、ネットワーク、使用回数、保持時間、受信、送信、最終確認）。`--limit` は 1-1000（既定 20）。`--search` は IP のプレフィックス、国コード、ASN、組織名に一致します。`--json` は `{"rows": [...], "total": n}` を出力します。
- `stats export [--format json|csv] [--out FILE]`: 出口IPのテーブルを JSON または CSV で、標準出力または `FILE`（モード 0600）に出力します。デーモンは 48 MiB を超えるエクスポートを拒否します（`stats exits --limit/--offset` を使ってください）。
- `stats reset [--yes]`: すべての統計を削除します。ターミナルでは確認を求め、ターミナルがない場合は `--yes` が必要です（終了コード 2）。収集が有効なら、収集は続きます。

収集と保持は設定です。`cirquora config set stats.enabled false`、`cirquora config set stats.retention_days 90`（7-3650）。変更は即座に反映されます。

### `cirquora system`
ホールシステムモード: このコンピューターのすべての TCP 通信を、IP 露出保護（キルスイッチ）付きで Tor 経由にします。ガイド: [system-mode.md](system-mode.md)。`status`、`lanes`、`restore --dry-run` 以外のすべてに、権限を持つヘルパー `cirquora-netd` が必要です。ヘルパーがない場合、`connect` は終了コード 11 で終了し、何も変更しません。

- `system connect [--mode whole-system|proxy-pool] [--lanes N] [--no-protection] [--accept-incomplete-relay-list] [--no-wait] [--yes]`: モードを接続します（既定は `whole-system`。選択したモードは `system.mode` として保存され、デスクトップアプリの 1 つのボタンと `auto_connect` が再利用します）。`--lanes` は 8-22 でなければなりません（範囲外または数値でない値は、リクエストの前に終了コード 2 で終了します。デーモンも再度検証し、終了コードは 5）。`--no-protection` はキルスイッチなしで接続します。Tor が失敗すると実際の IP が露出します。確認が必要で（`--yes`、非対話の場合は終了コード 2）、`system protection on` までその設定が保存されます。`--lanes` と `--no-protection` は設定に保存されます。`--accept-incomplete-relay-list` はキルスイッチを**弱めます**（`--no-protection` と同様に確認が必要）。C Tor エンジンは接続先のリレーをすべて列挙できないため、既定では保護付きの接続は拒否されます（`relay_list_incomplete`）。このフラグは、この接続に限って（保存されません）、Tor の接続に対するベストエフォートのファイアウォール許可を受け入れます。`whole-system` では、コマンドは状態が `connected` または `degraded` になるまで（`--timeout` まで、既定 180 秒）待ち、進捗を標準エラー出力に表示します。`--no-wait` は、ルールと TUN がインストールされて計測された時点で戻ります。終了コード: 0 は connected/degraded、9 はタイムアウト時点でまだ接続中（ネットワークは保護されたまま）、11/12/13 は上の表を参照、1 は失敗です。`--mode proxy-pool` は、エンジンと設定済みのすべてのエンドポイントを起動します（ヘルパーは関与しません）。
- `system disconnect [--restore-network]`: ブロックし、解体し、武装解除します（逆順）。`--restore-network` は、ステートレスな緊急リストアも実行します。プロキシエンドポイントには触れません（`stop --all` を使ってください）。
- `system status [--json]`: モード、状態（`connected (12/12 lanes)`、`BLOCKED` など）、保護（計測値: `on (armed)`、`on (BLOCKING since ...)`、`OFF`、`UNAVAILABLE`）、稼働中のレーン、出口の国、レイテンシの中央値、フロー、トラフィック、ブロックした UDP パケット、直近のエラー。`--json` は `SystemStatus` オブジェクトを出力します。デーモンが応答する限り終了コードは 0 です。
- `system lanes [--json]`: レーンごとに 1 行（LANE、STATE、EXIT IP、CC、LATENCY、FLOWS、IN、OUT、IP AGE、DUP）。すべての値は計測値で、不明な場合は `-` です。`DUP` は、他の稼働中のレーンと共有している出口IPを示します。`--json` はレーンのオブジェクトの配列を出力します。接続されていない場合は空です（注記付き）。
- `system refresh [<lane-id>...]`: 指定したレーンに新しい ID を与えます。指定がなければすべてのレーンです。接続されていない場合は終了コード 13 です。
- `system restore [--dry-run] [--platform linux|macos|windows] [--yes]`: 緊急リストア。すべてのルール、ルート、TUN デバイス、DNS の上書きを削除します。冪等です。確認を求めます（非対話で `--yes` がない場合は終了コード 2）。**デーモンなしで動作します**: デーモンが動作していない（またはヘルパーに到達できない）場合、コマンドは `cirquora-restore` バイナリと同じコードを直接実行し、標準エラー出力でそのことを伝えます（管理者権限が必要）。`--dry-run` はデーモンに接続せず、何も変更しません。実行されるコマンドを表示します（`--platform` で他のプラットフォームのものを表示できます。`--dry-run` との併用のみ）。
- `system protection on|off [--yes]`: 実行時にキルスイッチを切り替えます。`off` は常に確認が必要で（`--yes`、非対話の場合は終了コード 2）、Tor が不健全なためにネットワークがブロックされている間は拒否されます（終了コード 13。ネットワークを元に戻す必要があれば `system restore` を使ってください）。

### `cirquora daemon stop`
デーモンに穏やかな停止を依頼します（IPC コマンド `shutdown`）。デーモンはすべてのエンドポイントとエンジンを停止し、ポートを解放し、ソケットを削除します。CLI は、ソケットが接続を受け付けなくなるまで待ちます（`--timeout` で上限、既定 30 秒）。デーモンが動作していなければ終了コード 3、デーモンがリクエストを受け付けたのにまだ動作している場合は 9 です。認可は、他のすべてのコマンドと同じく、ソケットの所有者のみの権限によります。`--json` は `{"stopped": true}` を出力します。

### `cirquora version`
クライアントのバージョン、デーモンのバージョン（到達できる場合）、エンジンのバックエンドとバージョン、ビルドターゲットを表示します。`--json` に対応しています。デーモンなしでも動作します（終了コード 0。デーモンのフィールドは省略されます）。

## 使用例

以下の `rotate` の出力は、実際の Tor ネットワーク（Arti）上のプールで得た実物です。他の出力は、モックエンジン（偽の `198.18.x.x` の出口）を使うデーモンで生成したもので、そのためレイテンシが `0ms` になっています。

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

ホールシステムモード（テストと同様に、モックエンジンとモックヘルパーを使うデーモン。偽の `198.18.x.x` の出口）:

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

スクリプト: `--json` を指定しても、終了コードはエラーの種類を伝えるため、`cirquora rotate p1 || echo "rc=$?"` が使えます。（停止中のエンドポイントのローテーションは `endpoint is not running` で終了コード 1、未知の名前は終了コード 4 になります）。多数のエンドポイントの起動で、一部だけが起動した場合は、終了コード 10 を返します。`--json list` のオブジェクトの形は `{config, effective, status}` で、リッスンポートは `.config.listen_port` です。

## 安全に関する動作

- 破壊的なコマンドは、`--yes` がない限り確認を求めます。非対話モードで `--yes` がない場合は、終了コード 2 で失敗します。
- ループバック以外でのリッスンを有効にすることは、単一のフラグではできません。設定で定義された明示的なオプトインと auth フィールドが必要で、警告が表示されます。
