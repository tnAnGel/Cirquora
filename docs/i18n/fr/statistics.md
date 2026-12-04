# Statistiques

> Traduit de l'original anglais ; en cas de divergence, la version anglaise fait foi.

Cirquora tient un petit relevé local de votre usage de Tor : quelles adresses IP de sortie (exit IP) il a trouvées et utilisées, quel volume de trafic a transité par le programme et par quelle sortie, et à quelle fréquence les identités ont changé. Il s'affiche sur l'écran **Statistics** de l'application et via `cirquora stats` ([CLI](cli.md#cirquora-stats)). Rien ne quitte jamais votre machine.

Cette page décrit la fonctionnalité du point de vue de l'utilisateur.

## Ce qui est collecté

Uniquement des faits mesurés :

- **Adresses IP de sortie de Tor**, trouvées par les sondes de sortie périodiques de vos points de terminaison proxy (proxy endpoints), avec pays, réseau (ASN et organisation) et ville issus de la base GeoIP locale. Pour chaque sortie : première et dernière date d'observation, nombre de fois où un point de terminaison y est tombé, durée pendant laquelle un point de terminaison l'a conservée, octets entrants/sortants et connexions qui lui sont attribués.
- **Trafic** : octets entrants et sortants et nombre de connexions client, par heure, par point de terminaison et par IP de sortie.
- **Changements d'identité** : chaque fois que la sortie d'un point de terminaison a changé ou que son identité a été renouvelée (« New IP », rotation automatique, remplacement d'une sortie en double, changement naturel de circuit constaté par une sonde).
- **Résultats des sondes** : succès, échecs et paliers de latence (jusqu'à 350 ms, jusqu'à 800 ms, plus lent).
- **Client Tor** (Tor client) : combien de fois il est devenu prêt et pendant combien de secondes il l'a été.
- **Doublons** : combien de recherches de sortie unique se sont terminées avec une sortie en double non résolue.
- **Faits sur le réseau Tor**, uniquement quand le moteur sait les fournir : relais et relais de sortie (exit relays) du consensus actuel. Sinon l'écran affiche « no data ».

## Ce qui n'est jamais collecté

- Les destinations : ni domaines, ni URL, ni adresses IP des sites que vous visitez, ni ports.
- Les clients : ni adresses des programmes ou appareils qui utilisent votre proxy.
- Le contenu du trafic.
- Quoi que ce soit sur l'utilisateur, la machine ou le réseau en dehors des adresses de sortie de Tor.

La base de données n'a aucune colonne pour cela et aucune API ne les accepte. La suite de tests vérifie le fichier de base, les exports, les rapports et le journal d'activité à la recherche des adresses de destination et de client du trafic de test réel.

## Comment le trafic est attribué à une IP de sortie

Tor ne dit pas à Cirquora quel relais de sortie chaque connexion individuelle a utilisé. Cirquora attribue donc les octets d'un point de terminaison à **l'IP de sortie qu'il avait lors de sa dernière sonde réussie** (la sonde utilise la même clé d'isolation que le trafic du point de terminaison, elle mesure donc les mêmes circuits). Considérez le trafic par IP comme « approximativement attribué à la dernière sortie mesurée » :

- Juste avant que la sortie d'un point de terminaison change, les octets déjà transférés sont transmis, de sorte qu'ils restent attachés à l'ancienne sortie.
- Les circuits peuvent changer entre deux sondes ; les octets de cet intervalle vont à la dernière sortie mesurée.
- Les octets d'un point de terminaison qui n'a pas encore de sortie mesurée (par exemple juste après un démarrage, avant la première sonde) sont comptés dans les totaux et dans un compteur distinct *non attribué* (unattributed). Les sommes par IP sont donc égales au total moins exactement ce montant ; rien n'est deviné.
- Les totaux sont exacts : ils égalent les compteurs des points de terminaison. Les quelques octets du contrôle de vie local du démon sur un point de terminaison sont inclus dans les totaux d'octets (environ cinq octets par contrôle), mais pas dans le nombre de connexions, qui ne compte que les connexions client.

« Exit IPs found » est le nombre d'**IP de sortie distinctes observées par les sondes**. Le nombre de relais et de relais de sortie du consensus actuel est affiché à côté, à titre d'information de contexte, quand le moteur le fournit.

## Contrôles

En bas de l'écran **Statistics** (ou avec `cirquora config set`) :

| Réglage | Par défaut | Signification |
|---|---|---|
| `stats.enabled` | activé | Collecter les statistiques localement. Le désactiver arrête immédiatement l'enregistrement ; les données existantes restent jusqu'à ce que vous les effaciez. |
| `stats.retention_days` | 365 | Durée de conservation des données (7 à 3650 jours). Les lignes plus anciennes sont supprimées automatiquement (au démarrage, une fois par jour et immédiatement quand vous raccourcissez la période). |

- **Export** (JSON ou CSV) : la table des IP de sortie, `cirquora stats export --format csv --out exits.csv`. Les cellules CSV qui pourraient être interprétées comme des formules de tableur sont neutralisées.
- **Clear statistics** : supprime tout (`cirquora stats reset --yes`). La taille de la base est bornée par la durée de conservation et par des plafonds stricts de lignes, quel que soit le trafic.

## Pour les intégrateurs

Les statistiques sont agrégées (lignes horaires et quotidiennes), pas des événements. Le démon les écrit par lots sans toucher au chemin du trafic.

- Commandes IPC (voir `crates/cirquora-ipc/src/proto.rs`) : `stats_report {range, exit_sort, limit, tz_offset_minutes}`, `stats_overview`, `stats_exit_ips {sort, limit, offset, search}` (répond `{rows, total}`), `stats_export {format}` (répond `{format, text}` ; le démon refuse les exports de plus de 48 MiB), `stats_reset`. Sujet d'événement `stats` : `stats_updated`, au plus une fois toutes les 5 s et seulement si quelque chose a été enregistré.
- Commandes de l'application de bureau : `stats_report`, `stats_overview`, `stats_exit_ips` (lignes seulement), `stats_export` (texte), `stats_reset` ; événement `cirquora://stats-updated`.
- API HTTP (lecture seule) : `GET /v1/stats/overview`, `GET /v1/stats/report?range=` ([API](../../api.md#statistics)).
- Plages de temps : day (tranches horaires), week (6 heures), month (quotidien), year (hebdomadaire), all (mois calendaires). La carte de chaleur (heatmap) utilise le décalage UTC du lecteur (`tz_offset_minutes` ; UTC via HTTP).
- Les sources d'événements sont les identifiants de points de terminaison et, pour le mode système, `lane:N` ; toutes passent par l'enregistreur unique du démon (`Manager::stats_recorder()`).
