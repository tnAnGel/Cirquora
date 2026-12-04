> Traduzido do original em inglês; em caso de divergência, prevalece a versão em inglês.

# Instalação

Status: **ainda não existem versões publicadas.** O Cirquora está em pré-alfa, portanto você compila a partir do código-fonte (veja [getting-started.md](getting-started.md) e [building.md](../../building.md)). Esta página define o que será publicado, como verificar e a matriz de verificação por plataforma. Não trate nenhuma plataforma como suportada até que ela apareça como "verificada" abaixo. O modo de sistema inteiro (experimental) tem a sua própria matriz mais adiante.

## Conteúdo

- [Matriz de verificação](#matriz-de-verificação)
- [Verificando downloads](#verificando-downloads)
- [Notas por plataforma](#notas-por-plataforma)
- [Headless / Docker / systemd](#headless--docker--systemd)
- [Locais dos dados](#locais-dos-dados)
- [Desinstalação](#desinstalação)

## Matriz de verificação

"Verificada" significa que uma compilação foi produzida pelo workflow de release, instalada em hardware real ou em uma VM limpa dessa plataforma, e que os cenários principais (iniciar o daemon/aplicativo, criar um endpoint, passar uma requisição pelo proxy usando o backend mock ou real, parar de forma limpa) foram executados. Nenhum **pacote instalador** foi verificado em qualquer plataforma. Separadamente dos pacotes, compilações a partir do código-fonte foram executadas no macOS (Apple Silicon): o daemon, a CLI, os dois backends Tor contra a rede real e uma compilação debug do desktop.

| Plataforma | Arquitetura | Pacote | Status |
|---|---|---|---|
| Windows 10/11 | x86_64 | NSIS, MSI | não testado |
| Windows 11 | ARM64 | NSIS, MSI | não testado |
| macOS | Apple Silicon | DMG | compilado em modo headless; DMG montado, app iniciado a partir de uma cópia, engine chegou a Ready, encerramento limpo; apenas assinatura ad hoc (veja [macos-verification.md](../../macos-verification.md)); endpoint por proxy não verificado no app empacotado |
| macOS | Intel | DMG | não testado |
| Linux | x86_64 | AppImage, DEB, RPM | compilado e instalado em contêineres amd64 limpos sob emulação (Debian 12, Ubuntu 24.04, Fedora; AppImage extraído), o app iniciou sob Xvfb e fez o bootstrap do Arti; **sem hardware x86_64 real, sem sessão de desktop real** ([linux-verification.md](../../linux-verification.md)) |
| Linux | ARM64 | AppImage, DEB, RPM | DEB compilado (contêiner Debian 12 arm64, 15,7 MiB) e o binário no estilo instalado iniciou sob Xvfb; AppImage/RPM não testados |
| Linux | x86_64 | Binário do daemon headless | compilado de forma cruzada a partir do macOS e compilado em um contêiner amd64; executado com Arti real em contêineres limpos (`IsTor:true` por dois endpoints); não em hardware real |
| Linux | ARM64 | Binário do daemon headless | compilação a partir do código-fonte, CLI, engine mock e execução com Arti real verificados em um contêiner Debian 12 (como root e como usuário sem privilégios); sem pacote |
| Docker | linux/arm64 e linux/amd64 | Imagem | compilada, saudável e iniciada em ambas (amd64 sob emulação); `--read-only` exige `--tmpfs /tmp`; tráfego real pelo Tor através de um contêiner não testado |

### O que os pacotes Linux contêm

Os **DEB e RPM contêm apenas o binário desktop** (`/usr/bin/cirquora-desktop`, ícones, o arquivo desktop e um plugin GStreamer). Eles **não** contêm a CLI `cirquora`, o `cirquora-daemon` nem o helper do modo de sistema inteiro (`cirquora-netd`, `cirquora-restore`). Com eles instalados, `cirquora` não está no seu PATH: compile a CLI e o daemon a partir do código-fonte (`cargo build --release --locked -p cirquora-daemon -p cirquora-cli`) ou use os binários de `scripts/build.sh`. O app desktop embute o seu próprio manager, então funciona sem o daemon; a CLI precisa de um daemon, então use o modo de execução Background com um `cirquora-daemon` instalado separadamente ([getting-started.md](getting-started.md)). O campo de mantenedor do pacote é um espaço reservado.

### Matriz do modo de sistema inteiro (experimental)

O helper ainda não faz parte de nenhum pacote; veja [system-mode-install.md](../../system-mode-install.md) e [system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources).

| Plataforma | Backend | Status |
|---|---|---|
| Linux | nftables, roteamento por política, `ip tuntap` | Verificado por execução em um laboratório de vazamentos Docker (Debian 12, oráculo de captura de pacotes); scripts de instalação verificados em contêineres; **nunca em uma máquina ou placa de rede reais** ([system-mode-linux.md](../../system-mode-linux.md)) |
| macOS | pf, utun, `networksetup` | Apenas compilado, dry-run e testes unitários; **nunca executado contra um sistema real** ([system-mode-macos.md](../../system-mode-macos.md)) |
| Windows | WFP, Wintun | Apenas compilado, testes com fixtures e dry-run; **nunca executado** ([system-mode-windows.md](../../system-mode-windows.md)) |

## Verificando downloads

Cada versão incluirá `SHA256SUMS` e SBOMs CycloneDX (Rust e npm).

```sh
sha256sum -c SHA256SUMS --ignore-missing      # Linux
shasum -a 256 -c SHA256SUMS --ignore-missing  # macOS
Get-FileHash .\Cirquora_x64-setup.exe -Algorithm SHA256   # Windows PowerShell
```

Os checksums publicados ao lado dos arquivos protegem contra corrupção, não contra uma página de release comprometida. As assinaturas de código (Authenticode do Windows, notarização da Apple) serão mencionadas nas notas de versão somente quando as credenciais correspondentes tiverem sido realmente usadas.

## Notas por plataforma

- **Windows**: o aplicativo Tauri depende do runtime WebView2. Compilações não assinadas disparam avisos do SmartScreen.
- **macOS**: compilações não assinadas ou não notarizadas são bloqueadas pelo Gatekeeper até serem permitidas explicitamente.
- **Linux**: o AppImage precisa do FUSE (ou de extração); DEB/RPM exigem os pacotes de runtime do WebKitGTK 4.1 (o DEB declara `libwebkit2gtk-4.1-0`, `libgtk-3-0`, `libayatana-appindicator3-1`). Sem um barramento de sessão D-Bus, o app registra um aviso e inicia sem a proteção de instância única; sem um Secret Service (GNOME Keyring/KWallet/KeePassXC), salvar credenciais de proxy no chaveiro falha com uma mensagem acionável, use `CIRQUORA_SECRET_<REF>`. O socket IPC recorre a `/tmp/cirquora-<uid>/` quando `XDG_RUNTIME_DIR` não está definido.

## Headless / Docker / systemd

Os exemplos ficam em `deploy/` (`cirquora.service`, `docker-compose.example.yml`). A imagem Docker foi compilada em arm64 e amd64 e iniciada (o engine Arti fez o bootstrap); um contêiner `--read-only` exige `--tmpfs /tmp`. As units do systemd passam em `systemd-analyze verify` e foram executadas em um contêiner Debian 12 com systemd (arm64, amd64 emulado com um drop-in do Rosetta), mas não foram executadas em um host systemd real. Uma unit em nível de usuário é `deploy/cirquora.user.service`; um instalador de LaunchAgent para macOS é `scripts/macos/install-service.sh` (verificado); veja [service-install.md](../../service-install.md). Observações:

- Contêineres: o loopback dentro de um contêiner não é acessível a partir do host; publicar portas no host expõe os endpoints além do loopback e exige a adesão explícita ao acesso externo com autenticação (veja [design-notes.md](../../design-notes.md#security-boundaries)). Vincule a porta publicada a `127.0.0.1` no host.
- Execute como usuário sem privilégios; a unit do systemd aplica opções de sandboxing.

## Locais dos dados

Resolvidos em tempo de execução conforme a convenção de cada plataforma (Application Support no macOS, `%APPDATA%` no Windows, diretórios XDG no Linux). `CIRQUORA_DATA_DIR` substitui. `cirquora config path` mostra a visão da CLI sobre os caminhos (veja [getting-started.md](getting-started.md#onde-ficam-os-dados)).

## Desinstalação

Remova o aplicativo e o seu diretório de dados. Os segredos armazenados no chaveiro do SO sob o nome de serviço do Cirquora devem ser apagados separadamente. Se você instalou o helper do modo de sistema inteiro, desconecte primeiro (ou `cirquora system restore`) e depois execute o desinstalador do helper (`scripts/system/uninstall-linux.sh`, `uninstall-macos.sh` ou o script do Windows), que restaura a rede antes de remover qualquer coisa ([system-mode-install.md](../../system-mode-install.md)).
