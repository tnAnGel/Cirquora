> 英語の原文からの翻訳です。相違がある場合は英語版が優先されます。

# ホールシステムモード（ユーザーガイド）

ホールシステムモード（whole-system mode）は、**このコンピューターのすべての TCP 通信**を Tor 経由にし、DNS を Tor 経由で応答し、
**IP 露出保護（IP exposure protection）**をオンにしている場合は、直接接続にフォールバックするくらいなら、ネットワークを遮断します。
従来の**プロキシプール**モード（アプリケーションが自分から使うローカルのプロキシエンドポイント）と並んで存在します。

設計: [system-mode-architecture.md](../../system-mode-architecture.md)。
まだ漏れうるもの: [system-mode-threat-model.md](../../system-mode-threat-model.md)。ヘルパーのインストール:
[system-mode-install.md](../../system-mode-install.md)。

## 目次

- [ステータス：何が検証済みで何が未検証か](#ステータス何が検証済みで何が未検証か)
- [仕組み](#仕組み)
- [有効にする](#有効にする)
- [IP 露出保護の説明](#ip-露出保護の説明)
- [レーン](#レーン)
- [設定](#設定)
- [コマンドラインと API](#コマンドラインと-api)
- [制限：何を保護しないか](#制限何を保護しないか)
- [トラブルシューティング](#トラブルシューティング)
- [復旧：ネットワークを元に戻す](#復旧ネットワークを元に戻す)

## ステータス：何が検証済みで何が未検証か

| 部分 | 実行して検証済み | 未検証 |
|---|---|---|
| デーモン、IPC、CLI の連携（connect、レーン、`lane:N` ソースを持つ統計、blocked/復旧、restore、設定の検証、`helper_missing`、シャットダウン、auto-connect） | はい: **モック**のヘルパーバックエンド、メモリ内の TUN、モックの Tor エンジンを使ったデーモンのテスト（実際のネットワーク変更はなし） | - |
| モックのヘルパーとメモリ内の TUN を使い、オーケストレーターを通した実際の Tor（Arti） | はい。1 回だけ穏やかに実行（開発ノートを参照） | 長時間のソーク |
| Linux のファイアウォール/ルーティング/DNS（nftables、ポリシールーティング） | はい。コンテナーラボで（[system-mode-linux.md](../../system-mode-linux.md) を参照） | すべてのリーク経路に対するパケットキャプチャによる証明、ブート/アップデートの競合 |
| macOS（pf、utun、`networksetup`）と Windows（WFP、Wintun）のバックエンド | コンパイル、ドライランとユニットテストのみ | **実際のシステムでは一度も実行していません**。まだ頼らないでください |
| ヘルパーからデーモンへの TUN デバイスの引き渡し | はい（unix）: デーモンのテストは、モックバックエンドを持つヘルパーサーバーに対して、実際の unix ソケット上で実際の `NetdClient` を使います。ディスクリプターは `SCM_RIGHTS` として届き、採用され、ヘルパーが TUN を再作成した後に再度取得されます | 実際のマシンでの実際の権限を持つヘルパーを使うデーモン（一度も実行していません）。Windows のデータパイププロバイダー（`HelperPipeProvider`）はコンパイルできますが、一度も実行していません |

1 回の実機実行（RUN、2026-12-04）: 公開 Tor ネットワーク上の実際の Arti エンジン、netd の**モック**ヘルパー（このマシンのファイアウォール、ルート、DNS は一切変更されません）、
メモリ内の TUN、プロセス内のデーモンに対する `cirquora` CLI
（`cargo run -p cirquora-daemon --example live_system_cli`）。connect コマンドの約 16 秒後に 8 本のレーンがすべて稼働し、
状態は `degraded (2/8)` から `connected` になり、TUN -> スタック -> レーン -> Tor を通して取得した 1 回の HTTP リクエストは `HTTP/1.1 200 OK` を返し、
`disconnect` の後でモックのヘルパーはクリーンでした。実行の最後の CLI の出力（出口IPは実際の Tor の出口です）:

```console
$ cirquora system status
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
Exit countries: AT, DE, FR, NL, SE, UA, US
Latency:      3046 ms (median of live lanes)
Flows:        0 active
Traffic:      in 888 B, out 56 B
Blocked UDP:  0 packet(s) (Tor cannot carry UDP)
$ cirquora system lanes
LANE  STATE    EXIT IP          CC  LATENCY  FLOWS  IN     OUT   IP AGE  DUP
0     healthy  192.42.116.143   NL  3276 ms  0      888 B  56 B  15s     -
1     healthy  185.220.101.169  DE  3088 ms  0      0 B    0 B   15s     -
2     healthy  109.70.100.13    AT  2034 ms  0      0 B    0 B   16s     -
3     healthy  203.55.81.1      FR  2324 ms  0      0 B    0 B   16s     -
4     healthy  204.8.96.168     US  3005 ms  0      0 B    0 B   16s     -
5     healthy  193.218.118.128  UA  3460 ms  0      0 B    0 B   12s     -
6     healthy  171.25.193.132   SE  4768 ms  0      0 B    0 B   15s     -
7     healthy  45.66.35.40      NL  1671 ms  0      0 B    0 B   14s     -
```

「サポート対象」とは、テストレポートがそれを証明していることを意味します。執筆時点で、日常使用が証明されているプラットフォームはありません。
ホールシステムモードは**実験的**なものとして扱ってください。

## 仕組み

```
 アプリケーション ──TCP──▶ TUN デバイス ──▶ ユーザー空間 TCP スタック ──▶ レーン（8-22 個の Tor アイデンティティの 1 つ） ──▶ Tor ──▶ 出口
      │                                   │
      └──DNS（ポート 53）───────────────▶ Cirquora が Tor 経由で応答（出口が名前を解決）
```

* **デーモン**は管理者権限なしで動作します。ネットワークに対するすべての変更（ファイアウォールのルール、TUN、ルート、リゾルバー）は、
  それができる唯一のプロセスである、権限を持つ小さな**ヘルパー**（helper）`cirquora-netd` が行います。デーモンはローカルソケットでヘルパーに接続します
  （既定は、Linux では `/run/cirquora-netd/netd.sock`、macOS では `/var/run/cirquora-netd/netd.sock`、
  Windows では `\\.\pipe\cirquora-netd`。環境変数 `CIRQUORA_NETD_SOCKET` で上書きできます）。
* **順序は不変条件**です。最初にブロックのルールがインストールされ、次に TUN とルートがインストールされ、
  その後で初めて通信が Tor を流れます。切断はその逆順です。その間に直接通信が許可される瞬間はありません。
* UDP は Tor で運べないためブロックされます（ステータスの「Blocked UDP」カウンターがその量を示します）。IPv6 は既定で
  ブロックされます。
* 出口が見るのは IP アドレスではなく名前です。アプリケーションが Cirquora 経由で名前を解決した場合、接続は出口で
  その**名前**に対して行われます。

## 有効にする

1. **ヘルパーを一度インストールする**（管理者権限が必要です。アプリは最初の connect で説明します）。
   [system-mode-install.md](../../system-mode-install.md) を参照してください。ヘルパーがないと、すべての system コマンドはエラー
   `helper_missing` で失敗し、**何も変更されません**。
2. デーモン（`cirquora-daemon`、またはそれを内蔵するデスクトップアプリ）を起動します。
3. 接続します。

   ```console
   $ cirquora system connect              # whole-system, 12 lanes (or the saved count), protection ON
   $ cirquora system connect --lanes 16
   $ cirquora system status
   ```

   `connect` は、ルールと TUN がインストールされて**計測された**時点で戻り、その後レーンを待ちます。デスクトップアプリの Home
   画面は、大きなボタン 1 つで同じことを行います。
4. 任意: `auto_connect`（設定 `system.auto_connect`）は、最後に接続したモードがホールシステムモードだった場合、デーモンの起動時に
   ホールシステムモードを復元します。

保存されるモード（`system.mode`）は最後に接続したモードです（デスクトップのボタンと `auto_connect` がそれを再利用します。モードなしの IPC コマンド `system_connect` も同様です）。`cirquora system connect --mode proxy-pool` は、代わりに
エンジンと設定済みのすべてのプロキシエンドポイントを起動します（ヘルパーは不要です）。

## IP 露出保護の説明

保護は、OS のファイアウォール内の**キルスイッチ**（kill switch）です。ホールシステムモードがオンで、保護が**オン**（既定）の間:

* マシンから直接出ていくことが許される通信は、ループバック、TUN デバイス、ローカルネットワーク（`lan_exempt` の場合）、
  そして Cirquora 自身の Tor リレーへの接続だけです。
* Tor が使えないとき（起動中、クラッシュ、すべてのレーンが停止）、ヘルパーは**トンネルもブロック**します。アプリケーションは
  ネットワークを持たない状態（「Blocked」）になります。これはバグではなく、保護が働いている状態です。あなたの実際の IP アドレスは
  誰にも見えません。
* 状態は実際のルールから**計測**され、仮定されることはありません。ルールをインストールまたは検証できない場合、接続は
  失敗し、成功を装うことはありません。
* ルールは OS のカーネル内にあります。**アプリ、デーモン、ヘルパーのクラッシュ後も維持され**、（設計として）接続中のデーモンの通常のシャットダウン後も維持されます。
  再接続、切断、または `cirquora system restore` を実行するまで、マシンはブロックされたままです。デーモンは停止時にこれをログに記録し、
  ステータスには保護が `blocking` と表示されます。

保護が**オフ**の場合: Tor の障害は何もブロックしません。警告が表示され、猶予期間の後にトンネルが取り外されて直接通信が使えるようになります。
**その場合、Tor が落ちている間は実際の IP アドレスが露出します。** オフにするには常に明示的な確認が必要で（CLI では `--yes`、アプリではダイアログ）、
Tor が不健全なためにネットワークがブロックされている間は拒否されます（代わりにネットワークをリストアしてください）。

接続中の変更は、隙間なく反映されます。保護をオンにするときは先にルールが武装され、オフにするときは、
トンネルが通信を運んだままルールが取り除かれます。

## レーン

**レーン**（lane）は、このモードの永続的な Tor アイデンティティで、独自のサーキットと、Tor が許す範囲で独自の出口IPを持ちます。
**8〜22** 個のレーン（既定は 12）を選べます。範囲外の値は、どこでも（設定、IPC、CLI、UI）拒否されます。新しい TCP
接続は、稼働中のレーンに分散されます（`sticky`: 同じ宛先は同じレーンを維持、または `round_robin`）。停止したレーンは、指数的な待ち時間を挟んで
新しいアイデンティティに置き換えられます。レーンは能動的なプローブで監視され、表示されるすべてのフィールド
（出口IP、国、レイテンシ）は計測値です。

状態: **Connected** = すべてのレーンが稼働中、**Degraded** = 一部が稼働中、**Blocked** = 稼働中のレーンなし（保護がブロック）。
`cirquora system refresh [lane...]`（「New IP」）は、選んだレーンまたはすべてのレーンに新しいアイデンティティを与えます。2 つのレーンが
同じ出口IPになることはあり、その場合は `DUP` と表示されます（出口を決めるのは Tor であり、一意性はベストエフォートです）。

## 設定

`cirquora config get system` / `cirquora config set system.<field> <value>`（または Settings 画面）。インポートしたプロファイルが
これらを変更することはありません。

| フィールド | 既定値 | 意味 |
|---|---|---|
| `mode` | `proxy_pool` | 最後に選んだモード |
| `ip_protection` | `true` | キルスイッチ |
| `lanes` | 12 | 8-22 |
| `dispatch` | `sticky` | `sticky` または `round_robin` |
| `lane_rotation_secs` | なし | この間隔ごとに各レーンのアイデンティティを置き換える（60 以上） |
| `lan_exempt` | `true` | プライベート範囲は Tor とブロックを迂回する |
| `ipv6` | `block` | `block` または `route` |
| `udp` | `block` | `block` のみ |
| `exit_countries` | 空 | すべてのレーンの出口の国の許可リスト |
| `auto_connect` | `false` | デーモンの起動時に接続する |

接続中に**その場で**適用されるもの: `lanes`、`dispatch`、`lane_rotation_secs`（新しいプールが起動し、サービス提供を始めた時点で
入れ替わります。隙間はありません）。**次回の接続**で適用されるもの: `ipv6`、`udp`、`lan_exempt`、`exit_countries`。`ip_protection` は
`system protection on|off` で変更します（接続中に保護をオフにしてしまう設定の編集は拒否されます）。

### デーモンのその他のネットワーク利用

デーモンがネットワーク上で行うそれ以外のことも、このモードではすべて Tor 経由になります。唯一の例外は、`geoip_update_via` を自分で `direct` に設定した場合の
GeoIP データベースの更新です。これは**直接**接続し（ヘルパーはデーモン自身の通信を許可します）、GeoIP のホストに実際の IP を見せてしまいます。
そのため保護が**オン**の場合、デーモンは**拒否**します。`connect` は `direct_egress_feature` で失敗し（何もインストールされません）、
接続中に設定を変更するとステータスに同じエラーが表示され、更新処理自身のダイヤルも拒否されます。保護が**オフ**の場合は、
接続のたび、およびそのような更新のたびに、アクティビティログで警告するだけです。既定の `tor` のままにしてください。

### リレーのリストが不完全な Tor エンジン（C Tor）

キルスイッチは、Tor 自身の接続を、プロセスの識別と、エンジンが通知するリレーアドレスのリストで許可します
（[relay-allowlist.md](../../relay-allowlist.md)）。Arti エンジンは、ダイヤルする前にすべてのアドレスを通知します（正確なリスト）。C Tor エンジンは
それができず、そのリストはベストエフォートです。保護がオンの場合、そのようなエンジンでの接続は**拒否**されます（`relay_list_incomplete`）。
`cirquora system connect --accept-incomplete-relay-list`（または IPC コマンド `system_connect` の `accept_incomplete_relay_list`）は、
その 1 回の接続に限ってこれを受け入れます。**これはキルスイッチを弱めます**（リストにないリレーへの Tor の接続はファイアウォールにブロックされるため、
可用性が損なわれます。プラットフォームがエンジンを識別で照合できない場合、許可は宛先のみになります）。保存されることはなく、
警告としてログに記録され、`auto_connect` がこれを使うことは決してありません。

## コマンドラインと API

```console
cirquora system connect [--mode whole-system|proxy-pool] [--lanes N] [--no-protection] [--accept-incomplete-relay-list] [--no-wait] [--yes]
cirquora system disconnect [--restore-network]
cirquora system status [--json]
cirquora system lanes [--json]
cirquora system refresh [<lane-id>...]
cirquora system restore [--dry-run] [--platform linux|macos|windows] [--yes]
cirquora system protection on|off [--yes]
```

完全なリファレンス: [cli.md](cli.md#cirquora-system)。ローカルの IPC コマンド: `system_status`、`system_connect{mode?, accept_incomplete_relay_list?}`、
`system_disconnect{restore_network?}`、`system_restore`、`system_set_protection{enabled, confirmed?}`、
`system_refresh_lanes{ids?}`。イベント（トピック `system`）: `system`（完全な `SystemStatus`。1 秒あたり最大 4 回）と
`system_blocked`。エラーコード: `helper_missing`、`protection_unavailable`、`confirmation_required`、`wrong_state`、
`netd_failed`、`unsupported`、`relay_list_incomplete`、`direct_egress_feature`、および通常の `invalid_config`。任意のループバック HTTP API には、読み取り専用のルートが 1 つあります。
`GET /v1/system/status`（[api.md](../../api.md)）。接続と保護スイッチは、意図的に HTTP では公開されていません。

### TUN の引き渡しとドリフト

ヘルパーが TUN インターフェースを作成します（`prepare`）。その後、デーモンは netd のリクエスト `tun_handoff` で、ヘルパーからパケットデバイスを
受け取ります（unix: ファイルディスクリプターは専用の接続で `SCM_RIGHTS` として運ばれ、macOS では `Utun` フレーミング、Linux では
`Raw`。`crates/cirquora-daemon/src/system.rs` の `HelperFdSource`）。Windows ではヘルパーが Wintun のセッションを保持し、
認証付きのデータパイプを提供します。デーモンは `HelperPipeProvider`（`into_pipe`。コンパイル確認のみで、Windows では一度も実行していません）でそれを採用します。メモリ内のテストは、これを
`MemTun` に置き換えます。デーモンのテストでは、実際の unix ソケット上で、ヘルパーサーバー（モックバックエンド）に対して実際のクライアントも動かします。

ヘルパーが TUN の再作成を報告するたびに、ディスクリプターは再度要求されます。コントローラーは、ヘルパーの `reconcile` を
定期的に（`Timing::reconcile_interval`、30 秒）、スリープからの復帰後（壁時計のジャンプ）、そして
`Manager::system_network_changed()`（デスクトップシェルのような、プラットフォームのネットワーク監視向け）で実行し、ルート、DNS、キルスイッチを
修復し、`tun_recreated` の後にはスタックを停止して新しいディスクリプターを取得します。ヘルパーはさらに独自の
ループを実行します（`netd.json` の `reconcile_secs`。インストーラーが 10 秒として書き込み、`engine_uids` でエンジンのアカウントを固定します）。macOS では
デーモンがプラン内でデバイスに `utun9` と名付けます（utun デバイスの名前はカーネルが付けます。ヘルパーは単なる `utun` を拒否します）。実行時の
保護スイッチはヘルパーに記憶されるため、後の修復は保護がオフでも動作します。

## 制限：何を保護しないか

短縮版です。完全なリストは [system-mode-threat-model.md](../../system-mode-threat-model.md#9-honest-limits-what-whole-system-mode-does-not-do) にあります。

* **Tor Browser ではありません。** アプリケーションはフィンガープリント（ユーザーエージェント、フォント、canvas、TLS、タイムゾーン、言語）を保持します。
  WebRTC は、ページにローカルのインターフェースアドレスを明かすことがあります。ログイン済みのアカウントと Cookie は、IP が何であれあなたを特定します。
* **出口リレーは宛先と暗号化されていない通信を見ます。** HTTPS などのエンドツーエンドの暗号化を使ってください。
* 両端を監視する攻撃者による**トラフィック相関**への防御はありません。レーンを増やしても変わりません。
* **UDP は動作せず**（QUIC/HTTP3、VoIP、ゲーム、LAN 外の NTP）、**IPv6 は既定でブロック**されます。Tor の出口を
  ブロックするサービスは、あなたをブロックします。
* **保護されないもの:** ブリッジされた仮想マシン、他のデバイス（このコンピューターにテザリングしたスマートフォン、ルーター）、そして
  このコンピューターのパケット経路を使わないすべてのもの。ローカルの管理者や、エンジンのアカウントとして動作するプロセスは、
  保護を迂回できます。
* プロバイダーは、あなたが Tor を使っていることを見られます（ブリッジは役立ちますが、完全には隠せません）。

## トラブルシューティング

| 症状 | 原因と対処 |
|---|---|
| `helper_missing` / 終了コード 11 | ネットワークヘルパーがインストールされていない、動作していない、またはソケットのパスが異なります。インストールするか（[system-mode-install.md](../../system-mode-install.md)）、`CIRQUORA_NETD_SOCKET` を設定してください。何も変更されていません。 |
| `relay_list_incomplete` | エンジン（C Tor）が接続先のリレーをすべて列挙できず、保護がオンです。Arti エンジンを使うか、`--accept-incomplete-relay-list` でその 1 回の接続に限ってより弱い許可を受け入れてください。 |
| `direct_egress_feature` | ある設定が、デーモン自身の通信を Tor の外に出そうとしています（`geoip_update_via=direct`）。`tor` に戻すか、保護をオフにしてください。何も変更されていません。 |
| `protection_unavailable` / 終了コード 12 | ヘルパーがここでキルスイッチをインストールまたは検証できません（権限、`nft`/`pfctl` の欠如、未対応のプラットフォーム）。接続は意図的に拒否されており、メッセージが原因を示します。 |
| connect 時の `tun: ...` エラー | ヘルパーから TUN デバイスを受け取れませんでした（ディスクリプターの引き渡しの失敗）。保護がオンの場合、ネットワークはブロックされたままです。`cirquora system restore` を実行するか、ヘルパーを修正して再度接続してください。 |
| ステータスが `BLOCKED` で、アプリケーションにネットワークがない | Tor が使えません（稼働中のレーンなし）。これは保護です。復旧（Tor が数秒間安定すること）を待ち、`cirquora system refresh` を試し、`cirquora logs --component system` を確認してください。ネットワークが変わった場合（新しい Wi-Fi）、少し時間がかかることがあります。 |
| ステータスが `connecting (0/N lanes up)` のまま | Tor クライアントがブートストラップ中か、ネットワークがありません。ブロックされたネットワークではブリッジが必要な場合があります（このモードではまだ対象外です）。 |
| `wrong_state` / 終了コード 13 | コマンドが状態に合っていません（接続中の connect、切断中の refresh、変更中の保護の切り替え）。 |
| Tor クライアントを停止できない | ホールシステムモードが接続されている間、`engine stop` は拒否されます。先に `cirquora system disconnect` を実行してください。 |
| デーモンの停止後にインターネットがない | 設計どおりです。保護がオンの場合、通常のシャットダウンでもキルスイッチは残ります。デーモンを起動して接続するか、`cirquora system restore` を実行してください。 |
| LAN のプリンター/NAS に到達できない | `system.lan_exempt` がオフか、デバイスがプライベート範囲の外にあります。 |
| VPN が動作している | 2 つのトンネル製品を組み合わせないでください。脅威モデルの V8 を参照してください。 |

ログ: `cirquora logs --component system`。デーモンをフォアグラウンドで動かす場合は `RUST_LOG=debug` を設定してください。

## 復旧：ネットワークを元に戻す

推奨される順に:

1. `cirquora system disconnect`（通常の方法。逆順で、安全です）。
2. `cirquora system restore`（緊急用）: Cirquora のすべてのルール、ルート、TUN デバイス、DNS の上書きを削除します。いつでも、
   繰り返し実行しても安全です。**その後は、実際の IP がすべてのアプリケーションに露出します。** 確認を求めます（省略するには `--yes`）。
   **デーモンなしで動作します**: デーモンが応答しない場合、コマンドは単体のツール
   `cirquora-restore` と同じコードを直接実行し、そのことを伝えます（その場合は管理者権限が必要です）。`--dry-run` は削除される内容を表示するだけで、
   何も変更せず、何にも接続しません（`--platform` で他のプラットフォームのコマンドを表示できます）。
3. 単体の `cirquora-restore` バイナリ（デーモンもヘルパーの状態も不要。[system-mode-install.md](../../system-mode-install.md#5-the-emergency-binary-cirquora-restore) を参照）。
4. デスクトップアプリ: Blocked バナーとトレイメニューの **Restore network** ボタン。
5. 最後の手段として、マシンがツールをまったく起動できない場合: リストアのバイナリに同梱された `RESTORE.txt` のセーフモード向けのメモ。

アプリとヘルパーをアンインストールしても、すべてのルール、ルート、ドライバーは削除されます。
