# Architecture

> Traduit de l'original anglais ; en cas de divergence, la version anglaise fait foi.

État : pré-alpha. Le pool de proxys est vérifié sur macOS (et sans interface dans des conteneurs Linux) ; le mode système complet est expérimental et vérifié uniquement dans un laboratoire de conteneurs Linux ([system-mode.md](system-mode.md#état--ce-qui-est-vérifié-et-ce-qui-ne-lest-pas)). Implémentés et testés : le cœur, l'abstraction du moteur, le backend Arti (vérifié en conditions réelles), le backend C Tor (vérifié une fois en conditions réelles avec Tor 0.4.9.17), les écouteurs proxy, la santé et les métriques, le stockage SQLite, le manager et le démon, l'IPC (socket Unix ; pipe Windows non testé), la CLI, le pool à sorties uniques avec rotation, l'API HTTP optionnelle (fonctionnalité cargo `http-api`, partielle), le résolveur de secrets via le trousseau du système, ainsi que l'interface de bureau et le shell Tauri (dont un programme de mise à jour signé, inactif tant que les clés de signature ne sont pas configurées), les statistiques d'usage et le mode système complet (lanes, TUN avec une pile TCP en espace utilisateur, DNS à travers Tor, le helper privilégié et le kill switch). Voir [roadmap.md](../../roadmap.md), les notes sur les backends ([Arti](../../arti-backend-notes.md), [C Tor](../../ctor-backend-notes.md)) et les [notes de conception](../../design-notes.md).

## Sommaire

- [Composants](#composants)
- [Terminologie](#terminologie)
- [Flux de données](#flux-de-données)
- [Mode système complet](#mode-système-complet)
- [Statistiques](#statistiques)
- [Machine d'états de santé](#machine-détats-de-santé)
- [Modèles de processus](#modèles-de-processus)
- [Modèle de menaces et frontières de sécurité](#modèle-de-menaces-et-frontières-de-sécurité)

## Composants

<p align="center">
  <img src="../../assets/components.svg" alt="Composants de Cirquora : les clients joignent le démon par IPC ou l'application de bureau embarque le Manager ; le Manager contrôle les listeners proxy, le moniteur de santé et les métriques, avec un stockage SQLite, une base GeoIP locale et cirquora-core ; les listeners appellent le trait TorEngine (Arti, C Tor ou un mock réservé aux tests) vers le réseau Tor" width="100%">
</p>

Les frontières des crates et leurs fusions (p. ex. le pool dans le manager, les données géographiques issues du moteur) sont décrites dans l'[design-notes.md](../../design-notes.md#workspace-layout).

### Crates

| Crate | Rôle |
|---|---|
| `cirquora-core` | Modèles de domaine, réglages, validation, codes d'erreur, énumérations d'état de santé et de moteur |
| `cirquora-engine` | Le trait `TorEngine`, options de flux d'isolation et de politique géographique, moteur simulé (développement uniquement) |
| `cirquora-engine-arti` | Backend Arti |
| `cirquora-engine-ctor` | Backend C Tor (un processus enfant `tor`, rattachement au port de contrôle) |
| `cirquora-proxy` | Écouteurs SOCKS5 et HTTP CONNECT, relais, limites de connexions |
| `cirquora-health` | Machine d'états de santé par point de terminaison et superviseur |
| `cirquora-metrics` | Métriques agrégées et lots d'états à débit borné |
| `cirquora-storage` | Stockage SQLite, migrations, import et export de profils |
| `cirquora-geo` | GeoIP local : lecteur GeoLite2 (`maxminddb`) remplaçable à chaud, mise à jour atomique avec validation, service de mise à jour autonome ([design-notes.md](../../design-notes.md#geoip-database)) |
| `cirquora-ipc` | Protocole JSON versionné délimité par des sauts de ligne, transport par socket Unix / named pipe, client et serveur |
| `cirquora-lanes` | Mode système complet : le pool de 8 à 22 lanes (identités Tor persistantes avec sondes, remplacement avec backoff, indicateurs de sortie en double) et le répartiteur (sticky ou round robin) |
| `cirquora-tunstack` | Mode système complet : pile TCP/IP en espace utilisateur au-dessus d'un périphérique TUN ; chaque flux TCP va vers un gestionnaire de flux (lane plus moteur), le DNS du port 53 vers un gestionnaire DNS, tout le reste relève de la politique (UDP et IPv6 bloqués) |
| `cirquora-dns` | Mode système complet : répond aux messages DNS bruts en résolvant via le moteur Tor (`TorEngine::resolve`), jamais le résolveur du système ; en UDP et en TCP |
| `cirquora-netd` | Le helper privilégié `cirquora-netd`, l'outil autonome `cirquora-restore`, le moteur de plan qui impose l'ordre, le protocole de communication, le client, et les backends Linux (nftables, routage par politique), macOS (pf, utun) et Windows (WFP, Wintun) |
| `cirquora-system` | L'orchestrateur du mode système complet (`SystemController`) : machine d'états, ordre de connexion, gestion de l'indisponibilité de Tor, boucle de liste d'autorisation des relais, réparation de la dérive, point d'accroche des statistiques |
| `cirquora-stats` | Enregistrement par lots des statistiques, respectueux de la vie privée (agrégats horaires et quotidiens), et requêtes de rapport bornées |
| `cirquora-daemon` | La bibliothèque du manager et le binaire sans interface `cirquora-daemon` ; API HTTP optionnelle en boucle locale (fonctionnalité `http-api` : jeton Bearer, contrôle de `Host`, [api.md](../../api.md)) ; fabrique de moteurs (`arti`, `ctor`, `mock` selon la fonctionnalité) ; résolveur de secrets via le trousseau / l'environnement ; logique d'unicité de sortie et de rotation ; câblage du service GeoIP ; hébergement du contrôleur système et de l'enregistreur de statistiques |
| `cirquora-cli` | La commande `cirquora` |
| `apps/desktop` | Shell Tauri 2 (`src-tauri` : backend intégré ou démon en arrière-plan, zone de notification, close-to-tray, écriture dans le trousseau, programme de mise à jour signé (inactif tant que les clés n'existent pas), commandes d'installation du helper, zone de notification) et interface React (`ui` : neuf écrans et une bibliothèque de graphiques SVG) |

### Base GeoIP

Le manager possède un `GeoDb` (sans verrou, remplaçable à chaud) et un `GeoService`. Le moteur remis à chaque consommateur est enveloppé de sorte que chaque sortie sondée est enrichie localement avec le pays (uniquement si le moteur n'en a signalé aucun), la ville et l'ASN. Le service télécharge et met à jour les fichiers GeoLite2 via le client Tor (clé d'isolation `sys:geoip`) ou, en opt-in explicite, directement ; voir l'[design-notes.md](../../design-notes.md#geoip-database) pour la vérification de version, la validation, le remplacement atomique et les notes de licence.

## Terminologie

Ces termes ne sont pas interchangeables dans le code, l'interface ou la documentation.

| Terme | Signification dans Cirquora | Appartient à |
|---|---|---|
| **Point de terminaison proxy** (proxy endpoint) | Un écouteur local (`ProxyConfig` : IP, port, protocole) qui accepte des clients SOCKS5 ou HTTP CONNECT. Un « point de terminaison logique ». | `cirquora-proxy` / manager |
| **Client Tor** (Tor client) | Une instance de moteur (`TorEngine`) : s'amorce, conserve l'état d'annuaire et des gardes, construit des circuits. Partagé par tous les points de terminaison. | backend du moteur |
| **Circuit** | Un chemin à travers des relais Tor construit par le client. Interne au moteur ; non exposé par point de terminaison. | backend du moteur |
| **Flux** (stream) | Une connexion TCP proxifiée, transportée par un circuit. Ouvert via `TorEngine::connect`. | backend du moteur |
| **Clé d'isolation** (isolation key) | Valeur propre à chaque point de terminaison ; des flux ayant des clés différentes ne doivent pas partager un circuit. | manager / moteur |
| **Relais de sortie** (exit relay) | Le dernier relais d'un circuit, qui se connecte à la destination. | réseau Tor |
| **IP de sortie** (exit IP) | L'adresse que voit la destination. Une observation issue de `probe_exit` ; Tor ne la promet jamais unique ni stable. Cirquora impose l'unicité au sein du pool au mieux (voir ci-dessous), il ne la présume pas. | `ExitInfo` |

1000 points de terminaison logiques ne représentent pas 1000 circuits indépendants ni 1000 IP uniques.

### Sorties uniques et rotation (au mieux)

Tor choisit les sorties en pondérant par la bande passante et n'évite pas d'attribuer la même sortie à deux clés d'isolation ; les collisions augmentent donc avec la taille du pool (effet d'anniversaire) et avec une politique géographique restrictive. Le manager tient donc un registre borné `exit IP -> endpoints` des points de terminaison *en service*, alimenté uniquement par des sondes mesurées (la sonde utilise la même clé d'isolation que le trafic du point de terminaison). Lorsqu'un point de terminaison avec `unique_exit` devient prêt, change de sortie, ou est le plus récent de deux points de terminaison partageant une sortie, le manager appelle `TorEngine::rotate_isolation(key)` (un nouveau jeton d'isolation pour ce seul point de terminaison ; les autres conservent leurs circuits), sonde de nouveau, et recommence jusqu'à 8 fois avec un léger délai aléatoire, sous une borne de concurrence globale (4). S'il ne peut pas converger, le point de terminaison est maintenu `Degraded` avec un `last_error` explicite ; `exit_unique` dans `ProxyStatus` est toujours l'état mesuré. Les points de terminaison sticky ne cèdent jamais et ne font jamais l'objet d'une rotation automatique ; un minuteur fait tourner les points de terminaison ayant `rotation.interval_secs` (minimum 30 s).

## Flux de données

<p align="center">
  <img src="../../assets/data-flow.svg" alt="Flux de données en sept étapes : application, listener proxy, TorEngine connect, circuit et flux Tor avec octets copiés dans les deux sens, puis mises à jour de santé, de métriques et de stockage ; aucune connexion directe de repli" width="100%">
</p>

1. Une application se connecte à `127.0.0.1:<port>` et parle SOCKS5 ou HTTP CONNECT.
2. L'écouteur proxy vérifie les limites (plafonds de connexions par point de terminaison et globaux), puis analyse la requête. Les noms de domaine restent non résolus.
3. Il appelle `engine.connect(target, StreamOptions { isolation, geo })`. Le moteur sélectionne ou construit un circuit cohérent avec la clé d'isolation et la politique géographique, ou échoue.
4. En cas de succès, les octets sont copiés dans les deux sens ; les compteurs d'octets et de connexions alimentent l'agrégateur de métriques. En cas d'échec, le client reçoit une erreur adaptée au protocole. Il n'y a aucun repli vers une connexion directe.
5. Les compteurs d'erreurs passifs et les sondes actives à faible fréquence (`probe_exit`) alimentent la machine d'états de santé, qui met à jour l'état du point de terminaison.
6. L'agrégateur de métriques publie des instantanés à débit borné ; l'interface, la CLI et l'API ne reçoivent que des agrégats et des changements d'état, jamais des événements par connexion.
7. Le stockage reçoit les changements de configuration, les entrées bornées du journal d'activité et les statistiques agrégées.

## Mode système complet

Un second point d'entrée vers le même `TorEngine`. Au lieu d'un écouteur local par point de terminaison, le trafic du système d'exploitation entre dans un périphérique TUN ; la pile de `cirquora-tunstack` termine chaque flux TCP et le confie à une lane ; le DNS est répondu à travers Tor par `cirquora-dns` ; l'UDP et l'IPv6 sont bloqués. Le démon s'exécute sans droits d'administrateur : le seul processus privilégié est le helper `cirquora-netd`, qui installe d'abord le kill switch, puis le périphérique TUN, les routes et le résolveur, et transmet le descripteur du TUN au démon par une socket locale. L'ordre « bloquer d'abord, puis tunnel » est imposé par le moteur de plan du helper, pas par convention.

<p align="center">
  <img src="../../assets/system-mode-path.svg" alt="Chemin du mode système complet : applications, périphérique TUN, pile TCP en espace utilisateur, lanes, TorEngine partagé, réseau Tor ; le helper privilégié cirquora-netd crée le périphérique TUN et le kill switch du pare-feu ; cirquora-restore supprime tout sans le démon" width="100%">
</p>

Détails : [system-mode-architecture.md](../../system-mode-architecture.md) (machine d'états, ordre de connexion, boucle de liste d'autorisation des relais, réparation de la dérive, invariants), [system-mode-sequence.svg](../../assets/system-mode-sequence.svg) et [system-mode-states.svg](../../assets/system-mode-states.svg), la décision [design-notes.md](../../design-notes.md#whole-system-mode) et le catalogue des fuites [system-mode-threat-model.md](../../system-mode-threat-model.md). Le pool de proxys et le mode système complet se choisissent sur **Home** ; ce sont des modes distincts (`system.mode`) au-dessus d'un seul moteur. Vérification : laboratoire de conteneurs Linux uniquement ; les backends macOS et Windows n'ont jamais tourné sur un vrai système.

## Statistiques

Le démon possède un seul enregistreur (`Manager::stats_recorder()`) ; les sources sont les identifiants de points de terminaison et, en mode système complet, `lane:N`. Les événements (sortie vue, changement d'identité, résultat de sonde, compteurs de trafic) sont regroupés en agrégats horaires et quotidiens dans SQLite sans toucher au chemin du trafic, avec une durée de conservation et des plafonds stricts de lignes. Les destinations et les adresses de clients n'ont ni colonne ni API. Les rapports sont des requêtes bornées (`stats_report`, `stats_overview`, `stats_exit_ips`) utilisées par l'écran Statistics, `cirquora stats` et deux routes HTTP en lecture seule. Voir [statistics.md](statistics.md).

## Machine d'états de santé

Neuf états (`HealthState` dans `cirquora-core`). L'implémentation se trouve dans `cirquora-health` (`machine.rs`) ; le diagramme montre les transitions qui y sont implémentées, pas une ébauche de conception antérieure : `Recovering` revient à `Starting` sur le minuteur de reprise (ou à `Failed` quand les tentatives sont épuisées), `Failed` ne se quitte que par un `start` manuel, une défaillance du moteur fait passer les points de terminaison à `Recovering`, une erreur fatale à `Failed`, et `stop` est accepté depuis tout état en fonctionnement.

<p align="center">
  <img src="../../assets/health-states.svg" alt="Machine à états de santé d'un endpoint à neuf états : Stopped, Starting, Bootstrapping, Ready, Healthy, Degraded, Recovering, Failed, Stopping, et les transitions entre eux" width="100%">
</p>

Propriétés exigées par la spécification : nouvelles tentatives bornées, backoff exponentiel avec gigue, un coupe-circuit qui empêche les boucles de redémarrage, un plafond de sondes simultanées, et l'isolation (un point de terminaison défaillant ne doit pas affecter les autres). `is_serving()` couvre Ready, Healthy et Degraded ; `is_problem()` couvre Degraded, Recovering et Failed.

Remarque : l'état du moteur (`EngineState` : stopped, bootstrapping, ready, failed, stopping) est distinct de l'état `HealthState` par point de terminaison.

## Modèles de processus

| Mode | Où s'exécute le manager | Quand l'interface se ferme |
|---|---|---|
| Desktop | Intégré au processus Tauri | Les points de terminaison s'arrêtent |
| Background | `cirquora-daemon` | Les points de terminaison continuent de fonctionner |
| Sans interface / CLI | `cirquora-daemon`, piloté par la CLI | sans objet |

Canal de contrôle : socket de domaine Unix (vérifié sur macOS) ou named pipe Windows (implémenté, jamais exécuté sous Windows) avec permissions réservées au propriétaire, requêtes/réponses JSON délimitées par des sauts de ligne ([design-notes.md](../../design-notes.md#ipc-and-daemon-model)). La commande `shutdown` arrête proprement le démon (`cirquora daemon stop`, et « Stop background service » de l'application de bureau).

Les mots de passe des écouteurs résident dans le trousseau du système (service `dev.cirquora.app`, compte = le `secret_ref` du point de terminaison). Le shell de bureau les écrit ; le manager intégré et `cirquora-daemon` les lisent (démon : trousseau, puis variables d'environnement `CIRQUORA_SECRET_<REF>`). Le réglage du mode d'exécution prend effet au prochain démarrage de l'application ; il n'est pas basculé à chaud.

## Modèle de menaces et frontières de sécurité

Actifs : la véritable IP de l'utilisateur (vis-à-vis des destinations), les configurations des points de terminaison, les identifiants des écouteurs, le canal de contrôle local.

| Menace | Atténuation | Risque résiduel |
|---|---|---|
| D'autres machines atteignent un point de terminaison local | Liaison en boucle locale par défaut ; la liaison externe exige consentement, authentification et avertissement | Pare-feu mal configuré en cas de consentement |
| D'autres utilisateurs locaux contrôlent le démon | Socket/pipe réservé au propriétaire | Un logiciel malveillant du même compte est hors périmètre |
| Une page web malveillante dialogue avec le proxy ou l'API locale | API désactivée par défaut, boucle locale, authentification par jeton ; le proxy exige une poignée de main de protocole explicite ; aucune autorisation CORS | Les attaques par navigateur contre des services en boucle locale sont une classe connue ; voir [security.md](security.md) |
| Entrée de configuration/IPC malformée (injection, traversée de chemin) | Validation typée à chaque frontière | Bogues ; couverts par des tests de non-régression de sécurité (prévus) |
| Fuite de secrets | Trousseau, journaux masqués, aucun secret dans les exports | La disponibilité du trousseau varie selon la plateforme |
| Connexion directe silencieuse | Contrat de `TorEngine::connect` : échec en mode fermé | Les applications qui contournent le proxy ne sont pas gérées par Cirquora |
| Épuisement des ressources | Limites sur les points de terminaison, connexions, démarrages/sondes parallèles ; files bornées | Capacité réelle non mesurée |
| Dépendances vulnérables | cargo-deny, cargo-audit, npm audit en CI | Failles zero-day |

Hors périmètre en mode pool de proxys (voir l'[design-notes.md](../../design-notes.md#security-boundaries) ; le mode système complet supplante en partie les éléments 1, 2 et 7 pour lui-même, voir l'[design-notes.md](../../design-notes.md#whole-system-mode) et son [modèle de menace](../../system-mode-threat-model.md)) : protection contre les fuites à l'échelle du système, applications qui ignorent le proxy, empreinte des applications, UDP, sorties uniques garanties (l'unicité n'est imposée qu'au mieux), protection contre l'observation par le relais de sortie du trafic non chiffré.
