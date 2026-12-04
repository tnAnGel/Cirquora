> 英語の原文からの翻訳です。相違がある場合は英語版が優先されます。

# インストール

ステータス: **リリースはまだありません。** Cirquora はプレアルファ版のため、ソースからビルドして使います（[getting-started.md](getting-started.md) と [building.md](../../building.md) を参照）。このページでは、何が公開される予定か、それをどう検証するか、そしてプラットフォームの検証マトリクスを定めます。下の表で「検証済み」と表示されるまでは、どのプラットフォームもサポート対象とは見なさないでください。ホールシステムモード（実験的）には、後述の独自のマトリクスがあります。

## 目次

- [検証マトリクス](#検証マトリクス)
- [ダウンロードの検証](#ダウンロードの検証)
- [プラットフォーム別の注意](#プラットフォーム別の注意)
- [ヘッドレス / Docker / systemd](#ヘッドレス--docker--systemd)
- [データの保存場所](#データの保存場所)
- [アンインストール](#アンインストール)

## 検証マトリクス

「検証済み」とは、リリースワークフローでビルドが生成され、そのプラットフォームの実機またはクリーンな VM にインストールされ、主要なシナリオ（デーモン/アプリの起動、エンドポイントの作成、モックまたは実際のバックエンドを通したリクエストのプロキシ、きれいな停止）が実行されたことを意味します。**インストーラーパッケージ**は、どのプラットフォームでも検証されていません。パッケージとは別に、macOS（Apple Silicon）ではソースビルドを実行しました。デーモン、CLI、実際のネットワークに対する両方の Tor バックエンド、そしてデバッグ版のデスクトップビルドです。

| プラットフォーム | アーキテクチャ | パッケージ | ステータス |
|---|---|---|---|
| Windows 10/11 | x86_64 | NSIS、MSI | 未検証 |
| Windows 11 | ARM64 | NSIS、MSI | 未検証 |
| macOS | Apple Silicon | DMG | ヘッドレスでビルドし、DMG をマウントし、コピーからアプリを起動し、エンジンが Ready に到達し、きれいに終了。アドホック署名のみ（[macos-verification.md](../../macos-verification.md) を参照）。パッケージ化されたアプリでのプロキシ経由のエンドポイントは未確認 |
| macOS | Intel | DMG | 未検証 |
| Linux | x86_64 | AppImage、DEB、RPM | エミュレーション下のクリーンな amd64 コンテナー（Debian 12、Ubuntu 24.04、Fedora。AppImage は展開）でビルドとインストールを行い、アプリは Xvfb 下で起動して Arti をブートストラップ。**実際の x86_64 ハードウェアも実際のデスクトップセッションもなし**（[linux-verification.md](../../linux-verification.md)） |
| Linux | ARM64 | AppImage、DEB、RPM | DEB をビルド（Debian 12 arm64 コンテナー、15.7 MiB）し、インストール相当のバイナリを Xvfb 下で起動。AppImage と RPM は未検証 |
| Linux | x86_64 | ヘッドレスのデーモンバイナリ | macOS からクロスビルドし、amd64 コンテナーでもビルド。クリーンなコンテナーで実際の Arti により実行（2 つのエンドポイント経由で `IsTor:true`）。実機では未実施 |
| Linux | ARM64 | ヘッドレスのデーモンバイナリ | Debian 12 コンテナーで、ソースビルド、CLI、モックエンジン、実際の Arti の実行を検証（root と非特権ユーザーの両方）。パッケージなし |
| Docker | linux/arm64 と linux/amd64 | イメージ | 両方でビルドし、healthy で起動（amd64 はエミュレーション）。`--read-only` には `--tmpfs /tmp` が必要。コンテナー経由の実際の Tor の通信は未テスト |

### Linux パッケージの内容

**DEB と RPM にはデスクトップのバイナリだけ**が含まれます（`/usr/bin/cirquora-desktop`、アイコン、desktop ファイル、GStreamer プラグイン）。`cirquora` CLI、`cirquora-daemon`、ホールシステムのヘルパー（`cirquora-netd`、`cirquora-restore`）は含まれ**ません**。インストールしても `cirquora` は PATH 上にありません。CLI とデーモンをソースからビルドする（`cargo build --release --locked -p cirquora-daemon -p cirquora-cli`）か、`scripts/build.sh` で得たバイナリを使ってください。デスクトップアプリは独自のマネージャーを内蔵しているため、デーモンなしで動作します。CLI にはデーモンが必要なので、別途インストールした `cirquora-daemon` を使う Background の実行モードにしてください（[getting-started.md](getting-started.md)）。パッケージのメンテナー欄はプレースホルダーです。

### ホールシステムモードのマトリクス（実験的）

ヘルパーはまだどのパッケージにも含まれていません。[system-mode-install.md](../../system-mode-install.md) と [system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources) を参照してください。

| プラットフォーム | バックエンド | ステータス |
|---|---|---|
| Linux | nftables、ポリシールーティング、`ip tuntap` | Docker のリークラボ（Debian 12、パケットキャプチャのオラクル）で実行して検証。インストーラースクリプトはコンテナーで確認。**実際のマシンや NIC では未実施**（[system-mode-linux.md](../../system-mode-linux.md)） |
| macOS | pf、utun、`networksetup` | コンパイル、ドライランとユニットテストのみ。**実際のシステムでは一度も実行していません**（[system-mode-macos.md](../../system-mode-macos.md)） |
| Windows | WFP、Wintun | コンパイル、フィクスチャとドライランのテストのみ。**一度も実行していません**（[system-mode-windows.md](../../system-mode-windows.md)） |

## ダウンロードの検証

各リリースには `SHA256SUMS` と CycloneDX の SBOM（Rust と npm）が含まれる予定です。

```sh
sha256sum -c SHA256SUMS --ignore-missing      # Linux
shasum -a 256 -c SHA256SUMS --ignore-missing  # macOS
Get-FileHash .\Cirquora_x64-setup.exe -Algorithm SHA256   # Windows PowerShell
```

ファイルの隣に公開されるチェックサムは、破損から保護するものであり、侵害されたリリースページからは保護しません。コード署名（Windows の Authenticode、Apple のノータリゼーション）は、対応する認証情報が実際に使われた場合にのみ、リリースノートに記載されます。

## プラットフォーム別の注意

- **Windows**: Tauri アプリは WebView2 ランタイムに依存します。未署名のビルドは SmartScreen の警告を引き起こします。
- **macOS**: 署名またはノータリゼーションされていないビルドは、明示的に許可するまで Gatekeeper にブロックされます。
- **Linux**: AppImage には FUSE（または展開）が必要です。DEB/RPM には WebKitGTK 4.1 のランタイムパッケージが必要です（DEB は `libwebkit2gtk-4.1-0`、`libgtk-3-0`、`libayatana-appindicator3-1` を宣言しています）。D-Bus のセッションバスがない場合、アプリは警告をログに記録し、単一インスタンス保護なしで起動します。Secret Service（GNOME Keyring/KWallet/KeePassXC）がない場合、プロキシの認証情報をキーチェーンに保存することは、対処方法を示すメッセージとともに失敗するため、`CIRQUORA_SECRET_<REF>` を使ってください。`XDG_RUNTIME_DIR` が未設定の場合、IPC ソケットは `/tmp/cirquora-<uid>/` にフォールバックします。

## ヘッドレス / Docker / systemd

例は `deploy/`（`cirquora.service`、`docker-compose.example.yml`）にあります。Docker イメージは arm64 と amd64 でビルドして起動しました（Arti エンジンがブートストラップしました）。`--read-only` のコンテナーには `--tmpfs /tmp` が必要です。systemd ユニットは `systemd-analyze verify` を通過し、systemd 付きの Debian 12 コンテナー（arm64。Rosetta のドロップインでエミュレートした amd64）で動作しましたが、実際の systemd ホストでは実行されていません。ユーザーレベルのユニットは `deploy/cirquora.user.service`、macOS の LaunchAgent インストーラーは `scripts/macos/install-service.sh`（検証済み）です。[service-install.md](../../service-install.md) を参照してください。注意点:

- コンテナー: コンテナー内のループバックにはホストから到達できません。ポートをホストに公開するとエンドポイントがループバックの外に公開されるため、認証付きの明示的な外部アクセスのオプトインが必要です（[design-notes.md](../../design-notes.md#security-boundaries) を参照）。公開したポートは、ホスト側で `127.0.0.1` にバインドしてください。
- 非特権ユーザーとして実行してください。systemd ユニットはサンドボックスのオプションを適用します。

## データの保存場所

実行時に、プラットフォームの慣習に従って決定されます（macOS では Application Support、Windows では `%APPDATA%`、Linux では XDG ディレクトリ）。`CIRQUORA_DATA_DIR` で上書きできます。`cirquora config path` は、CLI から見たパスを表示します（[getting-started.md](getting-started.md#データの保存場所)を参照）。

## アンインストール

アプリケーションとそのデータディレクトリを削除します。OS のキーチェーンに Cirquora のサービス名で保存されたシークレットは、別途削除してください。ホールシステムのヘルパーをインストールした場合は、先に切断する（または `cirquora system restore` を実行する）か、その後ヘルパーのアンインストーラー（`scripts/system/uninstall-linux.sh`、`uninstall-macos.sh`、または Windows 用のスクリプト）を実行してください。これは、何かを削除する前にネットワークを元に戻します（[system-mode-install.md](../../system-mode-install.md)）。
