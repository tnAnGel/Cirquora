# Installation

> Traduit de l'original anglais ; en cas de divergence, la version anglaise fait foi.

État : **aucune version publiée n'existe pour le moment.** Cirquora est en pré-alpha ; vous compilez donc depuis les sources (voir [getting-started.md](getting-started.md) et [building.md](../../building.md)). Cette page définit ce qui sera publié, comment le vérifier, ainsi que la matrice de vérification des plateformes. Ne considérez aucune plateforme comme prise en charge tant qu'elle n'apparaît pas comme « verified » ci-dessous. Le mode système complet (expérimental) a sa propre matrice plus bas.

## Sommaire

- [Matrice de vérification](#matrice-de-vérification)
- [Vérifier les téléchargements](#vérifier-les-téléchargements)
- [Notes par plateforme](#notes-par-plateforme)
- [Sans interface / Docker / systemd](#sans-interface--docker--systemd)
- [Emplacements des données](#emplacements-des-données)
- [Désinstallation](#désinstallation)

## Matrice de vérification

« Verified » signifie qu'un build a été produit par le workflow de publication, installé sur du matériel réel ou une VM propre de cette plateforme, et que les scénarios essentiels (démarrer le démon/l'application, créer un point de terminaison, faire passer une requête par le backend simulé ou réel, s'arrêter proprement) ont été exécutés. Aucun **paquet d'installation** n'a été vérifié sur aucune plateforme. Indépendamment des paquets, des builds depuis les sources ont été exécutés sur macOS (Apple Silicon) : le démon, la CLI, les deux backends Tor contre le réseau réel, et un build de bureau en mode debug.

| Plateforme | Architecture | Paquet | État |
|---|---|---|---|
| Windows 10/11 | x86_64 | NSIS, MSI | non testé |
| Windows 11 | ARM64 | NSIS, MSI | non testé |
| macOS | Apple Silicon | DMG | construit sans interface ; DMG monté, application lancée depuis une copie, moteur arrivé à Ready, fermeture propre ; signature ad hoc seulement (voir [macos-verification.md](../../macos-verification.md)) ; point de terminaison à travers le proxy non vérifié dans l'application empaquetée |
| macOS | Intel | DMG | non testé |
| Linux | x86_64 | AppImage, DEB, RPM | construit et installé dans des conteneurs amd64 propres sous émulation (Debian 12, Ubuntu 24.04, Fedora ; AppImage extraite), l'application a démarré sous Xvfb et Arti a fait son bootstrap ; **ni vrai matériel x86_64, ni session de bureau réelle** ([linux-verification.md](../../linux-verification.md)) |
| Linux | ARM64 | AppImage, DEB, RPM | DEB construit (conteneur Debian 12 arm64, 15,7 MiB) et binaire de type installé démarré sous Xvfb ; AppImage/RPM non testés |
| Linux | x86_64 | Binaire du démon sans interface | compilé en croisé depuis macOS et construit dans un conteneur amd64 ; exécuté avec Arti réel dans des conteneurs propres (`IsTor:true` via deux points de terminaison) ; pas sur du vrai matériel |
| Linux | ARM64 | Binaire du démon sans interface | build depuis les sources, CLI, moteur simulé et exécution avec Arti réel vérifiés dans un conteneur Debian 12 (en root et en utilisateur non privilégié) ; pas de paquet |
| Docker | linux/arm64 et linux/amd64 | Image | construite, saine et démarrée sur les deux (amd64 sous émulation) ; `--read-only` exige `--tmpfs /tmp` ; trafic Tor réel à travers un conteneur non testé |

### Contenu des paquets Linux

Les **DEB et RPM ne contiennent que le binaire de bureau** (`/usr/bin/cirquora-desktop`, les icônes, le fichier desktop et un plugin GStreamer). Ils ne contiennent **pas** la CLI `cirquora`, le `cirquora-daemon` ni le helper du mode système complet (`cirquora-netd`, `cirquora-restore`). Une fois installés, `cirquora` n'est pas dans votre PATH : compilez la CLI et le démon depuis les sources (`cargo build --release --locked -p cirquora-daemon -p cirquora-cli`) ou utilisez les binaires de `scripts/build.sh`. L'application de bureau embarque son propre manager et fonctionne donc sans le démon ; la CLI a besoin d'un démon, utilisez donc le mode d'exécution Background avec un `cirquora-daemon` installé séparément ([getting-started.md](getting-started.md)). Le champ mainteneur du paquet est un espace réservé.

### Matrice du mode système complet (expérimental)

Le helper ne fait encore partie d'aucun paquet ; voir [system-mode-install.md](../../system-mode-install.md) et [system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources).

| Plateforme | Backend | État |
|---|---|---|
| Linux | nftables, routage par politique, `ip tuntap` | Vérifié par exécution dans un laboratoire de fuites Docker (Debian 12, oracle de capture de paquets) ; scripts d'installation contrôlés dans des conteneurs ; **jamais sur une vraie machine ni une vraie carte réseau** ([system-mode-linux.md](../../system-mode-linux.md)) |
| macOS | pf, utun, `networksetup` | Compilé, tests à blanc et unitaires seulement ; **jamais exécuté sur un vrai système** ([system-mode-macos.md](../../system-mode-macos.md)) |
| Windows | WFP, Wintun | Compilé, tests sur fixtures et à blanc seulement ; **jamais exécuté** ([system-mode-windows.md](../../system-mode-windows.md)) |

## Vérifier les téléchargements

Chaque version publiée inclura `SHA256SUMS` et des SBOM CycloneDX (Rust et npm).

```sh
sha256sum -c SHA256SUMS --ignore-missing      # Linux
shasum -a 256 -c SHA256SUMS --ignore-missing  # macOS
Get-FileHash .\Cirquora_x64-setup.exe -Algorithm SHA256   # Windows PowerShell
```

Les sommes de contrôle publiées à côté des fichiers protègent contre la corruption, pas contre une page de publication compromise. Les signatures de code (Authenticode sous Windows, notarisation Apple) ne seront mentionnées dans les notes de version que si les identifiants correspondants ont réellement été utilisés.

## Notes par plateforme

- **Windows** : l'application Tauri dépend du runtime WebView2. Les builds non signés déclenchent des avertissements SmartScreen.
- **macOS** : les builds non signés ou non notarisés sont bloqués par Gatekeeper tant qu'ils ne sont pas explicitement autorisés.
- **Linux** : l'AppImage nécessite FUSE (ou une extraction) ; les DEB/RPM exigent les paquets d'exécution WebKitGTK 4.1 (le DEB déclare `libwebkit2gtk-4.1-0`, `libgtk-3-0`, `libayatana-appindicator3-1`). Sans bus de session D-Bus, l'application journalise un avertissement et démarre sans protection d'instance unique ; sans Secret Service (GNOME Keyring/KWallet/KeePassXC), l'enregistrement des identifiants de proxy dans le trousseau échoue avec un message exploitable, utilisez `CIRQUORA_SECRET_<REF>`. La socket IPC se rabat sur `/tmp/cirquora-<uid>/` quand `XDG_RUNTIME_DIR` n'est pas défini.

## Sans interface / Docker / systemd

Des exemples se trouvent dans `deploy/` (`cirquora.service`, `docker-compose.example.yml`). L'image Docker a été construite en arm64 et en amd64 et démarrée (le moteur Arti a fait son bootstrap) ; un conteneur `--read-only` exige `--tmpfs /tmp`. Les unités systemd passent `systemd-analyze verify` et ont tourné dans un conteneur Debian 12 avec systemd (arm64, amd64 émulé avec un drop-in Rosetta), mais n'ont pas été exécutées sur un véritable hôte systemd. Une unité au niveau utilisateur est `deploy/cirquora.user.service` ; un installeur LaunchAgent macOS est `scripts/macos/install-service.sh` (vérifié) ; voir [service-install.md](../../service-install.md). Remarques :

- Conteneurs : la boucle locale à l'intérieur d'un conteneur n'est pas accessible depuis l'hôte ; publier des ports vers l'hôte expose les points de terminaison au-delà de la boucle locale et exige le consentement explicite à l'accès externe avec authentification (voir [design-notes.md](../../design-notes.md#security-boundaries)). Liez le port publié à `127.0.0.1` sur l'hôte.
- Exécutez avec un utilisateur non privilégié ; l'unité systemd applique des options de sandboxing.

## Emplacements des données

Résolus à l'exécution selon la convention de chaque plateforme (Application Support sous macOS, `%APPDATA%` sous Windows, répertoires XDG sous Linux). `CIRQUORA_DATA_DIR` les remplace. `cirquora config path` affiche la vision de la CLI sur ces chemins (voir [getting-started.md](getting-started.md#emplacement-des-données)).

## Désinstallation

Supprimez l'application et son répertoire de données. Les secrets stockés dans le trousseau du système sous le nom de service Cirquora doivent être supprimés séparément. Si vous avez installé le helper du mode système complet, déconnectez-vous d'abord (ou `cirquora system restore`), puis exécutez le désinstalleur du helper (`scripts/system/uninstall-linux.sh`, `uninstall-macos.sh`, ou le script Windows), qui rétablit le réseau avant de rien supprimer ([system-mode-install.md](../../system-mode-install.md)).
