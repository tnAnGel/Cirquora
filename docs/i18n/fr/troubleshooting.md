# Dépannage

> Traduit de l'original anglais ; en cas de divergence, la version anglaise fait foi.

D'abord les symptômes (pour des questions plutôt que des symptômes : [FAQ](faq.md)), ensuite les causes probables. Tout ce qui est marqué *(plateforme non testée)* provient de la lecture du code ou de la documentation de la plateforme, et non d'une exécution sur cette plateforme ; seul macOS a été vérifié.

## Sommaire

- [Premières vérifications](#premières-vérifications)
- [La CLI indique que le démon n'est pas en cours d'exécution (code 3)](#la-cli-indique-que-le-démon-nest-pas-en-cours-dexécution-code-3)
- [Port déjà utilisé](#port-déjà-utilisé)
- [Le moteur reste bloqué en bootstrap ou a échoué](#le-moteur-reste-bloqué-en-bootstrap-ou-a-échoué)
- [C Tor : binaire tor introuvable](#c-tor--binaire-tor-introuvable)
- [Aucune sortie pour un pays](#aucune-sortie-pour-un-pays)
- [La base GeoIP est absente ou ne se met pas à jour](#la-base-geoip-est-absente-ou-ne-se-met-pas-à-jour)
- [Doublons dans le pool](#doublons-dans-le-pool)
- [L'IP que je vois diffère de celle que rapporte Cirquora](#lip-que-je-vois-diffère-de-celle-que-rapporte-cirquora)
- [Les connexions sont lentes ou expirent](#les-connexions-sont-lentes-ou-expirent)
- [Trop de fichiers ouverts (EMFILE) avec de grands pools](#trop-de-fichiers-ouverts-emfile-avec-de-grands-pools)
- [Erreurs de trousseau sous Linux](#erreurs-de-trousseau-sous-linux)
- [La fenêtre disparaît et je ne peux pas la ramener (Linux, GNOME)](#la-fenêtre-disparaît-et-je-ne-peux-pas-la-ramener-linux-gnome)
- [L'API HTTP répond 401, 403 ou ne répond pas](#lapi-http-répond-401-403-ou-ne-répond-pas)
- [Docker : un conteneur `--read-only` ne démarre pas](#docker--un-conteneur---read-only-ne-démarre-pas)
- [Mode système complet](#mode-système-complet)
- [Statistiques](#statistiques)
- [Notes par plateforme](#notes-par-plateforme)
- [FAQ](#faq)
- [Signaler un bogue](#signaler-un-bogue)

## Premières vérifications

```sh
cirquora version            # versions du client et du démon, moteur
cirquora status             # état du moteur et nombre de points de terminaison
cirquora list               # état par point de terminaison, sortie, colonne UNIQUE
cirquora logs -n 50 --level warn
```

Dans l'interface : Activity (filtrez par niveau) et le champ *Last error* de l'inspecteur. Les points de terminaison ne servent du trafic que lorsque le **moteur est Ready**.

## La CLI indique que le démon n'est pas en cours d'exécution (code 3)

- Rien n'écoute sur le socket. Démarrez `cirquora-daemon` ; en mode bureau, notez que le manager intégré n'a pas de socket : la CLI dialogue avec un démon, utilisez donc le mode d'exécution Background (ou lancez vous-même le démon).
- Socket différent : le démon, la CLI et l'application doivent s'accorder. Passez `--socket PATH` ou définissez `CIRQUORA_SOCKET` pour les deux.
- `insecure socket location: directory ... must be owned by you with mode 0700` : le répertoire du socket doit être le vôtre et privé (par exemple `chmod 700 /tmp/mydir`). Les répertoires partagés tels que `/tmp` lui-même sont rejetés.
- `CIRQUORA_SOCKET` est lue par le démon, la CLI et l'application de bureau. Priorité partout : l'option `--socket`, puis `CIRQUORA_SOCKET`, puis la valeur par défaut propre à l'utilisateur.
- `path must be shorter than SUN_LEN` : les chemins de socket Unix sont limités à environ 104 (macOS) ou 108 (Linux) caractères. Utilisez un chemin plus court.
- Un socket orphelin laissé par un démon qui a planté est nettoyé au démarrage suivant ; si un autre démon est actif pour le même socket, le nouveau refuse de démarrer.

## Port déjà utilisé

Code d'erreur `port_in_use`, code de sortie CLI 6 (« local port conflict »).

- Un autre point de terminaison Cirquora utilise le port : les ports sont uniques par adresse.
- Un autre programme l'occupe : `lsof -nP -iTCP:10801 -sTCP:LISTEN` (macOS, Linux) ou `netstat -ano | findstr 10801` (Windows).
- Utilisez **Suggest free port** dans la boîte de dialogue du point de terminaison (IPC `suggest_port`), qui parcourt les ports à partir de 10800.
- Les ports inférieurs à 1024 sont rejetés par conception.
- Windows *(plateforme non testée)* : Hyper-V/WSL peuvent réserver des plages de ports (`netsh int ipv4 show excludedportrange protocol=tcp`) ; la liaison dans l'une d'elles échoue même si aucun programme ne l'utilise, et Cirquora la signale comme un conflit.

## Le moteur reste bloqué en bootstrap ou a échoué

Overview affiche *Bootstrapping NN%* ou *Failed: reason* ; `cirquora status` affiche la même chose.

- Un premier démarrage télécharge les informations d'annuaire : de quelques secondes à une minute est normal (6 à 8 s à froid lors de nos exécutions). Le bootstrap a un délai d'expiration de 180 s pour Arti.
- Vérifiez la connectivité vers le réseau Tor. De nombreux réseaux d'entreprise, et certains réseaux nationaux, bloquent Tor ; Cirquora n'a **ni bridges ni transports enfichables**, il ne peut donc pas contourner cela.
- Un décalage d'horloge fait échouer la validation du consensus Tor : vérifiez l'heure du système.
- Arti conserve son état dans `<data_dir>/arti` ; un répertoire d'état ne peut être utilisé que par un client à la fois. Deux démons sur le même répertoire de données entrent en conflit (`LocalResourceAlreadyInUse`).
- Lisez `cirquora logs --component engine` et, pour plus de détails, lancez le démon avec `--log debug`.
- En dernier recours : arrêtez le démon, déplacez `<data_dir>/arti` (ou `ctor`) de côté et redémarrez. Cela ne supprime que l'état d'annuaire en cache de Tor, pas vos points de terminaison.

## C Tor : binaire tor introuvable

Le backend C Tor a besoin de l'exécutable `tor` (>= 0.4.7) : installez-le (Homebrew `brew install tor`, le paquet de votre distribution) et rendez-le détectable via le `PATH` ou `CIRQUORA_TOR_BIN=/absolute/path/to/tor`. S'il est absent, le moteur se termine en *Failed* avec un message exploitable ; corrigez le problème et redémarrez le moteur. Cirquora refuse un `tor` qui n'est pas un fichier régulier exécutable ou qui est modifiable par tous. Revenez à Arti avec `cirquora config set engine arti`.

## Aucune sortie pour un pays

`no exit relay available for geo policy` (code `no_exit_for_policy`, code de sortie CLI 8) ; le point de terminaison reste arrêté ou en échec, et son écouteur ne s'ouvre jamais.

- Le pays n'a peut-être aucun relais de sortie utilisable en ce moment : Locations affiche la disponibilité rapportée par le moteur. Certains codes n'en ont tout simplement aucun (`ZZ` et `VA` ont échoué ainsi lors des tests réels, ce qui correspond au comportement voulu d'échec en mode fermé).
- Les petits pays ont peu de sorties ; une politique stricte laisse peu de marge, et l'unicité devient plus difficile.
- Retirez **strict** pour laisser le moteur se replier sur une autre sortie (il consigne un avertissement), ou élargissez la liste d'autorisation.
- Arti utilise un seul pays par point de terminaison même si plusieurs sont autorisés ; C Tor prend en charge les listes nativement.
- Le moteur doit être Ready ; avant cela, la disponibilité est inconnue, et non vide.

## La base GeoIP est absente ou ne se met pas à jour

La base est téléchargée et mise à jour automatiquement ; voir `cirquora geoip status` ou Settings -> Network -> GeoIP database.

- « waiting for Tor » : le premier téléchargement passe par Tor et démarre dès que le client Tor est prêt (il est démarré à la demande sauf si vous l'avez arrêté avec **Stop engine**). Démarrez le moteur ou attendez le bootstrap.
- `error` avec un message réseau : GitHub (`raw.githubusercontent.com`) peut être inaccessible via vos sorties Tor ou bloqué pour vous. Le téléchargement est retenté de lui-même (5 minutes, puis jusqu'à 6 heures). Si Tor n'y accède pas pendant des jours, vous pouvez passer **Download path** sur Direct, en sachant que GitHub voit alors votre adresse IP.
- « not a valid GeoIP database » / « older than the installed one » : le serveur a envoyé quelque chose d'inutilisable ; votre base actuelle est conservée.
- Pour repartir de zéro, quittez l'application et supprimez `<data dir>/geoip/`.
- Tant qu'aucune base n'existe, les pays de sortie proviennent de la table propre au moteur Tor ; la ville et l'ASN restent vides.

## Doublons dans le pool

Le badge `dup` (`DUP` dans `cirquora list`) signifie qu'un autre point de terminaison en service a mesuré la même IP de sortie.

- Normal pendant quelques secondes après le démarrage ou après un changement de circuit Tor ; Cirquora fait automatiquement tourner le point de terminaison le plus récent si `unique_exit` est activé (par défaut).
- Doublons persistants avec `degraded` et *could not obtain a unique exit IP* : le pool est plus grand que les sorties disponibles pour la politique de pays du point de terminaison. Réduisez le pool, élargissez la politique, ou acceptez le partage.
- `unique_exit` est désactivé pour ce point de terminaison (l'inspecteur affiche *Unique exit IP: Off*), ou le point de terminaison est **sticky** (les points de terminaison sticky ne cèdent jamais).
- L'unicité est au mieux ; voir les [limites](README.md#comment-fonctionne-lunicité-et-ses-limites) dans le README. Appuyez sur **New IP** pour forcer une nouvelle tentative.
- Des IP différentes dans le même /16 ne sont pas des doublons pour Cirquora ; si vous avez besoin de réseaux différents, cela dépasse ce qu'il mesure.

## L'IP que je vois diffère de celle que rapporte Cirquora

L'IP de sortie rapportée par Cirquora provient de sa sonde, une petite requête passant par la propre clé d'isolation du point de terminaison. Les connexions de votre application peuvent utiliser un autre circuit : Tor remplace les circuits périodiquement, et la rotation n'affecte que les nouvelles connexions. Lors d'une exécution réelle, un `curl` via un point de terminaison Arti est sorti par une IP différente du dernier résultat de la sonde, tandis que le point de terminaison HTTP CONNECT correspondait. Considérez l'IP rapportée comme une observation ; confirmez avec `curl --socks5-hostname 127.0.0.1:PORT https://check.torproject.org/api/ip`. Une nouvelle sonde a lieu toutes les `health_interval_secs`.

## Les connexions sont lentes ou expirent

Tor est plus lent qu'une connexion directe et varie d'un circuit à l'autre (latences de sonde de 0,7 s à près de 10 s lors d'une exécution réelle ; ce n'est pas un benchmark). Essayez **New IP** sur un point de terminaison lent, vérifiez le pays de sortie et réduisez la concurrence. Les clients `socks5` (et non `socks5h`) qui résolvent les noms localement peuvent échouer sur des noms que seul Tor sait résoudre : utilisez `socks5h`. Les plafonds de connexions (`max_connections_per_endpoint` 512, `max_connections_total` 8192) refusent les connexions au-delà. UDP n'est pas proxifié.

## Trop de fichiers ouverts (EMFILE) avec de grands pools

Chaque point de terminaison est un socket d'écoute et chaque connexion consomme davantage de descripteurs. La limite souple par défaut est basse sur certains systèmes (les shells et applications graphiques macOS démarrent couramment à 256, de nombreux systèmes Linux à 1024) ; un pool de plusieurs centaines de points de terminaison peut donc échouer avec `EMFILE`/« Too many open files ». La boucle d'acceptation temporise, mais des points de terminaison peuvent ne pas démarrer.

- Sous Unix, le démon relève sa limite souple vers la limite stricte (plafonnée à 65535) au démarrage et refuse de démarrer avec un message clair si `limits.max_endpoints` ne peut pas tenir. Si votre limite stricte est basse, relevez-la : `ulimit -n 65536` dans le shell qui démarre le démon, `LimitNOFILE=` dans une unité systemd (l'unité d'exemple définit 65536), `--ulimit nofile=65536:65536` pour Docker.
- macOS plafonne les descripteurs par processus à `kern.maxfilesperproc` ; de très grands pools peuvent nécessiter `launchctl limit maxfiles`.
- Windows n'a pas de limite de descripteurs pour les sockets *(plateforme non testée)*.
- Mesuré : 1000 points de terminaison simulés ont utilisé 1015 descripteurs au repos ([performance.md](../../performance.md)) ; le trafic réel en ajoute.

## Erreurs de trousseau sous Linux

L'enregistrement d'un point de terminaison avec un mot de passe échoue avec une erreur de trousseau/Secret Service sur les systèmes sans Secret Service en fonctionnement (serveurs sans interface, conteneurs, gestionnaires de fenêtres minimaux sans gnome-keyring ni KWallet) *(plateforme non testée)*.

- Installez et déverrouillez un fournisseur de Secret Service (gnome-keyring, KeePassXC avec l'intégration Secret Service, KWallet).
- Pour les démons sans interface, utilisez plutôt la variable d'environnement : définissez `CIRQUORA_SECRET_<REF>` avant de démarrer le démon, voir [configuration](configuration.md#secrets).
- Les points de terminaison en boucle locale sans authentification n'ont besoin d'aucun secret.

Le Keychain de macOS et le Credential Manager de Windows fonctionnent sans configuration supplémentaire (Windows non testé).

## La fenêtre disparaît et je ne peux pas la ramener (Linux, GNOME)

Lorsque **Close to tray** est activé, fermer la fenêtre la masque. GNOME standard n'affiche pas les icônes de la zone de notification sans l'extension AppIndicator ; il peut donc n'y avoir rien sur quoi cliquer *(plateforme non testée)*. Installez l'extension « AppIndicator and KStatusNotifierItem Support », ou désactivez **Close to tray** (il est désactivé par défaut). Les événements de clic gauche sur l'icône de la zone de notification ne se déclenchent pas avec libappindicator sous Linux ; utilisez le menu de l'icône (Show / Hide, Start all, Stop all, Quit).

## L'API HTTP répond 401, 403 ou ne répond pas

L'[API HTTP](../../api.md) n'existe que dans un démon compilé avec la fonctionnalité `http-api` et ne tourne que si `api_enabled` est true (redémarrez le démon après `cirquora config set api_enabled true`) ; le journal indique alors `local HTTP API enabled`. Elle écoute sur `127.0.0.1` (IPv4) au port `api_port` (17650 par défaut).

- **401** `unauthorized` : `Authorization: Bearer <token>` manquant ou erroné. Le jeton est `<data_dir>/api-token` ou `CIRQUORA_API_TOKEN` (une valeur de moins de 16 caractères est ignorée et le fichier est utilisé).
- **403** `unexpected Host header` : le `Host` doit être `127.0.0.1:<port>`, `localhost:<port>` ou `[::1]:<port>`, avec le port. Les proxys inverses et redirections de port qui le réécrivent sont rejetés volontairement.
- **404** sur un chemin du fichier OpenAPI : cette opération est encore prévue (`x-status: planned`).
- **Connexion refusée** : la fonctionnalité n'est pas compilée, `api_enabled` est désactivé, le port diffère, ou vous avez utilisé `[::1]`.

## Docker : un conteneur `--read-only` ne démarre pas

`cannot bind IPC endpoint: Read-only file system`. La couche IPC apprend son propre identifiant d'utilisateur en créant un petit fichier dans le répertoire temporaire ; un système de fichiers racine `--read-only` a donc besoin d'un `/tmp` inscriptible. Ajoutez `--tmpfs /tmp` (ou `-e TMPDIR=/run/cirquora` avec le tmpfs `/run/cirquora`) à la commande `docker run` ; dans un fichier compose, ajoutez `/tmp` à `tmpfs:`. Les commandes de [getting-started.md](getting-started.md#docker) le font déjà. Constaté sur linux/amd64 et linux/arm64 ([linux-verification.md](../../linux-verification.md)). Atteindre les points de terminaison depuis l'hôte est une autre question : ils écoutent en boucle locale à l'intérieur du conteneur.

## Mode système complet

Guide et tableau complet : [system-mode.md](system-mode.md#dépannage). Le mode système complet est expérimental ; vérifié uniquement dans un laboratoire de conteneurs Linux. Les situations les plus courantes :

| Symptôme | Cause et action |
|---|---|
| **Helper manquant** : `helper_missing`, code de sortie CLI 11, « the network helper (cirquora-netd) is not reachable » | Le helper privilégié n'est pas installé, ne tourne pas, ou le chemin de la socket diffère. Rien n'a été modifié. Installez-le ([system-mode-install.md](../../system-mode-install.md) ; l'écran Home le propose), démarrez son service, ou faites pointer `CIRQUORA_NETD_SOCKET` vers la bonne socket. Le helper n'est livré dans aucun paquet pour le moment : un build depuis les sources doit fournir `cirquora-netd` et `cirquora-restore`. |
| **Réseau bloqué** : Home indique Blocked, les applications n'ont pas de réseau | La protection est activée et Tor est inutilisable (aucune lane active), ou des règles ont été laissées par un plantage ou par un démon arrêté pendant la connexion. C'est le kill switch qui fonctionne, pas un bogue. Attendez quelques secondes que les lanes se rétablissent, essayez **Refresh circuits** / `cirquora system refresh`, lisez `cirquora logs --component system`. Si vous voulez simplement récupérer votre réseau : **Restore network** (bannière de Home, Settings, zone de notification) ou `cirquora system restore`. |
| **Après une restauration** | Votre vraie IP est exposée à toutes les applications jusqu'à ce que vous vous reconnectiez. Si autre chose bloque encore le trafic, exécutez `cirquora system restore --dry-run` pour voir ce qui serait supprimé, et cherchez un VPN ou un gestionnaire de pare-feu qui rajoute des règles. |
| **Restauration sans démon** | `cirquora system restore` détecte que le démon ne répond pas et exécute lui-même le code de restauration autonome (il nécessite des droits d'administrateur : `sudo cirquora system restore --yes` sous Linux et macOS, une invite élevée sous Windows). Le binaire autonome `cirquora-restore` fait la même chose. Si aucun des deux ne peut démarrer, voir `RESTORE.txt` livré avec l'outil de restauration. |
| **C Tor : liste de relais incomplète** : `relay_list_incomplete` | Le kill switch laisse Tor joindre ses relais d'après une liste que le moteur annonce. Arti annonce chaque relais avant de le contacter (exact) ; C Tor ne le peut pas : avec la protection activée, la connexion est donc refusée. Utilisez Arti (`cirquora config set engine arti`), ou acceptez le permis plus faible pour cette connexion avec `cirquora system connect --accept-incomplete-relay-list` (les relais absents de la liste sont bloqués, la disponibilité en pâtit). Voir [relay-allowlist.md](../../relay-allowlist.md). |
| `direct_egress_feature` | Un réglage enverrait le trafic propre du démon en dehors de Tor (`geoip_update_via=direct`). Remettez-le à `tor`. |
| `protection_unavailable` (sortie 12) | Le helper ne peut pas installer ou vérifier le kill switch (`nft` ou `pfctl` absent, permissions, plateforme non prise en charge). La connexion est refusée volontairement. |
| Plus d'internet après l'arrêt du démon ou de l'application | Par conception avec la protection activée : un arrêt normal pendant la connexion laisse le kill switch dans le noyau. Démarrez le démon et connectez-vous, ou restaurez. |
| `engine stop` refusé | Le mode système complet est connecté : faites d'abord `cirquora system disconnect`. |
| Rien ne fonctionne mais la protection indique Armed | Tor fonctionne mais la destination utilise l'UDP (QUIC, VoIP), l'IPv6, ou bloque les sorties Tor. L'UDP et l'IPv6 sont bloqués par conception. Essayez le site en HTTPS dans une autre application. |
| Imprimante ou NAS du réseau local inaccessible | `system.lan_exempt` est désactivé, ou l'appareil est hors des plages privées. |
| macOS ou Windows | Les backends n'ont jamais tourné sur un vrai système. Considérez tout problème là-bas comme attendu et utilisez l'outil de restauration ; signalez ce que vous avez vu. |

## Statistiques

- L'écran Statistics indique que la collecte est désactivée : `cirquora config set stats.enabled true` (ou le bloc de réglages en bas de l'écran Statistics).
- Cartes vides : les IP de sortie apparaissent une fois mesurées par les sondes ; prévoyez quelques minutes après le premier démarrage.
- « Tor network now: no data » : le moteur n'a pas rapporté de faits de consensus (le moteur simulé et un client pas encore amorcé n'en rapportent pas).
- Le trafic par IP de sortie ne s'additionne pas au total : les octets d'un point de terminaison sans sortie mesurée ne sont comptés que dans le total ([comment le trafic est attribué](statistics.md#comment-le-trafic-est-attribué-à-une-ip-de-sortie)).

## Notes par plateforme

- **macOS** : un build non signé ou non notarisé est bloqué par Gatekeeper tant que vous ne l'autorisez pas (System Settings -> Privacy & Security). Aucune version publiée n'est encore signée.
- **Windows** *(jamais exécuté ici)* : l'application de bureau nécessite le runtime WebView2 ; SmartScreen avertit pour les builds non signés. Le pipe IPC utilise une ACL protégée (utilisateur courant et SYSTEM) ; seule la compilation a été vérifiée.
- **Linux** *(démon et CLI exécutés dans des conteneurs ; pas de session de bureau réelle)* : le build de bureau nécessite WebKitGTK 4.1 et les bibliothèques appindicator ; l'AppImage nécessite FUSE (ou une extraction).

## FAQ

Déplacée vers [faq.md](faq.md) : ce qu'est Cirquora, garanties d'unicité, limites, backends, sécurité et vie privée, plateformes et mises à jour.

## Signaler un bogue

Ouvrez un ticket (issue) avec : le système d'exploitation et sa version, la sortie de `cirquora version`, le moteur (Arti ou C Tor), ce que vous avez fait, et les lignes pertinentes de `cirquora logs` ou du lot **Export diagnostics** (relisez-le d'abord ; il contient l'état du moteur, les réglages et les événements récents, mais ni trafic ni mots de passe). Pour les problèmes de sécurité, suivez [SECURITY.md](../../../SECURITY.md) et n'ouvrez pas de ticket public.
