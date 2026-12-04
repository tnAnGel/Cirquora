# Cirquora のインストール

英語の原文: [INSTALL.md](../../../INSTALL.md)

方法は 2 つあります。Releases ページから完成したファイルをダウンロードする（いちばん簡単）か、ソースコードから自分でビルドするかです。どちらか一方を選んでください。

> Cirquora はベータ版（0.9.8）です。インストーラーには署名がないため、macOS と Windows は初回起動時に警告を出します。これは想定どおりの動作で、方法 1 の手順 3 に回避のしかたを書いています。

## 目次

- [方法 1 リリースをダウンロードする](#方法-1-リリースをダウンロードする)
- [方法 2 ソースからビルドする](#方法-2-ソースからビルドする)
  - [macOS](#macos)
  - [Linux](#linux)
  - [Windows](#windows)
- [起動して動作を確認する](#起動して動作を確認する)
- [コマンドラインのみ（ウィンドウなし）](#コマンドラインのみウィンドウなし)
- [うまくいかないとき](#うまくいかないとき)
- [アンインストール](#アンインストール)

## 方法 1 リリースをダウンロードする

1. [Releases ページ](https://github.com/tnAnGel/Cirquora/releases)を開き、いちばん新しいバージョンを選びます。ページが空なら、まだリリースがありません。[方法 2](#方法-2-ソースからビルドする) を使ってください。
2. **Assets** から、お使いのシステム用のファイルをダウンロードします。

   | システム | ファイル |
   |---|---|
   | macOS、Apple Silicon（M1 以降） | `cirquora-<version>-macos-arm64.dmg` |
   | macOS、Intel | `cirquora-<version>-macos-x86_64.dmg` |
   | Windows 10/11 | `cirquora-<version>-windows-x86_64-setup.exe` |
   | Linux、Debian/Ubuntu | `cirquora-<version>-linux-x86_64.deb`（ARM: `linux-arm64`） |
   | Linux、Fedora/openSUSE | `cirquora-<version>-linux-x86_64.rpm` |
   | Linux、共通 | `cirquora-<version>-linux-x86_64.AppImage` |

   お使いの Mac がどちらか分からない場合は、Apple メニュー → **このMacについて** を開きます。「Apple M1/M2/M3…」なら arm64、「Intel」なら x86_64 です。
3. インストールします。ファイルに署名がないため、システムが一度だけ確認を求めます。
   - **macOS:** DMG を開き、Cirquora を「アプリケーション」にドラッグして、開いてみます。macOS に拒否されたら、**システム設定 → プライバシーとセキュリティ** を開き、下にスクロールして **このまま開く** をクリックします。アプリが「壊れている」と表示される場合は、ターミナルで次のコマンドを一度実行してから、もう一度開いてください。
     ```sh
     xattr -dr com.apple.quarantine /Applications/Cirquora.app
     ```
   - **Windows:** セットアップファイルを実行します。「Windows によって PC が保護されました」と表示されたら、**詳細情報 → 実行** をクリックします。
   - **Linux:** `.deb` なら `sudo apt install ./cirquora-<version>-linux-x86_64.deb` を実行します。`.rpm` なら `sudo dnf install ./cirquora-<version>-linux-x86_64.rpm` を実行します。AppImage は実行権限を付けて起動します。
     ```sh
     chmod +x cirquora-<version>-linux-x86_64.AppImage
     ./cirquora-<version>-linux-x86_64.AppImage
     ```
4. 任意: ダウンロードしたファイルを検証します。同じリリースの `SHA256SUMS` をファイルの隣に置き、`shasum -a 256 -c SHA256SUMS --ignore-missing`（macOS）または `sha256sum -c SHA256SUMS --ignore-missing`（Linux）を実行します。詳細と Windows での方法は [docs/installing.md](../../installing.md) にあります。

## 方法 2 ソースからビルドする

ターミナルを使います。macOS では **ターミナル**（アプリケーション → ユーティリティ）、Windows では **コマンドプロンプト** または PowerShell、Linux ではお使いのものです。コマンドは 1 行ずつコピーしてください。`#` で始まる行はコメントです。

### 先に必要なもの

| ツール | バージョン | 入手方法 |
|---|---|---|
| Git | 任意 | macOS: 下の Command Line Tools に含まれます。Linux: `sudo apt install git`。Windows: `winget install Git.Git`。 |
| Rust | 1.94 以上 | [rustup.rs](https://rustup.rs): 表示されている 1 行のインストーラーを実行し、新しいターミナルを開きます。`rustc --version` で確認できます。 |
| Node.js | 20.19 以上、または 22 LTS | [nodejs.org](https://nodejs.org)（LTS のボタン）。`node --version` で確認できます。Node 18 では動きません。必要なのはデスクトップアプリだけです。 |

そのうえで、OS ごとのシステム側の準備をします。

### macOS

```sh
xcode-select --install            # コンパイラと git。すでにインストール済みと表示されたら省略
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
scripts/build.sh --yes
```

`--yes` を付けると、足りないビルド用ツール（Tauri のツールと Web 側の依存関係）をスクリプトが自分でインストールします。初回のビルドは、すべてを一からコンパイルするため時間がかかります（15〜30 分は普通です）。スクリプトはビルドの細かい出力の代わりに進行バーを表示します。各ステップの完全なログは `dist/logs/` にあります。

結果: `dist/<version>/macos-<arch>/` に、アプリ（`Cirquora.app` と `.dmg`）、コマンドラインツール `cirquora`、`cirquora-daemon` ができます。アプリはダブルクリックするか、ターミナルから開きます。

```sh
open dist/*/macos-*/Cirquora.app
```

### Linux

まずビルド用のパッケージをインストールします（Debian/Ubuntu の場合。ほかのディストリビューションは [docs/building.md](../../building.md) を参照）。

```sh
sudo apt update
sudo apt install -y git curl build-essential pkg-config libwebkit2gtk-4.1-dev \
  libayatana-appindicator3-dev librsvg2-dev libgtk-3-dev libssl-dev libxdo-dev patchelf
```

次にビルドします。

```sh
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
scripts/build.sh --yes
```

結果: `dist/<version>/linux-<arch>/` に `.deb`、`.AppImage`（`rpm` があれば `.rpm` も）、`cirquora`、`cirquora-daemon` ができます。`.deb` は方法 1 と同じ手順でインストールするか、AppImage を実行してください。

ウィンドウが不要な場合（たとえばサーバー）は、GTK 関連のパッケージも Node も要りません。[コマンドラインのみ](#コマンドラインのみウィンドウなし)を参照してください。

### Windows

Windows はまだテストしていないため、この手順は多少の修正が必要になるかもしれません。うまくいかなかった点があれば報告してください。

1. 「C++ によるデスクトップ開発」ワークロード付きで **Visual Studio Build Tools** をインストールします。
   ```bat
   winget install Microsoft.VisualStudio.2022.BuildTools
   ```
   Windows 11 には WebView2 ランタイムが最初から入っています。Windows 10 では [Microsoft](https://developer.microsoft.com/microsoft-edge/webview2/) から入手が必要な場合があります。
2. 上の表のとおり Rust（MSVC ツールチェーン。これが既定です）と Node.js をインストールし、**新しい**コマンドプロンプトを開きます。
3. ビルドします。
   ```bat
   git clone https://github.com/tnAnGel/Cirquora.git
   cd Cirquora
   scripts\build.bat --yes
   ```
   結果: `dist\<version>\windows-<arch>\` に、インストーラー（`.exe`、`.msi`）、`cirquora.exe`、`cirquora-daemon.exe` ができます。Windows 版にはホールシステムモードがなく、プロキシプールのみです。

ビルドが「パスが長すぎる」エラーで止まる場合は、長いパスを一度だけ有効にします: `git config --global core.longpaths true`。また、`C:\src` のような短いフォルダーにクローンしてください。

### そのほかのビルドオプション

```sh
scripts/build.sh --list                          # このコンピューターでビルドできるもの
scripts/build.sh --component daemon,cli          # コマンドライン部分のみ（Node も GUI パッケージも不要）
scripts/build.sh linux-x86_64 --component daemon,cli   # 別のシステム向けのクロスビルド
scripts/build.sh check                           # フォーマット、lint、すべてのテスト
```

詳細: [docs/building.md](../../building.md) と [docs/cross-compilation.md](../../cross-compilation.md)。

## 起動して動作を確認する

1. アプリを起動します。**Proxies → New proxy** でプロキシを作成して開始します（または **Home** の **Connect** を押します）。ステータスが *Running* になり、出口 IP と国が表示されるまで待ちます。
2. そのアドレス（例: `127.0.0.1:45801`）をコピーし、ターミナルから試します。
   ```sh
   curl --proxy socks5h://127.0.0.1:45801 https://check.torproject.org/api/ip
   ```
   応答に `"IsTor":true` が含まれていれば成功です。`socks5h` の `h` は重要で、名前解決も Tor 経由にします。
3. ブラウザやほかのプログラムで使うには、そのプログラムのプロキシ設定に同じ SOCKS5 アドレスを設定します。[docs/using-with-other-software.md](../../using-with-other-software.md) を参照してください。

**ホールシステムモード**（コンピューターのすべての通信）は実験的な機能で、管理者パスワードによるヘルパーの一度きりのインストールが必要です。先に [docs/system-mode.md](../../system-mode.md) を読んでください。動作を確認できたのは Linux のみです。macOS と Windows では、まだ頼らないでください。

## コマンドラインのみ（ウィンドウなし）

サーバーや簡単なテストには、デスクトップアプリは必要ありません。

```sh
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon &         # このターミナルのバックグラウンドで起動
target/release/cirquora status
```

サービスとして動かす方法: [docs/getting-started.md の systemd と Docker](../../getting-started.md)。

## うまくいかないとき

| 症状 | 対処 |
|---|---|
| `command not found: cargo` または `rustc` | Rust をインストールしたあとで**新しい**ターミナルを開くか、`source ~/.cargo/env` を実行します。 |
| `rustc` が古い、"requires rustc 1.94" | `rustup update stable` |
| `styleText is not a function` のような Node や Vite のエラー | Node が古すぎます。Node 20.19 以上か 22 LTS をインストールしてください。 |
| Linux: `Package webkit2gtk-4.1 was not found` | Linux の手順にある GTK/WebKit パッケージが入っていません。 |
| macOS: アプリが「壊れている」または「開けない」 | 方法 1 の手順 3 にある `xattr` コマンド、または **このまま開く** を使います。 |
| ビルドが途中で失敗した | エラーに書かれたログ `dist/logs/<step>.log` を開きます。最後の数行に原因があります。スクリプトをもう一度実行してください。完了済みの部分は再利用されます。 |
| リンク中にメモリ不足になる | ほかのプログラムを閉じてください。RAM が 8 GB 未満なら、`--component daemon,cli` のみをビルドします。 |

詳細: [docs/troubleshooting.md](../../troubleshooting.md)。それでも解決しない場合は、OS、実行したコマンド、ログの最後の数行を添えて [issue](https://github.com/tnAnGel/Cirquora/issues) を立ててください。

## アンインストール

アプリは通常の方法で削除します（macOS は「アプリケーション」、Windows は「アプリ」、Linux は `sudo apt remove cirquora`）。ホールシステムモード用のバックグラウンドサービスをインストールした場合は、先にアプリの **Settings** から削除するか、`cirquora system restore` を実行してください。具体的な手順は [docs/installing.md](../../installing.md#uninstalling) にあります。データ（プロキシと統計）は、そこに記載のユーザーデータフォルダーに保存されています。完全に消すには、そのフォルダーを削除してください。
