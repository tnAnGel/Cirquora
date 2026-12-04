# Premiers pas

> Traduit de l'original anglais ; en cas de divergence, la version anglaise fait foi.

Cirquora est **en pré-alpha et n'a pas encore de versions publiées** : vous le compilez depuis les sources. Cette page vous mène d'un dépôt fraîchement cloné à un proxy local fonctionnel. Seul macOS (Apple Silicon) a été vérifié pour l'application de bureau ; le démon et la CLI ont aussi été exécutés dans des conteneurs Linux ; pour les autres systèmes, les étapes sont celles que documente l'outillage de build, signalées comme non testées.

## Sommaire

- [Ce dont vous avez besoin](#ce-dont-vous-avez-besoin)
- [Installation selon le système d'exploitation](#installation-selon-le-système-dexploitation)
- [Voie 1 : application de bureau](#voie-1--application-de-bureau)
- [Voie 2 : démon et CLI](#voie-2--démon-et-cli)
- [Docker](#docker)
- [Exécuter comme service (systemd)](#exécuter-comme-service-systemd)
- [Votre première requête](#votre-première-requête)
- [Emplacement des données](#emplacement-des-données)
- [Désinstallation](#désinstallation)
- [Étapes suivantes](#étapes-suivantes)

## Ce dont vous avez besoin

| Outil | Version | Pour |
|---|---|---|
| Rust | stable (voir `rust-toolchain.toml`) ; MSRV 1.94 | tout |
| Node.js | LTS actuelle | interface de bureau |
| Tauri CLI | `^2` (`cargo install tauri-cli --version "^2" --locked`) | application de bureau |
| binaire `tor`, >= 0.4.7 | optionnel | uniquement si vous choisissez le backend C Tor |
| `curl` | n'importe laquelle | essayer le proxy |

Le backend par défaut est **Arti**, qui est compilé dans l'application ; aucune installation de Tor séparée n'est nécessaire.

## Installation selon le système d'exploitation

| Système | État | Remarques |
|---|---|---|
| macOS (Apple Silicon) | **Vérifié** (plateforme de développement) | Xcode Command Line Tools. Le démon, la CLI et un build de bureau en mode debug ont été exécutés. macOS Intel : non testé. |
| Linux (x86_64, ARM64) | Démon et CLI exécutés dans des conteneurs Debian 12 (Arti réel ; x86_64 sous émulation) ; application de bureau démarrée sous Xvfb ; **aucune session de bureau réelle** | Une chaîne d'outils C et `pkg-config` ; l'application de bureau nécessite en plus les paquets de développement WebKitGTK 4.1, libsoup 3, librsvg et appindicator (voir les [prérequis de Tauri 2](https://v2.tauri.app/start/prerequisites/)). Le démon et la CLI n'ont besoin d'aucun paquet d'interface graphique. |
| Windows 10/11 (x86_64, ARM64) | Compilation croisée uniquement, **jamais exécuté** | MSVC Build Tools et le runtime WebView2 pour l'application de bureau. Le transport IPC par named pipe n'a jamais été exécuté sous Windows. |

Les installeurs précompilés (DMG, NSIS, MSI, AppImage, DEB, RPM) sont visés par le workflow de publication, mais **aucune version n'a été publiée**. Voir [installing.md](installing.md) pour la matrice de vérification et [release-process.md](../../release-process.md).

Récupérez les sources :

```sh
git clone <repository-url> Cirquora
cd Cirquora
```

## Voie 1 : application de bureau

```sh
cd apps/desktop/ui && npm ci          # une seule fois
cd ../src-tauri
cargo install tauri-cli --version "^2" --locked   # une seule fois
cargo tauri dev                       # fenêtre de développement
cargo tauri build                     # bundle de la plateforme (voir docs/building.md)
```

0. Facultatif : le premier écran est **Home**. Choisissez *Proxy pool* et appuyez sur **Connect** pour démarrer le moteur et vos proxys en une seule étape. *Whole system* nécessite le helper privilégié et est expérimental ([system-mode.md](system-mode.md)).
1. Ouvrez **Overview** et appuyez sur **Start engine**. Arti s'amorce (bootstrap) en quelques secondes à moins d'une minute lors d'un premier lancement.
2. Ouvrez **Proxies -> New proxy**, donnez-lui un nom, appuyez sur **Suggest free port**, puis créez-le. Pour tout un pool, utilisez la flèche à côté de **New proxy** -> **New group of proxies...** et créez-en jusqu'à 200 d'un coup (voir [créer un pool](user-guide.md#créer-un-pool)).
3. Appuyez sur l'icône de lecture sur sa ligne. L'état passe par Starting, Ready, Healthy ; l'IP de sortie et le pays apparaissent après la première sonde.
4. Copiez le point de terminaison (`127.0.0.1:PORT`) depuis le menu de la ligne ou l'inspecteur et utilisez-le comme proxy SOCKS5 ou HTTP.

Mode d'exécution (Settings -> General) : **Desktop** arrête tous les points de terminaison lorsque vous fermez la fenêtre ; **Background** démarre un démon qui les maintient en fonctionnement, et la fenêtre dialogue alors avec lui par IPC. Une modification s'applique au prochain démarrage. Pour la visite complète, voir le [guide utilisateur](user-guide.md).

## Voie 2 : démon et CLI

```sh
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon          # premier plan ; Ctrl-C ou `cirquora daemon stop` pour arrêter
```

Dans un autre terminal :

```sh
alias cirquora=target/release/cirquora
cirquora status
cirquora config import pool.json        # crée les points de terminaison à partir d'un profil (voir ci-dessous)
cirquora start --all                    # démarre aussi le moteur Tor s'il est arrêté
cirquora list
```

`start --all` affiche une ligne par point de terminaison (`ok    pool-1 (127.0.0.1:10801) -> ready`) ; quelques secondes plus tard, `list` les montre `healthy` avec pays de sortie, IP de sortie et `unique`. Renouvelez-en un avec `cirquora rotate pool-1`. Les commandes de cette section et de la [référence de la CLI](cli.md) ont été exécutées contre un vrai démon (moteur simulé, fausses IP de sortie).

La CLI n'a pas de commande « créer un point de terminaison » : les points de terminaison se créent dans l'interface ou en important un profil. Un profil minimal avec trois points de terminaison :

```json
{"schema_version":1,"proxies":[
 {"id":"p1","name":"pool-1","listen_ip":"127.0.0.1","listen_port":10801,"protocol":"socks5"},
 {"id":"p2","name":"pool-2","listen_ip":"127.0.0.1","listen_port":10802,"protocol":"socks5"},
 {"id":"p3","name":"pool-3","listen_ip":"127.0.0.1","listen_port":10803,"protocol":"http_connect"}]}
```

Validez-le d'abord avec `cirquora config validate pool.json` ou `config import pool.json --dry-run`. Les champs du profil sont décrits dans la [référence de configuration](configuration.md). Les ports doivent être supérieurs ou égaux à 1024.

Les options du démon sont `--data-dir`, `--engine`, `--tor-bin`, `--socket`, `--log` (syntaxe RUST_LOG). Le démon, la CLI et l'application de bureau respectent tous `CIRQUORA_SOCKET` (priorité : l'option `--socket`, puis la variable, puis la valeur par défaut propre à l'utilisateur), de sorte qu'une seule variable exportée les maintient d'accord. Le moteur prend par défaut celui enregistré dans les réglages (Arti sur une installation neuve). Pour utiliser le backend C Tor, voir [Choisir un backend](#choisir-un-backend).

### Choisir un backend

```sh
cirquora config set engine c_tor     # ou : arti
```

C Tor nécessite un binaire `tor` installé séparément (0.4.7 ou plus récent ; `brew install tor`, `apt install tor`, ...). Cirquora le cherche, dans cet ordre, à `cirquora-daemon --tor-bin PATH` (à utiliser avec `--engine ctor`, qui écrit le moteur sans le tiret bas), dans la variable d'environnement `CIRQUORA_TOR_BIN` (un chemin absolu vers un exécutable non inscriptible par tous), puis dans le `PATH`. S'il est absent, le moteur se termine à l'état *Failed* au démarrage, par exemple `engine error: tor binary /nonexistent/tor: No such file or directory`, et `cirquora status` l'affiche ; les points de terminaison restent arrêtés jusqu'à ce que vous corrigiez et redémarriez le moteur. Arrêtez puis démarrez le moteur (ou redémarrez le démon) après avoir changé de backend. C Tor garde son état dans `<data_dir>/ctor`. Les différences figurent dans la [comparaison](README.md#arti-ou-c-tor) du README.

## Docker

```sh
docker build -t cirquora-daemon .
docker run -d --name cirquora --read-only --cap-drop ALL \
  --tmpfs /run/cirquora:uid=10001,gid=10001,mode=0700 \
  --tmpfs /tmp \
  -v cirquora-data:/var/lib/cirquora cirquora-daemon
docker exec cirquora cirquora --socket /run/cirquora/cirquora.sock status
```

L'image s'exécute avec l'uid 10001, utilise `/var/lib/cirquora` comme répertoire de données et `/run/cirquora/cirquora.sock` comme socket, et possède un `HEALTHCHECK` qui exécute `cirquora status`. Un exemple de fichier Compose est [`deploy/docker-compose.example.yml`](../../../deploy/docker-compose.example.yml).

**Atteindre les points de terminaison depuis l'hôte.** Les points de terminaison écoutent sur `127.0.0.1` *à l'intérieur du conteneur*, ce que l'hôte ne peut pas atteindre. Pour les utiliser depuis l'hôte, vous devez donner au point de terminaison une adresse d'écoute hors boucle locale avec `allow_external: true` et une entrée `auth` (le mot de passe est lu dans le trousseau ou depuis `CIRQUORA_SECRET_<REF>`, voir [configuration](configuration.md#secrets)), publier le port, et **lier le port publié à la boucle locale de l'hôte** (`-p 127.0.0.1:10801:10801`). Ne publiez pas les ports proxy sur toutes les interfaces. L'image Docker a été construite et testée en fumée une fois avec le moteur simulé (désormais réservé au développement) ; son exécution sur le vrai Tor dans un conteneur n'a pas été vérifiée ici.

## Exécuter comme service (systemd)

[`deploy/cirquora.service`](../../../deploy/cirquora.service) est un exemple d'unité durcie : utilisateur dédié `cirquora`, `StateDirectory`, un `RuntimeDirectory` pour le socket, options de sandboxing. Elle n'a **pas été exécutée sur un véritable hôte systemd**. Relisez-la, installez le binaire au chemin utilisé dans `ExecStart`, et adaptez.

## Votre première requête

Utilisez `socks5h` (le `h` fait envoyer le nom d'hôte au proxy par curl, de sorte que le DNS est résolu au niveau du relais de sortie) :

```sh
curl --socks5-hostname 127.0.0.1:10801 https://check.torproject.org/api/ip
# {"IsTor":true,"IP":"..."}
```

Pour un point de terminaison HTTP CONNECT : `curl -x http://127.0.0.1:10803 https://api.ipify.org`. D'autres recettes (navigateurs, Python, Node, proxychains, conteneurs) se trouvent dans [using-with-other-software.md](using-with-other-software.md).

## Emplacement des données

| Système | Répertoire de données par défaut |
|---|---|
| macOS | `~/Library/Application Support/Cirquora` |
| Linux | `$XDG_DATA_HOME/cirquora` (généralement `~/.local/share/cirquora`) |
| Windows | `%APPDATA%\Cirquora` |

Modifiable avec `CIRQUORA_DATA_DIR` ou l'option `--data-dir` du démon. Il contient `cirquora.db` (réglages, points de terminaison, groupes, journal d'activité borné), l'état du moteur (`arti/` ou `ctor/`), `api-token` (uniquement si l'API est activée) et, pour l'application de bureau, `shell.json`. Le socket IPC se trouve dans un emplacement d'exécution propre à l'utilisateur (ou `--socket`). `cirquora config path` affiche la vision de la CLI sur ces chemins ; notez qu'elle ne connaît pas un démon lancé avec un `--data-dir` personnalisé.

## Désinstallation

Arrêtez le démon (`cirquora daemon stop`), puis supprimez l'application et son répertoire de données. Les mots de passe des écouteurs stockés dans le trousseau du système utilisent le nom de service `dev.cirquora.app` ; supprimez ces entrées séparément.

## Étapes suivantes

- [Guide utilisateur](user-guide.md) : chaque écran (Home, Lanes, Statistics, ...), IP de sortie uniques et rotation, profils géographiques.
- [Mode système complet](system-mode.md) (expérimental) : faire passer tout l'ordinateur par Tor avec un kill switch. Nécessite un helper privilégié ; vérifié uniquement dans un laboratoire de conteneurs Linux, jamais sur macOS ni Windows.
- [Utiliser le pool avec d'autres logiciels](using-with-other-software.md).
- [Dépannage et FAQ](troubleshooting.md).
