# Référence de la CLI

> Traduit de l'original anglais ; en cas de divergence, la version anglaise fait foi.

Binaire : `cirquora` (`crates/cirquora-cli`). État : implémenté et couvert par des tests d'intégration contre la bibliothèque et le binaire du démon sous Unix (la suite de tests est limitée à Unix ; vérifiée sur macOS). Chaque commande ci-dessous a aussi été exécutée à la main contre un vrai démon construit avec le moteur simulé (fausses IP de sortie) ; l'exemple `rotate` plus bas provient de Tor réel. Le transport par named pipe de Windows n'est pas testé. Les options et la sortie peuvent encore changer avant la première version publiée.

La CLI est un client léger du démon via l'IPC locale ([design-notes.md](../../design-notes.md#ipc-and-daemon-model)) ; l'application de bureau utilise les mêmes commandes. Elle ne démarre **pas** de démon : lancez d'abord `cirquora-daemon` (le code de sortie 3 signifie qu'aucun n'est joignable).

## Sommaire

- [Options globales](#options-globales) et [codes de sortie](#codes-de-sortie)
- [Commandes](#commandes) : status, list, start, stop, rotate, inspect, config, groups, logs, geoip, stats, system, daemon stop, version
- [Exemples](#exemples)
- [Comportement de sécurité](#comportement-de-sécurité)

Créer ou supprimer des points de terminaison individuels n'est pas une commande de la CLI : créez les points de terminaison dans l'interface de bureau (un par un, ou N à la fois avec **New group of proxies...**) ou avec `cirquora config import` (voir [configuration](configuration.md#profils) et [créer un pool](user-guide.md#créer-un-pool)).

## Options globales

| Option | Signification |
|---|---|
| `--json` | Sortie lisible par machine sur stdout (un document JSON par commande). Lorsqu'elle est définie, les erreurs vont sur stderr au format JSON. |
| `--socket <path>` | Remplace le chemin du socket/pipe du démon. Par défaut : emplacement d'exécution propre à l'utilisateur. Également lu depuis la variable d'environnement `CIRQUORA_SOCKET`. |
| `--timeout <secs>` | Délai d'expiration des requêtes (10 par défaut ; 240 pour `start`, 120 pour `rotate` ; `geoip update` et `daemon stop` ont leurs propres valeurs par défaut plus longues, voir plus bas). |
| `--no-color` | Désactive la couleur ANSI. Respecte aussi `NO_COLOR`. |
| `-q, --quiet` | Supprime la sortie non essentielle. |
| `-v, --verbose` | Augmente la verbosité des journaux côté client (répétable). |

## Codes de sortie

| Code | Signification |
|---|---|
| 0 | Succès |
| 1 | Échec générique |
| 2 | Erreur d'usage (arguments invalides) |
| 3 | Démon non démarré / connexion impossible |
| 4 | Introuvable (proxy, groupe) |
| 5 | Configuration invalide |
| 6 | Conflit de port |
| 7 | Limite dépassée |
| 8 | Aucune sortie disponible pour la politique géographique |
| 9 | Délai dépassé |
| 10 | Opération partiellement terminée (commandes par lot ; détails dans la sortie) |
| 11 | `helper_missing` : le helper réseau privilégié n'est pas installé ou n'est pas joignable (mode système complet ; rien n'a été modifié) |
| 12 | `protection_unavailable` : le helper ne peut pas installer ou vérifier le kill switch sur cette machine |
| 13 | `wrong_state` : la commande ne convient pas à l'état actuel (connexion alors que déjà connecté, refresh alors que déconnecté, ...) |
| 14 | `unsupported` : le mode système complet n'est pas compilé dans ce démon |

Les codes 4 à 9 correspondent aux valeurs de `CirquoraError::code()` (`not_found`, `invalid_config`, `port_in_use`, `limit_exceeded`, `no_exit_for_policy`, `timeout`).

## Commandes

### `cirquora status`
Affiche l'état du démon et du moteur : type de moteur, état du moteur (pourcentage de bootstrap), nombre de points de terminaison par état de santé, connexions actives, débit agrégé.
Code 0 si le démon répond (même si le moteur a échoué) ; 3 sinon. La vue texte nomme le moteur C Tor `c-tor` ; JSON et réglages utilisent `c_tor`. `--json` renvoie un objet avec `daemon_version`, `engine` (`kind`, `state` sous forme d'objet tel que `{"state":"ready"}`), `endpoints` (nombre par état de santé plus `total`), `connections`, `traffic`.

### `cirquora list`
Liste les points de terminaison proxy.
Options : `--group <name|id>`, `--state <state>` (l'un des neuf états de santé ; une valeur inconnue donne le code 2), `--country <cc>`, `--sort <field>` (`id`, `name` (par défaut), `status`, `group`, `port`, `country`, `latency`, `uptime`), `--no-header`.
Colonnes : id, status, name, group, point de terminaison local, pays de sortie, IP de sortie, UNIQUE, latence, durée de fonctionnement. Les valeurs inconnues s'affichent `-`, jamais une valeur de substitution. Un point de terminaison arrêté continue d'afficher sa dernière sortie observée jusqu'à ce qu'il soit sondé de nouveau, avec UNIQUE `-`.
`UNIQUE` est **mesuré** : `unique` lorsqu'aucun autre point de terminaison en service n'a actuellement la même IP de sortie, `DUP` (en rouge dans un terminal) lorsqu'au moins un l'a, `-` lorsque c'est inconnu. Une note sur stderr compte les doublons. La sortie `--json` fournit `status.exit_unique` et `status.ip_changed_at` pour chaque point de terminaison.

### `cirquora start <target...>`
Démarre des points de terminaison par id, préfixe d'id unique ou nom, ou `--group <g>` ou `--all` ; sans aucun de ceux-ci, la commande renvoie le code 2. Si le moteur est arrêté, il est démarré d'abord (c'est ainsi qu'un démon sans interface se met en route). Attend que le point de terminaison quitte Starting/Bootstrapping, sauf avec `--no-wait`. La sortie est une ligne par point de terminaison (`ok    pool-1 (127.0.0.1:10801) -> ready`). Code 10 si certains ont échoué.

### `cirquora stop <target...>`
Arrête des points de terminaison (mêmes sélecteurs). Arrêt progressif par défaut ; `--force` ferme immédiatement les connexions actives (le drainage est de toute façon borné par le démon). `--all` demande confirmation ; sans terminal, il exige `-y/--yes` ou renvoie le code 2.

### `cirquora rotate <target...>`
Nouvelle identité : obtient une nouvelle IP de sortie pour les points de terminaison indiqués (ids, noms, `--group <g>` ou `--all`) tandis que tous les autres conservent leurs circuits. Chaque point de terminaison reçoit une nouvelle identité d'isolation et sa sortie est sondée de nouveau ; si le point de terminaison a `unique_exit` (valeur par défaut) et qu'un autre point de terminaison en service partage la nouvelle IP, il refait une rotation, jusqu'à 8 tentatives. La nouvelle IP est aussi rendue différente de l'ancienne (au mieux). Les connexions existantes conservent leur ancien circuit ; les nouvelles connexions utilisent le nouveau.
Avec `--all` / `--group`, seuls les points de terminaison en service font l'objet d'une rotation ; nommer un point de terminaison arrêté est une erreur. Option : `--no-wait` (la rotation continue dans le démon ; les résultats sont signalés `pending`).
Sortie : `ok    <name>: <old ip> -> <new ip> (unique|DUP, N attempt(s))` par point de terminaison (`..    <name>: rotating in the background` avec `--no-wait`, `FAIL  <name>: <error>` en cas d'échec) ; `--json` affiche `{"results":[{"id","name","ok","old_ip","new_ip","attempts","unique","pending","error"}]}`. Code 10 si certains points de terminaison ont échoué ; un seul point de terminaison en échec renvoie 1 avec son erreur, par exemple `could not obtain a unique exit IP (pool larger than available exits for policy?)`.
L'unicité est imposée par Cirquora au mieux ; Tor ne garantit pas des sorties distinctes (voir [arti-backend-notes.md](../../arti-backend-notes.md)).

### `cirquora inspect <target>`
Affiche un point de terminaison en détail : configuration (résolue avec l'héritage de groupe), état, dernière erreur, heure de la dernière vérification, connexions, trafic, informations de sortie observées (signalées comme observation), caractère unique ou non de cette sortie dans le pool, date du dernier changement d'IP, politique de rotation effective, événements récents.
Option : `--events <n>` (10 par défaut).

### `cirquora config`
Sous-commandes :
- `config get [key]` / `config set <key> <value>` : réglages de l'application. Les clés sont les noms des [réglages](configuration.md#réglages-de-lapplication), imbriqués avec un point (`limits.max_endpoints`). La valeur est analysée comme du JSON si possible, sinon prise comme chaîne ; les valeurs de moteur sont `arti`, `c_tor`, `mock`. Les modifications affectant le moteur et les écouteurs prennent effet après le redémarrage du moteur ou du démon.
- `config export [--format json|toml] [-o file]` : export de profil versionné (sans secrets).
- `config import <file> [--dry-run] [--replace]` : valide et, sauf avec `--dry-run`, applique ; migre les `schema_version` plus anciennes. Fusionne par défaut (les entrées dont l'id existe déjà sont signalées comme conflits, rien n'est modifié et le code de sortie est 5) ; `--replace` remplace tous les points de terminaison, groupes et profils géographiques. Les réglages sensibles pour la sécurité contenus dans un fichier importé ne sont pas appliqués et sont listés sur stderr ; des avertissements sont affichés pour les points de terminaison hors boucle locale ou à démarrage automatique.
- `config path` : affiche les répertoires de données et de configuration et le chemin du socket que la CLI utiliserait.
- `config validate <file>`.
Une entrée invalide donne le code 5 et affiche les erreurs de validation.

### `cirquora groups`
- `groups list` (id, name, endpoints, serving)
- `groups show <group>`
- `groups create <name>` / `groups delete <group> [--yes]` (la suppression conserve les points de terminaison, dégroupés ; sans terminal, `--yes` est requis)
- `groups start <group>` / `groups stop <group>` (`nothing to start` / `nothing to stop` quand le groupe n'a aucun point de terminaison concerné)

### `cirquora logs`
Affiche le journal d'activité borné.
Options : `--level <error|warn|info|debug>`, `--component <name>`, `--since <duration|timestamp>`, `-n, --lines <n>` (50 par défaut), `-f, --follow`, `--grep <text>` (insensible à la casse). `--since` accepte `30s`, `10m`, `2h`, `1d`, des secondes unix ou un horodatage UTC RFC 3339.
Les journaux ne contiennent jamais le trafic des utilisateurs, les destinations ni les secrets ; `--follow` s'exécute jusqu'à interruption.

### `cirquora geoip`
Base GeoIP locale (voir la [configuration](configuration.md#base-geoip)).
- `geoip status` : état (`missing`, `downloading`, `ready`, `updating`, `error`), date de build, dernière vérification et dernière mise à jour, source (`tor` ou `direct`), éditions installées, dernière erreur. `--json` affiche l'objet `GeoipStatus`.
- `geoip update [--no-wait]` : vérifie maintenant s'il existe une base plus récente et attend le résultat (borné par `--timeout`, 600 s par défaut) ; `--no-wait` ne fait que déclencher la vérification. Si l'attente est interrompue par `--timeout`, la commande renvoie 1 (« timed out waiting for the GeoIP check ») alors que le démon continue. L'application le fait d'elle-même ; utilisez-le pour forcer une vérification ou dans des scripts. Le moteur simulé n'a pas de réseau : l'état y reste donc `missing`.

### `cirquora stats`
Statistiques d'usage locales (mesurées uniquement, jamais de destinations ni de clients ; voir les [statistiques](statistics.md)).
- `stats [--range day|week|month|year|all] [--json]` : résumé de la plage (`week` par défaut) : trafic entrant/sortant, connexions, IP de sortie distinctes vues et actives maintenant, pays et réseaux, changements d'identité, succès des sondes, taux d'unicité, sessions et temps de disponibilité du client Tor, faits sur le réseau Tor (ou « no data from the engine »), les 10 premières IP de sortie par trafic et les pays. `--json` affiche le `StatsReport` complet.
- `stats exits [--sort traffic|used|time|last] [--limit N] [--offset N] [--search TEXT] [--json]` : tableau des IP de sortie (IP, pays, réseau, nombre d'utilisations, durée de conservation, entrant, sortant, dernière observation). `--limit` 1-1000 (20 par défaut) ; `--search` correspond à un préfixe d'IP, un code de pays, un ASN ou une organisation. `--json` affiche `{"rows": [...], "total": n}`.
- `stats export [--format json|csv] [--out FILE]` : le tableau des IP de sortie en JSON ou CSV sur stdout, ou dans `FILE` (mode 0600). Le démon refuse les exports de plus de 48 MiB (utilisez `stats exits --limit/--offset`).
- `stats reset [--yes]` : supprime toutes les statistiques. Demande confirmation dans un terminal ; sans terminal, `--yes` est requis (code 2). La collecte continue si elle est activée.

La collecte et la rétention sont des réglages : `cirquora config set stats.enabled false`, `cirquora config set stats.retention_days 90` (7-3650) ; les changements s'appliquent immédiatement.

### `cirquora system`
Mode système complet : tout le trafic TCP de cet ordinateur à travers Tor avec la protection contre l'exposition de l'IP (kill switch). Guide : [system-mode.md](system-mode.md). Nécessite le helper privilégié `cirquora-netd` pour tout sauf `status`, `lanes` et `restore --dry-run` ; sans lui, `connect` renvoie 11 et ne change rien.

- `system connect [--mode whole-system|proxy-pool] [--lanes N] [--no-protection] [--accept-incomplete-relay-list] [--no-wait] [--yes]` : connecte le mode (`whole-system` par défaut ; le mode choisi est enregistré dans `system.mode`, que le bouton unique de l'application de bureau et `auto_connect` réutilisent). `--lanes` doit être 8-22 (une valeur hors de la plage, ou qui n'est pas un nombre, renvoie 2 avant toute requête ; le démon valide à nouveau, code 5). `--no-protection` connecte sans le kill switch : votre vraie IP est exposée si Tor tombe ; cela demande une confirmation (`--yes`, ou code 2 en mode non interactif) et reste enregistré jusqu'à `system protection on`. `--lanes` et `--no-protection` sont enregistrés dans les réglages. `--accept-incomplete-relay-list` AFFAIBLIT le kill switch (demande une confirmation comme `--no-protection`) : le moteur C Tor ne peut pas lister chaque relais qu'il va contacter, donc par défaut une connexion protégée avec lui est refusée (`relay_list_incomplete`) ; l'option accepte un permis de pare-feu au mieux pour les connexions de Tor, pour cette connexion seulement (jamais enregistré). Pour `whole-system`, la commande attend (jusqu'à `--timeout`, 180 s par défaut) que l'état soit `connected` ou `degraded` et affiche la progression sur stderr ; `--no-wait` rend la main une fois les règles et le TUN installés et mesurés. Code 0 connected/degraded, 9 toujours en connexion au délai (le réseau reste protégé), 11/12/13 voir le tableau ci-dessus, 1 échec. `--mode proxy-pool` démarre le moteur et chaque point de terminaison configuré (aucun helper impliqué).
- `system disconnect [--restore-network]` : bloquer, démonter, désarmer (ordre inverse). `--restore-network` exécute aussi la restauration d'urgence sans état. Les points de terminaison proxy ne sont pas touchés (utilisez `stop --all`).
- `system status [--json]` : mode, état (`connected (12/12 lanes)`, `BLOCKED`, ...), protection (mesurée : `on (armed)`, `on (BLOCKING since ...)`, `OFF`, `UNAVAILABLE`), lanes actives, pays de sortie, latence médiane, flux, trafic, paquets UDP bloqués, dernière erreur. `--json` affiche l'objet `SystemStatus`. Code 0 dès que le démon répond.
- `system lanes [--json]` : une ligne par lane (LANE, STATE, EXIT IP, CC, LATENCY, FLOWS, IN, OUT, IP AGE, DUP). Chaque valeur est mesurée ; `-` quand elle est inconnue ; `DUP` marque une IP de sortie partagée avec une autre lane active. `--json` affiche le tableau des objets lane. Vide (avec une note) quand non connecté.
- `system refresh [<lane-id>...]` : nouvelle identité pour les lanes indiquées, toutes les lanes si aucune n'est indiquée. Code 13 si non connecté.
- `system restore [--dry-run] [--platform linux|macos|windows] [--yes]` : restauration d'urgence, supprime chaque règle, route, périphérique TUN et remplacement DNS ; idempotente. Demande confirmation (non interactif sans `--yes` : code 2). **Fonctionne sans le démon** : si le démon ne tourne pas (ou ne peut pas joindre son helper), la commande exécute directement le même code que le binaire `cirquora-restore` et le dit sur stderr (nécessite des droits d'administrateur). `--dry-run` ne contacte jamais le démon et ne change rien ; il affiche les commandes qui s'exécuteraient (`--platform` montre celles d'une autre plateforme ; uniquement avec `--dry-run`).
- `system protection on|off [--yes]` : bascule le kill switch à l'exécution. `off` demande toujours une confirmation (`--yes`, ou code 2 en mode non interactif) et est refusé tant que le réseau est bloqué parce que Tor est en mauvaise santé (code 13 ; utilisez `system restore` si vous avez besoin de récupérer le réseau).

### `cirquora daemon stop`
Demande au démon de s'arrêter proprement (commande IPC `shutdown`) : il arrête tous les points de terminaison et le moteur, libère les ports et supprime le socket. La CLI attend que le socket cesse d'accepter des connexions (borné par `--timeout`, 30 s par défaut). Code 3 si aucun démon n'est en cours d'exécution, 9 si le démon a accepté la requête mais fonctionne toujours. L'autorisation repose sur la permission réservée au propriétaire du socket, comme pour toutes les autres commandes. `--json` affiche `{"stopped": true}`.

### `cirquora version`
Affiche la version du client, la version du démon (si joignable), le backend et la version du moteur, la cible de build. `--json` est pris en charge. Fonctionne sans démon (code 0 ; champs du démon absents).

## Exemples

La sortie de `rotate` ci-dessous est réelle, issue d'un pool sur le réseau Tor réel (Arti). Les autres sorties ont été produites par un démon avec le moteur simulé (fausses sorties `198.18.x.x`), c'est pourquoi la latence est `0ms` :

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

Mode système complet (démon avec le moteur simulé et le helper simulé, comme dans les tests ; fausses sorties `198.18.x.x`) :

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

Scripts : avec `--json`, le code de sortie porte toujours la classe d'erreur ; `cirquora rotate p1 || echo "rc=$?"` fonctionne donc (faire la rotation d'un point de terminaison arrêté renvoie 1 avec `endpoint is not running`, un nom inconnu renvoie 4). Le démarrage de nombreux points de terminaison renvoie le code 10 si seuls certains d'entre eux ont démarré. Les objets de `--json list` ont la forme `{config, effective, status}` ; le port d'écoute est `.config.listen_port`.

## Comportement de sécurité

- Les commandes destructrices demandent confirmation sauf avec `--yes` ; en mode non interactif sans `--yes`, elles échouent avec le code 2.
- L'activation de l'écoute hors boucle locale n'est pas disponible via une seule option ; elle exige le consentement explicite et les champs d'authentification définis dans la configuration, et affiche un avertissement.
