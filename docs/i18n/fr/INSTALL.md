# Installer Cirquora

> Traduit de l'original anglais : [INSTALL.md](../../../INSTALL.md). En cas de divergence, la version anglaise prévaut.

Il y a deux voies : télécharger un fichier prêt à l'emploi depuis la page Releases (le plus simple) ou le compiler vous-même à partir du code source. Choisissez-en une.

> Cirquora est en bêta (0.9.8). Les installeurs ne sont pas signés, donc macOS et Windows afficheront un avertissement au premier lancement. C'est normal, et l'étape 3 de la première voie explique comment le contourner.

## Sommaire

- [Voie 1 : télécharger une version](#voie-1--télécharger-une-version)
- [Voie 2 : compiler depuis les sources](#voie-2--compiler-depuis-les-sources)
  - [macOS](#macos)
  - [Linux](#linux)
  - [Windows](#windows)
- [Lancer et vérifier que ça marche](#lancer-et-vérifier-que-ça-marche)
- [Ligne de commande seule (sans fenêtre)](#ligne-de-commande-seule-sans-fenêtre)
- [Un problème est survenu](#un-problème-est-survenu)
- [Désinstaller](#désinstaller)

## Voie 1 : télécharger une version

1. Ouvrez la [page Releases](https://github.com/tnAnGel/Cirquora/releases) et prenez la version la plus récente. Si la page est vide, il n'y a pas encore de version : utilisez la [voie 2](#voie-2--compiler-depuis-les-sources).
2. Sous **Assets**, téléchargez le fichier correspondant à votre système :

   | Système | Fichier |
   |---|---|
   | macOS, Apple Silicon (M1 et suivants) | `cirquora-<version>-macos-arm64.dmg` |
   | macOS, Intel | `cirquora-<version>-macos-x86_64.dmg` |
   | Windows 10/11 | `cirquora-<version>-windows-x86_64-setup.exe` |
   | Linux, Debian/Ubuntu | `cirquora-<version>-linux-x86_64.deb` (ARM : `linux-arm64`) |
   | Linux, Fedora/openSUSE | `cirquora-<version>-linux-x86_64.rpm` |
   | Linux, tous | `cirquora-<version>-linux-x86_64.AppImage` |

   Vous ne savez pas quel Mac vous avez ? Menu Pomme → **À propos de ce Mac** : « Apple M1/M2/M3… » signifie arm64, « Intel » signifie x86_64.
3. Installez-le. Comme le fichier n'est pas signé, votre système demande une confirmation une seule fois :
   - **macOS :** ouvrez le DMG, glissez Cirquora dans Applications et essayez de l'ouvrir. Quand macOS refuse, allez dans **Réglages Système → Confidentialité et sécurité**, faites défiler vers le bas et cliquez sur **Ouvrir quand même**. Si le message dit que l'app est « endommagée », exécutez une fois ceci dans le Terminal, puis rouvrez-la :
     ```sh
     xattr -dr com.apple.quarantine /Applications/Cirquora.app
     ```
   - **Windows :** lancez le fichier d'installation. Quand « Windows a protégé votre ordinateur » apparaît, cliquez sur **Informations complémentaires → Exécuter quand même**.
   - **Linux :** pour un `.deb`, exécutez `sudo apt install ./cirquora-<version>-linux-x86_64.deb`. Pour un `.rpm`, exécutez `sudo dnf install ./cirquora-<version>-linux-x86_64.rpm`. Pour un AppImage, rendez-le exécutable et lancez-le :
     ```sh
     chmod +x cirquora-<version>-linux-x86_64.AppImage
     ./cirquora-<version>-linux-x86_64.AppImage
     ```
4. Facultatif : vérifiez le téléchargement. Placez `SHA256SUMS` de la même version à côté du fichier et exécutez `shasum -a 256 -c SHA256SUMS --ignore-missing` (macOS) ou `sha256sum -c SHA256SUMS --ignore-missing` (Linux). Les détails et la méthode pour Windows sont dans [docs/installing.md](../../installing.md).

## Voie 2 : compiler depuis les sources

Vous allez utiliser un terminal. Sous macOS, c'est **Terminal** (Applications → Utilitaires), sous Windows l'**Invite de commandes** ou PowerShell, sous Linux celui que vous avez. Copiez les commandes une par une ; les lignes qui commencent par `#` sont des commentaires.

### Ce qu'il faut d'abord

| Outil | Version | Comment l'obtenir |
|---|---|---|
| Git | quelconque | macOS : fourni avec les Command Line Tools ci-dessous. Linux : `sudo apt install git`. Windows : `winget install Git.Git`. |
| Rust | 1.94 ou plus récent | [rustup.rs](https://rustup.rs) : lancez l'installeur en une ligne indiqué là-bas, puis ouvrez un nouveau terminal. Vérifiez avec `rustc --version`. |
| Node.js | 20.19 ou plus récent, ou 22 LTS | [nodejs.org](https://nodejs.org) (le bouton LTS). Vérifiez avec `node --version`. Node 18 ne fonctionne pas. Seule l'application de bureau en a besoin. |

Ensuite, les éléments système, selon l'OS.

### macOS

```sh
xcode-select --install            # compilateurs et git ; ignorez si le message dit que c'est déjà installé
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
scripts/build.sh --yes
```

`--yes` autorise le script à installer lui-même les outils de compilation manquants (l'outil Tauri et les dépendances web). La première compilation est longue, car tout est compilé depuis zéro (15 à 30 minutes, c'est normal). Le script affiche une barre de progression à la place de la sortie de compilation ; le journal complet de chaque étape se trouve dans `dist/logs/`.

Résultat : `dist/<version>/macos-<arch>/` contient l'application (`Cirquora.app` et un `.dmg`), l'outil en ligne de commande `cirquora` et `cirquora-daemon`. Ouvrez l'application par double-clic, ou depuis le terminal :

```sh
open dist/*/macos-*/Cirquora.app
```

### Linux

Installez d'abord les paquets de compilation (Debian/Ubuntu ; pour les autres distributions, voir [docs/building.md](../../building.md)) :

```sh
sudo apt update
sudo apt install -y git curl build-essential pkg-config libwebkit2gtk-4.1-dev \
  libayatana-appindicator3-dev librsvg2-dev libgtk-3-dev libssl-dev libxdo-dev patchelf
```

Puis compilez :

```sh
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
scripts/build.sh --yes
```

Résultat : `dist/<version>/linux-<arch>/` contient `.deb`, `.AppImage` (et `.rpm` si `rpm` est installé), `cirquora` et `cirquora-daemon`. Installez le `.deb` comme dans la voie 1, ou lancez l'AppImage.

Pas besoin de fenêtre (un serveur, par exemple) ? Alors les paquets GTK et Node ne sont pas nécessaires. Voir [Ligne de commande seule](#ligne-de-commande-seule-sans-fenêtre).

### Windows

Windows n'a pas encore été testé, donc cette voie peut demander de petites corrections. Signalez tout ce qui échoue.

1. Installez les **Visual Studio Build Tools** avec la charge de travail « Développement Desktop en C++ » :
   ```bat
   winget install Microsoft.VisualStudio.2022.BuildTools
   ```
   Windows 11 a déjà le runtime WebView2 ; sous Windows 10, il faudra peut-être le prendre chez [Microsoft](https://developer.microsoft.com/microsoft-edge/webview2/).
2. Installez Rust (avec la chaîne d'outils MSVC, qui est celle par défaut) et Node.js comme dans le tableau ci-dessus, puis ouvrez une **nouvelle** Invite de commandes.
3. Compilez :
   ```bat
   git clone https://github.com/tnAnGel/Cirquora.git
   cd Cirquora
   scripts\build.bat --yes
   ```
   Résultat : `dist\<version>\windows-<arch>\` avec l'installeur (`.exe`, `.msi`), `cirquora.exe` et `cirquora-daemon.exe`. Les builds Windows n'ont pas de mode système complet, seulement le pool de proxys.

Si la compilation s'arrête avec une erreur « path too long » (chemin trop long), activez une fois les chemins longs : `git config --global core.longpaths true`, et clonez dans un dossier court comme `C:\src`.

### Autres options de compilation

```sh
scripts/build.sh --list                          # ce que cet ordinateur peut compiler
scripts/build.sh --component daemon,cli          # seulement les parties en ligne de commande (sans Node ni paquets GUI)
scripts/build.sh linux-x86_64 --component daemon,cli   # compilation croisée pour un autre système
scripts/build.sh check                           # formatage, lint et tous les tests
```

Plus de détails : [docs/building.md](../../building.md) et [docs/cross-compilation.md](../../cross-compilation.md).

## Lancer et vérifier que ça marche

1. Lancez l'application. Dans **Proxies → New proxy**, créez un proxy et démarrez-le (ou appuyez sur **Connect** sur **Home**). Attendez que son état soit *Running* et qu'il affiche une IP de sortie et un pays.
2. Copiez son adresse (par exemple `127.0.0.1:45801`) et essayez-la depuis un terminal :
   ```sh
   curl --proxy socks5h://127.0.0.1:45801 https://check.torproject.org/api/ip
   ```
   La réponse doit contenir `"IsTor":true`. Le `h` de `socks5h` compte : il fait passer aussi la résolution des noms par Tor.
3. Pour l'utiliser dans un navigateur ou un autre programme, saisissez la même adresse SOCKS5 dans les réglages de proxy de ce programme. Voir [docs/using-with-other-software.md](../../using-with-other-software.md).

Le **mode système complet** (tout le trafic de l'ordinateur) est expérimental et demande l'installation unique d'un helper avec un mot de passe administrateur. Lisez d'abord [docs/system-mode.md](../../system-mode.md). Il n'a été vérifié que sous Linux ; ne comptez pas encore dessus sous macOS ou Windows.

## Ligne de commande seule (sans fenêtre)

Pour un serveur ou un test rapide, vous n'avez pas besoin de l'application de bureau :

```sh
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon &         # démarre en arrière-plan dans ce terminal
target/release/cirquora status
```

L'exécuter comme service : [systemd et Docker dans docs/getting-started.md](../../getting-started.md).

## Un problème est survenu

| Symptôme | Solution |
|---|---|
| `command not found: cargo` ou `rustc` | Ouvrez un **nouveau** terminal après l'installation de Rust, ou exécutez `source ~/.cargo/env`. |
| `rustc` trop ancien, « requires rustc 1.94 » | `rustup update stable` |
| Erreurs Node ou Vite comme `styleText is not a function` | Node est trop ancien. Installez Node 20.19+ ou 22 LTS. |
| Linux : `Package webkit2gtk-4.1 was not found` | Les paquets GTK/WebKit de l'étape Linux manquent. |
| macOS : l'app « est endommagée » ou « ne peut pas être ouverte » | La commande `xattr` ou **Ouvrir quand même** de la voie 1, étape 3. |
| La compilation a échoué en cours de route | Ouvrez le journal indiqué dans l'erreur, `dist/logs/<step>.log` ; les dernières lignes donnent la cause. Relancez le script : les parties terminées sont réutilisées. |
| Mémoire insuffisante pendant l'édition de liens | Fermez les autres programmes ; avec moins de 8 Go de RAM, compilez seulement `--component daemon,cli`. |

Plus de détails : [docs/troubleshooting.md](../../troubleshooting.md). Si vous êtes toujours bloqué, ouvrez une [issue](https://github.com/tnAnGel/Cirquora/issues) avec l'OS, la commande et les dernières lignes du journal.

## Désinstaller

Supprimez l'application de la façon habituelle (Applications sous macOS, *Applications* sous Windows, `sudo apt remove cirquora` sous Linux). Si vous avez installé le service en arrière-plan pour le mode système complet, retirez-le d'abord depuis **Settings** dans l'application, ou exécutez `cirquora system restore` ; les étapes exactes sont dans [docs/installing.md](../../installing.md#uninstalling). Vos données (proxys et statistiques) sont conservées dans le dossier de données utilisateur indiqué là ; supprimez-le pour un nettoyage complet.
