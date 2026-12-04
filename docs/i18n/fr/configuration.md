# Référence de configuration

> Traduit de l'original anglais ; en cas de divergence, la version anglaise fait foi.

Tout ce que vous pouvez configurer : réglages de l'application, champs des points de terminaison et des groupes, profils, variables d'environnement et options du démon. Les noms de champs sont les noms JSON/TOML utilisés dans les profils, dans `cirquora config get|set`, et sur les interfaces IPC et HTTP.

## Sommaire

- [Où la configuration est stockée](#où-la-configuration-est-stockée)
- [Réglages de l'application](#réglages-de-lapplication)
- [Réglages du mode système complet](#réglages-du-mode-système-complet)
- [Réglages des statistiques](#réglages-des-statistiques)
- [Base GeoIP](#base-geoip)
- [Limites de ressources](#limites-de-ressources)
- [Champs des points de terminaison](#champs-des-points-de-terminaison)
- [Valeurs par défaut des groupes et héritage](#valeurs-par-défaut-des-groupes-et-héritage)
- [Politique géographique et profils géographiques](#politique-géographique-et-profils-géographiques)
- [Politique de rotation](#politique-de-rotation)
- [Réglages de reprise](#réglages-de-reprise)
- [Profils](#profils)
- [Mises à jour (application de bureau)](#mises-à-jour-application-de-bureau)
- [Secrets](#secrets)
- [Variables d'environnement](#variables-denvironnement)
- [Options du démon](#options-du-démon)
- [Règles de validation](#règles-de-validation)

## Où la configuration est stockée

Les réglages, points de terminaison, groupes et profils géographiques résident dans la base SQLite `cirquora.db` du répertoire de données ([emplacements](getting-started.md#emplacement-des-données)). Il n'y a pas de fichier de configuration à éditer à la main : modifiez-les dans l'interface, avec `cirquora config set`, ou en important un profil. Le shell de bureau conserve en outre des préférences propres au shell dans le même répertoire : `shell.json` (`{"close_to_tray": false}` ; **Close to tray**, désactivé par défaut) et `update.json` (préférences de mise à jour, voir [Mises à jour](#mises-à-jour-application-de-bureau)). Elles ne font pas partie du tableau des réglages ci-dessous et ne sont pas exportées avec les profils.

## Réglages de l'application

`cirquora config get [key]` les affiche ; `config set <key> <value>` en modifie un (clés imbriquées avec un point, p. ex. `limits.max_endpoints`). Les valeurs par défaut sont celles d'une installation neuve.

| Clé | Type | Défaut | Signification |
|---|---|---|---|
| `language` | `"en"` \| `"ru"` | `"en"` | Langue de l'interface. |
| `theme` | `"system"` \| `"light"` \| `"dark"` | `"system"` | Thème de l'interface. |
| `run_mode` | `"desktop"` \| `"background"` | `"desktop"` | Desktop : l'application héberge le manager et sa fermeture arrête les points de terminaison. Background : l'application démarre et utilise `cirquora-daemon` ; les points de terminaison survivent à la fermeture de la fenêtre. S'applique au prochain démarrage de l'application. |
| `engine` | `"arti"` \| `"c_tor"` \| `"mock"` | `"arti"` | Backend Tor. `c_tor` nécessite un `tor` installé séparément (>= 0.4.7). `mock` est un faux moteur pour le développement, disponible uniquement dans les builds compilés avec la fonctionnalité `mock-engine`. Prend effet au (re)démarrage du moteur. |
| `default_exit_country` | ISO 3166-1 alpha-2 ou `null` | `null` | Lorsqu'un **nouveau** point de terminaison n'a ni politique géographique propre ni valeur géographique par défaut de groupe, ce pays est défini comme liste d'autorisation non stricte. |
| `unique_exit_default` | bool | `true` | Valeur par défaut de `unique_exit` pour les nouveaux points de terminaison. |
| `auto_reconnect` | bool | `true` | Stocké et affiché dans Settings -> Health Monitoring. La reprise des points de terminaison est en réalité régie par les [réglages de reprise](#réglages-de-reprise) ; cet indicateur n'a pas d'effet distinct dans le code actuel. |
| `dns_via_tor` | bool | `true` | Exposé par souci de transparence. Les points de terminaison proxy résolvent toujours les noms au niveau du relais de sortie ; aucun chemin de code ne résout localement. Ne le désactivez pas. |
| `health_interval_secs` | entier | `60` | Secondes entre deux sondes de sortie actives de chaque point de terminaison. Valide : 5-86400 (l'interface propose 5-3600). |
| `notifications` | bool | `true` | Notifications de bureau pour les défaillances du moteur et des points de terminaison. |
| `start_minimized` | bool | `false` | L'application de bureau démarre masquée (zone de notification/barre des tâches). |
| `limits` | objet | voir ci-dessous | [Limites de ressources](#limites-de-ressources). |
| `api_enabled` | bool | `false` | Démarre l'[API HTTP](../../api.md) optionnelle (uniquement dans un démon compilé avec la fonctionnalité `http-api`). |
| `api_port` | entier | `17650` | Port de boucle locale de l'API HTTP ; au moins 1024. |
| `telemetry` | bool | `false` | Toujours false ; `true` est rejeté. Cirquora n'a aucune télémétrie. |
| `geoip_auto_update` | bool | `true` | Maintient la [base GeoIP](#base-geoip) à jour automatiquement (vérification au démarrage, puis chaque jour). |
| `geoip_update_via` | `"tor"` \| `"direct"` | `"tor"` | Chemin de téléchargement de la base GeoIP. `direct` révèle votre adresse IP à GitHub ; jamais repris d'un profil importé. |
| `geoip_asn` | bool | `true` | Conserve aussi la base ASN (environ 9 Mo). |
| `geoip_city` | bool | `false` | Conserve aussi la base City (environ 50 Mo). |
| `system` | objet | voir ci-dessous | [Réglages du mode système complet](#réglages-du-mode-système-complet) (`system.mode`, `system.lanes`, ...). |
| `stats` | objet | voir ci-dessous | [Réglages des statistiques](#réglages-des-statistiques) (`stats.enabled`, `stats.retention_days`). |

`config set` stocke une valeur au format JSON lorsqu'elle s'analyse comme du JSON : `config set unique_exit_default false` est donc un booléen et `config set engine c_tor` une chaîne.

## Réglages du mode système complet

Le bloc `system` des réglages ([guide](system-mode.md)). Affichez-le avec `cirquora config get system`, modifiez un champ avec `cirquora config set system.<field> <value>`, ou utilisez Settings -> Whole-system mode. Les profils importés ne les modifient jamais (l'importeur ignore tout le bloc). Tout est validé de façon identique dans l'interface, la CLI, l'IPC et le shell de bureau ; une valeur hors de sa plage est rejetée avec `invalid_config` et rien n'est enregistré.

| Clé | Type | Par défaut | Valide | Signification |
|---|---|---|---|---|
| `system.mode` | `"proxy_pool"` \| `"whole_system"` | `"proxy_pool"` | | Le dernier mode auquel vous vous êtes connecté. Le bouton de Home, `auto_connect` et `system_connect` sans mode le réutilisent. `cirquora system connect` l'enregistre. |
| `system.ip_protection` | bool | `true` | | Le kill switch. Désactivez-le avec `cirquora system protection off` (demande une confirmation), pas en modifiant le réglage pendant la connexion (refusé). Désactivé, votre vraie IP est exposée chaque fois que Tor est hors service. |
| `system.lanes` | entier | `12` | **8-22** | Nombre de lanes (identités Tor). Appliqué à chaud pendant la connexion (un nouveau pool est substitué sans interruption). `connect --lanes N` l'enregistre. |
| `system.dispatch` | `"sticky"` \| `"round_robin"` | `"sticky"` | | Comment les nouvelles connexions TCP choisissent une lane (sticky : la même destination garde sa lane). À chaud. |
| `system.lane_rotation_secs` | entier ou `null` | `null` | au moins 60 | Remplace l'identité de chaque lane à cette fréquence. À chaud. |
| `system.lan_exempt` | bool | `true` | | Les plages d'adresses privées contournent Tor et le blocage (imprimantes, NAS, routeur). À la prochaine connexion. |
| `system.ipv6` | `"block"` \| `"route"` | `"block"` | | L'IPv6 est bloqué, ou acheminé dans le tunnel. À la prochaine connexion. `route` n'a été exécuté en conditions réelles sur aucune plateforme. |
| `system.udp` | `"block"` | `"block"` | uniquement `block` | Tor ne peut pas transporter l'UDP ; il est abandonné et compté. |
| `system.exit_countries` | liste de codes ISO | `[]` | au plus 64 | Liste d'autorisation des pays de sortie pour chaque lane. À la prochaine connexion. |
| `system.auto_connect` | bool | `false` | | Rétablit le mode système complet au démarrage du démon s'il était le dernier mode connecté. N'utilise jamais `--accept-incomplete-relay-list`. |

Emplacement du helper : `CIRQUORA_NETD_SOCKET` (variable d'environnement) remplace la socket par défaut du helper (`/run/cirquora-netd/netd.sock` sous Linux, `/var/run/cirquora-netd/netd.sock` sous macOS, `\\.\pipe\cirquora-netd` sous Windows) ; `CIRQUORA_NETD_STATE_DIR` remplace le répertoire d'état du helper (Linux, par défaut `/var/lib/cirquora-netd`). Le helper lit son propre fichier `netd.json`, appartenant à root (écrit par les installateurs : `reconcile_secs`, `engine_uids`, ...) ; il ne fait pas partie des réglages de l'application et n'est pas exporté ([system-mode-install.md](../../system-mode-install.md)).

## Réglages des statistiques

Le bloc `stats` ([statistiques](statistics.md)). Les changements s'appliquent immédiatement.

| Clé | Type | Par défaut | Valide | Signification |
|---|---|---|---|---|
| `stats.enabled` | bool | `true` | | Enregistre les statistiques localement. Le désactiver arrête immédiatement l'enregistrement ; les données existantes restent jusqu'à ce que vous les effaciez (`cirquora stats reset --yes`, ou le bloc de réglages en bas de l'écran Statistics). |
| `stats.retention_days` | entier | `365` | 7-3650 | Durée de conservation des données. Les lignes plus anciennes sont supprimées au démarrage, une fois par jour et immédiatement quand vous raccourcissez la période. |

Les statistiques vivent dans le même `cirquora.db`. Elles ne contiennent jamais de destinations, de ports ni d'adresses de clients.

## Base GeoIP

Les IP de sortie sont résolues en pays, réseau (ASN) et ville **localement** avec les bases MaxMind GeoLite2 ; aucun service de recherche n'est contacté. Vous n'avez jamais à les gérer : elles sont téléchargées au premier lancement et mises à jour automatiquement ([design-notes.md](../../design-notes.md#geoip-database)).

* Emplacement : `<data dir>/geoip/` avec `GeoLite2-Country.mmdb`, `GeoLite2-ASN.mmdb` et `GeoLite2-City.mmdb` optionnels, une copie `.prev` du fichier précédent de chacun (secours) et `meta.json` (ETag par fichier, dates de build, dernière vérification, dernière mise à jour, source). Supprimez le répertoire pour forcer un nouveau téléchargement propre.
* Source : `https://raw.githubusercontent.com/P3TERX/GeoLite.mmdb/download/<file>` (miroir de MaxMind GeoLite2). La vérification de version est une requête conditionnelle (`If-None-Match` avec l'ETag stocké) ; un `304` coûte quelques centaines d'octets.
* Calendrier : première vérification environ 5 secondes après le démarrage (attend que le client Tor soit prêt ; le client est démarré à la demande sauf si vous l'avez arrêté), puis toutes les 24 heures avec une variation aléatoire ; les échecs sont retentés avec backoff (de 5 minutes jusqu'à 6 heures). `cirquora geoip update` ou **Check now** dans Settings vérifie immédiatement.
* Chemin : via le client Tor par défaut (clé d'isolation `sys:geoip`). `geoip_update_via: direct` télécharge depuis cet ordinateur et montre votre adresse IP à GitHub.
* Sûreté : chaque fichier est limité en taille, validé (vrai mmdb, bonne édition, date de build plausible, parcours d'intégrité complet, pas plus ancien que celui installé) et remplacé atomiquement ; un mauvais téléchargement ne remplace jamais une bonne base.
* Attribution : ce produit inclut des données GeoLite2 créées par MaxMind, disponibles sur <https://www.maxmind.com> (EULA GeoLite2, CC BY-SA 4.0). Les bases ne sont pas incluses ; elles sont téléchargées à l'exécution.

## Limites de ressources

Appliquées par le manager et la couche proxy. `cirquora config set limits.<name> <n>`.

| Clé | Défaut | Valide | Signification |
|---|---|---|---|
| `max_endpoints` | 1000 | 1-10000 | En créer davantage échoue avec `limit_exceeded`. |
| `max_connections_total` | 8192 | >= 1 | Connexions client simultanées sur tous les points de terminaison ; au-delà, les nouvelles connexions sont refusées. |
| `max_connections_per_endpoint` | 512 | >= 1 | Connexions simultanées par point de terminaison. |
| `max_parallel_health_checks` | 4 | >= 1 | Sondes de sortie simultanées. |
| `max_parallel_starts` | 16 | >= 1 | Points de terminaison démarrant en même temps (`start --all`). |
| `event_queue_capacity` | 1024 | 16-1000000 | File d'événements bornée ; un débordement est signalé aux abonnés par un événement « lagged ». |
| `log_retention_rows` | 10000 | 100-1000000 | Lignes du journal d'activité conservées dans la base de données. |

La limite de fichiers ouverts du système d'exploitation borne aussi le pool, voir le [dépannage](troubleshooting.md#trop-de-fichiers-ouverts-emfile-avec-de-grands-pools).

## Champs des points de terminaison

Une entrée de `proxies` dans un profil (`ProxyConfig`).

| Champ | Type | Défaut | Signification |
|---|---|---|---|
| `id` | chaîne | (obligatoire dans les profils) | Identifiant stable ; toute chaîne unique (l'interface génère des UUID). Les commandes CLI acceptent un id, un préfixe d'id unique ou le nom. |
| `name` | chaîne | (obligatoire) | 1 à 64 caractères imprimables, sans caractères de contrôle. |
| `group` | id de groupe ou `null` | `null` | Groupe auquel appartient le point de terminaison. |
| `listen_ip` | adresse IP | `127.0.0.1` dans l'interface | Adresse d'écoute. Boucle locale sauf si `allow_external`. |
| `listen_port` | entier | (obligatoire) | 1024-65535. Doit être unique par adresse ; une adresse générique entre en conflit avec toutes les adresses de ce port. |
| `protocol` | `"socks5"` \| `"http_connect"` | (obligatoire) | SOCKS5 (CONNECT uniquement ; ni UDP ni BIND) ou HTTP CONNECT. |
| `overrides` | objet | `{}` | Surcharges par point de terminaison des valeurs par défaut du groupe : `geo`, `recovery`, `rotation`, `unique_exit`. Voir [héritage](#valeurs-par-défaut-des-groupes-et-héritage). |
| `allow_external` | bool | `false` | Consentement explicite pour un `listen_ip` hors boucle locale. Exige `auth`. |
| `auth` | `{username, secret_ref}` ou `null` | `null` | Nom d'utilisateur/mot de passe de l'écouteur. Seule une **référence** au mot de passe est stockée, voir [Secrets](#secrets). |
| `auto_start` | bool | `false` | Démarre en même temps que le moteur. |
| `unique_exit` | bool | `true` | Impose, au mieux, des IP de sortie uniques pour ce point de terminaison. |
| `rotation` | politique de rotation ou `null` | `null` | Rotation automatique ou sticky ; `null` hérite de la valeur par défaut du groupe (sinon, à la demande uniquement). |

## Valeurs par défaut des groupes et héritage

Un groupe (`groups` dans un profil) possède `id`, `name` (1 à 64 caractères) et `defaults` : `geo`, `recovery`, `rotation`, `unique_exit`. Pour un point de terminaison, la valeur effective est : la valeur propre du point de terminaison si elle est définie, sinon celle du groupe, sinon la valeur par défaut de l'application (aucune restriction géographique, réglages de reprise par défaut, rotation à la demande). `unique_exit` sur un groupe n'est qu'une **suggestion** servant à préremplir les nouveaux points de terminaison dans l'interface ; l'indicateur qui compte est celui de chaque point de terminaison. `cirquora inspect` affiche les valeurs résolues.

## Politique géographique et profils géographiques

| Champ | Signification |
|---|---|
| `allow` | Pays de sortie autorisés (ISO alpha-2, stockés en majuscules). Vide = n'importe lequel. |
| `exclude` | Pays de sortie exclus. |
| `strict` | `true` : échoue (`no_exit_for_policy`) si aucune sortie ne correspond ; ne s'assouplit jamais. `false` : le moteur peut utiliser une autre sortie et consigne un avertissement. |

Un pays ne peut pas figurer dans les deux listes. Un **profil géographique** (`geo_profiles` dans un profil) est `{id, name, policy}` : une politique enregistrée que l'interface copie sur des points de terminaison ou des groupes. La prise en charge varie selon le backend ([comparaison](README.md#arti-ou-c-tor) du README).

## Politique de rotation

| Champ | Signification |
|---|---|
| `interval_secs` | New IP automatique toutes les N secondes ; 30-604800 ; `null` = à la demande. |
| `sticky` | Ne jamais effectuer de rotation automatique et ne jamais céder lors d'un conflit d'unicité. Ne peut pas être combiné avec `interval_secs`. |

## Réglages de reprise

| Champ | Défaut | Signification |
|---|---|---|
| `enabled` | `true` | Reprise automatique d'un point de terminaison dégradé ou en échec. |
| `max_attempts` | 5 | Tentatives consécutives avant que le point de terminaison reste `failed` (coupe-circuit). Interface : 1-100. |
| `base_backoff_ms` | 1000 | Backoff exponentiel initial (avec gigue). Interface : au moins 100. |
| `max_backoff_ms` | 60000 | Plafond du backoff ; au moins la valeur initiale. |

## Profils

Un profil est le document portable et versionné destiné à la sauvegarde et à la création en masse. Formats : JSON ou TOML.

```json
{
  "schema_version": 1,
  "settings": { "...": "optional; only the safe subset is applied on import" },
  "groups": [
    {"id": "g-de", "name": "germany", "defaults": {"geo": {"allow": ["DE"], "strict": true}}}
  ],
  "proxies": [
    {"id": "p1", "name": "pool-1", "listen_ip": "127.0.0.1", "listen_port": 10801,
     "protocol": "socks5", "auto_start": true, "group": "g-de"}
  ],
  "geo_profiles": [
    {"id": "gp1", "name": "EU", "policy": {"allow": ["DE", "NL", "SE"], "exclude": [], "strict": false}}
  ]
}
```

- `schema_version` est obligatoire ; les versions plus anciennes sont migrées à l'import.
- Export : `cirquora config export [--format json|toml] [-o file]`, ou Settings -> Advanced. Les exports ne contiennent **aucun secret**.
- Import : `cirquora config validate <file>`, `config import <file> [--dry-run] [--replace]`, ou Settings -> Advanced -> Import (limite de 8 Mo dans l'interface). La validation couvre chaque entrée ; rien n'est appliqué si quoi que ce soit est invalide. La fusion signale les conflits d'id ; `--replace` remplace tous les points de terminaison, groupes et profils géographiques.
- Les **réglages** sensibles pour la sécurité contenus dans un fichier importé (`engine`, `api_enabled`, `api_port`, `run_mode`, `limits`, `dns_via_tor`, `telemetry`, `system`) ne sont jamais appliqués ; l'importeur les liste. Les points de terminaison importés qui se lient hors de la boucle locale ou qui démarrent automatiquement génèrent des avertissements.
- `settings` dans l'exemple est un espace réservé : omettez la clé ou fournissez un objet de réglages complet (`cirquora config export` montre la forme). Les points de terminaison et groupes de la forme indiquée ont été vérifiés en les important dans un démon en fonctionnement.

## Mises à jour (application de bureau)

Le shell de bureau contient un programme de mise à jour signé (Settings -> About -> Updates : version actuelle, **Check now**, **Check for updates automatically**, **Update channel** Stable ou Beta). Les préférences sont stockées dans `update.json` (`auto_check`, `true` par défaut ; `channel`, `stable` par défaut). Il vérifie 45 secondes après le démarrage puis toutes les 24 heures, ne propose que des versions strictement plus récentes (le canal stable ne propose jamais de préversions), vérifie une signature minisign avec la clé publique intégrée à l'application, et n'installe qu'après que vous avez appuyé sur **Install update** (la base de données est d'abord sauvegardée sous `cirquora.db.pre-update-<version>`). **État :** le code est dans l'arbre, mais la clé de signature et la première version n'existent pas encore ; un build sans vraie clé publique indique donc « Updates are not available in this build » et ne fait aucune requête réseau ; c'est inactif tant que les clés de signature ne sont pas configurées, prévu avec la première version ([updater.md](../../updater.md)). Le démon et la CLI ne vérifient jamais les mises à jour.

## Secrets

Les mots de passe des points de terminaison (pour `auth`) ne sont jamais écrits dans la base de données, les profils, les journaux ni les diagnostics. `auth.secret_ref` est un nom servant à retrouver le mot de passe :

1. **Trousseau du système**, nom de service `dev.cirquora.app`, compte = `secret_ref` (macOS Keychain, Windows Credential Manager, Secret Service sous Linux). L'application de bureau l'écrit lorsque vous enregistrez un point de terminaison avec des identifiants.
2. **Variable d'environnement** `CIRQUORA_SECRET_<REF>` pour les démons sans interface : `<REF>` est `secret_ref` en majuscules, avec chaque caractère non alphanumérique remplacé par `_` (`pool-1` devient `CIRQUORA_SECRET_POOL_1`). Le démon essaie d'abord le trousseau, puis l'environnement.

Sous Linux sans Secret Service (serveurs sans interface, bureaux minimaux), le trousseau est indisponible ; utilisez la variable d'environnement. Voir le [dépannage](troubleshooting.md#erreurs-de-trousseau-sous-linux).

## Variables d'environnement

| Variable | Utilisée par | Signification |
|---|---|---|
| `CIRQUORA_DATA_DIR` | démon, CLI, bureau | Répertoire de données (par défaut selon le système). |
| `CIRQUORA_SOCKET` | démon, CLI, bureau (l'option `--socket` l'emporte) | Chemin du socket IPC ou nom du pipe Windows. Le répertoire doit vous appartenir avec le mode 0700 ; le chemin doit être plus court que la limite de longueur de chemin de socket du système (environ 104 caractères sous macOS, 108 sous Linux). |
| `CIRQUORA_ENGINE` | shell de bureau | Surcharge de développement : `arti`, `ctor` ou `mock` (`mock` exige un build avec la fonctionnalité `mock-engine`). |
| `CIRQUORA_TRAY` | shell de bureau | `1` ou `0` force l'hypothèse « l'icône de la zone de notification est visible » utilisée par **Close to tray** sous Linux (sinon devinée d'après `XDG_CURRENT_DESKTOP`). |
| `CIRQUORA_DAEMON_BIN` | shell de bureau | Chemin du binaire `cirquora-daemon` à lancer en mode background. |
| `CIRQUORA_TOR_BIN` | backend C Tor | Chemin du binaire `tor` (sinon `PATH`). Doit être un chemin absolu vers un exécutable non modifiable par tous. |
| `CIRQUORA_API_TOKEN` | démon avec `http-api` | Jeton Bearer (au moins 16 caractères) à la place de `<data_dir>/api-token`. Une valeur plus courte est ignorée silencieusement et le fichier de jeton est utilisé. |
| `CIRQUORA_UPDATE_ENDPOINT` | shell de bureau | Remplace l'URL du manifeste de mise à jour (https uniquement) ; voir [Mises à jour](#mises-à-jour-application-de-bureau). |
| `CIRQUORA_NETD_SOCKET` | démon, CLI, shell de bureau | Socket (Windows : pipe) du helper privilégié `cirquora-netd` ; voir les [réglages du mode système complet](#réglages-du-mode-système-complet). |
| `CIRQUORA_NETD_STATE_DIR` | helper (Linux) | Répertoire d'état du helper (plan, époque, marqueurs). |
| `CIRQUORA_SECRET_<REF>` | démon | Mot de passe de l'écouteur, voir [Secrets](#secrets). |
| `RUST_LOG` | démon | Filtre de journalisation (prioritaire sur `--log`). |
| `NO_COLOR` | CLI | Désactive les couleurs. |

## Options du démon

`cirquora-daemon [run] [--data-dir <dir>] [--engine <arti|ctor>] [--tor-bin <path>] [--socket <path>] [--log <filter>]` (`--log` prend la syntaxe RUST_LOG, `info` par défaut). Sans `--engine`, le démon utilise le moteur des réglages enregistrés. Attention à l'orthographe : la valeur de l'option est `ctor`, alors que la valeur du réglage enregistré est `c_tor`. `--engine mock` n'existe que dans les builds avec la fonctionnalité `mock-engine`. `--tor-bin` (ou `CIRQUORA_TOR_BIN`, puis `PATH`) désigne le binaire `tor` pour C Tor ; ce n'est volontairement pas un réglage enregistré. Le démon s'exécute au premier plan ; arrêtez-le avec `cirquora daemon stop`, SIGTERM ou Ctrl-C. Sous Unix, au démarrage, il relève sa limite souple de fichiers ouverts vers la limite stricte (plafonnée à 65535) et refuse de démarrer avec un message clair si `limits.max_endpoints` ne peut pas tenir.

## Règles de validation

Appliquées de manière identique à chaque frontière (interface, CLI, IPC, import, API) :

- Nom : 1 à 64 caractères imprimables.
- Port : 1024-65535 (les ports privilégiés sont rejetés), pas deux points de terminaison sur la même adresse et le même port.
- Un `listen_ip` hors boucle locale exige `allow_external: true` et `auth`.
- Intervalle de rotation 30-604800 s, pas avec `sticky`.
- Les codes de pays sont deux lettres ASCII ; un pays ne peut pas être à la fois autorisé et exclu.
- Réglages du mode système complet : lanes 8-22, rotation d'au moins 60 s, au plus 64 pays de sortie, `udp` uniquement `block`.
- Statistiques : `stats.retention_days` 7-3650.
- Réglages : `language` vaut `en` ou `ru` ; `health_interval_secs` 5-86400 ; `api_port` >= 1024 ; `telemetry` doit être false ; limites dans les plages ci-dessus.
