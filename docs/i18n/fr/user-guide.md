# Guide utilisateur

> Traduit de l'original anglais ; en cas de divergence, la version anglaise fait foi.

Ce guide parcourt l'application de bureau écran par écran et explique les idées qui sous-tendent un pool de proxys aux IP de sortie distinctes, ainsi que le mode système complet expérimental. Les mêmes opérations existent dans la [CLI](cli.md). Les captures d'écran sont prises avec le backend de développement de l'interface (données simulées et helper simulé) et étiquetées comme telles.

## Sommaire

- [Les concepts en une minute](#les-concepts-en-une-minute)
- [Disposition, raccourcis, palette de commandes](#disposition-raccourcis-palette-de-commandes)
- [Home](#home)
- [Lanes](#lanes)
- [Overview](#overview)
- [Proxies](#proxies)
- [Créer un pool](#créer-un-pool)
- [IP de sortie uniques et rotation](#ip-de-sortie-uniques-et-rotation)
- [Groupes](#groupes)
- [Emplacements et profils géographiques](#emplacements-et-profils-géographiques)
- [Statistics](#statistics)
- [Activity](#activity)
- [Settings](#settings)
- [Mode système complet, protection et restauration](#mode-système-complet-protection-et-restauration)
- [Exporter le pool](#exporter-le-pool)
- [Modes d'exécution : bureau et arrière-plan](#modes-dexécution--bureau-et-arrière-plan)

## Les concepts en une minute

| Terme | Signification |
|---|---|
| **Point de terminaison proxy** (proxy endpoint) | Un écouteur local (`127.0.0.1:PORT`, SOCKS5 ou HTTP CONNECT) auquel se connecte votre logiciel. L'interface l'appelle « proxy ». |
| **Client Tor / moteur** (Tor client / engine) | Une instance d'implémentation Tor (Arti ou C Tor) partagée par tous les points de terminaison. Vous la démarrez et l'arrêtez dans **Overview**. |
| **Circuit** | Un chemin à travers trois relais Tor, construit par le moteur. Non affiché par point de terminaison. |
| **Flux** (stream) | Une connexion TCP proxifiée, transportée par un circuit. |
| **Relais de sortie** (exit relay) | Le dernier relais d'un circuit ; c'est lui qui se connecte à la destination. |
| **IP de sortie** (exit IP) | L'adresse que voit la destination. Cirquora la mesure avec une petite sonde ; c'est une observation, pas une promesse. |
| **Clé d'isolation** (isolation key) | Valeur propre à chaque point de terminaison ; des flux ayant des clés différentes ne partagent jamais un circuit. « New IP » donne à un point de terminaison une nouvelle clé. |

Un point de terminaison ne peut acheminer du trafic que lorsque le moteur est **Ready**. États d'un point de terminaison : Stopped, Starting, Bootstrapping, Ready, Healthy, Degraded, Recovering, Failed, Stopping. « En service » (serving) signifie Ready, Healthy ou Degraded.

## Disposition, raccourcis, palette de commandes

Une barre latérale avec neuf écrans (Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings), une barre d'état (état du moteur, points de terminaison en fonctionnement/total, problèmes, connexions, débit) et une barre de titre avec la palette de commandes, la liste des raccourcis et les sélecteurs de thème et de langue. Une étiquette jaune « Dev backend » dans la barre de titre signifie que l'interface fonctionne avec des données simulées.

| Raccourci (Cmd sous macOS, Ctrl ailleurs) | Action |
|---|---|
| `Mod+1` ... `Mod+9` | Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings |
| `Mod+K` | Palette de commandes (naviguer, démarrer/arrêter tout, New IP, exporter le pool, thème, langue, actions du moteur) |
| `?` | Liste des raccourcis |
| `Mod+N` | New proxy |
| `Mod+B` | Réduire ou développer la barre latérale |

L'interface est disponible en anglais et en russe (la langue suit celle du système au premier démarrage ; modifiez-la dans Settings -> General ou dans la barre de titre). Thème : système, clair ou sombre.

## Home

<img src="../../assets/screenshot-home.png" alt="Home" width="720">

*Capture d'écran du backend de développement : données simulées et helper simulé.*

Le premier écran. Il répond à une seule question : « mon trafic passe-t-il par Tor, et comment l'activer ou le désactiver ? ».

- **Ce à quoi se connecter.** Deux cartes : **Whole system** (tout le trafic TCP de cet ordinateur passe par Tor, le DNS est résolu à travers Tor, l'UDP et l'IPv6 sont bloqués ; nécessite le helper privilégié) et **Proxy pool** (démarre vos points de terminaison proxy locaux ; seuls les programmes que vous dirigez vers un proxy utilisent Tor, rien d'autre ne change). Le choix est enregistré et réutilisé par le bouton, la zone de notification et `auto_connect`. Il est verrouillé pendant la connexion : déconnectez-vous pour le changer.
- **Le bouton.** Un grand bouton **Connect** / **Disconnect** avec l'état en dessous : Disconnected, Connecting (avec les lanes actives), Connected, Degraded (certaines lanes hors service), Blocked (voir ci-dessous), Failed. **Options** ouvre Settings -> Whole-system mode (lanes, protection et les autres [réglages](configuration.md#réglages-du-mode-système-complet)) ; **Refresh circuits** donne aux circuits une nouvelle identité (disponible pendant la connexion).
- **Trois cartes.** Proxys en fonctionnement (ou lanes actives), pays de sortie, latence médiane. Toutes les valeurs sont mesurées.
- **Protection contre l'exposition de l'IP** (IP exposure protection). Un commutateur (activé par défaut) avec une explication. **Off** demande une confirmation et dit ce que cela expose. Elle ne s'applique qu'au mode système complet ; le mode pool de proxys ne modifie jamais votre réseau.
- **Première connexion sans le helper.** Une boîte de dialogue explique qu'un petit helper privilégié doit être installé, demande au système d'exploitation les droits d'administrateur (« Install helper and connect ») et ne fait rien tant que vous n'avez pas accepté. Voir [installer le helper](../../system-mode-install.md). Avec un backend de développement, c'est simulé.
- **Bannière Blocked.** Quand le réseau est bloqué (protection activée et Tor inutilisable, ou règles laissées par un plantage), la bannière l'indique, avec **Retry** et **Restore network**. Voir la [récupération](#récupération--rétablir-le-réseau).

Fermer la fenêtre ne déconnecte jamais le mode système complet. Quitter alors que la protection est armée est refusé une première fois avec un avertissement, car le kill switch reste dans le système jusqu'à ce que vous vous déconnectiez ou rétablissiez le réseau.

## Lanes

<img src="../../assets/screenshot-lanes.png" alt="Lanes" width="720">

*Capture d'écran du backend de développement : lanes simulées.*

L'écran **Lanes** montre le mode système complet de l'intérieur. Une **lane** est une identité Tor permanente de ce mode : ses propres circuits et, autant que Tor le permet, sa propre IP de sortie. Les nouvelles connexions TCP sont réparties sur les lanes actives (**sticky** : la même destination garde sa lane, ou **round robin**). Cinq cartes : lanes actives sur le total, pays de sortie, latence médiane, paquets UDP bloqués (Tor ne peut pas transporter l'UDP) et l'état de la protection lu dans les règles du pare-feu. Le tableau a une ligne par lane : état (Healthy, Starting, Recovering, Failed, Stopped), IP de sortie, pays, latence, flux actifs, octets entrants et sortants, date du dernier succès de la sonde, durée pendant laquelle l'IP de sortie est conservée, dernière erreur, et un bouton **New IP** pour cette lane. Filtres : All, Live, Starting, Failed, Stopped, et une recherche par numéro de lane, IP ou pays. **Refresh all** (et le **New IP** par lane) donne aux lanes une nouvelle identité ; **les connexions d'une lane renouvelée sont fermées** et doivent se reconnecter, et l'application demande confirmation avant de remplacer toutes les lanes. Une lane qui partage son IP de sortie avec une autre lane active est signalée comme doublon : c'est Tor qui choisit les sorties, l'unicité est donc ici aussi au mieux. L'écran est vide (avec une indication) tant que le mode système complet n'est pas connecté. Les mêmes données se trouvent dans `cirquora system lanes`.

## Overview

<img src="../../assets/screenshot-overview.png" alt="Overview" width="720">

*Capture d'écran du backend de développement avec des données d'exemple.*

Cinq tuiles : état du moteur (avec le pourcentage de bootstrap), points de terminaison en fonctionnement sur le total, points de terminaison avec problèmes, connexions actives, débit (descendant et montant). En dessous : **Start engine / Stop engine** et **Refresh circuits** (nouveaux circuits pour les nouvelles connexions ; les connexions existantes continuent), un court graphique de trafic, la santé des groupes, et les derniers événements importants avec un lien vers Activity.

Arrêter le moteur arrête d'abord tous les points de terminaison.

## Proxies

<img src="../../assets/screenshot-proxies.png" alt="Proxies avec l'inspecteur" width="720">

*Capture d'écran du backend de développement avec des données d'exemple.*

Le tableau principal (virtualisé, il reste donc réactif avec de gros pools). Colonnes : état, nom, groupe, pays, point de terminaison local, IP de sortie, latence, durée de fonctionnement, actions de ligne ; le menu **Columns** ajoute le protocole, les connexions, le trafic et la dernière vérification. Un badge **dup** à côté de l'IP de sortie signifie qu'un autre point de terminaison en service a actuellement la même IP de sortie (mesurée) ; une coche signifie unique.

- **Search** recherche par nom, port ou IP. Filtres : état (tous / en fonctionnement / problèmes / arrêtés), pays, groupe.
- **Actions de ligne** : démarrer ou arrêter, **New IP**, et un menu (redémarrer, modifier, copier le point de terminaison, copier l'IP de sortie, supprimer).
- **Sélectionnez** des lignes avec les cases à cocher ou la barre d'espace ; le menu **Actions** agit sur la sélection : démarrer, arrêter, redémarrer, **New IP for selected**, supprimer, **Export selected as list** ; et sur tout le pool : **Start all**, **Stop all**, **New IP for all running**, **Export pool as list**.
- **Inspecteur** (clic sur une ligne) : détails de connexion, latence, durée de fonctionnement, connexions actives, trafic, pays et IP de sortie, caractère unique ou non de l'IP de sortie, date de son dernier changement, politique géographique (propre ou héritée), protocole, groupe, liaison, démarrage automatique, réglages d'unicité de sortie et de rotation, événements récents de ce point de terminaison, et Stop / Restart / New IP / Edit / Delete.
- Clavier : flèches pour se déplacer, Espace pour sélectionner, Entrée pour modifier.

Champs de la boîte de dialogue de modification : nom, protocole, port local (avec **Suggest free port**), groupe, adresse d'écoute, pays de sortie (autorisés, exclus, strict), démarrage automatique, IP de sortie unique, rotation d'IP, et **Allow external access** (voir [Modèle de sécurité](security.md) ; exige des identifiants et une confirmation explicite).

## Créer un pool

**Un par un.** Proxies -> **New proxy** (`Mod+N` ; la partie principale du bouton scindé crée un proxy, la flèche ouvre **New proxy...** et **New group of proxies...**). Utilisez **Suggest free port** à chaque fois ; les ports vont de 1024 à 65535 et doivent être uniques.

**Tout un groupe à la fois.** Utilisez la flèche à côté de **New proxy** (ou la palette de commandes) -> **New group of proxies...**, ou basculez la boîte de dialogue sur **Multiple**. Choisissez combien (1-200, dans la limite du nombre de points de terminaison), un préfixe de nom, le premier port (les ports sont attribués dans l'ordre, en sautant ceux déjà utilisés), le protocole, les réglages de sortie et de rotation, et éventuellement un groupe (aucun, existant ou nouveau). Les points de terminaison créés en lot le sont toujours sur `127.0.0.1` (utilisez un proxy unique pour l'accès externe). La création se fait un par un avec une progression et peut être interrompue ; si quelque chose échoue, on vous indique combien ont été créés et pourquoi, et vous pouvez les garder ou **Delete the created ones**.

**Beaucoup à la fois depuis un fichier.** Écrivez un [profil](configuration.md#profils) avec N points de terminaison et importez-le : Settings -> Advanced -> **Import...**, ou `cirquora config import pool.json`. Un générateur pour 20 ports consécutifs :

```sh
python3 - > pool.json <<'EOF'
import json
print(json.dumps({"schema_version": 1, "proxies": [
    {"id": f"p{i}", "name": f"pool-{i}", "listen_ip": "127.0.0.1",
     "listen_port": 10800 + i, "protocol": "socks5", "auto_start": True}
    for i in range(1, 21)]}))
EOF
cirquora config import pool.json --dry-run && cirquora config import pool.json && cirquora start --all
```

Les imports valident d'abord et ne changent rien en cas d'erreur. Les fichiers importés ne modifient jamais les réglages sensibles pour la sécurité (moteur, API, limites, mode d'exécution) ; les entrées qui se lient hors de la boucle locale ou qui démarrent automatiquement produisent des avertissements.

Ensuite, **Start all** (menu Actions) ou `cirquora start --all`. Les points de terminaison passent à Healthy une fois leur sonde de sortie réussie. Avec **IP de sortie uniques** activées (valeur par défaut), le pool converge vers des IP de sortie distinctes dans les secondes qui suivent, jusqu'à environ une minute ; un pool de 20 a pris jusqu'à 73 s lors du test réel ([mesures](../../arti-backend-notes.md)).

Dimensionnement pratique : chaque point de terminaison représente une vraie charge de circuits sur le réseau Tor. Commencez avec ce dont vous avez besoin, pas avec 1000. Si vous avez besoin de plus de points de terminaison que de sorties disponibles pour votre politique de pays, l'unicité ne peut pas être tenue (voir ci-dessous).

## IP de sortie uniques et rotation

**IP de sortie unique** (par point de terminaison, activée par défaut ; la valeur par défaut pour les nouveaux points de terminaison se trouve dans Settings -> Network). Lorsqu'elle est activée, Cirquora mesure l'IP de sortie du point de terminaison et, si un autre point de terminaison en service la partage, donne à ce point de terminaison une nouvelle clé d'isolation et le sonde de nouveau (jusqu'à 8 tentatives). S'il ne parvient pas à obtenir une IP unique, le point de terminaison reste actif mais passe à **Degraded** avec le message « could not obtain a unique exit IP (pool larger than available exits for policy?) ».

C'est **au mieux**. Tor ne garantit pas des sorties distinctes ; voir le [README](README.md#comment-fonctionne-lunicité-et-ses-limites) pour les limites.

**New IP.** Disponible sur une ligne, dans l'inspecteur, dans les actions groupées, dans la palette de commandes, dans la CLI (`cirquora rotate <name|id>|--group|--all`) et dans l'API HTTP. Elle donne au point de terminaison une identité neuve, sonde la sortie et, si l'unicité de sortie est activée, recommence jusqu'à ce que la nouvelle IP diffère de celle de tous les autres points de terminaison en service (et de l'ancienne, au mieux). Elle attend jusqu'à environ une minute ; les points de terminaison qui n'ont pas convergé sont signalés comme *pending* et continuent en arrière-plan. Seuls les points de terminaison choisis changent ; les autres conservent leurs circuits. Les connexions existantes via le point de terminaison en rotation continuent sur l'ancien circuit ; les **nouvelles** connexions utilisent le nouveau.

**Politique de rotation d'IP** (point de terminaison, ou valeur par défaut du groupe) :

| Mode | Comportement |
|---|---|
| À la demande (par défaut) | Ne change que lorsque vous appuyez sur New IP (ou lorsque Tor remplace de lui-même un circuit expiré). |
| Toutes les N secondes | New IP automatique sur minuteur. Minimum 30 s, maximum une semaine. |
| Sticky | Conserve l'IP actuelle aussi longtemps que possible : jamais changée de lui-même par Cirquora, et ne cède jamais lors d'un conflit d'unicité. Tor peut néanmoins remplacer un circuit expiré. Un point de terminaison sticky ne peut pas avoir en plus un intervalle. |

## Groupes

Un groupe partage des valeurs par défaut entre points de terminaison : **politique géographique**, **réglages de reprise**, **politique de rotation**, et une valeur suggérée d'*unicité de sortie* utilisée pour préremplir les nouveaux points de terminaison. Le réglage propre à un point de terminaison l'emporte sur celui du groupe (l'interface signale les surcharges). Chaque groupe indique combien de ses points de terminaison sont en fonctionnement ou ont des problèmes, avec **Start all** et **Stop all** pour le groupe. Vous pouvez ajouter des points de terminaison existants à un groupe, les déplacer ou les retirer, renommer ou supprimer le groupe ; supprimer un groupe dégroupe ses points de terminaison (ils conservent leurs propres réglages et continuent de fonctionner, mais perdent les valeurs par défaut du groupe).

Réglages de reprise : reprise automatique activée ou non, nombre maximal de tentatives (1-100), backoff initial (au moins 100 ms), backoff maximal (au moins égal à l'initial). Après le nombre maximal de tentatives, le point de terminaison reste **Failed** (coupe-circuit) jusqu'à ce que vous le redémarriez.

## Emplacements et profils géographiques

**Locations** liste les pays de sortie avec le nombre de relais de sortie que le moteur rapporte actuellement et le nombre de vos points de terminaison qui sortent par là. La disponibilité provient du moteur ; rien n'est deviné. Si le moteur n'est pas prêt, l'écran indique que la disponibilité est inconnue.

Une **politique géographique** comprend une liste d'autorisation, une liste d'exclusion et un indicateur **strict** :

- Liste d'autorisation vide = n'importe quel pays (sauf ceux exclus).
- **Strict** : si aucune sortie ne correspond, le point de terminaison échoue (code d'erreur `no_exit_for_policy`, code de sortie CLI 8) au lieu de s'assouplir. Il ne se replie jamais silencieusement.
- Non strict : le moteur peut utiliser une autre sortie et consigne un avertissement.

Un **profil géographique** est une politique nommée et enregistrée. Créez-en un de zéro ou à partir de pays sélectionnés, puis **Apply** sur des points de terminaison sélectionnés ou comme valeur par défaut d'un groupe (cela copie la politique ; les modifications ultérieures du profil ne changent pas les points de terminaison qui l'utilisent déjà).

Les différences entre backends comptent ici : Arti prend en charge un pays par flux (plusieurs pays autorisés sont émulés en en choisissant un, si bien qu'un point de terminaison reste dans un seul pays) et émule les listes d'exclusion ; C Tor prend en charge nativement les listes d'autorisation et d'exclusion. Voir le [README](README.md#arti-ou-c-tor).

**Astuce.** Avec une politique stricte à un seul pays, le nombre d'IP de sortie distinctes est limité par les sorties disponibles dans ce pays. Un test réel avec 10 points de terminaison en `DE` strict a convergé vers 10 IP uniques (`DE` strict, une exécution). Un pool plus grand que le nombre de sorties du pays choisi ne peut pas être unique ; les points de terminaison excédentaires restent dégradés.

## Statistics

<img src="../../assets/screenshot-stats.png" alt="Statistics" width="720">

*Capture d'écran du backend de développement : données d'exemple, étiquetées « Demo data » dans l'application.*

Un relevé local et mesuré de votre usage de Tor (détails et règles exactes : [statistics.md](statistics.md)). Rien ne quitte votre ordinateur, et les destinations et adresses de clients ne sont jamais enregistrées.

- **Plage :** 24 hours, 7 days, 30 days, Year, All time.
- **Cartes** (certaines avec une petite tendance) : trafic entrant et sortant, IP de sortie trouvées (distinctes, mesurées par les sondes) avec les relais et relais de sortie du consensus actuel quand le moteur sait les fournir, pays, réseaux (ASN), connexions, changements d'identité (chaque fois qu'un point de terminaison ou une lane a obtenu une nouvelle sortie), disponibilité du client Tor, succès des sondes, IP de sortie actives.
- **Graphiques** (SVG, avec détails au survol et une alternative **View as table** pour chaque graphique) : trafic dans le temps (tranches d'une heure, d'un jour ou d'une semaine), trafic par pays de sortie et par réseau (ASN), principales IP de sortie, trafic par point de terminaison et par lane, distribution de la latence des sondes, unicité des IP (changements d'identité terminés sur une IP unique par rapport à un doublon restant), carte de chaleur de l'activité par jour de la semaine et par heure dans votre heure locale, et IP de sortie par période.
- **Tableau des IP de sortie** (toutes les IP de sortie depuis le début de la collecte) : tri par trafic, nombre d'utilisations, durée de conservation ou dernière observation ; recherche par préfixe d'IP, pays, ASN ou organisation ; copie d'une IP ; export en JSON ou CSV.
- **Réglages et effacement** forment un bloc en bas de l'écran Statistics : collecte des statistiques activée ou non, rétention en jours (7 à 3650), **Clear statistics**.

Le trafic par IP de sortie est approximatif : Tor ne dit pas quelle sortie chaque connexion a utilisée ; les octets d'un point de terminaison sont donc attribués à l'IP de sortie qu'il avait lors de sa dernière sonde réussie. Les totaux sont exacts. Mêmes données : `cirquora stats`, `cirquora stats exits`, `cirquora stats export`.

## Activity

Un journal d'événements Cirquora (moteur, proxy, santé, rotation, stockage) en direct et borné : niveau, composant, message. Recherche, filtre de niveau (tous, info et plus, avertissements et erreurs, erreurs seulement), filtre de composant, pause et reprise, aller au plus récent, copie d'un événement. **Export diagnostics** produit un lot sans secret (état du moteur, réglages, événements récents) pour les rapports de bogue ; relisez-le avant de le partager. Le journal ne contient jamais votre trafic, vos destinations ni vos mots de passe. Le nombre de lignes conservées est `limits.log_retention_rows`.

## Settings

Dix sections. Chaque champ est documenté dans la [référence de configuration](configuration.md).

| Section | Contenu |
|---|---|
| General | Langue, mode d'exécution, démarrage réduit, notifications, fermeture vers la zone de notification (désactivée par défaut ; stockée par l'application, pas dans la base des réglages), arrêt du service d'arrière-plan |
| Appearance | Thème, barre latérale réduite (s'appliquent immédiatement) |
| Network | Pays de sortie par défaut, IP de sortie uniques par défaut, DNS via Tor (voir l'avertissement ci-dessous), informations sur la liaison locale, **GeoIP database** (état, Check now, mise à jour automatique, chemin de téléchargement, ASN et City) |
| Whole-system mode | Lanes (8-22), répartition, rotation des lanes, protection contre l'exposition de l'IP, exemption du réseau local, IPv6, pays de sortie, connexion automatique et **Restore network** ([référence des réglages](configuration.md#réglages-du-mode-système-complet)) |
| Tor Engine | Arti, Tor (C) ou Mock, état du moteur, ce que prend en charge le moteur choisi |
| Health Monitoring | Intervalle de vérification, reconnexion automatique |
| Privacy & Security | Télémétrie (désactivée en permanence), secrets, le modèle de sécurité et ses limites |
| Integrations | API HTTP locale optionnelle : activée/désactivée et port |
| Advanced | Limites de ressources, export (JSON ou TOML) et import de profil |
| About | Version, **Updates** (check now, vérification automatique, canal Stable ou Beta ; inactif jusqu'à la première version signée, voir [configuration](configuration.md#mises-à-jour-application-de-bureau)), licence, utilisation responsable, mention de non-officialité, attribution GeoLite2 |

Les modifications de la plupart des sections sont mises en attente : utilisez **Save changes**, **Discard changes** ou **Reset to defaults** dans le pied de page. Appearance et la langue s'appliquent instantanément.

### Base GeoIP

Le pays, le réseau et (en option) la ville de chaque IP de sortie proviennent de bases MaxMind GeoLite2 stockées sur votre ordinateur ; rien n'est recherché en ligne. **Vous n'avez rien à faire :** au premier lancement, l'application télécharge la base (la barre d'état affiche « Downloading GeoIP database… » et Locations dit la même chose), puis vérifie s'il en existe une plus récente à chaque démarrage et une fois par jour, l'installe en arrière-plan et vous le signale une seule fois par un petit avis (« GeoIP database updated automatically », plus une notification système si les notifications sont activées). Settings -> Network -> GeoIP database affiche la date de build, la dernière vérification et un bouton **Check now**. Par défaut, le téléchargement passe par Tor : GitHub ne voit jamais votre adresse IP ; **Direct** est un opt-in qui la lui montre (l'écran vous en avertit). Si un téléchargement échoue, l'application l'indique avec la raison, conserve l'ancienne base et réessaie d'elle-même ; les pays de sortie proviennent entre-temps du moteur Tor. Les données GeoIP sont statistiques et peuvent être erronées, surtout pour les villes.

## Mode système complet, protection et restauration

Le mode système complet (expérimental) envoie **tout le trafic TCP de cet ordinateur** à travers Tor sans aucune configuration par programme. Guide complet : [system-mode.md](system-mode.md). L'essentiel :

1. **Installez le helper une fois.** Tout ce qui modifie le réseau (règles de pare-feu, périphérique TUN, routes, résolveur) est fait par le petit helper privilégié `cirquora-netd` ; l'application et le démon s'exécutent sans droits d'administrateur. La première connexion (Connect) sur **Home** propose de l'installer. Sans lui, Connect échoue avec `helper_missing` et rien n'est modifié. Les paquets du helper ne font encore partie d'aucune version, voir [system-mode-install.md](../../system-mode-install.md).
2. **Connect** sur **Home** (choisissez *Whole system*), ou `cirquora system connect`. Les règles sont d'abord installées et mesurées, puis le tunnel démarre, puis l'application attend les lanes. États : *connected* (toutes les lanes actives), *degraded* (certaines), *blocked* (aucune, la protection coupe le réseau).
3. **La protection contre l'exposition de l'IP** (par défaut activée) est un kill switch dans le pare-feu du système d'exploitation. Si Tor cesse de fonctionner, vos applications n'ont **plus de réseau** au lieu d'utiliser silencieusement votre vraie connexion. C'est la protection qui fonctionne, pas un bogue. Les règles vivent dans le noyau : elles survivent à un plantage de l'application, du démon ou du helper, et un arrêt normal du démon pendant la connexion laisse la machine bloquée jusqu'à ce que vous vous reconnectiez, vous déconnectiez ou rétablissiez le réseau. Avec la protection **désactivée**, une panne de Tor expose votre vraie adresse IP ; l'application demande confirmation à chaque fois.
4. **Ce qui ne fonctionne toujours pas.** L'UDP (QUIC, VoIP, jeux, NTP hors réseau local) est bloqué ; l'IPv6 est bloqué par défaut ; les services qui bloquent les sorties Tor vous bloquent ; les applications gardent leurs empreintes et les comptes connectés vous identifient quelle que soit l'IP ; les autres appareils et les machines virtuelles en pont ne sont pas couverts. Voir [les limites](system-mode.md#limites--ce-qui-nest-pas-protégé).
5. **Plateformes.** Vérifié par exécution uniquement dans un laboratoire de conteneurs Linux. Les backends macOS et Windows existent mais n'ont **jamais été exécutés sur un vrai système** ; ne vous y fiez pas.
6. **C Tor.** Avec la protection activée, une connexion avec le moteur C Tor est refusée (`relay_list_incomplete`) parce qu'il ne peut pas lister chaque relais qu'il contacte ; utilisez Arti, ou acceptez un permis de pare-feu plus faible pour une connexion en ligne de commande ([pourquoi](../../relay-allowlist.md)).

### Récupération : rétablir le réseau

Par ordre de préférence :

1. **Disconnect** sur Home (ordre inverse, sûr).
2. **Restore network** : le bouton de la bannière Blocked sur Home, dans Settings -> Whole-system mode et dans le menu de la zone de notification, ou `cirquora system restore`. Il supprime chaque règle, route, périphérique TUN et remplacement DNS installé par Cirquora, demande confirmation, peut être répété sans risque, et **fonctionne sans le démon** (la commande exécute alors elle-même le code autonome de `cirquora-restore` et nécessite des droits d'administrateur). Votre vraie IP est ensuite exposée à toutes les applications. `cirquora system restore --dry-run` affiche ce qui serait supprimé et ne change rien.
3. L'outil autonome `cirquora-restore`, et les notes du mode sans échec `RESTORE.txt` livrées avec lui ([system-mode-install.md](../../system-mode-install.md#5-the-emergency-binary-cirquora-restore)).

Désinstaller l'application et le helper supprime aussi les règles, routes et pilotes. Symptômes et remèdes : [dépannage](troubleshooting.md#mode-système-complet).

## Exporter le pool

Proxies -> Actions -> **Export pool as list...** (ou la palette de commandes, ou **Export selected as list...**). Choisissez **URL** (`socks5://127.0.0.1:10801` ; les points de terminaison HTTP CONNECT sont listés sous la forme `http://127.0.0.1:10803`), **host:port** (`127.0.0.1:10801`) ou **For apps**, puis copiez ou utilisez **Save as file**. Les lignes sont ordonnées par port. **For apps** affiche des extraits prêts à copier pour curl, Python requests, Node.js, Firefox, Chrome / Edge et proxychains, construits à partir du point de terminaison au port le plus bas (remplacez le port pour en utiliser un autre). Les points de terminaison qui exigent un nom d'utilisateur et un mot de passe sont listés sans identifiants ; la boîte de dialogue vous indique combien, et l'extrait porte un espace réservé `USER:PASS`. Les recettes d'utilisation de la liste se trouvent dans [using-with-other-software.md](using-with-other-software.md).

## Modes d'exécution : bureau et arrière-plan

| Mode | Où s'exécute le manager | Quand vous fermez la fenêtre |
|---|---|---|
| Desktop | Dans l'application | Les points de terminaison s'arrêtent |
| Background | Un `cirquora-daemon` lancé par l'application | Les points de terminaison continuent de fonctionner ; Settings -> General propose **Stop background service** |

L'usage sans interface correspond au démon et à la CLI sans l'application. Le changement de mode d'exécution s'applique au prochain démarrage de l'application. **Close to tray** masque la fenêtre au lieu de quitter ; sous Linux/GNOME, la zone de notification peut ne pas être visible, voir le [dépannage](troubleshooting.md#la-fenêtre-disparaît-et-je-ne-peux-pas-la-ramener-linux-gnome).
