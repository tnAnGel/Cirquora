# Mode système complet (guide utilisateur)

> Traduit de l'original anglais ; en cas de divergence, la version anglaise fait foi.

Le mode système complet (whole-system mode) envoie **tout le trafic TCP de cet ordinateur** à travers Tor, répond au DNS à travers Tor et, avec la
**protection contre l'exposition de l'IP** (IP exposure protection) activée, bloque le réseau plutôt que de retomber sur une connexion directe.
Il vient s'ajouter à l'ancien mode **pool de proxys** (points de terminaison proxy locaux auxquels les applications choisissent de se connecter).

Conception : [system-mode-architecture.md](../../system-mode-architecture.md).
Ce qui peut encore fuiter : [system-mode-threat-model.md](../../system-mode-threat-model.md). Installation du helper :
[system-mode-install.md](../../system-mode-install.md).

## Sommaire

- [État : ce qui est vérifié et ce qui ne l'est pas](#état--ce-qui-est-vérifié-et-ce-qui-ne-lest-pas)
- [Fonctionnement](#fonctionnement)
- [L'activer](#lactiver)
- [La protection contre l'exposition de l'IP expliquée](#la-protection-contre-lexposition-de-lip-expliquée)
- [Lanes](#lanes)
- [Réglages](#réglages)
- [Ligne de commande et API](#ligne-de-commande-et-api)
- [Limites : ce qui n'est pas protégé](#limites--ce-qui-nest-pas-protégé)
- [Dépannage](#dépannage)
- [Récupération : rétablir le réseau](#récupération--rétablir-le-réseau)

## État : ce qui est vérifié et ce qui ne l'est pas

| Partie | Vérifié par exécution | Non vérifié |
|---|---|---|
| Démon, IPC, intégration CLI (connexion, lanes, statistiques avec sources `lane:N`, blocage/récupération, restauration, validation des réglages, `helper_missing`, arrêt, connexion automatique) | Oui : tests du démon avec le backend de helper **simulé** (mock), un TUN en mémoire et un moteur Tor simulé (aucun changement réel du réseau) | - |
| Tor réel (Arti) via l'orchestrateur avec le helper simulé et un TUN en mémoire | Oui, une exécution douce (voir les notes de développement) | Un test d'endurance (soak) long |
| Pare-feu/routage/DNS Linux (nftables, routage par politique) | Oui, dans un laboratoire de conteneurs (voir [system-mode-linux.md](../../system-mode-linux.md)) | Preuve par capture de paquets pour chaque chemin de fuite ; courses au démarrage/à la mise à jour |
| Backends macOS (pf, utun, `networksetup`) et Windows (WFP, Wintun) | Compilés, essais à blanc (dry-run) et tests unitaires seulement | **Jamais exécutés sur un vrai système**. Ne vous y fiez pas encore |
| Transmission du périphérique TUN du helper au démon | Oui (unix) : les tests du démon utilisent le vrai `NetdClient` sur une vraie socket unix face au serveur du helper avec le backend simulé : le descripteur arrive en `SCM_RIGHTS`, est adopté, et est repris après que le helper a recréé le TUN | Un démon avec le vrai helper privilégié sur une vraie machine (jamais exécuté) ; le fournisseur de canal de données Windows (`HelperPipeProvider`) compile mais n'a jamais été exécuté |

Une exécution réelle (RUN, 2026-12-04) : le vrai moteur Arti sur le réseau Tor public, le helper netd **simulé** (aucun changement de pare-feu, de route ou de DNS sur la machine), un TUN en mémoire, la CLI `cirquora` face au démon dans le même processus
(`cargo run -p cirquora-daemon --example live_system_cli`). Les huit lanes étaient toutes actives environ 16 s après la commande de connexion, l'état
est passé de `degraded (2/8)` à `connected`, une requête HTTP acheminée par TUN -> pile -> lane -> Tor a reçu `HTTP/1.1 200 OK`,
le helper simulé était propre après `disconnect`. Sortie de la CLI à la fin de l'exécution (les IP de sortie sont de vraies sorties Tor) :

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

« Pris en charge » signifie qu'un rapport de test le prouve. À l'heure où ces lignes sont écrites, aucune plateforme n'est prouvée pour un usage quotidien. Considérez le mode système
complet comme **expérimental**.

## Fonctionnement

```
 applications ──TCP──▶ TUN device ──▶ userspace TCP stack ──▶ lane (one of 8-22 Tor identities) ──▶ Tor ──▶ exit
      │                                   │
      └──DNS (port 53)─────────────────▶ answered by Cirquora through Tor (the exit resolves names)
```

* Le **démon** s'exécute sans droits d'administrateur. Chaque modification du réseau (règles de pare-feu, TUN, routes, résolveur)
  est faite par le petit **helper** privilégié `cirquora-netd`, le seul processus qui le puisse. Le démon le joint par
  une socket locale (par défaut `/run/cirquora-netd/netd.sock` sous Linux, `/var/run/cirquora-netd/netd.sock` sous macOS,
  `\\.\pipe\cirquora-netd` sous Windows ; à remplacer par la variable d'environnement `CIRQUORA_NETD_SOCKET`).
* **L'ordre est un invariant** : les règles de blocage sont installées d'abord, puis le TUN et les routes, et seulement ensuite
  le trafic passe par Tor. La déconnexion suit l'ordre inverse. Il n'y a aucun moment intermédiaire où le trafic direct
  est autorisé.
* L'UDP ne peut pas être transporté par Tor et il est bloqué (le compteur « Blocked UDP » de l'état indique combien). L'IPv6 est
  bloqué par défaut.
* La sortie voit des noms, pas des adresses IP : quand une application a résolu un nom via Cirquora, la connexion est
  établie vers le **nom** au niveau de la sortie.

## L'activer

1. **Installez le helper une fois** (nécessite des droits d'administrateur ; l'application l'explique à la première connexion). Voir
   [system-mode-install.md](../../system-mode-install.md). Sans lui, chaque commande système échoue avec l'erreur
   `helper_missing` et **rien n'est modifié**.
2. Démarrez le démon (`cirquora-daemon`, ou l'application de bureau qui l'embarque).
3. Connectez-vous :

   ```console
   $ cirquora system connect              # whole-system, 12 lanes (or the saved count), protection ON
   $ cirquora system connect --lanes 16
   $ cirquora system status
   ```

   `connect` rend la main quand les règles et le TUN sont installés **et mesurés**, puis attend les lanes. L'écran d'accueil
   (Home) de l'application de bureau fait la même chose avec son grand bouton unique.
4. Facultatif : `auto_connect` (réglage `system.auto_connect`) rétablit le mode système complet au démarrage du démon si
   le mode système complet était le dernier mode auquel vous vous êtes connecté.

Le mode enregistré (`system.mode`) est le dernier mode auquel vous vous êtes connecté (le bouton du bureau et `auto_connect` le réutilisent ; la commande IPC `system_connect` sans mode aussi) ; `cirquora system connect --mode proxy-pool` démarre à la place le
moteur et tous les points de terminaison proxy configurés (aucun helper nécessaire).

## La protection contre l'exposition de l'IP expliquée

La protection est un **kill switch** dans le pare-feu du système d'exploitation. Tant que le mode système complet est actif et que la
protection est **activée** (par défaut) :

* le seul trafic autorisé à quitter directement la machine est la boucle locale (loopback), le périphérique TUN, le réseau local (si
  `lan_exempt`) et les propres connexions de Cirquora vers les relais Tor ;
* quand Tor n'est pas utilisable (démarrage, plantage, toutes les lanes mortes), le helper **bloque aussi le tunnel**. Vos applications
  n'ont alors simplement plus de réseau (« Blocked »). C'est la protection qui fonctionne, pas un bogue. Votre vraie adresse IP n'est
  montrée à personne ;
* l'état est **mesuré** à partir des règles réelles, jamais supposé. Si les règles ne peuvent pas être installées ou vérifiées, la connexion
  échoue et ne prétend pas réussir ;
* les règles vivent dans le noyau du système d'exploitation. Elles **survivent à un plantage de l'application, du démon ou du helper** et (par
  conception) à un arrêt normal du démon pendant la connexion : la machine reste bloquée jusqu'à ce que vous vous reconnectiez, vous vous déconnectiez ou
  exécutiez `cirquora system restore`. Le démon le consigne quand il s'arrête et l'état affiche la protection `blocking`.

Avec la protection **désactivée** : les pannes de Tor ne bloquent rien ; vous voyez un avertissement et, après un délai de grâce, le tunnel
est supprimé pour que le trafic direct fonctionne. **Votre vraie adresse IP est alors exposée chaque fois que Tor est hors service.** La désactiver
exige toujours une confirmation explicite (`--yes` en CLI, une boîte de dialogue dans l'application), et elle est refusée tant que le réseau est
bloqué parce que Tor est en mauvaise santé (rétablissez plutôt le réseau).

Les changements en cours de connexion s'appliquent sans interruption : activer la protection arme d'abord les règles ; la désactiver les retire
alors que le tunnel continue de transporter le trafic.

## Lanes

Une **lane** est une identité Tor permanente de ce mode : ses propres circuits et, autant que Tor le permet, sa propre IP de sortie. Vous choisissez
de **8 à 22** lanes (12 par défaut) ; les valeurs hors de cette plage sont rejetées partout (réglages, IPC, CLI, interface). Les nouvelles connexions TCP
sont réparties sur les lanes actives (`sticky` : la même destination garde la même lane ; ou `round_robin`). Une lane morte
est remplacée par une nouvelle identité avec une pause exponentielle. Les lanes sont surveillées par des sondes actives ; chaque champ affiché
(IP de sortie, pays, latence) est mesuré.

États : **Connected** = toutes les lanes actives, **Degraded** = certaines actives, **Blocked** = aucune active (la protection bloque).
`cirquora system refresh [lane...]` (« New IP ») donne une nouvelle identité aux lanes choisies ou à toutes ; deux lanes peuvent quand même se retrouver avec
la même IP de sortie, ce qui est signalé par `DUP` (c'est Tor qui décide des sorties ; l'unicité est au mieux).

## Réglages

`cirquora config get system` / `cirquora config set system.<field> <value>` (ou l'écran Settings). Les profils importés
ne les modifient jamais.

| Champ | Par défaut | Signification |
|---|---|---|
| `mode` | `proxy_pool` | Dernier mode choisi |
| `ip_protection` | `true` | Le kill switch |
| `lanes` | 12 | 8-22 |
| `dispatch` | `sticky` | `sticky` ou `round_robin` |
| `lane_rotation_secs` | aucun | Remplacer l'identité de chaque lane à cette fréquence (au moins 60) |
| `lan_exempt` | `true` | Les plages privées contournent Tor et le blocage |
| `ipv6` | `block` | `block` ou `route` |
| `udp` | `block` | Uniquement `block` |
| `exit_countries` | vide | Liste d'autorisation des pays de sortie pour chaque lane |
| `auto_connect` | `false` | Se connecter au démarrage du démon |

Appliqués **à chaud** pendant la connexion : `lanes`, `dispatch`, `lane_rotation_secs` (un nouveau pool est démarré et substitué dès qu'il
est opérationnel ; sans interruption). Appliqués à la **prochaine connexion** : `ipv6`, `udp`, `lan_exempt`, `exit_countries`. `ip_protection` change
via `system protection on|off` (les modifications de réglages qui la désactiveraient pendant la connexion sont refusées).

### Autre usage réseau du démon

Tout le reste de ce que fait le démon sur le réseau passe aussi par Tor dans ce mode. La seule exception est la mise à jour de la base GeoIP
quand vous réglez vous-même `geoip_update_via` sur `direct` : elle se connecterait **directement** (le helper autorise le trafic propre du démon)
et montrerait votre vraie IP à l'hôte GeoIP. Avec la protection **activée**, le démon **refuse** donc : `connect` échoue avec
`direct_egress_feature` (rien n'est installé), modifier le réglage pendant la connexion affiche la même erreur dans l'état, et la
connexion propre du programme de mise à jour est refusée. Avec la protection **désactivée**, il avertit seulement dans le journal d'activité à chaque connexion et à chaque mise à jour
de ce type. Laissez la valeur par défaut `tor`.

### Moteurs Tor avec une liste de relais incomplète (C Tor)

Le kill switch autorise les connexions propres de Tor par identité de processus et par une liste d'adresses de relais que le moteur annonce
([relay-allowlist.md](../../relay-allowlist.md)). Le moteur Arti annonce chaque adresse avant de la contacter (liste exacte). Le moteur C Tor
ne le peut pas : sa liste est au mieux. Avec la protection activée, une connexion avec un tel moteur est **refusée** (`relay_list_incomplete`).
`cirquora system connect --accept-incomplete-relay-list` (ou `accept_incomplete_relay_list` dans la commande IPC
`system_connect`) l'accepte pour cette seule connexion : **cela affaiblit le kill switch** (les connexions de Tor vers des relais absents de
la liste sont bloquées par le pare-feu, donc la disponibilité en souffre ; là où la plateforme ne peut pas identifier le moteur, le permis
ne porte que sur la destination). Il n'est jamais enregistré et il est journalisé comme avertissement ; `auto_connect` ne l'utilise jamais.

## Ligne de commande et API

```console
cirquora system connect [--mode whole-system|proxy-pool] [--lanes N] [--no-protection] [--accept-incomplete-relay-list] [--no-wait] [--yes]
cirquora system disconnect [--restore-network]
cirquora system status [--json]
cirquora system lanes [--json]
cirquora system refresh [<lane-id>...]
cirquora system restore [--dry-run] [--platform linux|macos|windows] [--yes]
cirquora system protection on|off [--yes]
```

Référence complète : [cli.md](cli.md#cirquora-system). Commandes IPC locales : `system_status`, `system_connect{mode?, accept_incomplete_relay_list?}`,
`system_disconnect{restore_network?}`, `system_restore`, `system_set_protection{enabled, confirmed?}`,
`system_refresh_lanes{ids?}` ; événements (sujet `system`) : `system` (`SystemStatus` complet, au plus 4 par seconde) et
`system_blocked`. Codes d'erreur : `helper_missing`, `protection_unavailable`, `confirmation_required`, `wrong_state`,
`netd_failed`, `unsupported`, `relay_list_incomplete`, `direct_egress_feature`, plus l'habituel `invalid_config`. L'API HTTP facultative en boucle locale a une seule route en lecture seule,
`GET /v1/system/status` ([api.md](../../api.md)) ; la connexion et le commutateur de protection ne sont volontairement pas exposés via HTTP.

### Transmission du TUN et dérive

Le helper crée l'interface TUN (`prepare`) ; le démon reçoit ensuite le périphérique de paquets du helper avec la requête netd
`tun_handoff` (unix : le descripteur de fichier voyage en `SCM_RIGHTS` sur une connexion dédiée, encadrement `Utun` sous macOS et
`Raw` sous Linux ; `HelperFdSource` dans `crates/cirquora-daemon/src/system.rs`). Sous Windows, le helper garde la session Wintun et
propose un canal de données authentifié ; le démon l'adopte avec `HelperPipeProvider` (`into_pipe`, vérifié à la compilation seulement, jamais exécuté sous
Windows). Les tests en mémoire le remplacent par un `MemTun` ; un test du démon pilote aussi le vrai client sur une vraie socket unix face au serveur
du helper (backend simulé).

Le descripteur est redemandé chaque fois que le helper signale un TUN recréé : le contrôleur exécute périodiquement le `reconcile` du helper
(`Timing::reconcile_interval`, 30 s), après un réveil de veille (saut d'horloge) et sur
`Manager::system_network_changed()` (pour un observateur réseau de la plateforme, comme l'enveloppe de bureau), répare les routes, le DNS et le kill
switch, et après `tun_recreated` il arrête la pile et prend un nouveau descripteur. Le helper exécute en plus sa propre
boucle (`reconcile_secs` dans `netd.json`, écrit par les installateurs à 10 s, avec `engine_uids` qui épingle le compte du moteur). Sous macOS,
le démon nomme le périphérique `utun9` dans son plan (le noyau nomme les périphériques utun ; le helper refuse un `utun` nu). Un commutateur de protection
à l'exécution est mémorisé par le helper, de sorte qu'une réparation ultérieure fonctionne aussi avec la protection désactivée.

## Limites : ce qui n'est pas protégé

Version courte ; la liste complète est dans [system-mode-threat-model.md](../../system-mode-threat-model.md#9-honest-limits-what-whole-system-mode-does-not-do).

* **Ce n'est pas Tor Browser.** Les applications gardent leurs empreintes (user agent, polices, canvas, TLS, fuseau horaire, langue).
  WebRTC peut encore révéler à une page les adresses des interfaces locales. Les comptes connectés et les cookies vous identifient quelle que soit l'IP.
* **Les relais de sortie voient les destinations et le trafic non chiffré.** Utilisez HTTPS ou un autre chiffrement de bout en bout.
* **La corrélation de trafic** par un adversaire qui observe les deux extrémités n'est pas couverte ; davantage de lanes n'y change rien.
* **L'UDP ne fonctionne pas** (QUIC/HTTP3, VoIP, jeux, NTP hors réseau local) et **l'IPv6 est bloqué** par défaut. Les services qui bloquent les sorties
  Tor vous bloquent.
* **Non protégés :** les machines virtuelles en pont (bridged), les autres appareils (téléphones en partage de connexion depuis cet ordinateur, le routeur) et tout
  ce qui n'utilise pas le chemin de paquets de cet ordinateur. Un administrateur local ou un processus exécuté sous le compte du moteur
  peut contourner la protection.
* Votre fournisseur peut voir que vous utilisez Tor (les bridges aident mais ne le cachent pas entièrement).

## Dépannage

| Symptôme | Cause et action |
|---|---|
| `helper_missing` / code de sortie 11 | Le helper réseau n'est pas installé ou ne tourne pas, ou le chemin de la socket diffère. Installez-le ([system-mode-install.md](../../system-mode-install.md)) ou définissez `CIRQUORA_NETD_SOCKET`. Rien n'a été modifié. |
| `relay_list_incomplete` | Le moteur (C Tor) ne peut pas lister chaque relais qu'il contacte et la protection est activée. Utilisez le moteur Arti, ou acceptez le permis plus faible pour une connexion avec `--accept-incomplete-relay-list`. |
| `direct_egress_feature` | Un réglage enverrait le trafic propre du démon en dehors de Tor (`geoip_update_via=direct`). Remettez-le à `tor`, ou désactivez la protection. Rien n'a été modifié. |
| `protection_unavailable` / sortie 12 | Le helper ne peut pas installer ou vérifier le kill switch ici (permissions, `nft`/`pfctl` absent, plateforme non prise en charge). La connexion est refusée volontairement ; le message nomme la cause. |
| Erreur `tun: ...` à la connexion | Le périphérique TUN n'a pas pu être reçu du helper (échec de la transmission du descripteur). Le réseau reste bloqué quand la protection est activée ; exécutez `cirquora system restore` ou réparez le helper puis reconnectez-vous. |
| État `BLOCKED`, les applications n'ont pas de réseau | Tor n'est pas utilisable (aucune lane active). C'est la protection. Attendez la récupération (quelques secondes de Tor stable), essayez `cirquora system refresh`, consultez `cirquora logs --component system`. Un changement de réseau (nouveau Wi-Fi) peut prendre un moment. |
| L'état reste `connecting (0/N lanes up)` | Le client Tor (Tor client) est en bootstrap ou n'a pas de réseau. Les réseaux bloqués peuvent nécessiter des bridges (pas encore couverts par ce mode). |
| `wrong_state` / sortie 13 | La commande ne convient pas à l'état (connexion alors que déjà connecté, refresh alors que déconnecté, changement de protection pendant qu'elle change). |
| Impossible d'arrêter le client Tor | `engine stop` est refusé tant que le mode système complet est connecté : faites d'abord `cirquora system disconnect`. |
| Plus d'internet après l'arrêt du démon | Par conception : avec la protection activée, un arrêt normal laisse le kill switch en place. Démarrez le démon et connectez-vous, ou `cirquora system restore`. |
| Imprimante/NAS du réseau local inaccessible | `system.lan_exempt` est désactivé, ou l'appareil est hors des plages privées. |
| Un VPN est en cours d'exécution | Ne combinez pas deux produits de tunnel ; voir le modèle de menace V8. |

Journaux : `cirquora logs --component system` ; avec le démon au premier plan, définissez `RUST_LOG=debug`.

## Récupération : rétablir le réseau

Par ordre de préférence :

1. `cirquora system disconnect` (la voie normale ; ordre inverse, sûre).
2. `cirquora system restore` (urgence) : supprime chaque règle, route, périphérique TUN et remplacement DNS de Cirquora. Peut être exécutée à tout
   moment, plusieurs fois. **Votre vraie IP est ensuite exposée à toutes les applications.** Elle demande une confirmation (`--yes` pour l'éviter).
   Elle fonctionne **sans le démon** : quand le démon ne répond pas, la commande exécute directement le même code que l'outil autonome
   `cirquora-restore` et le dit (elle nécessite alors des droits d'administrateur). `--dry-run` affiche ce qui serait supprimé et
   ne change rien, sans rien contacter (`--platform` affiche les commandes d'une autre plateforme).
3. Le binaire autonome `cirquora-restore` (sans démon, sans état du helper ; voir [system-mode-install.md](../../system-mode-install.md#5-the-emergency-binary-cirquora-restore)).
4. L'application de bureau : le bouton **Restore network** dans la bannière de blocage et le menu de la barre d'état.
5. Dernier recours, si la machine ne peut pas du tout lancer l'outil : les notes du mode sans échec dans `RESTORE.txt` livré avec le binaire
   de restauration.

Désinstaller l'application et le helper supprime aussi toutes les règles, routes et pilotes.
