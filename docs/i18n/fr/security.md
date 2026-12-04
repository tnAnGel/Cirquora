# Modèle de sécurité

> Traduit de l'original anglais ; en cas de divergence, la version anglaise fait foi.

Ce que Cirquora protège, ce qu'il ne protège pas, comment les interfaces locales sont sécurisées, et les exigences de durcissement avec leur état de revue. Signaler une vulnérabilité : [SECURITY.md](../../../SECURITY.md). Décisions et non-objectifs : [design-notes.md](../../design-notes.md#security-boundaries). Le catalogue des fuites du mode système complet : [system-mode-threat-model.md](../../system-mode-threat-model.md).

## Sommaire

- [Ce que c'est, et ce que ce n'est pas](#ce-que-cest-et-ce-que-ce-nest-pas)
- [Actifs et frontières de confiance](#actifs-et-frontières-de-confiance)
- [Mode système complet](#mode-système-complet)
- [Exposition réseau](#exposition-réseau)
- [Contrôle local : IPC et API HTTP](#contrôle-local--ipc-et-api-http)
- [Secrets et vie privée](#secrets-et-vie-privée)
- [Le shell de bureau](#le-shell-de-bureau)
- [Sondes de sortie : ce qu'elles peuvent et ne peuvent pas prouver](#sondes-de-sortie--ce-quelles-peuvent-et-ne-peuvent-pas-prouver)
- [Lacunes connues](#lacunes-connues)
- [Exigences de durcissement et état](#exigences-de-durcissement-et-état)

## Ce que c'est, et ce que ce n'est pas

Cirquora exécute des **points de terminaison proxy locaux** qui font passer le trafic par Tor et, comme second mode expérimental, peut faire passer tout l'ordinateur par Tor ([ci-dessous](#mode-système-complet)). En mode pool de proxys, il protège le trafic des programmes que vous configurez pour utiliser un point de terminaison, à la manière de Tor : la destination voit l'IP d'un relais de sortie au lieu de la vôtre, et votre FAI voit du trafic Tor au lieu de la destination.

Ce n'est **pas** :

- (en mode pool de proxys) un VPN ou un tunnel à l'échelle du système ; il n'y a pas de kill switch ni de protection contre les fuites pour les programmes qui n'utilisent pas un point de terminaison ou qui ignorent leur réglage de proxy. Le mode système complet ajoute les deux, avec les limites ci-dessous ;
- Tor Browser : pas de résistance à l'empreinte de navigateur, pas d'isolation par site de premier niveau (first-party isolation) ;
- une protection contre la lecture ou la modification du trafic non chiffré par le relais de sortie (utilisez HTTPS/TLS de bout en bout) ;
- un moyen de cacher à votre réseau que vous utilisez Tor (pas de bridges ni de transports enfichables) ;
- une garantie d'IP de sortie uniques ou stables (au mieux, voir le [README](README.md#comment-fonctionne-lunicité-et-ses-limites)) ;
- une défense contre un logiciel malveillant s'exécutant sous votre propre utilisateur, ni contre une machine compromise.

## Actifs et frontières de confiance

Actifs : votre véritable IP (vis-à-vis des destinations), la configuration des points de terminaison, les identifiants des écouteurs, le canal de contrôle local. Frontières de confiance : les autres machines du réseau ; les autres utilisateurs locaux ; les pages web de votre navigateur qui peuvent atteindre la boucle locale ; le réseau Tor lui-même ; les fichiers importés ou partagés que vous chargez. Le tableau des menaces avec leurs mesures d'atténuation et les risques résiduels se trouve dans [architecture.md](architecture.md#modèle-de-menaces-et-frontières-de-sécurité).

## Mode système complet

Décision et compromis : [design-notes.md](../../design-notes.md#whole-system-mode). Catalogue des fuites, invariants et limites honnêtes : [system-mode-threat-model.md](../../system-mode-threat-model.md). Vue utilisateur : [system-mode.md](system-mode.md). **État : expérimental.** Le backend Linux a passé un laboratoire de fuites avec capture de paquets dans des conteneurs Docker ; les backends macOS et Windows n'ont **jamais été exécutés sur un vrai système**. Aucune revue de sécurité indépendante n'a encore couvert ce mode.

- **Séparation des privilèges.** Le démon et l'application s'exécutent sans privilèges. Le seul processus privilégié est le helper `cirquora-netd` (root sous Linux, un LaunchDaemon sous macOS, un service sous Windows). Il écoute sur une socket locale réservée au propriétaire (named pipe sous Windows), contrôle le pair, valide strictement chaque champ du plan, limite le débit des requêtes (les opérations d'urgence en sont exemptées), journalise ce qu'il fait et s'exécute avec un jeu de capacités réduit sous systemd. L'installation du helper depuis l'application de bureau ne prend aucun argument, vérifie le SHA-256 de chaque fichier embarqué par rapport à un hachage intégré à l'exécutable signé, et élève ses privilèges via `pkexec`, `osascript` ou UAC avec des tableaux d'arguments ([system-mode-desktop.md](../../system-mode-desktop.md)).
- **Invariant d'ordre.** Règles de blocage d'abord, puis le périphérique TUN et les routes, puis le trafic ; la déconnexion suit l'ordre inverse. Le moteur de plan refuse un plan qui viole l'ordre. L'état est mesuré à partir des règles réelles (jamais supposé) et une connexion qui ne peut pas vérifier le kill switch échoue.
- **Persistance du kill switch.** Les règles vivent dans le noyau et survivent à un plantage de l'application, du démon ou du helper ; le helper réarme le plan persisté au démarrage et, s'il ne le peut pas, installe un refus par défaut d'urgence (échec en mode fermé). L'état persisté porte une version de format et une époque monotone, de sorte qu'un état revenu en arrière ou d'un format plus récent est refusé.
- **Identité du moteur.** Le pare-feu autorise les connexions du moteur vers les relais par identité de processus (et par une liste de relais quand aucune identité n'existe). Un processus exécuté sous le compte du moteur peut contourner la protection ; un administrateur local aussi.
- **Liste de relais.** Arti annonce chaque relais avant de le contacter (exact). C Tor ne le peut pas : une connexion protégée avec lui est donc refusée, sauf si l'utilisateur accepte un permis plus faible pour cette seule connexion ([relay-allowlist.md](../../relay-allowlist.md)).
- **Aucune sortie directe.** Avec la protection activée, les réglages qui enverraient le trafic propre du démon en dehors de Tor (la mise à jour GeoIP réglée sur `direct`) font échouer `connect`.
- **Récupération du réseau.** `cirquora system restore` et `cirquora-restore` suppriment chaque règle, route, périphérique TUN et remplacement DNS, et fonctionnent sans le démon.
- **Ce qu'il n'apporte pas.** Aucune résistance à l'empreinte de navigateur ; UDP et IPv6 bloqués ; les relais de sortie voient le trafic non chiffré ; aucune défense contre la corrélation de trafic ; les autres appareils, les machines virtuelles en pont et un second VPN ne sont pas couverts ; l'usage de Tor est visible de votre fournisseur.

## Exposition réseau

- Les points de terminaison se lient par défaut à la **boucle locale**. Se lier ailleurs exige `allow_external: true` **et** une authentification (nom d'utilisateur et mot de passe), imposées à la validation puis de nouveau au moment de la liaison. L'interface demande une confirmation explicite. Les identifiants transitent en clair sur le réseau local (le mot de passe SOCKS5 et HTTP Basic ne sont pas chiffrés) ; n'utilisez donc l'accès externe que sur des réseaux de confiance et ajoutez une règle de pare-feu.
- Les points de terminaison en boucle locale ne sont **pas authentifiés** par défaut : tout utilisateur ou processus local de la machine peut les utiliser et consommer vos circuits Tor. Sur des machines partagées, activez l'authentification sur le point de terminaison ou n'exécutez pas Cirquora.
- Les ports inférieurs à 1024 sont rejetés.
- **Échec en mode fermé (fail closed) :** si le moteur n'est pas Ready, ou si une politique géographique stricte ne peut pas être satisfaite, les connexions échouent. Il n'y a aucun repli vers une connexion directe dans le code du proxy ou du démon.
- **Pas de DNS local :** les noms d'hôte sont transmis à Tor et résolus au niveau du relais de sortie. Les clients doivent envoyer des noms d'hôte (`socks5h`), voir [utilisation avec d'autres logiciels](using-with-other-software.md).
- Les limites de connexions, de points de terminaison et de débit sont appliquées avec des files bornées ([configuration](configuration.md#limites-de-ressources)). Le serveur SOCKS5 n'accepte que CONNECT ; le serveur HTTP n'accepte que CONNECT et rejette les constructions de request smuggling.

## Contrôle local : IPC et API HTTP

- **IPC** entre le démon, la CLI et l'application : un socket de domaine Unix dans un répertoire qui vous appartient avec le mode 0700, le socket en mode 0600, une vérification de l'uid du pair à l'acceptation ; sous Windows, un named pipe (ACL par défaut, **non durci**, voir les [lacunes connues](#lacunes-connues)). Les messages sont du JSON délimité par des sauts de ligne, de taille limitée, désérialisés en commandes typées et validés avec les mêmes validateurs que tous les autres points d'entrée. L'autorisation est la permission système du socket : quiconque peut l'ouvrir peut contrôler le démon, y compris `shutdown`.
- **API HTTP** (optionnelle, [api.md](../../api.md)) : désactivée par défaut et absente des builds par défaut ; boucle locale uniquement ; jeton Bearer avec comparaison en temps constant ; liste d'autorisation de l'en-tête `Host` contre le DNS rebinding ; pas d'en-têtes CORS ; corps JSON plafonnés et champs inconnus rejetés. Le jeton est un fichier du répertoire de données (0600 sous Unix) ou une variable d'environnement ; tant que l'API est activée, tout programme local détenant le jeton contrôle vos points de terminaison.

## Secrets et vie privée

- Les mots de passe des écouteurs résident dans le trousseau du système (service `dev.cirquora.app`) ou, pour les démons sans interface, dans les variables d'environnement `CIRQUORA_SECRET_<REF>` ([configuration](configuration.md#secrets)). Ils n'apparaissent jamais dans la base de données, les exports, les journaux, les diagnostics ou les charges utiles IPC ; un secret manquant fait échouer le démarrage du point de terminaison au lieu de le démarrer sans authentification.
- Les journaux et le flux d'activité n'enregistrent que des événements Cirquora. Les destinations et le contenu du trafic ne sont jamais journalisés ; les motifs de secrets connus sont masqués dans les journaux et les diagnostics.
- **Aucune télémétrie**, aucune analyse d'usage. La seule activité réseau est le trafic Tor, la sonde de sortie, le téléchargement de la base GeoIP (via Tor par défaut) et, dans l'application de bureau, la vérification des mises à jour, qui est **inerte tant qu'une clé de signature n'est pas configurée** (aucune requête n'est faite ; [updater.md](../../updater.md)). Les statistiques restent dans la base locale et ne contiennent jamais de destinations ni d'adresses de clients ([statistics.md](statistics.md)). C'est une déclaration de conception appuyée par une revue de code ; une capture de paquets sur une version candidate n'a pas été réalisée.
- Les profils importés ne peuvent pas modifier les réglages sensibles pour la sécurité (moteur, API, limites, mode d'exécution, indicateur DNS, télémétrie) ; l'importeur indique ce qu'il a ignoré et avertit des points de terminaison qui se lient en externe ou démarrent automatiquement. Considérez malgré tout les profils d'autrui comme non fiables.

## Le shell de bureau

Tauri 2 avec un ensemble de capacités verrouillé (pas de permission shell, système de fichiers, HTTP, dialogue ni opener pour la webview), une CSP stricte ([csp.md](../../csp.md) : `default-src 'none'`, scripts uniquement depuis l'application, connexions uniquement vers l'IPC Tauri), aucun contenu distant, des arguments de commande typés et validés en Rust. Chaque commande de l'application a sa propre permission `allow-<command>`, et un test maintient la liste des permissions, le fichier de capacités et le gestionnaire de commandes synchronisés. Le plugin de mise à jour est compilé mais inactif tant qu'une vraie clé publique n'est pas configurée. L'interface est du React simple, sans injection de HTML brut. Points plus faibles connus : la CSP autorise un style en ligne identifié par hachage, l'installeur du helper privilégié s'appuie sur l'invite d'élévation du système d'exploitation (SMAppService de macOS et l'empaquetage signé ne sont pas implémentés), et les commandes du mode système complet dans la webview ne sont aussi sûres que la webview elle-même (une XSS équivaudrait au contrôle de l'application et, avec le helper installé, du commutateur de protection ; aucune n'a été trouvée).

## Sondes de sortie : ce qu'elles peuvent et ne peuvent pas prouver

Pour connaître l'IP et le pays de sortie de chaque point de terminaison, Cirquora effectue une petite requête **HTTP en clair** via ce point de terminaison vers un service d'écho d'IP. Un relais de sortie (ou quiconque situé au-delà) peut voir et falsifier cette réponse ; l'IP de sortie affichée, la valeur mesurée de `exit_unique` et les décisions qui en découlent sont donc des observations, pas des preuves. Le pays est dérivé de GeoIP (la base locale MaxMind GeoLite2, téléchargée par défaut via Tor ; voir l'[design-notes.md](../../design-notes.md#geoip-database)) et peut être erroné. Les politiques géographiques strictes sont appliquées par le moteur (et, pour C Tor, vérifiées par rapport à la sortie réelle du circuit), pas par la sonde.

## Lacunes connues

Risques acceptés et points ouverts :

- Named pipe Windows : une DACL protégée (utilisateur courant et SYSTEM) et une vérification côté client de l'identité du serveur (SID) sont implémentées et compilées en croisé pour x86_64 et arm64, mais jamais exécutées sous Windows.
- La gestion du répertoire du socket Unix acceptait les répertoires partagés à bit sticky dans la version revue, et le client ne vérifie pas l'uid du serveur.
- La couche proxy bloque elle-même les cibles en boucle locale, privées, lien-local et non spécifiées (`target_blocked`) en plus des politiques du moteur et de sortie ; c'est couvert par des tests mais configurable uniquement pour les tests.
- Les écouteurs en boucle locale ne sont pas authentifiés par défaut (hôtes multi-utilisateurs).
- Windows n'a jamais été exécuté, et Linux n'a été exécuté sans interface que dans des conteneurs ; Linux sans Secret Service ne peut pas stocker d'identifiants dans un trousseau.
- Mode système complet : backends macOS et Windows jamais exécutés sur un vrai système ; pas encore de revue indépendante du mode ; résidus listés dans le modèle de menace (par exemple, la sortie du moteur est fondée sur le processus et non limitée à la liste de relais).
- Avis sur les dépendances : deux vulnérabilités RustSec dans des crates transitives propres à Arti (faible exposition) et plusieurs avertissements de crates non maintenues sont suivis dans `deny.toml`.

## Exigences de durcissement et état

« Reviewed » signifie que l'élément a été vérifié par lecture du code ; ce n'est ni une preuve ni un résultat de test. Les éléments sans cette mention n'ont pas été vérifiés indépendamment. Les correctifs figurent dans le [changelog](../../../CHANGELOG.md).

| Exigence | État |
|---|---|
| Les points de terminaison se lient par défaut à la boucle locale ; la liaison externe exige consentement et authentification, à la validation et à la liaison | Reviewed ; des tests unitaires existent |
| Aucun repli vers des connexions directes en cas de défaillance du moteur | Reviewed |
| Noms d'hôte jamais résolus localement | Reviewed |
| API HTTP optionnelle désactivée par défaut, boucle locale, jeton Bearer, contrôle de Host, pas de CORS | Reviewed ; exercée en conditions réelles contre le démon (401 sans jeton, 404 pour un id inconnu) |
| Limites de connexions, de points de terminaison, de parallélisme et files bornées | Reviewed ; test de saturation avec backend simulé dans [performance.md](../../performance.md) |
| Répertoire Unix 0700 et socket 0600 ; gestion des sockets orphelins ; vérification de l'uid du pair | Reviewed (avec la lacune du répertoire à bit sticky ci-dessus) |
| ACL du pipe Windows limitée à l'utilisateur courant | Implémentée (DACL protégée), vérifiée à la compilation seulement, jamais exécutée sous Windows |
| Requêtes IPC typées, de taille limitée et validées | Reviewed |
| Le démon s'exécute sans privilèges ; unité systemd d'exemple en sandbox | `systemd-analyze verify` et un démarrage dans un conteneur Debian 12 avec systemd ; **non exécutée** sur un hôte réel |
| Mode système complet : kill switch mesuré et non supposé, ordre bloquer d'abord, échec en mode fermé, survit aux plantages, restauration sans le démon | Linux : vérifié par exécution dans un laboratoire de fuites en conteneurs avec un oracle de capture de paquets ([system-mode-linux.md](../../system-mode-linux.md)) ; macOS et Windows : tests à blanc et sur fixtures seulement |
| Helper privilégié : contrôle du pair, validation stricte, pas de shell, hachages des fichiers de l'installeur | Tests unitaires et d'intégration avec un backend simulé ; vraies installations sous Linux uniquement dans des conteneurs ; macOS et Windows seulement raisonnés |
| Tauri : capacités minimales, ACL par commande, CSP stricte, aucun contenu distant, commandes typées | Reviewed et vérifié par des tests (synchronisation des ACL, CSP dans [csp.md](../../csp.md)) ; voir les points plus faibles ci-dessus |
| Secrets dans le trousseau, masquage dans les journaux et les exports | Reviewed |
| Aucune télémétrie | Reviewed dans le code ; aucune capture réseau réalisée |
| Import : limite de taille, vérification de schéma, validation avant application, aucune exécution de code | Reviewed ; liste de refus des réglages pour les champs sensibles pour la sécurité |
| Tableaux d'arguments pour les processus enfants ; torrc construit uniquement à partir de valeurs validées (C Tor) | Décrit dans [ctor-backend-notes.md](../../ctor-backend-notes.md) ; tests hors ligne |
| Rust `unsafe` uniquement avec justification | Aucun `unsafe` dans les crates du dépôt au moment de la revue |
| `cargo deny`, `cargo audit`, `npm audit --omit=dev` en CI ; Dependabot ; fichiers de verrouillage commités | Configurés ; la CI n'a pas tourné sur un runner hébergé, les outils ont été exécutés localement |
| Artefacts de publication avec sommes de contrôle et SBOM ; signature lorsque des identifiants existent | Workflow écrit, jamais exécuté ([release-process.md](../../release-process.md)) ; aucun certificat ni clé de mise à jour n'existe encore |
| Test de non-régression de sécurité pour chaque vulnérabilité corrigée | Règle de processus |
