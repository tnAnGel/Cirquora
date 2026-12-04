# Documentation de Cirquora

> Traduit de l'original anglais ; en cas de divergence, la version anglaise fait foi.

> Remarque : cet index est la traduction de `docs/README.md`. Il est nommé `index.md` car `README.md` dans ce répertoire est la traduction du README racine du projet.

Cirquora est un orchestrateur multiplateforme pour un pool de proxys Tor locaux (SOCKS5 et HTTP CONNECT) avec des IP de sortie distinctes, un « New IP » en un clic et un contrôle du pays de sortie par point de terminaison, plus un mode système complet expérimental avec un kill switch. Il est en pré-alpha : le pool de proxys est vérifié sur macOS (et, sans interface, dans des conteneurs Linux) ; le mode système complet est expérimental et vérifié uniquement dans un laboratoire de conteneurs Linux. Commencez par le [README du projet](README.md) pour la vue d'ensemble, le schéma d'architecture et les limites assumées.

## À lire dans cet ordre

| Si vous voulez... | Lisez |
|---|---|
| Le compiler et l'exécuter pour la première fois | [Premiers pas](getting-started.md) |
| Connaître chaque écran (Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings), les IP uniques, la rotation, les profils géographiques | [Guide utilisateur](user-guide.md) |
| Faire passer tout l'ordinateur par Tor (expérimental), comprendre la protection, récupérer le réseau | [Mode système complet](system-mode.md), [installer le helper](../../system-mode-install.md), [application de bureau](../../system-mode-desktop.md) |
| Voir ce que Cirquora enregistre de votre usage (et ce qu'il n'enregistre jamais) | [Statistiques](statistics.md) |
| Brancher le pool sur curl, des navigateurs, Python, Node, proxychains, des applications Docker | [Utiliser le pool avec d'autres logiciels](using-with-other-software.md) |
| L'automatiser par script | [Référence de la CLI](cli.md), [API HTTP](../../api.md), [OpenAPI](../../openapi.yaml) |
| Consulter un réglage ou un champ de profil | [Référence de configuration](configuration.md) |
| Résoudre un problème | [Dépannage](troubleshooting.md) |
| Obtenir des réponses rapides (unicité, limites, backends, vie privée, mises à jour, mode système complet) | [FAQ](faq.md) |
| Comprendre son fonctionnement | [Architecture](architecture.md), [architecture du mode système](../../system-mode-architecture.md), [design-notes.md](../../design-notes.md) |
| Contribuer | [Guide de développement](../../development.md), [Building](../../building.md), [Compilation croisée](../../cross-compilation.md), [Fuzzing](../../fuzzing.md), [CONTRIBUTING](../../../CONTRIBUTING.md) |
| Publier une version | [Processus de publication](../../release-process.md), [Installation et matrice de vérification](installing.md), [CI](../../ci.md), [Mise à jour](../../updater.md), [Notes de build Windows](../../windows-build-notes.md) |
| Voir ce qui est fait et ce qui reste | [Feuille de route](../../roadmap.md) |

## Mode système complet (expérimental)

| Document | Contenu |
|---|---|
| [system-mode.md](system-mode.md) | Guide utilisateur : fonctionnement, activation, protection, lanes, réglages, limites, récupération. Commence par ce qui est vérifié et ce qui ne l'est pas |
| [system-mode-install.md](../../system-mode-install.md) | Installation du helper sur chaque système, privilèges, réarmement au démarrage, l'outil d'urgence `cirquora-restore` |
| [system-mode-desktop.md](../../system-mode-desktop.md) | Écran Home, barre d'état, notifications, règles de fermeture, empaquetage du helper |
| [system-mode-architecture.md](../../system-mode-architecture.md) | L'orchestrateur : machine d'états, ordre de connexion, boucle de liste d'autorisation des relais, gestion de la dérive, invariants |
| [system-mode-threat-model.md](../../system-mode-threat-model.md) | Catalogue des fuites, invariants, limites honnêtes |
| [system-mode-linux.md](../../system-mode-linux.md) | Backend Linux et laboratoire de fuites Docker (la seule plateforme vérifiée par exécution) |
| [system-mode-macos.md](../../system-mode-macos.md), [system-mode-windows.md](../../system-mode-windows.md) | Backends macOS (pf, utun) et Windows (WFP, Wintun) : compilés et testés à blanc seulement ; listes de recette |
| [relay-allowlist.md](../../relay-allowlist.md) | Quels relais le moteur signale au pare-feu (Arti exact, C Tor partiel) |

## Références et preuves

| Document | Contenu |
|---|---|
| [Notes sur le backend Arti](../../arti-backend-notes.md) | Capacités, limites, résultats des tests réels et mesures du pool à sorties uniques |
| [Notes sur le backend C Tor](../../ctor-backend-notes.md) | Modèle de processus, sélection de la sortie par point de terminaison, limites, vérification en conditions réelles |
| [Résultats du soak](../../soak-results.md) | Montée en charge sur Tor réel (10, 25, 50 points de terminaison) et mini-soak de 12 à 15 minutes ; bogues trouvés. Pas de résultat sur 24 h |
| [Unicité](../../uniqueness.md) | Modèle et mesures de la tenue des « IP de sortie distinctes » |
| [Performances](../../performance.md) | Méthodologie des benchmarks et résultats avec backend simulé (pas les performances de Tor) |
| [Statistiques](statistics.md) | Description de la fonctionnalité Statistiques |
| [Vérification Linux](../../linux-verification.md) | Build x86_64 (émulé), paquets, installations en conteneur propre, image Docker, systemd |
| [Vérification macOS](../../macos-verification.md) | DMG, signature, instance unique |
| [notes de build Windows](../../windows-build-notes.md) | Windows n'est compilé qu'en croisé ; jamais exécuté |
| [Accessibilité](../../accessibility.md) | Contrôles WCAG 2.2 AA et problèmes ouverts de l'interface de bureau |
| [CSP](../../csp.md) | Content Security Policy de l'interface de bureau |
| [Mise à jour](../../updater.md) | Conception de la mise à jour automatique signée ; inactive tant que les clés ne sont pas configurées |
| [Feuille de route](../../roadmap.md) | Phases, ce qui est fait, ce qui reste |
| [Changelog](../../../CHANGELOG.md) | Ce qui a changé |



## Terminologie

Ces termes ne sont jamais interchangeables dans le code, l'interface ou les documents de Cirquora : **point de terminaison proxy** (proxy endpoint, un écouteur local), **client Tor** (Tor client, l'instance de moteur partagée), **circuit** (un chemin à travers des relais Tor), **flux** (stream, une connexion proxifiée), **relais de sortie** (exit relay, le dernier relais), **IP de sortie** (exit IP, ce que voit la destination ; une observation). Voir [architecture.md](architecture.md#terminologie).

## Traductions

L'anglais est la source. Les traductions reproduisent cette arborescence sous `docs/i18n/<code>/` pour `zh-CN`, `ru`, `es`, `pt-BR`, `fr`, `de`, `ja`, `ko` ; elles peuvent avoir du retard sur le texte anglais, qui l'emporte en cas de différence. Les captures d'écran de `docs/assets/` sont partagées.

## Conventions

- Les faits mesurés sont étiquetés avec ce qui a été mesuré, où et comment ; les plateformes non testées le disent.
- Les captures d'écran proviennent du backend de développement de l'interface et montrent des données d'exemple, sauf mention contraire dans la légende.
- Pas un produit officiel du Tor Project ; « Tor » est une marque du Tor Project, Inc.
