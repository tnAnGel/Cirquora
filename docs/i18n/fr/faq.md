# Foire aux questions

> Traduit de l'original anglais ; en cas de divergence, la version anglaise fait foi.

Réponses courtes avec un renvoi vers la page qui détaille. Pour les symptômes et les remèdes, voir le [dépannage](troubleshooting.md). Cirquora est en pré-alpha et vérifié uniquement sur macOS.

## Sommaire

- [Ce que c'est](#ce-que-cest)
- [IP de sortie et rotation](#ip-de-sortie-et-rotation)
- [Pools et limites](#pools-et-limites)
- [Backends : Arti et C Tor](#backends--arti-et-c-tor)
- [Sécurité et vie privée](#sécurité-et-vie-privée)
- [Mode système complet et statistiques](#mode-système-complet-et-statistiques)
- [Utilisation](#utilisation)
- [Plateformes et mises à jour](#plateformes-et-mises-à-jour)

## Ce que c'est

**Que fait Cirquora ?** Il exécute un pool de points de terminaison proxy (proxy endpoints) locaux (SOCKS5 ou HTTP CONNECT sur `127.0.0.1:PORT`) qui envoient le trafic à travers Tor, tente de donner à chaque point de terminaison une IP de sortie différente, et vous permet d'obtenir une nouvelle IP pour un point de terminaison en un clic ou une commande. Voir le [README](README.md).

**Est-ce un VPN ?** En mode pool de proxys par défaut, non : seuls les programmes que vous dirigez vers un point de terminaison utilisent Tor, rien d'autre n'est touché et il n'y a pas de kill switch. Le **mode système complet** (whole-system mode), expérimental, envoie bien tout le trafic TCP de l'ordinateur à travers Tor avec un kill switch, mais il n'est vérifié que dans un laboratoire de conteneurs Linux, jamais sur macOS ni Windows, et ce n'est pas Tor Browser ([system-mode.md](system-mode.md), [modèle de sécurité](security.md)).

**Est-ce Tor Browser ?** Non. Il n'offre aucune résistance au fingerprinting du navigateur ; c'est un pool de proxys pour des programmes. Voir [utiliser avec d'autres logiciels](using-with-other-software.md).

**Est-ce un produit officiel du Tor Project ?** Non. « Tor » est une marque du Tor Project, Inc.

## IP de sortie et rotation

**Les IP de sortie sont-elles garanties uniques ?** Non. Tor ne garantit pas des sorties distinctes. Avec **unique exit** activé (par défaut), Cirquora mesure l'IP de sortie de chaque point de terminaison et, si un autre point de terminaison en service la partage, renouvelle ce point de terminaison (jusqu'à 8 tentatives). S'il n'y parvient pas, le point de terminaison est marqué **Degraded** et l'indique. Voir le [guide utilisateur](user-guide.md#ip-de-sortie-uniques-et-rotation).

**Comment obtenir une nouvelle IP ?** **New IP** sur une ligne, dans l'inspecteur, dans le menu Actions en masse ou la palette de commandes ; `cirquora rotate <name|id>`, `--group <g>` ou `--all` ; `POST /v1/proxies/{id}/rotate` sur l'[API HTTP](../../api.md). Seuls les points de terminaison choisis changent. Les connexions existantes gardent leur ancien circuit ; les nouvelles utilisent le nouveau.

**Un point de terminaison peut-il se renouveler tout seul ?** Oui : définissez un intervalle **IP rotation** (de 30 s à une semaine) sur le point de terminaison ou son groupe. Les points de terminaison **Sticky** ne se renouvellent jamais d'eux-mêmes et ne cèdent jamais dans un conflit d'unicité.

**L'IP que voit mon programme diffère de celle qu'affiche Cirquora.** L'IP affichée est le résultat de la propre sonde de Cirquora via la clé d'isolation du point de terminaison ; Tor peut utiliser un autre circuit pour vos connexions. Voir le [dépannage](troubleshooting.md#lip-que-je-vois-diffère-de-celle-que-rapporte-cirquora).

**Puis-je choisir le pays de sortie ?** Oui, par point de terminaison ou par groupe (liste d'autorisation, liste d'exclusion, **strict**). Arti utilise un seul pays par point de terminaison ; C Tor gère nativement les listes. Voir la [politique géographique](configuration.md#politique-géographique-et-profils-géographiques).

**D'où viennent le pays, la ville et l'ASN ?** Des bases MaxMind GeoLite2 que Cirquora télécharge au premier lancement et maintient à jour lui-même, par défaut à travers Tor. Les recherches sont locales ; aucun service de recherche n'est contacté. Voir la [base GeoIP](configuration.md#base-geoip).

## Pools et limites

**Combien de points de terminaison puis-je exécuter ?** La limite par défaut est 1000 (`limits.max_endpoints`, 1-10000). Chaque point de terminaison avec du trafic utilise des circuits sur le réseau Tor public et les sorties dans les pays choisis sont en nombre fini ; utilisez-en donc le moins possible. Mesures : [performance.md](../../performance.md).

**Comment créer beaucoup de points de terminaison ?** Bureau : la flèche à côté de **New proxy** -> **New group of proxies...** (1 à 200 d'un coup, ports attribués dans l'ordre). Sans interface : écrivez un [profil](configuration.md#profils) et exécutez `cirquora config import`. Voir [créer un pool](user-guide.md#créer-un-pool).

**Comment remettre tout le pool à un autre programme ?** Proxies -> Actions -> **Export pool as list...** (lignes URL ou `host:port`, copier ou enregistrer dans un fichier). Voir [utiliser avec d'autres logiciels](using-with-other-software.md#obtenir-la-liste).

## Backends : Arti et C Tor

**Arti ou C Tor ?** Arti est compilé dans l'application, ne nécessite rien d'installé et est le choix par défaut. C Tor pilote un binaire `tor` installé séparément (0.4.7 ou plus récent) et gère nativement les listes multi-pays d'autorisation et d'exclusion. Comparaison : README [Arti vs C Tor](README.md#arti-ou-c-tor).

**Comment utiliser C Tor ?** Installez `tor` (`brew install tor`, le paquet de votre distribution), rendez-le trouvable dans `PATH` ou définissez `CIRQUORA_TOR_BIN=/absolute/path/to/tor` (option du démon `--tor-bin`), puis `cirquora config set engine c_tor` (ou Settings -> Tor Engine) et redémarrez le moteur. Voir [premiers pas](getting-started.md#choisir-un-backend) et [dépannage](troubleshooting.md#c-tor--binaire-tor-introuvable).

**Puis-je utiliser des bridges ou obfs4 ?** Pas dans Cirquora aujourd'hui. **Les services onion (.onion) ?** Non activés dans cette version.

## Sécurité et vie privée

**Journalise-t-il mon trafic ?** Non. Le journal d'activité ne contient que des événements de Cirquora, jamais de destinations ni de contenu, et les exports de diagnostic ne contiennent aucun secret.

**Appelle-t-il « la maison » ?** Il n'y a ni télémétrie ni analytique. L'activité réseau se compose du trafic Tor, de la sonde de sortie (une simple requête HTTP vers un service d'écho d'IP à travers Tor) et du téléchargement de la base GeoIP (par défaut à travers Tor). Une fois le programme de mise à jour actif (voir [plateformes et mises à jour](#plateformes-et-mises-à-jour)), l'application de bureau récupère aussi un petit manifeste de mise à jour en HTTPS, au démarrage puis chaque jour, sauf si vous le désactivez dans Settings -> About ; le démon et la CLI ne le font jamais.

**Où sont stockés les mots de passe ?** Les mots de passe des écouteurs ne sont jamais écrits dans la base de données, les profils ou les journaux. Ils résident dans le trousseau du système (service `dev.cirquora.app`) ou, pour les démons sans interface, dans des variables d'environnement `CIRQUORA_SECRET_<REF>`. Voir [secrets](configuration.md#secrets).

**Puis-je joindre les points de terminaison depuis une autre machine ?** Seulement avec l'option explicite **Allow external access** plus un nom d'utilisateur et un mot de passe, et vous devriez ajouter une règle de pare-feu. Par défaut, seule la boucle locale (loopback) est ouverte.

**L'API HTTP est-elle active ?** Non. Elle est désactivée par défaut et n'existe que dans les démons compilés avec la fonctionnalité `http-api`. Voir [api.md](../../api.md).

## Mode système complet et statistiques

**Qu'est-ce que le mode système complet ?** Un bouton sur Home qui envoie tout le trafic TCP de l'ordinateur à travers Tor, répond au DNS à travers Tor et bloque l'UDP et l'IPv6, sans configurer chaque programme. Il exécute de 8 à 22 identités Tor (« lanes ») et nécessite un petit helper privilégié. Expérimental. [Guide](system-mode.md).

**Qu'est-ce que la protection contre l'exposition de l'IP ?** Un kill switch dans le pare-feu du système d'exploitation, activé par défaut : si Tor cesse de fonctionner, vos applications n'ont plus de réseau au lieu d'utiliser votre vraie connexion. Elle est mesurée à partir des règles réelles, survit aux plantages, et la désactiver demande une confirmation. [Détails](system-mode.md#la-protection-contre-lexposition-de-lip-expliquée).

**Mon internet a disparu.** Probablement la protection : Tor est inutilisable, ou le démon s'est arrêté pendant la connexion. Appuyez sur **Restore network** (ou `cirquora system restore`, qui fonctionne sans le démon). [Récupération](system-mode.md#récupération--rétablir-le-réseau).

**Puis-je l'utiliser avec C Tor ?** Avec la protection activée, une connexion avec C Tor est refusée car sa liste de relais est incomplète ; utilisez Arti ou acceptez un permis plus faible pour une connexion ([relay-allowlist.md](../../relay-allowlist.md)).

**Est-ce sûr sur macOS ou Windows ?** Pas encore. Ces backends compilent et passent des tests sur fixtures mais n'ont jamais tourné sur un vrai système.

**Que consigne Statistics ?** Les IP de sortie utilisées par vos points de terminaison et vos lanes, le trafic par heure et par sortie, les changements d'identité et les résultats des sondes, en local. Jamais les destinations, les ports ni les adresses des clients. Vous pouvez la désactiver, raccourcir la rétention, exporter et effacer ([statistics.md](statistics.md)).

## Utilisation

**Pourquoi `socks5h` et pas `socks5` ?** `socks5h` envoie le nom d'hôte au proxy afin que le DNS soit résolu au niveau du relais de sortie (exit relay). Voir [les règles qui comptent](using-with-other-software.md#règles-importantes).

**L'UDP fonctionne-t-il ?** Non. Les points de terminaison ne proxifient que le TCP (SOCKS5 CONNECT ; pas d'UDP ASSOCIATE ni de BIND). En mode système complet, l'UDP (QUIC, VoIP, jeux) est bloqué et l'IPv6 l'est par défaut.

**Que se passe-t-il quand je ferme la fenêtre ?** En mode d'exécution **Desktop**, tous les points de terminaison s'arrêtent. En mode **Background**, un démon les garde actifs ; Settings -> General propose **Stop background service**. **Close to tray** (désactivé par défaut) masque la fenêtre au lieu de quitter. Voir les [modes d'exécution](user-guide.md#modes-dexécution--bureau-et-arrière-plan).

**Puis-je l'automatiser par script ?** Oui : la [CLI](cli.md) (`--json` sur chaque commande) et, en option, l'[API HTTP](../../api.md).

## Plateformes et mises à jour

**Quelles plateformes fonctionnent ?** macOS (Apple Silicon) est entièrement vérifié pour le pool de proxys. Sous Linux, le démon et la CLI ont tourné dans des conteneurs (arm64 et x86_64 émulé) et l'application de bureau a démarré sous Xvfb ; il n'y a pas de test sur un vrai bureau. Windows a été compilé en croisé et jamais exécuté. Mode système complet : laboratoire de conteneurs Linux uniquement ; les backends macOS et Windows n'ont jamais tourné sur un vrai système. Les retours sont bienvenus, voir [CONTRIBUTING.md](../../../CONTRIBUTING.md).

**Comment les mises à jour sont-elles distribuées ?** Aujourd'hui, vous recompilez depuis les sources ; aucune version n'a été publiée. L'application de bureau contient un programme de mise à jour signé (Settings -> About -> Updates : **Check now**, vérification automatique, canal Stable ou Beta) qui n'installe jamais sans votre confirmation et vérifie une signature avec une clé intégrée à l'application. Il reste inactif jusqu'à la première version signée (il affiche alors « Updates are not available in this build »), considérez-le donc comme **prévu pour la 1.0**. Le démon et la CLI ne vérifient jamais les mises à jour. Détails : [configuration](configuration.md#mises-à-jour-application-de-bureau), [installing.md](installing.md), [changelog](../../../CHANGELOG.md).
