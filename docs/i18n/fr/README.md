<div align="center">

<img src="../../assets/logo.svg" alt="Logo de Cirquora" width="120" height="120">

# Cirquora

**Un pool de proxys Tor locaux avec des IP de sortie distinctes, un « New IP » en un clic et un contrôle du pays par point de terminaison. Ou faites passer tout l'ordinateur par Tor avec un kill switch (expérimental).**
Utilisez-le comme application de bureau ou comme service sans interface, 24 h/24 et 7 j/7.

[![License: MIT](https://img.shields.io/badge/license-MIT-2ea44f.svg)](../../../LICENSE)
[![Rust](https://img.shields.io/badge/rust-stable%20%E2%89%A5%201.94-dea584.svg?logo=rust&logoColor=white)](../../building.md)
[![Tauri 2](https://img.shields.io/badge/desktop-Tauri%202-24c8db.svg?logo=tauri&logoColor=white)](../../../apps/desktop)
[![Status: pre-alpha](https://img.shields.io/badge/status-pre--alpha-orange.svg)](../../roadmap.md)
[![Verified on: macOS](https://img.shields.io/badge/proxy%20pool%20verified%20on-macOS%20(Apple%20Silicon)-lightgrey.svg?logo=apple&logoColor=white)](installing.md)
[![Whole-system mode: experimental](https://img.shields.io/badge/whole--system%20mode-experimental%2C%20Linux%20verified-orange.svg)](system-mode.md)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [Русский](../ru/README.md) · [Español](../es/README.md) · [Português (Brasil)](../pt-BR/README.md) · **Français** · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [한국어](../ko/README.md)

</div>

> Traduit de l'original anglais ; en cas de divergence, la version anglaise fait foi.

<p align="center">
  <img src="../../assets/screenshot-proxies.png" alt="Écran Proxies de Cirquora avec l'inspecteur ouvert" width="900"><br>
  <sub>L'écran Proxies avec l'inspecteur. Capture de l'interface exécutée avec le <b>backend de développement (données d'exemple)</b>, et non sur un réseau Tor réel. Prise le 2026-12-04.</sub>
</p>

> **Bêta (première version publique 0.9.8).** Le mode pool de proxys n'est entièrement vérifié que sur macOS (Apple Silicon) ; sous Linux, seuls le démon et la CLI en ligne de commande ont été exécutés (arm64 et x86_64 émulé), avec un vrai Tor dans des conteneurs Debian 12. **Le mode « Tout le système » est expérimental :** son backend Linux a passé un laboratoire de fuites avec capture de paquets dans des conteneurs Docker (jamais sur un vrai bureau ni avec une vraie carte réseau), les **backends macOS et Windows n'ont jamais été exécutés sur un vrai système**, et rien n'a été testé sous Windows (compilation croisée seulement). Les fichiers de version sont produits par le workflow de publication lorsqu'une étiquette de version est poussée (la première est `0.9.8`, une préversion avec des installateurs non signés ; voir [Démarrage rapide](#démarrage-rapide)) ; si la page des releases de ce dépôt n'en montre pas encore, compilez depuis les sources. Les interfaces peuvent encore changer. Détail par plateforme et par fonction : [État](#état-et-vérification).

> **Pas un produit officiel du Tor Project.** Cirquora est un projet indépendant, non affilié au Tor Project, ni approuvé ou parrainé par lui. « Tor » est une marque du Tor Project, Inc.

## Présentation

De nombreux outils ont besoin d'un proxy : scrapers, harnais de test, navigateurs, gestionnaires de téléchargement, bots, suites de QA. Cirquora vous fournit **un pool de points de terminaison proxy (proxy endpoints) locaux**, chacun parlant SOCKS5 ou HTTP CONNECT (au choix, par point de terminaison), par exemple `127.0.0.1:10801`, `127.0.0.1:10802`, ... Chaque point de terminaison fait passer son trafic par Tor et est isolé des autres, de sorte que des points de terminaison différents utilisent des circuits différents. Cirquora **mesure ensuite l'IP de sortie de chaque point de terminaison**, et lorsque deux points de terminaison aboutissent à la même IP de sortie, il en fait tourner un jusqu'à ce que le pool ait des IP de sortie distinctes.

Vous pouvez alors :

- pointer n'importe quel logiciel vers n'importe quel point de terminaison (`socks5h://127.0.0.1:10801`), ou exporter tout le pool sous forme de liste en un clic ;
- appuyer sur **New IP** pour obtenir une nouvelle IP de sortie sur un point de terminaison, une sélection ou tout le pool, tandis que les autres conservent la leur ;
- associer un point de terminaison à des pays de sortie (liste d'autorisation, liste d'exclusion, mode strict ou au mieux) ;
- le laisser tourner sans surveillance en démon (une unité systemd, un installeur LaunchAgent macOS et une image Docker sont fournis ; l'unité systemd n'a pas été exécutée sur un vrai hôte) et le piloter depuis la CLI, ou utiliser l'interface de bureau.

Un seul client Tor (Tor client) est partagé par tous les points de terminaison : un pool de 1000 points de terminaison représente 1000 écouteurs locaux, et non 1000 processus Tor.

**Mode système complet (expérimental).** Au lieu de pointer chaque programme vers un point de terminaison, un bouton de l'écran **Home** envoie tout le trafic TCP de l'ordinateur à travers Tor, répond au DNS à travers Tor, bloque l'UDP et l'IPv6 et (avec la **protection contre l'exposition de l'IP**, activée par défaut) coupe le réseau plutôt que de retomber sur une connexion directe. Il nécessite un petit helper privilégié (`cirquora-netd`) et fait tourner en parallèle de 8 à 22 identités Tor (« lanes »). Lisez [docs/system-mode.md](system-mode.md) et ses [limites](system-mode.md#limites--ce-qui-nest-pas-protégé) avant de l'utiliser ; il n'est **pas** vérifié sur macOS ni sous Windows.

## Fonctionnalités

| | |
|---|---|
| **Pool à sorties uniques** | IP de sortie mesurée par point de terminaison, détection des doublons (badge `dup`, colonne `UNIQUE`), rotation automatique du plus récent de deux points de terminaison en collision. Au mieux, voir [Comment fonctionne l'unicité, et ses limites](#comment-fonctionne-lunicité-et-ses-limites). |
| **New IP** | Par point de terminaison, sélection, groupe ou pool entier, depuis l'interface ; depuis la CLI (`cirquora rotate`) ; un point de terminaison à la fois depuis l'API HTTP optionnelle. Les autres points de terminaison conservent leurs circuits. |
| **Rotation automatique et « sticky »** | New IP toutes les N secondes (minimum 30), ou mode « sticky » pour conserver une IP aussi longtemps que possible (un point de terminaison sticky est aussi exempté de la rotation d'unicité). |
| **Pays de sortie par point de terminaison** | Listes d'autorisation et d'exclusion, mode strict qui échoue en mode fermé au lieu de s'assouplir. Profils géographiques enregistrés, valeurs par défaut de groupe avec surcharges par point de terminaison. |
| **Deux backends Tor** | Arti (Rust pur, par défaut) et le binaire C Tor, derrière une seule interface `TorEngine`. Voir [la comparaison](#arti-ou-c-tor). |
| **SOCKS5 et HTTP CONNECT** | Boucle locale par défaut ; le DNS est résolu au niveau du relais de sortie. Aucun repli silencieux vers une connexion directe. Les adresses de destination en boucle locale et privées sont refusées. |
| **Santé et reprise** | Machine d'états de santé à neuf états, sondes de sortie actives, backoff borné avec coupe-circuit. La **reprise automatique** (activée par défaut, par proxy ou par groupe) relance un point de terminaison défaillant à un rythme lent qui n'abandonne jamais, et ne relance jamais un point de terminaison que vous avez arrêté vous-même. Un point de terminaison défaillant n'affecte pas les autres. |
| **Bureau, démon, CLI** | Interface Tauri 2 + React (thème sombre, clair ou système ; anglais et russe ; drapeaux des pays), `cirquora-daemon` sans interface, CLI `cirquora` scriptable avec `--json`. |
| **GeoIP local** | Pays de sortie et réseau (ASN) résolus sur votre ordinateur à partir des données GeoLite (la ville est une option à activer, environ 50 Mo). Téléchargées via Tor au premier lancement et mises à jour automatiquement ; rien n'est envoyé à un service de recherche. Voir [design-notes.md](../../design-notes.md#geoip-database). |
| **Export pour d'autres logiciels** | Lignes `socks5://127.0.0.1:PORT` ou `host:port` ; l'interface copie des extraits prêts à l'emploi pour curl, Firefox, Chrome, Python, Node et proxychains ; les recettes Docker figurent dans [le guide](using-with-other-software.md). |
| **Mode système complet** (expérimental) | « Connect » en un bouton sur **Home** : tout le TCP de l'ordinateur à travers Tor, DNS répondu à travers Tor, UDP et IPv6 bloqués, exemption facultative du réseau local. Périphérique TUN et pile TCP en espace utilisateur propres, aucune configuration par application. [Guide](system-mode.md). |
| **Lanes** | De 8 à 22 identités Tor permanentes avec leurs propres circuits ; les nouvelles connexions y sont réparties (sticky ou round robin), les lanes mortes sont remplacées, les IP de sortie en double sont signalées. Écran **Lanes** et `cirquora system lanes`. |
| **Protection contre l'exposition de l'IP** (IP exposure protection) | Un kill switch dans le pare-feu du système, activé par défaut en mode système complet : si Tor est inutilisable, le réseau est bloqué, pas exposé. L'état est relu à partir des règles réelles. La désactiver exige une confirmation explicite. `cirquora system restore` rétablit le réseau, même sans le démon. |
| **Statistiques** | Un relevé local et mesuré des IP de sortie trouvées et utilisées, du trafic par heure, par point de terminaison et par sortie, des changements d'identité et des résultats des sondes, avec une bibliothèque de graphiques SVG (aire, barres, anneau, carte de chaleur, histogramme) et un export JSON/CSV. Jamais les destinations ni les clients. [Détails](statistics.md). |
| **Sûr par défaut** | Socket de contrôle local réservé au propriétaire, écouteurs en boucle locale uniquement, identifiants dans le trousseau du système (ou une variable d'environnement sur les hôtes sans interface), aucune télémétrie. Voir [Modèle de sécurité](#modèle-de-sécurité). |

## Captures d'écran

<table>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-home.png" alt="Écran Home avec Whole system connecté"></td>
    <td width="50%"><img src="../../assets/screenshot-lanes.png" alt="Écran Lanes"></td>
  </tr>
  <tr>
    <td align="center"><sub>Home : un bouton, choix du mode, protection contre l'exposition de l'IP</sub></td>
    <td align="center"><sub>Lanes : les identités Tor du mode système complet</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-stats.png" alt="Écran Statistics"></td>
    <td width="50%"><img src="../../assets/screenshot-overview.png" alt="Écran Overview"></td>
  </tr>
  <tr>
    <td align="center"><sub>Statistics (les données d'exemple sont étiquetées « Demo data » dans l'application)</sub></td>
    <td align="center"><sub>Overview</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-settings.png" alt="Écran Settings"></td>
    <td></td>
  </tr>
  <tr>
    <td align="center"><sub>Settings</sub></td>
    <td></td>
  </tr>
</table>

<sub>Thème sombre, prises le 2026-12-04 avec le **backend de développement** de l'interface (**données simulées et helper simulé**), étiqueté « Dev backend » dans la barre de titre. Les adresses IP, lanes et chiffres affichés sont des données d'exemple, pas un réseau Tor réel ni une vraie modification du réseau. Les exécutions réelles sur Tor figurent dans la sortie de la ligne de commande ci-dessous.</sub>

## Architecture

<p align="center">
  <img src="../../assets/architecture.svg" alt="Architecture de Cirquora : votre logiciel se connecte à des endpoints proxy locaux ; les endpoints ouvrent des flux via un seul TorEngine partagé (Arti ou C Tor) vers le réseau Tor puis les sites de destination ; le Manager contrôle les endpoints et le moteur ; l'application de bureau, la CLI et l'API HTTP pilotent le Manager par IPC" width="100%">
</p>

Un seul client Tor, de nombreux points de terminaison, une clé d'isolation par point de terminaison. Plus de détails dans [docs/architecture.md](architecture.md).

Le **mode système complet** ajoute un second point d'entrée au même moteur : le trafic du système d'exploitation entre dans un périphérique TUN, une pile TCP en espace utilisateur le transforme en flux, et ces flux sont répartis sur 8 à 22 lanes du moteur partagé. Le helper privilégié `cirquora-netd` (un processus distinct) installe le kill switch du pare-feu, le périphérique TUN, les routes et les réglages DNS ; le démon lui-même n'a besoin d'aucun droit d'administrateur.

<p align="center">
  <img src="../../assets/system-mode-path.svg" alt="Mode système complet : toutes les applications entrent dans un périphérique TUN ; une pile TCP en espace utilisateur dans le démon Cirquora répartit les flux sur des lanes du TorEngine partagé puis dans le réseau Tor ; le helper privilégié cirquora-netd crée le périphérique TUN et installe le kill switch du pare-feu ; cirquora-restore supprime tout sans le démon" width="100%">
</p>

Conception : [docs/system-mode-architecture.md](../../system-mode-architecture.md), [design-notes.md](../../design-notes.md#whole-system-mode), modèle de menace [docs/system-mode-threat-model.md](../../system-mode-threat-model.md).

## Comment fonctionne l'unicité, et ses limites

Tor choisit les relais de sortie en les pondérant par la bande passante et **ne promet pas** que deux circuits obtiennent des sorties différentes. À mesure que le pool grandit (effet d'anniversaire) ou lorsqu'une politique de pays laisse peu de sorties, les collisions deviennent probables. Cirquora ne présume donc pas l'unicité : il la mesure et la fait respecter :

1. Une fois qu'un point de terminaison est prêt, Cirquora envoie une petite requête HTTP en clair via la propre clé d'isolation de ce point de terminaison et enregistre l'**IP de sortie** observée.
2. Il tient un registre `exit IP -> endpoints` des points de terminaison *en service*. Si la nouvelle IP de sortie est déjà prise, le point de terminaison le plus récent reçoit une **nouvelle clé d'isolation** (nouveaux circuits, les autres points de terminaison ne sont pas touchés) et est sondé de nouveau, jusqu'à 8 tentatives.
3. S'il ne parvient pas à obtenir une IP de sortie unique (par exemple parce que le pool est plus grand que le nombre de sorties disponibles pour sa politique de pays), le point de terminaison reste actif mais est marqué **degraded** avec un message explicite. Il ne fait jamais semblant.
4. `exit_unique` dans le statut reflète toujours l'état **mesuré** : unique, doublon ou inconnu.

La tenue de cela dépend de la taille du pool et de la politique de pays : une politique stricte pour un pays qui a peu de relais de sortie ne peut pas donner des IP distinctes à un grand pool. Les taux de collision attendus, les plafonds par pays et les vérifications en conditions réelles figurent dans [docs/uniqueness.md](../../uniqueness.md).

Ce que cela ne vous apporte **pas** :

- Aucune garantie. L'unicité est au mieux et peut échouer ou être brièvement rompue (par exemple lorsque Tor remplace de lui-même un circuit expiré).
- Les connexions existantes conservent leur ancien circuit lorsqu'un point de terminaison effectue une rotation ; seules les nouvelles connexions utilisent le nouveau.
- Deux IP différentes peuvent appartenir au même opérateur ou au même réseau /16. « IP distincte » ne veut pas dire « opérateur distinct ».
- L'IP rapportée par le démon est celle que la sonde a vue, et la sonde est une simple requête HTTP : le relais de sortie qui la transporte pourrait donc rapporter une fausse IP. Lors d'exécutions réelles, une requête `curl` passant par un point de terminaison SOCKS5 est parfois sortie depuis une IP différente du dernier résultat de la sonde (voir la capture ci-dessous ; probablement un remplacement de circuit entre la sonde et la requête). Considérez la sortie rapportée comme une observation. Voir [docs/arti-backend-notes.md](../../arti-backend-notes.md) pour les résultats mesurés des tests de pool.
- Les pays de sortie proviennent de données GeoIP (la base locale GeoLite, ou la table propre au moteur Tor tant qu'elle n'est pas téléchargée) et peuvent être erronés.
- Ce produit inclut des données GeoLite créées par MaxMind, disponibles sur <https://www.maxmind.com>. Les bases sont téléchargées à l'exécution et ne font pas partie de ce dépôt.

## Démarrage rapide

> **Nouveau ici ? Suivez [INSTALL.md](INSTALL.md) :** instructions pas à pas pour télécharger une version ou compiler depuis les sources sous macOS, Linux et Windows, avec une vérification que tout fonctionne. Les sections ci-dessous sont la version courte.

Les **paquets de version** (installeurs de bureau pour macOS, Linux et Windows, et archives CLI + démon) sont joints à la pré-version GitHub de chaque tag de version, à partir de `0.9.8` ; les noms de fichiers, la vérification des sommes de contrôle et les étapes Gatekeeper/SmartScreen pour les builds non signés sont dans [docs/installing.md](installing.md). S'il n'y a pas encore de version, compilez depuis les sources : Rust stable (au moins 1.94, requis par les dépendances verrouillées) et, pour l'application de bureau, Node.js 20.19+ ou 22 LTS et les [prérequis de Tauri 2](https://v2.tauri.app/start/prerequisites/). Détails complets : [docs/getting-started.md](getting-started.md) et [docs/building.md](../../building.md).

### Application de bureau

```sh
git clone https://github.com/tnAnGel/Cirquora.git && cd Cirquora
cd apps/desktop/ui && npm ci && cd ../src-tauri
cargo install tauri-cli --version "^2" --locked
cargo tauri dev                      # or: cargo tauri build
```

Créez un proxy dans **Proxies -> New proxy**, démarrez le moteur (**Overview**), démarrez le proxy, copiez son point de terminaison ; ou appuyez sur **Connect** sur **Home** avec *Proxy pool* sélectionné. Avec le backend de développement (`npm run dev` dans `apps/desktop/ui`), l'interface n'affiche que des données d'exemple et le mode système complet est simulé (étiqueté « Dev backend »).

### Mode système complet (expérimental)

Installez le helper privilégié une fois (l'application le propose à la première connexion ; les étapes en ligne de commande figurent dans [docs/system-mode-install.md](../../system-mode-install.md)), puis appuyez sur **Connect** avec *Whole system* sélectionné sur **Home**, ou :

```sh
cirquora system connect            # 12 lanes (the saved count), IP exposure protection ON
cirquora system status
cirquora system disconnect         # or, if anything is stuck:
cirquora system restore            # removes every rule, route, TUN device and DNS override; works without the daemon
```

Lisez d'abord [docs/system-mode.md](system-mode.md). Le backend Linux a été vérifié dans un laboratoire de fuites Docker et dans une vraie machine virtuelle Debian 12 (arm64) avec systemd et le vrai Tor ([linux-verification.md](../../linux-verification.md)) ; **ne vous fiez pas encore à macOS ni à Windows** (jamais exécutés sur un vrai système). Il n'existe pas encore de version empaquetée ; le paquet de bureau construit avec `scripts/build.sh` embarque les binaires du helper et le bouton **Install background service** les installe ([docs/system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources)).

### Script de build

`scripts/build.sh` (macOS, Linux) et `scripts\build.bat` (Windows) construisent l'interface, l'application de bureau, le démon et la CLI pour une ou plusieurs plateformes et écrivent les artefacts et `SHA256SUMS` dans `dist/<version>/<os>-<arch>/` :

```sh
scripts/build.sh                      # on a terminal: interactive menu; otherwise the host platform
scripts/build.sh --list               # which platforms this host builds natively or by cross-compiling
scripts/build.sh linux-x86_64 --component daemon,cli
scripts/build.sh check                # fmt, clippy, tests, UI lint/typecheck/tests
```

Les installeurs de bureau ne peuvent être construits que nativement sur leur propre système ; les autres plateformes obtiennent les binaires en ligne de commande par compilation croisée (macOS : Linux et Windows nécessitent zigbuild / xwin installés). Des builds croisés de la CLI et du démon pour les cinq autres cibles ont été produits depuis macOS et les deux cibles Linux ont été exécutées dans des conteneurs ; celles de Windows et de macOS x86_64 n'ont jamais été exécutées. Seul le build macOS arm64 a été exécuté de bout en bout ; voir [docs/building.md](../../building.md) et [docs/cross-compilation.md](../../cross-compilation.md). Pour le paquet de bureau, le script prépare les binaires du helper (`cirquora-netd`, `cirquora-restore`, `cirquora-gateway`, `cirquora-daemon`) avec `scripts/system/stage-helper-bins.sh` (voir [docs/system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources)).

### Démon et CLI

```sh
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon &                 # runs in the foreground; use systemd or Docker for a service
target/release/cirquora status
```

### Docker (démon sans interface)

```sh
docker build -t cirquora-daemon .
docker run -d --name cirquora --read-only --tmpfs /tmp --cap-drop ALL \
  --tmpfs /run/cirquora:uid=10001,gid=10001,mode=0700 \
  -v cirquora-data:/var/lib/cirquora cirquora-daemon
docker exec cirquora cirquora --socket /run/cirquora/cirquora.sock status
```

Vérifié le 2026-12-03 (arm64, OrbStack) : l'image se construit, le démon démarre et le moteur Arti commence son bootstrap ; sans `--tmpfs /tmp`, un conteneur `--read-only` ne parvient pas à lier sa socket. Le trafic des points de terminaison à travers un conteneur n'a pas été testé, ni linux/amd64. Les points de terminaison écoutent en boucle locale **à l'intérieur** du conteneur. Pour les atteindre depuis l'hôte, il faut activer explicitement l'accès externe avec authentification (voir [docs/getting-started.md](getting-started.md#docker) et l'[design-notes.md](../../design-notes.md#security-boundaries)).

## La CLI en action

Un pool de trois points de terminaison sur le **réseau Tor réel** (backend Arti, macOS Apple Silicon, une exécution le 2026-12-03, build release, répertoire de données temporaire neuf ; les ports 45801-45803 ont servi à la capture). La sortie est reproduite telle quelle, sauf que la sortie `list` montrée est celle prise environ 25 secondes après `start` :

```console
$ cirquora config import pool.json
applied: 3 added, 0 updated, 0 removed
$ cirquora start --all
ok    pool-1 (127.0.0.1:45801) -> ready
ok    pool-2 (127.0.0.1:45802) -> ready
ok    pool-3 (127.0.0.1:45803) -> ready
$ cirquora list
ID  STATUS   NAME    GROUP  LOCAL            EXIT  EXIT IP        UNIQUE  LATENCY  UPTIME
p1  healthy  pool-1  -      127.0.0.1:45801  NL    192.42.116.19  unique  2372ms   27s
p2  healthy  pool-2  -      127.0.0.1:45802  US    23.129.64.174  unique  3847ms   27s
p3  healthy  pool-3  -      127.0.0.1:45803  LU    107.189.8.181  unique  2193ms   27s
$ curl --socks5-hostname 127.0.0.1:45801 https://check.torproject.org/api/ip
{"IsTor":true,"IP":"171.25.193.132"}
$ curl -x http://127.0.0.1:45803 https://check.torproject.org/api/ip
{"IsTor":true,"IP":"107.189.8.181"}
$ cirquora rotate pool-1
ok    pool-1: 192.42.116.19 -> 45.66.35.42 (unique, 1 attempt(s))
$ cirquora daemon stop
daemon stopped
```

Remarquez la première ligne `curl` : l'IP de sortie (`171.25.193.132`) diffère de celle de la sonde, `192.42.116.19`, pour le même point de terminaison, comme expliqué plus haut ; le point de terminaison HTTP CONNECT (`pool-3`) correspondait à sa sonde. Juste après `start`, `list` montre les points de terminaison à l'état `ready` sans sortie encore ; ils passent à `healthy` après la première sonde de sortie. La colonne de latence est l'aller-retour de la sonde de sortie à travers Tor, pas un test de débit.

Mode système complet, une exécution le 2026-12-04 avec le **vrai moteur Arti sur le réseau Tor public**, mais le helper était le helper **simulé** (aucun changement de pare-feu, de route ou de DNS sur cette machine) et le périphérique TUN était en mémoire ([docs/system-mode.md](system-mode.md#état--ce-qui-est-vérifié-et-ce-qui-ne-lest-pas)). Elle montre des lanes et des sorties, pas une machine protégée :

```console
$ cirquora system status
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
Exit countries: AT, DE, FR, NL, SE, UA, US
Latency:      3046 ms (median of live lanes)
Blocked UDP:  0 packet(s) (Tor cannot carry UDP)
$ cirquora system lanes
LANE  STATE    EXIT IP          CC  LATENCY  FLOWS  IN     OUT   IP AGE  DUP
0     healthy  192.42.116.143   NL  3276 ms  0      888 B  56 B  15s     -
1     healthy  185.220.101.169  DE  3088 ms  0      0 B    0 B   15s     -
2     healthy  109.70.100.13    AT  2034 ms  0      0 B    0 B   16s     -
...
```

Le fichier de pool utilisé ci-dessus (`pool.json`) est un profil (les ports sont simplement des ports libres) ; la CLI complète est décrite dans [docs/cli.md](cli.md) :

```json
{"schema_version":1,"proxies":[
 {"id":"p1","name":"pool-1","listen_ip":"127.0.0.1","listen_port":45801,"protocol":"socks5"},
 {"id":"p2","name":"pool-2","listen_ip":"127.0.0.1","listen_port":45802,"protocol":"socks5"},
 {"id":"p3","name":"pool-3","listen_ip":"127.0.0.1","listen_port":45803,"protocol":"http_connect"}]}
```

## Arti ou C Tor

Les deux backends reposent sur le même contrat `TorEngine` et sont utilisés par le même manager. Choisissez-en un dans **Settings -> Tor Engine** ou avec `cirquora config set engine arti|c_tor`.

| | **Arti** (par défaut) | **C Tor** |
|---|---|---|
| Implémentation | Bibliothèque Rust, dans le processus | Le binaire officiel `tor`, lancé et contrôlé via son port de contrôle (un processus pour tout le moteur) |
| Installation | Rien de plus (nécessite Rust 1.94+ pour compiler) | `tor` >= 0.4.7 doit être installé (PATH, ou `CIRQUORA_TOR_BIN`) ; vérifié en conditions réelles avec 0.4.9.17 uniquement |
| Pays de sortie par point de terminaison | Un pays par flux (stream) ; plusieurs pays autorisés sont émulés en en choisissant un ; les listes d'exclusion sont émulées | Listes d'autorisation et d'exclusion natives ; mode strict vérifié par rapport au pays de sortie réel, violations fermées |
| Nouvelle identité par point de terminaison | Nouveau jeton d'isolation | Nouvelle identité SOCKS et circuit construit par le contrôleur |
| Coût de démarrage avec de nombreux points de terminaison | Plus faible | La construction de circuit pour chaque nouvelle identité est sérialisée par moteur |
| Bridges, transports enfichables, services onion | Non activés dans ce build | Possibles dans Tor, **non câblés** dans Cirquora |
| Maturité | Arti est en 0.x et son API change chaque mois | Tor est mature, mais l'intégration du contrôle est nouvelle ici |
| Vérifié | Exécutions réelles sur macOS (pool de 20, DE strict, rotation) | Une exécution réelle sur macOS (52 pays de sortie, DE strict, rotation) plus des tests hors ligne |

Détails et limites : [docs/arti-backend-notes.md](../../arti-backend-notes.md) et [docs/ctor-backend-notes.md](../../ctor-backend-notes.md).

## Chiffres mesurés

Ce qui a été mesuré, et comment :

- **Surcharge propre à Cirquora** (backend simulé, serveur d'écho local, Apple M3 Max, 5 exécutions par taille) : 1000 points de terminaison démarrent en environ 27 ms, restent inactifs à environ 48 MiB de RSS et 1015 descripteurs de fichiers, sans fuite de descripteur ni de tâche après l'arrêt. Ces chiffres ne disent **rien** de la vitesse de Tor. Méthode, tableau et réserves : [docs/performance.md](../../performance.md).
- **Tor réel, Arti, pool de 20** (une exécution, macOS) : 20 points de terminaison sur 20 avaient des IP de sortie distinctes au bout de 73 s (19 après 14 s) ; « New IP » sur un point de terminaison a pris 1,9 s ; la rotation automatique à 30 s a changé l'IP à chacun des 3 cycles ; 10 points de terminaison avec `DE` strict ont convergé vers 10 IP uniques au bout de 65 s. 10 points de terminaison ont tenu 240 s de trafic keep-alive avec 0 réinitialisation. Source et réserves : [docs/arti-backend-notes.md](../../arti-backend-notes.md).
- **Montée en charge et mini-soak, Arti réel** (une machine, 12 à 15 minutes, **pas** un résultat sur 24 h) : 10 et 25 points de terminaison tous sains avec des sorties distinctes en 12 à 18 s ; à 50 points de terminaison, l'un a échoué sur un délai de sortie et le pool a mis environ 10 minutes à atteindre 49 sorties distinctes sur 50 ; environ 96 à 100 % des requêtes légères ont réussi. Une exécution de 24 heures n'a pas été faite. Constats et réserves : [docs/soak-results.md](../../soak-results.md).
- **Sorties en double attendues** sans application de l'unicité (modèle issu d'un vrai consensus) : environ 52 % de chances d'au moins un doublon dans un pool de 25, 94 % à 50. Tableau, plafonds par pays et vérifications en conditions réelles : [docs/uniqueness.md](../../uniqueness.md).
- Les chiffres issus d'une exécution sur le réseau public varient selon le consensus. Ce ne sont pas des garanties.

## Modèle de sécurité

- **Local uniquement par défaut.** Les écouteurs se lient à `127.0.0.1`. Une liaison hors boucle locale exige un consentement explicite par point de terminaison **et** un nom d'utilisateur et un mot de passe.
- **Échec en mode fermé (fail closed).** Si Tor n'est pas prêt ou si une politique de pays stricte ne peut pas être respectée, les connexions échouent ; il n'y a pas de repli vers une connexion directe. Les noms d'hôte sont résolus au niveau du relais de sortie, jamais localement.
- Le **mode système complet** ajoute un helper privilégié (`cirquora-netd`), seul processus autorisé à modifier le pare-feu, les routes, le TUN et le DNS ; on l'atteint par une socket locale réservée au propriétaire, il valide chaque plan et rejette les requêtes qui briseraient l'ordre « bloquer d'abord, puis tunnel ». Le kill switch vit dans le noyau et survit aux plantages de l'application, du démon et du helper. Limites honnêtes et catalogue des fuites : [system-mode-threat-model.md](../../system-mode-threat-model.md).
- Le **contrôle local** passe par un socket Unix avec des permissions réservées au propriétaire (sous Windows, un named pipe avec une ACL restreinte, compilé mais jamais exécuté sous Windows). L'API HTTP optionnelle se trouve derrière la fonctionnalité cargo `http-api` (absente des builds par défaut), est désactivée par défaut à l'exécution, limitée à la boucle locale et protégée par un jeton bearer ; voir [docs/api.md](../../api.md).
- Les **secrets** (mots de passe des écouteurs) résident dans le trousseau du système, ou dans des variables d'environnement `CIRQUORA_SECRET_<REF>` sur les hôtes sans interface ; les exports, journaux et diagnostics n'en contiennent aucun. **Aucune télémétrie.** Les seules requêtes que Cirquora émet de lui-même sont le téléchargement de la base GeoIP (via Tor par défaut) et, dans l'application de bureau, la vérification des mises à jour, qui est inerte (aucune requête n'est faite) tant qu'une clé de signature n'est pas configurée ([docs/updater.md](../../updater.md)). L'interface de bureau s'exécute sous une Content Security Policy stricte ([docs/csp.md](../../csp.md)). Les statistiques restent sur votre ordinateur et n'enregistrent jamais les destinations ni les clients ([docs/statistics.md](statistics.md)).
- Les workflows de CI exécutent `cargo deny`, `cargo audit` et `npm audit` (chaque nuit), mais **aucun des workflows n'a encore tourné sur GitHub** ([docs/ci.md](../../ci.md)).les vulnérabilités sont à signaler via [SECURITY.md](../../../SECURITY.md).

**Ce que Cirquora ne fait pas :**

- En **mode pool de proxys**, ce n'est pas un VPN : seuls les logiciels que vous dirigez vers un point de terminaison passent par Tor, tout le reste utilise votre connexion habituelle, et il n'y a pas de kill switch. Le **mode système complet** change cela, mais il est expérimental, vérifié uniquement dans un laboratoire de conteneurs Linux et dans une machine virtuelle Debian 12, et ce **n'est pas Tor Browser** : l'UDP (QUIC, VoIP) ne fonctionne pas, l'IPv6 est bloqué, les applications gardent leurs empreintes et les comptes vous identifient quelle que soit l'IP. Voir ses [limites](system-mode.md#limites--ce-qui-nest-pas-protégé).
- Ce n'est pas Tor Browser et il n'offre aucune résistance à l'empreinte de navigateur (fingerprinting).
- Il ne garantit pas des IP de sortie uniques ou stables.
- Il ne protège pas le trafic non chiffré vis-à-vis du relais de sortie qui le transporte, et il ne cache pas à votre FAI que vous utilisez Tor (pas de bridges ni de transports enfichables dans Cirquora). Il n'authentifie pas la sonde d'IP de sortie (voir plus haut).
- En mode pool de proxys, il n'empêche pas les applications qui ignorent leur réglage de proxy de fuir ; le mode système complet avec la protection activée y répond, dans les limites ci-dessus.

Lisez [docs/security.md](security.md) pour le modèle complet.

## Utilisation responsable

Tor est une ressource publique partagée, gérée par des bénévoles. Utilisez Cirquora conformément aux [lignes directrices du Tor Project](https://community.torproject.org/) : n'abusez pas des services tiers, ne martelez pas les sites, ne collectez pas et ne scannez pas d'adresses IP, et respectez les conditions des services auxquels vous vous connectez. Un pool de nombreux circuits multiplie votre charge sur le réseau ; gardez-le aussi petit que votre tâche le permet. Cirquora n'est pas un outil pour contourner des restrictions qu'un service vous a imposées, et vous êtes responsable de l'usage que vous en faites.

## État et vérification

« Vérifié » signifie que cela a été exécuté, ici, et que la page liée dans la ligne explique comment. Tout le reste est du code qui compile et est couvert par des tests, ou n'est que raisonné. Rien n'a encore été publié, signé ni exécuté en CI.

**Par plateforme**

| Plateforme | Pool de proxys, démon, CLI | Application de bureau | Mode système complet |
|---|---|---|---|
| macOS (Apple Silicon) | **Vérifié** (Tor réel, les deux moteurs) | DMG construit, lancé, fermeture propre ; signature ad hoc ([macos-verification.md](../../macos-verification.md)) | Backend compilé, tests à blanc et unitaires seulement ; helper jamais installé ni exécuté sur un vrai système. **Non vérifié** ([system-mode-macos.md](../../system-mode-macos.md)) |
| Linux arm64 / x86_64 | Démon et CLI exécutés dans des conteneurs Debian 12 avec Arti réel (x86_64 sous émulation) ; unité systemd vérifiée avec `systemd-analyze`, jamais exécutée sur un vrai hôte ([linux-verification.md](../../linux-verification.md)) | deb, rpm, AppImage construits ; le binaire a démarré sous Xvfb ; **aucune session de bureau réelle** | **Laboratoire et une vraie VM** : kill switch nftables, TUN, routes et DNS vérifiés dans des conteneurs Docker avec un oracle de capture de paquets (voir [system-mode-linux.md](../../system-mode-linux.md)), et la chaîne installée complète (helper, passerelle, moteur, 12 voies, vrai Tor, arrêts forcés, redémarrage, désinstallation) sur une VM Debian 12 arm64 pendant environ une heure ; ni test de longue durée, ni veille/reprise, ni NetworkManager, ni carte réseau physique |
| Windows | Compilation croisée et lint seulement, **jamais exécuté** ([windows-build-notes.md](../../windows-build-notes.md)) | Jamais construit ici | Backend WFP et Wintun compilé, tests sur fixtures et à blanc seulement. **Non vérifié** ([system-mode-windows.md](../../system-mode-windows.md)) |

**Par fonctionnalité**

| Fonctionnalité | État |
|---|---|
| Cœur, abstraction du moteur, écouteurs proxy, santé, métriques, stockage | Implémenté et testé |
| Backend Arti | Vérifié en conditions réelles sur macOS et dans des conteneurs Linux |
| Backend C Tor | Vérifié en conditions réelles sur macOS avec Tor 0.4.9.17, une exécution. Avec la protection du mode système complet activée, il est **refusé** car sa liste de relais est incomplète ([relay-allowlist.md](../../relay-allowlist.md)) ; Arti fournit une liste exacte |
| Pool à sorties uniques, New IP, rotation automatique, export du pool | Implémenté ; tests simulés plus exécutions réelles avec Arti |
| Capacité et soak, Tor réel | 10, 25 et 50 points de terminaison, un mini-soak de 12 à 15 minutes ; **pas d'exécution de 24 h** ([soak-results.md](../../soak-results.md)) |
| Démon, IPC, CLI, trousseau, `daemon stop` | Implémenté ; testé sur macOS et dans des conteneurs Linux |
| Base GeoIP locale | Implémenté ; téléchargement via Tor, Pays + ASN vérifiés en conditions réelles le 2026-12-03 |
| Statistiques (`cirquora stats`, écran Statistics) | Implémenté ; tests du démon et de l'interface ; l'interface n'a été vue qu'avec son backend de développement ([statistics.md](statistics.md)) |
| Mode système complet : orchestration, lanes, DNS, pile TCP | Implémenté ; testé avec le helper simulé, un TUN en mémoire et un moteur simulé ; une exécution avec Arti réel et le helper simulé (8 lanes sur 8, un HTTP 200 à travers la pile) |
| Helper privilégié `cirquora-netd`, `cirquora-restore` | Linux : laboratoire de fuites et une vraie VM. macOS, Windows : **jamais exécutés** sur un vrai système. L'empaquetage du helper pour la publication n'est pas fait |
| Interface de bureau et shell Tauri | Neuf écrans (Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings) ; CSP stricte ([csp.md](../../csp.md)) ; contrôles d'accessibilité sur le chrome ([accessibility.md](../../accessibility.md)) ; parcours couverts par des tests de composants, pas pilotés dans une vraie fenêtre sur chaque système |
| Programme de mise à jour | Le code et les tests existent ; **inactif** tant que le propriétaire n'a pas fourni de clés de signature et une première version ([updater.md](../../updater.md)) |
| Script de build (`scripts/build.sh`) | macOS arm64 de bout en bout ; builds croisés CLI et démon pour cinq autres cibles produits depuis macOS ; `build.bat` jamais exécuté sous Windows |
| API HTTP optionnelle (fonctionnalité cargo `http-api`) | Partielle (statut, proxys, groupes, GeoIP, statistiques, statut du mode système complet) ; voir [docs/api.md](../../api.md) |
| Image Docker | Construite et démarrée en arm64 et amd64 ; `--read-only` exige `--tmpfs /tmp` ; trafic Tor réel à travers elle non testé |
| Traductions (8 langues) | Peuvent contenir des erreurs ; l'anglais fait foi ; les corrections sont les bienvenues |
| Versions publiées, installeurs signés, CI sur un runner hébergé | Aucune pour le moment |

Feuille de route : [docs/roadmap.md](../../roadmap.md).

## Documentation

Index complet : [docs/README.md](index.md).

| Document | Contenu |
|---|---|
| [Installation pas à pas](INSTALL.md) | Télécharger ou compiler, selon le système, pour les débutants |
| [Premiers pas](getting-started.md) | Installation, premier pool, première requête |
| [Guide utilisateur](user-guide.md) | Chaque écran (Home, Lanes, Statistics, ...), IP unique et rotation, profils géographiques, mode système complet, restauration |
| [Mode système complet](system-mode.md) | Guide, protection expliquée, limites, récupération ; [installer le helper](../../system-mode-install.md), [modèle de menace](../../system-mode-threat-model.md), [architecture](../../system-mode-architecture.md) |
| [Statistiques](statistics.md) | Ce qui est enregistré, ce qui ne l'est jamais, comment le trafic est attribué |
| [Utiliser le pool avec d'autres logiciels](using-with-other-software.md) | curl, navigateurs, Python, Node, proxychains, applications Docker |
| [Référence de la CLI](cli.md) | Commandes (dont `system` et `stats`), options, codes de sortie |
| [API HTTP](../../api.md) et [OpenAPI](../../openapi.yaml) | API locale optionnelle |
| [Référence de configuration](configuration.md) | Chaque réglage (dont `system.*` et `stats.*`), champ de point de terminaison et de groupe, variables d'environnement |
| [Dépannage](troubleshooting.md) et [FAQ](faq.md) | Port utilisé, bootstrap, EMFILE, trousseau, zone de notification, helper manquant, réseau bloqué, restauration |
| [Architecture](architecture.md) | Composants, terminologie, machine d'états de santé |
| [Modèle de sécurité](security.md) | Frontières, liste de contrôle de durcissement  |
| [Guide de développement](../../development.md) | Build, tests, benchmarks, scripts de tests réels ; [building.md](../../building.md) |
| [Processus de publication](../../release-process.md), [Installation](installing.md) | Étiquetage, CI, matrice de vérification |
| Preuves : [soak](../../soak-results.md), [unicité](../../uniqueness.md), [performances](../../performance.md), [Arti](../../arti-backend-notes.md), [C Tor](../../ctor-backend-notes.md), [Linux](../../linux-verification.md), [macOS](../../macos-verification.md) | Faits mesurés et limites |
| [Notes de conception](../../design-notes.md) | Ce que nous avons choisi et pourquoi |
| [CONTRIBUTING](../../../CONTRIBUTING.md), [SECURITY](../../../SECURITY.md), [CODE_OF_CONDUCT](../../../CODE_OF_CONDUCT.md), [CHANGELOG](../../../CHANGELOG.md) | Politiques du projet |

## Licence

[MIT](../../../LICENSE). Les bibliothèques tierces, dont Arti, conservent leurs propres licences. GeoLite Data est créé par MaxMind et téléchargé à l'exécution selon les conditions de MaxMind (voir [design-notes.md](../../design-notes.md#geoip-database)).

## Auteur

Maxim Belyakov · Telegram [@Namnes](https://t.me/Namnes) · E-mail: darkzeit00@gmail.com

Attributions tierces : données GeoLite de MaxMind, drapeaux de flag-icons (MIT). Voir [THIRD_PARTY_NOTICES.md](../../../apps/desktop/ui/THIRD_PARTY_NOTICES.md).
