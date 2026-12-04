> 英語の原文からの翻訳です。相違がある場合は英語版が優先されます。

# トラブルシューティング

まず症状を挙げ（症状ではなく質問から探す場合は [FAQ](faq.md)）、続いて考えられる原因を示します。*（未検証のプラットフォーム）* と記したものは、そのプラットフォームでの実行ではなく、コードやプラットフォームの文書を読んで得た内容です。動作確認済みなのは macOS のみです。

## 目次

- [最初の確認](#最初の確認)
- [CLI がデーモン未起動と報告する (終了コード 3)](#cli-がデーモン未起動と報告する-終了コード-3)
- [ポートが使用中](#ポートが使用中)
- [エンジンがブートストラップ中のまま止まる、または失敗する](#エンジンがブートストラップ中のまま止まるまたは失敗する)
- [C Tor: tor バイナリが見つからない](#c-tor-tor-バイナリが見つからない)
- [国の出口がない](#国の出口がない)
- [GeoIP データベースがない、または更新されない](#geoip-データベースがないまたは更新されない)
- [プール内の重複](#プール内の重複)
- [自分に見える IP が Cirquora の報告と異なる](#自分に見える-ip-が-cirquora-の報告と異なる)
- [接続が遅い、またはタイムアウトする](#接続が遅いまたはタイムアウトする)
- [大規模プールでの Too many open files (EMFILE)](#大規模プールでの-too-many-open-files-emfile)
- [Linux でのキーチェーンエラー](#linux-でのキーチェーンエラー)
- [ウィンドウが消えて戻せない (Linux, GNOME)](#ウィンドウが消えて戻せない-linux-gnome)
- [HTTP API が 401、403 を返す、または応答しない](#http-api-が-401403-を返すまたは応答しない)
- [Docker: `--read-only` のコンテナーが起動しない](#docker---read-only-のコンテナーが起動しない)
- [ホールシステムモード](#ホールシステムモード)
- [Statistics](#statistics)
- [プラットフォーム別の注意](#プラットフォーム別の注意)
- [FAQ](#faq)
- [バグの報告](#バグの報告)

## 最初の確認

```sh
cirquora version            # client and daemon versions, engine
cirquora status             # engine state and endpoint counts
cirquora list               # per-endpoint state, exit, UNIQUE column
cirquora logs -n 50 --level warn
```

UI では、Activity（レベルでフィルター）とインスペクターの *Last error* を確認します。エンドポイントが処理を行うのは、**エンジンが Ready** のときだけです。

## CLI がデーモン未起動と報告する (終了コード 3)

- ソケットで待ち受けているものがありません。`cirquora-daemon` を起動してください。Desktop モードでは、組み込みのマネージャーにソケットがないことに注意してください。CLI はデーモンと通信するため、Background 実行モードを使うか、デーモンを自分で起動します。
- ソケットが異なる: デーモン、CLI、アプリは同じソケットに合意している必要があります。両方に `--socket PATH` を渡すか、`CIRQUORA_SOCKET` を設定してください。
- `insecure socket location: directory ... must be owned by you with mode 0700`: ソケットのディレクトリは自分のもので、非公開でなければなりません（たとえば `chmod 700 /tmp/mydir`）。`/tmp` そのもののような共有ディレクトリは拒否されます。
- `CIRQUORA_SOCKET` は、デーモン、CLI、デスクトップアプリのすべてが読み取ります。どこでも優先順位は、`--socket` フラグ、次に `CIRQUORA_SOCKET`、次にユーザーごとの既定値です。
- `path must be shorter than SUN_LEN`: Unix ソケットのパスは、約 104 文字（macOS）または 108 文字（Linux）に制限されています。より短いパスを使ってください。
- クラッシュしたデーモンが残した古いソケットは、次回の起動時に片付けられます。同じソケットに対して別のデーモンが生きている場合、新しいデーモンは起動を拒否します。

## ポートが使用中

エラーコード `port_in_use`、CLI の終了コード 6（「local port conflict」）。

- 別の Cirquora エンドポイントがそのポートを使っています。ポートはアドレスごとに一意です。
- 別のプログラムが使用中です: `lsof -nP -iTCP:10801 -sTCP:LISTEN`（macOS、Linux）または `netstat -ano | findstr 10801`（Windows）。
- エンドポイントのダイアログで **Suggest free port**（IPC の `suggest_port`）を使います。10800 から上方向にスキャンします。
- 1024 未満のポートは、仕様として拒否されます。
- Windows *（未検証のプラットフォーム）*: Hyper-V/WSL がポート範囲を予約することがあります（`netsh int ipv4 show excludedportrange protocol=tcp`）。その範囲内ではバインドに失敗し、どのプログラムも使っていなくても、Cirquora は競合として報告します。

## エンジンがブートストラップ中のまま止まる、または失敗する

Overview に *Bootstrapping NN%* または *Failed: reason* と表示されます。`cirquora status` でも同じです。

- 初回の起動ではディレクトリ情報をダウンロードします。数秒から 1 分程度は正常です（私たちの実行ではコールドスタートで 6-8 秒）。Arti のブートストラップのタイムアウトは 180 秒です。
- Tor ネットワークへの接続を確認してください。多くの企業ネットワークや一部の国のネットワークは Tor をブロックします。Cirquora には**ブリッジもプラガブルトランスポートもない**ため、それを回避できません。
- 時計のずれは Tor のコンセンサス検証を壊します。システム時刻を確認してください。
- Arti は状態を `<data_dir>/arti` に保持します。1 つの状態ディレクトリは、同時に 1 つのクライアントしか使えません。同じデータディレクトリで 2 つのデーモンを動かすと競合します（`LocalResourceAlreadyInUse`）。
- `cirquora logs --component engine` を読み、さらに詳しい情報が必要なら、デーモンを `--log debug` で実行してください。
- 最後の手段: デーモンを停止し、`<data_dir>/arti`（または `ctor`）を退避してから、再度起動します。破棄されるのは Tor がキャッシュしたディレクトリの状態だけで、エンドポイントは失われません。

## C Tor: tor バイナリが見つからない

C Tor バックエンドには `tor` の実行ファイル（>= 0.4.7）が必要です。インストールし（Homebrew の `brew install tor`、またはお使いのディストリビューションのパッケージ）、`PATH` または `CIRQUORA_TOR_BIN=/absolute/path/to/tor` で見つかるようにしてください。見つからない場合、エンジンは対処方法を示すメッセージとともに *Failed* で終了します。修正してから、再度エンジンを起動してください。Cirquora は、通常の実行ファイルではない `tor` や、誰でも書き込める `tor` を拒否します。`cirquora config set engine arti` で元に戻せます。

## 国の出口がない

`no exit relay available for geo policy`（コード `no_exit_for_policy`、CLI の終了コード 8）。エンドポイントは停止または failed のままで、そのリスナーは開きません。

- その国には、現時点で使える出口リレーがないのかもしれません。Locations にはエンジンが報告する利用可否が表示されます。一部のコードには単に出口がありません（実機テストでは `ZZ`、`VA` がこのように失敗しました。これは意図したフェイルクローズの動作です）。
- 小さな国には出口が少なく、strict なポリシーでは余裕がほとんどなく、一意性も難しくなります。
- **strict** を外すと、エンジンは別の出口にフォールバックできます（警告をログに記録します）。または、許可リストを広げてください。
- Arti は、複数の国を許可していても、エンドポイントごとに 1 か国を使います。C Tor はリストをネイティブにサポートします。
- エンジンは Ready でなければなりません。それまでは、利用可否は空ではなく不明です。

## GeoIP データベースがない、または更新されない

データベースは自動的にダウンロードされ、更新されます。`cirquora geoip status` または Settings -> Network -> GeoIP database で確認できます。

- 「waiting for Tor」: 最初のダウンロードは Tor 経由で行われ、Tor クライアントの準備が整い次第始まります（**Stop engine** で停止していない限り、クライアントはオンデマンドで起動されます）。エンジンを起動するか、ブートストラップが終わるまでお待ちください。
- ネットワークのメッセージを伴う `error`: GitHub（`raw.githubusercontent.com`）が Tor の出口から到達できないか、お使いの環境でブロックされている可能性があります。自動的に再試行します（5 分から始まり、最大 6 時間まで延びます）。Tor から何日も到達できない場合は、**Download path** を Direct に切り替えられますが、その場合 GitHub にお使いの IP アドレスが見えることを承知しておいてください。
- 「not a valid GeoIP database」/「older than the installed one」: サーバーが使えないものを返しました。現在のデータベースはそのまま保持されます。
- 最初からやり直すには、アプリを終了して `<data dir>/geoip/` を削除してください。
- データベースができるまでは、出口の国は Tor エンジン自身のテーブルから取得され、都市と ASN は空のままです。

## プール内の重複

`dup` バッジ（`cirquora list` では `DUP`）は、別の serving エンドポイントが同じ出口IPを計測したことを意味します。

- 起動後や Tor のサーキット変更の後の数秒間は正常です。`unique_exit` がオン（既定）であれば、Cirquora は新しい方のエンドポイントを自動的にローテーションします。
- `degraded` と *could not obtain a unique exit IP* のまま重複が続く場合: プールが、そのエンドポイントの国ポリシーで利用できる出口の数より大きくなっています。プールを小さくするか、ポリシーを広げるか、共有を受け入れてください。
- そのエンドポイントで `unique_exit` がオフ（インスペクターに *Unique exit IP: Off* と表示）か、エンドポイントが **sticky** です（sticky のエンドポイントは決して譲りません）。
- 一意性はベストエフォートです。README の[限界](README.md#一意性の仕組みとその限界)を参照してください。**New IP** を押すと、もう一度試行を強制できます。
- 同じ /16 の中の異なる IP は、Cirquora にとって重複ではありません。異なるネットワークが必要な場合、それは Cirquora が計測する範囲の外です。

## 自分に見える IP が Cirquora の報告と異なる

Cirquora が報告する出口IPは、プローブ、つまりエンドポイント自身の分離キーを使った小さなリクエストから得られたものです。アプリケーションの接続は別のサーキットを使うことがあります。Tor は定期的にサーキットを置き換え、ローテーションの影響を受けるのは新しい接続だけです。ある実機の実行では、Arti エンドポイント経由の `curl` が、直前のプローブ結果とは異なる IP から出ていきましたが、HTTP CONNECT エンドポイントでは一致しました。報告された IP は観測値として扱い、`curl --socks5-hostname 127.0.0.1:PORT https://check.torproject.org/api/ip` で確認してください。新しいプローブは `health_interval_secs` ごとに行われます。

## 接続が遅い、またはタイムアウトする

Tor は直接接続より遅く、サーキットごとにばらつきがあります（ある実機の実行では、プローブのレイテンシは 0.7 秒から 10 秒近くまで。これはベンチマークではありません）。遅いエンドポイントで **New IP** を試し、出口の国を確認して、同時実行数を下げてください。名前をローカルで解決する `socks5`（`socks5h` ではない）のクライアントは、Tor でしか解決できない名前で失敗することがあります。`socks5h` を使ってください。接続数の上限（`max_connections_per_endpoint` 512、`max_connections_total` 8192）を超える接続は拒否されます。UDP はプロキシされません。

## 大規模プールでの Too many open files (EMFILE)

すべてのエンドポイントは待ち受けソケットであり、すべての接続がさらにディスクリプターを使います。システムによっては、既定のソフトリミットが低く（macOS のシェルや GUI アプリは 256 から始まることが多く、多くの Linux は 1024）、数百エンドポイントのプールでは `EMFILE`／「Too many open files」で失敗することがあります。accept ループはバックオフしますが、エンドポイントが起動に失敗することがあります。

- Unix では、デーモンは起動時にソフトリミットをハードリミットまで（65535 を上限として）引き上げ、`limits.max_endpoints` が収まらない場合は、分かりやすいメッセージとともに起動を拒否します。ハードリミットが低い場合は、引き上げてください。デーモンを起動するシェルで `ulimit -n 65536`、systemd ユニットでは `LimitNOFILE=`（サンプルのユニットは 65536 を設定）、Docker では `--ulimit nofile=65536:65536` を使います。
- macOS はプロセスごとのディスクリプターを `kern.maxfilesperproc` で制限しています。非常に大きなプールでは `launchctl limit maxfiles` が必要になることがあります。
- Windows にはソケットのディスクリプター制限がありません *（未検証のプラットフォーム）*。
- 計測値: 1000 個のモックエンドポイントがアイドル時に 1015 個のディスクリプターを使いました（[performance.md](../../performance.md)）。実際のトラフィックでは、さらに増えます。

## Linux でのキーチェーンエラー

稼働中の Secret Service がないシステム（ヘッドレスサーバー、コンテナー、gnome-keyring や KWallet のない最小構成のウィンドウマネージャー）では、パスワード付きのエンドポイントを保存すると、キーチェーン/Secret Service のエラーで失敗します *（未検証のプラットフォーム）*。

- Secret Service プロバイダー（gnome-keyring、Secret Service 連携付きの KeePassXC、KWallet）をインストールし、ロックを解除してください。
- ヘッドレスのデーモンでは、代わりに環境変数を使います。デーモンを起動する前に `CIRQUORA_SECRET_<REF>` を設定してください。[設定](configuration.md#シークレット)を参照してください。
- 認証なしのループバックエンドポイントには、シークレットはまったく必要ありません。

macOS Keychain と Windows Credential Manager は、追加の設定なしで動作します（Windows は未検証）。

## ウィンドウが消えて戻せない (Linux, GNOME)

**Close to tray** がオンの場合、ウィンドウを閉じると隠れます。標準の GNOME は、AppIndicator 拡張機能がないとトレイアイコンを表示しないため、クリックできるものが何もない場合があります *（未検証のプラットフォーム）*。「AppIndicator and KStatusNotifierItem Support」拡張機能をインストールするか、**Close to tray** をオフにしてください（既定ではオフです）。Linux の libappindicator では、トレイの左クリックイベントは発生しません。トレイメニュー（Show / Hide、Start all、Stop all、Quit）を使ってください。

## HTTP API が 401、403 を返す、または応答しない

[HTTP API](../../api.md) は、`http-api` フィーチャー付きでビルドしたデーモンにのみ存在し、`api_enabled` が true の場合にだけ動作します（`cirquora config set api_enabled true` の後にデーモンを再起動してください）。その場合、ログに `local HTTP API enabled` と出ます。`127.0.0.1`（IPv4）の `api_port`（既定 17650）で待ち受けます。

- **401** `unauthorized`: `Authorization: Bearer <token>` がない、または間違っています。トークンは `<data_dir>/api-token` または `CIRQUORA_API_TOKEN` です（16 文字未満の値は無視され、ファイルが使われます）。
- **403** `unexpected Host header`: `Host` は、ポート付きの `127.0.0.1:<port>`、`localhost:<port>`、`[::1]:<port>` のいずれかでなければなりません。それを書き換えるリバースプロキシやポート転送は、意図的に拒否されます。
- OpenAPI ファイルにあるパスでの **404**: その操作はまだ計画中です（`x-status: planned`）。
- **接続拒否**: フィーチャーがコンパイルされていない、`api_enabled` がオフ、ポートが異なる、または `[::1]` を使っています。

## Docker: `--read-only` のコンテナーが起動しない

`cannot bind IPC endpoint: Read-only file system`。IPC 層は、一時ディレクトリに小さなファイルを作って自分のユーザー id を知るため、`--read-only` のルートファイルシステムには書き込み可能な `/tmp` が必要です。`docker run` のコマンドに `--tmpfs /tmp`（または `/run/cirquora` の tmpfs と合わせて `-e TMPDIR=/run/cirquora`）を追加してください。compose ファイルでは、`tmpfs:` に `/tmp` を追加します。[getting-started.md](getting-started.md#docker) のコマンドはすでにそうなっています。linux/amd64 と linux/arm64 で確認しました（[linux-verification.md](../../linux-verification.md)）。ホストからエンドポイントに到達する話は別の問題です。エンドポイントはコンテナーの内側のループバックで待ち受けます。

## ホールシステムモード

ガイドと完全な表: [system-mode.md](system-mode.md#トラブルシューティング)。ホールシステムモードは実験的で、Linux のコンテナーラボでのみ検証されています。よくある状況は次のとおりです。

| 症状 | 原因と対処 |
|---|---|
| **ヘルパーがない**: `helper_missing`、CLI の終了コード 11、「the network helper (cirquora-netd) is not reachable」 | 権限を持つヘルパーがインストールされていない、動作していない、またはソケットのパスが異なります。何も変更されていません。インストールするか（[system-mode-install.md](../../system-mode-install.md)。Home 画面が案内します）、そのサービスを起動するか、`CIRQUORA_NETD_SOCKET` を正しいソケットに向けてください。ヘルパーはまだどのパッケージにも同梱されていません。ソースビルドで `cirquora-netd` と `cirquora-restore` を用意する必要があります。 |
| **ネットワークがブロックされた**: Home に Blocked と表示され、アプリケーションにネットワークがない | 保護がオンで Tor が使えない（稼働中のレーンなし）、またはクラッシュや、接続中に停止したデーモンによってルールが残っています。これはバグではなく、キルスイッチが働いている状態です。レーンが復旧するまで数秒待ち、**Refresh circuits** / `cirquora system refresh` を試し、`cirquora logs --component system` を読んでください。ただネットワークを元に戻したいだけなら、**Restore network**（Home のバナー、Settings、トレイ）または `cirquora system restore` を使ってください。 |
| **リストアの後** | 再度接続するまで、実際の IP がすべてのアプリケーションに露出します。他の何かがまだ通信をブロックしている場合は、`cirquora system restore --dry-run` で削除される内容を確認し、ルールを再追加する VPN やファイアウォール管理ツールがないか確認してください。 |
| **デーモンなしでのリストア** | `cirquora system restore` は、デーモンが応答しないことを検出し、単体のリストアのコードを自分で実行します（管理者権限が必要です。Linux と macOS では `sudo cirquora system restore --yes`、Windows では昇格したプロンプト）。単体の `cirquora-restore` バイナリも同じことを行います。どちらも起動できない場合は、リストアツールに同梱された `RESTORE.txt` を参照してください。 |
| **C Tor: リレーのリストが不完全**: `relay_list_incomplete` | キルスイッチは、エンジンが通知するリストを使って、Tor がそのリレーに到達することを許可します。Arti はダイヤルする前にすべてのリレーを通知しますが（正確）、C Tor はそれができないため、保護がオンの場合、接続は拒否されます。Arti を使う（`cirquora config set engine arti`）か、`cirquora system connect --accept-incomplete-relay-list` でその 1 回の接続に限ってより弱い許可を受け入れてください（リストにないリレーはブロックされるため、可用性が損なわれます）。[relay-allowlist.md](../../relay-allowlist.md) を参照してください。 |
| `direct_egress_feature` | ある設定が、デーモン自身の通信を Tor の外に出そうとしています（`geoip_update_via=direct`）。`tor` に戻してください。 |
| `protection_unavailable`（終了コード 12） | ヘルパーがキルスイッチをインストールまたは検証できません（`nft` や `pfctl` の欠如、権限、未対応のプラットフォーム）。接続は意図的に拒否されます。 |
| デーモンやアプリの停止後にインターネットがない | 保護がオンの場合は設計どおりです。接続中の通常のシャットダウンでも、キルスイッチはカーネルに残ります。デーモンを起動して接続するか、リストアしてください。 |
| `engine stop` が拒否される | ホールシステムモードが接続されています。先に `cirquora system disconnect` を実行してください。 |
| 何も動かないが、保護は Armed と表示される | Tor は動いていますが、接続先が UDP（QUIC、VoIP）や IPv6 を使うか、Tor の出口をブロックしています。UDP と IPv6 は設計上ブロックされます。別のアプリケーションで、そのサイトを HTTPS で試してください。 |
| LAN のプリンターや NAS に到達できない | `system.lan_exempt` がオフか、デバイスがプライベート範囲の外にあります。 |
| macOS または Windows | バックエンドは実際のシステムで一度も実行されていません。そこでの問題は想定内のものとして扱い、リストアツールを使ってください。見たことを報告してください。 |

## Statistics

- Statistics 画面に収集がオフと表示される場合: `cirquora config set stats.enabled true`（または Statistics 画面の下部にある設定ブロック）。
- カードが空の場合: 出口IPはプローブが計測した後に表示されます。最初の起動から数分待ってください。
- 「Tor network now: no data」: エンジンがコンセンサスの事実を報告しませんでした（モックエンジンと、まだブートストラップされていないクライアントは報告しません）。
- 出口IPごとのトラフィックが合計と合わない場合: 計測された出口がないエンドポイントのバイト数は、合計にのみ数えられます（[トラフィックの帰属のしかた](statistics.md#トラフィックが出口ipに帰属される仕組み)）。

## プラットフォーム別の注意

- **macOS**: 署名またはノータリゼーションされていないビルドは、許可するまで Gatekeeper にブロックされます（System Settings -> Privacy & Security）。署名済みのリリースはまだありません。
- **Windows** *（ここでは一度も実行していません）*: デスクトップアプリには WebView2 ランタイムが必要です。未署名のビルドには SmartScreen が警告を出します。IPC のパイプは保護された ACL（現在のユーザーと SYSTEM）を使います。コンパイルのみ確認しています。
- **Linux** *（デーモンと CLI はコンテナーで実行。実際のデスクトップセッションはなし）*: デスクトップビルドには WebKitGTK 4.1 と appindicator ライブラリが必要です。AppImage には FUSE（または展開）が必要です。

## FAQ

[faq.md](faq.md) に移動しました。Cirquora とは何か、一意性の保証、制限、バックエンド、セキュリティとプライバシー、プラットフォームとアップデートについてです。

## バグの報告

次の情報を添えて issue を作成してください。OS とバージョン、`cirquora version` の出力、エンジン（Arti または C Tor）、行った操作、`cirquora logs` の該当行または **Export diagnostics** のバンドル（先に内容を確認してください。エンジンの状態、設定、最近のイベントは含まれますが、トラフィックやパスワードは含まれません）。セキュリティ上の問題は、公開の issue を作成せず、[SECURITY.md](../../../SECURITY.md) に従ってください。
