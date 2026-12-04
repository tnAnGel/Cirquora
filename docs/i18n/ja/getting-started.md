> 英語の原文からの翻訳です。相違がある場合は英語版が優先されます。

# はじめに

Cirquora は**プレアルファ版でリリースはまだありません**。ソースからビルドして使います。このページでは、クリーンなチェックアウトから動作するローカルプロキシまでの手順を説明します。デスクトップアプリで動作確認済みなのは macOS（Apple Silicon）のみで、デーモンと CLI は Linux コンテナーでも実行しました。他のシステムの手順はビルドツールの文書に基づくもので、未検証と明記しています。

## 目次

- [必要なもの](#必要なもの)
- [OS ごとのインストール](#os-ごとのインストール)
- [パス 1 デスクトップアプリ](#パス-1-デスクトップアプリ)
- [パス 2 デーモンと CLI](#パス-2-デーモンと-cli)
- [Docker](#docker)
- [サービスとして実行する (systemd)](#サービスとして実行する-systemd)
- [最初のリクエスト](#最初のリクエスト)
- [データの保存場所](#データの保存場所)
- [アンインストール](#アンインストール)
- [次のステップ](#次のステップ)

## 必要なもの

| ツール | バージョン | 用途 |
|---|---|---|
| Rust | stable（`rust-toolchain.toml` を参照）。MSRV 1.94 | すべて |
| Node.js | 最新の LTS | デスクトップ UI |
| Tauri CLI | `^2`（`cargo install tauri-cli --version "^2" --locked`） | デスクトップアプリ |
| `tor` バイナリ、>= 0.4.7 | 任意 | C Tor バックエンドを選ぶ場合のみ |
| `curl` | 任意 | プロキシの動作確認 |

既定のバックエンドは **Arti** で、コンパイル時に組み込まれています。別途 Tor をインストールする必要はありません。

## OS ごとのインストール

| OS | 状態 | 備考 |
|---|---|---|
| macOS（Apple Silicon） | **検証済み**（開発プラットフォーム） | Xcode Command Line Tools。デーモン、CLI、デバッグ版のデスクトップビルドを実行しました。Intel macOS は未検証です。 |
| Linux（x86_64、ARM64） | デーモンと CLI を Debian 12 コンテナーで実行（実際の Arti。x86_64 はエミュレーション）。デスクトップアプリは Xvfb 下で起動。**実際のデスクトップセッションはなし** | C ツールチェーンと `pkg-config`。デスクトップアプリにはさらに WebKitGTK 4.1、libsoup 3、librsvg、appindicator の開発用パッケージが必要です（[Tauri 2 の前提条件](https://v2.tauri.app/start/prerequisites/)を参照）。デーモンと CLI には GUI 用パッケージは不要です。 |
| Windows 10/11（x86_64、ARM64） | クロスコンパイルのみ、**一度も実行していません** | デスクトップアプリには MSVC Build Tools と WebView2 ランタイムが必要です。IPC の名前付きパイプトランスポートは Windows で一度も実行されていません。 |

ビルド済みインストーラー（DMG、NSIS、MSI、AppImage、DEB、RPM）はリリースワークフローの対象ですが、**リリースはまだ公開されていません**。検証マトリクスは [installing.md](installing.md) と [release-process.md](../../release-process.md) を参照してください。

ソースを取得します。

```sh
git clone <repository-url> Cirquora
cd Cirquora
```

## パス 1 デスクトップアプリ

```sh
cd apps/desktop/ui && npm ci          # once
cd ../src-tauri
cargo install tauri-cli --version "^2" --locked   # once
cargo tauri dev                       # development window
cargo tauri build                     # platform bundle (see docs/building.md)
```

0. 任意: 最初の画面は **Home** です。*Proxy pool* を選んで **Connect** を押すと、エンジンとプロキシを 1 ステップで起動できます。*Whole system* には権限を持つヘルパー（helper）が必要で、実験的です（[system-mode.md](system-mode.md)）。
1. **Overview** を開き、**Start engine** を押します。初回の Arti のブートストラップには、数秒から 1 分弱かかります。
2. **Proxies -> New proxy** を開き、名前を付けて **Suggest free port** を押し、作成します。プール全体を作るには、**New proxy** の横の矢印 -> **New group of proxies...** で、最大 200 個を一度に作成できます（[プールの作成](user-guide.md#プールの作成)を参照）。
3. その行の再生アイコンを押します。ステータスは Starting、Ready、Healthy と進み、最初のプローブの後に出口IPと国が表示されます。
4. 行のメニューまたはインスペクターからエンドポイント（`127.0.0.1:PORT`）をコピーし、SOCKS5 または HTTP プロキシとして使います。

実行モード（Settings -> General）: **Desktop** ではウィンドウを閉じるとすべてのエンドポイントが停止します。**Background** ではエンドポイントを動かし続けるデーモンが起動し、ウィンドウは IPC 経由でそのデーモンと通信します。変更は次回の起動時に反映されます。全体の説明は[ユーザーガイド](user-guide.md)を参照してください。

## パス 2 デーモンと CLI

```sh
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon          # foreground; Ctrl-C or `cirquora daemon stop` to stop
```

別のターミナルで次を実行します。

```sh
alias cirquora=target/release/cirquora
cirquora status
cirquora config import pool.json        # create endpoints from a profile (see below)
cirquora start --all                    # also starts the Tor engine if it is stopped
cirquora list
```

`start --all` はエンドポイントごとに 1 行を出力します（`ok    pool-1 (127.0.0.1:10801) -> ready`）。数秒後、`list` は出口の国、出口IP、`unique` とともにそれらを `healthy` と表示します。`cirquora rotate pool-1` で 1 つをローテーションできます。このセクションと [CLI リファレンス](cli.md)のコマンドは、実際のデーモン（モックエンジン、偽の出口IP）に対して実行しました。

CLI にはエンドポイントを「作成する」コマンドはありません。エンドポイントは UI で作成するか、プロファイルをインポートして作成します。3 つのエンドポイントを持つ最小のプロファイルは次のとおりです。

```json
{"schema_version":1,"proxies":[
 {"id":"p1","name":"pool-1","listen_ip":"127.0.0.1","listen_port":10801,"protocol":"socks5"},
 {"id":"p2","name":"pool-2","listen_ip":"127.0.0.1","listen_port":10802,"protocol":"socks5"},
 {"id":"p3","name":"pool-3","listen_ip":"127.0.0.1","listen_port":10803,"protocol":"http_connect"}]}
```

先に `cirquora config validate pool.json` または `config import pool.json --dry-run` で検証してください。プロファイルのフィールドは[設定リファレンス](configuration.md)にあります。ポートは 1024 以上でなければなりません。

デーモンのフラグは `--data-dir`、`--engine`、`--tor-bin`、`--socket`、`--log`（RUST_LOG 構文）です。デーモン、CLI、デスクトップアプリはいずれも `CIRQUORA_SOCKET` を尊重するため（優先順位: `--socket` フラグ、次にこの環境変数、次にユーザーごとの既定値）、エクスポートした 1 つの変数ですべてが一致します。エンジンの既定は、設定に保存されているもの（新規インストールでは Arti）です。C Tor バックエンドを使うには、[バックエンドの選択](#バックエンドの選択)を参照してください。

### バックエンドの選択

```sh
cirquora config set engine c_tor     # or: arti
```

C Tor には、別途インストールした `tor` バイナリ（0.4.7 以降。`brew install tor`、`apt install tor` など）が必要です。Cirquora は次の順で探します。`cirquora-daemon --tor-bin PATH`（`--engine ctor` と併用。こちらはアンダースコアなしの綴りです）、環境変数 `CIRQUORA_TOR_BIN`（誰でも書き込める状態ではない実行ファイルへの絶対パス）、そして `PATH` です。見つからない場合、エンジンは起動時に *Failed* になり（例: `engine error: tor binary /nonexistent/tor: No such file or directory`）、`cirquora status` にそれが表示されます。エンドポイントは、修正してエンジンを再度起動するまで停止したままです。変更後はエンジンを停止して再度起動する（またはデーモンを再起動する）必要があります。C Tor は状態を `<data_dir>/ctor` に保存します。違いは README の[比較](README.md#arti-と-c-tor)にあります。

## Docker

```sh
docker build -t cirquora-daemon .
docker run -d --name cirquora --read-only --cap-drop ALL \
  --tmpfs /run/cirquora:uid=10001,gid=10001,mode=0700 \
  --tmpfs /tmp \
  -v cirquora-data:/var/lib/cirquora cirquora-daemon
docker exec cirquora cirquora --socket /run/cirquora/cirquora.sock status
```

イメージは uid 10001 で動作し、データディレクトリに `/var/lib/cirquora`、ソケットに `/run/cirquora/cirquora.sock` を使います。`cirquora status` を実行する `HEALTHCHECK` も備えています。Compose ファイルの例は [`deploy/docker-compose.example.yml`](../../../deploy/docker-compose.example.yml) です。

**ホストからエンドポイントに到達する。** エンドポイントは*コンテナーの内側*の `127.0.0.1` で待ち受けるため、ホストからは到達できません。ホストから使うには、エンドポイントにループバック以外のリッスンアドレスを `allow_external: true` と `auth` エントリ付きで設定し（パスワードはキーチェーン、または `CIRQUORA_SECRET_<REF>` から読み取られます。[設定](configuration.md#シークレット)を参照）、ポートを公開し、**公開したポートをホストのループバックにバインドする**必要があります（`-p 127.0.0.1:10801:10801`）。プロキシのポートをすべてのインターフェースで公開しないでください。Docker イメージは、（現在は開発専用の）モックエンジンで一度ビルドとスモークテストを行いました。コンテナー内で実際の Tor を使った実行は、ここでは検証していません。

## サービスとして実行する (systemd)

[`deploy/cirquora.service`](../../../deploy/cirquora.service) は堅牢化したユニットの例です。専用の `cirquora` ユーザー、`StateDirectory`、ソケット用の `RuntimeDirectory`、サンドボックスのオプションを備えています。**実際の systemd ホストでは実行されていません**。内容を確認し、`ExecStart` で使われているパスにバイナリを配置し、必要に応じて調整してください。

## 最初のリクエスト

`socks5h` を使います（`h` により curl はホスト名をプロキシに送るため、DNS は出口リレー（exit relay）で解決されます）。

```sh
curl --socks5-hostname 127.0.0.1:10801 https://check.torproject.org/api/ip
# {"IsTor":true,"IP":"..."}
```

HTTP CONNECT エンドポイントの場合: `curl -x http://127.0.0.1:10803 https://api.ipify.org`。その他のレシピ（ブラウザー、Python、Node、proxychains、コンテナー）は [using-with-other-software.md](using-with-other-software.md) にあります。

## データの保存場所

| OS | 既定のデータディレクトリ |
|---|---|
| macOS | `~/Library/Application Support/Cirquora` |
| Linux | `$XDG_DATA_HOME/cirquora`（通常は `~/.local/share/cirquora`） |
| Windows | `%APPDATA%\Cirquora` |

`CIRQUORA_DATA_DIR` またはデーモンの `--data-dir` で上書きできます。ここには `cirquora.db`（設定、エンドポイント、グループ、上限付きのアクティビティログ）、エンジンの状態（`arti/` または `ctor/`）、`api-token`（API を有効にした場合のみ）、デスクトップアプリでは `shell.json` が保存されます。IPC ソケットはユーザーごとのランタイムの場所（または `--socket`）にあります。`cirquora config path` は、CLI から見たこれらのパスを表示します。独自の `--data-dir` で起動したデーモンについては把握していない点に注意してください。

## アンインストール

デーモンを停止し（`cirquora daemon stop`）、アプリケーションとそのデータディレクトリを削除します。OS のキーチェーンに保存されたリスナーのパスワードはサービス名 `dev.cirquora.app` を使っているため、そのエントリは別途削除してください。

## 次のステップ

- [ユーザーガイド](user-guide.md): すべての画面（Home、Lanes、Statistics など）、一意な出口IPとローテーション、ジオプロファイル。
- [ホールシステムモード](system-mode.md)（実験的）: キルスイッチ付きでコンピューター全体を Tor 経由にします。権限を持つヘルパーが必要です。Linux のコンテナーラボでのみ検証されており、macOS と Windows では未検証です。
- [他のソフトウェアでプールを使う](using-with-other-software.md)。
- [トラブルシューティングと FAQ](troubleshooting.md)。
