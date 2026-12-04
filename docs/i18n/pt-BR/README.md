> Traduzido do original em inglês; em caso de divergência, prevalece a versão em inglês.

<div align="center">

<img src="../../assets/logo.svg" alt="Logotipo do Cirquora" width="120" height="120">

# Cirquora

**Um pool de proxies Tor locais com IPs de saída distintos, um "New IP" com um clique e controle de país por endpoint. Ou envie o computador inteiro pelo Tor com um kill switch (experimental).**
Execute-o como aplicativo desktop ou como serviço headless, 24 horas por dia.

[![License: MIT](https://img.shields.io/badge/license-MIT-2ea44f.svg)](../../../LICENSE)
[![Rust](https://img.shields.io/badge/rust-stable%20%E2%89%A5%201.94-dea584.svg?logo=rust&logoColor=white)](../../building.md)
[![Tauri 2](https://img.shields.io/badge/desktop-Tauri%202-24c8db.svg?logo=tauri&logoColor=white)](../../../apps/desktop)
[![Status: pre-alpha](https://img.shields.io/badge/status-pre--alpha-orange.svg)](../../roadmap.md)
[![Verified on: macOS](https://img.shields.io/badge/proxy%20pool%20verified%20on-macOS%20(Apple%20Silicon)-lightgrey.svg?logo=apple&logoColor=white)](installing.md)
[![Whole-system mode: experimental](https://img.shields.io/badge/whole--system%20mode-experimental%2C%20Linux%20verified-orange.svg)](system-mode.md)

[English](../../../README.md) · [简体中文](../zh-CN/README.md) · [Русский](../ru/README.md) · [Español](../es/README.md) · **Português (Brasil)** · [Français](../fr/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [한국어](../ko/README.md)

</div>

<p align="center">
  <img src="../../assets/screenshot-proxies.png" alt="Tela Proxies do Cirquora com o inspetor aberto" width="900"><br>
  <sub>A tela Proxies com o inspetor. Captura de tela da interface rodando com o <b>backend de desenvolvimento (dados de exemplo)</b>, não em uma rede Tor real. Capturada em 2026-12-04.</sub>
</p>

> **Beta (primeira versão pública 0.9.8).** O modo de pool de proxies está totalmente verificado apenas no macOS (Apple Silicon); no Linux só foram executados o daemon e a CLI em linha de comando (arm64 e x86_64 emulado), com Tor real em contêineres Debian 12. **O modo de sistema inteiro é experimental:** seu backend de Linux passou por um laboratório de vazamentos com captura de pacotes em contêineres Docker (nunca em um desktop real nem com uma placa de rede real), os **backends de macOS e Windows nunca foram executados em um sistema real**, e nada foi testado no Windows aqui (apenas compilação cruzada). Os arquivos da versão são gerados pelo workflow de release quando uma tag de versão é enviada (a primeira é `0.9.8`, uma pré-versão com instaladores sem assinatura; veja [Início rápido](#início-rápido)); se a página de releases deste repositório ainda não mostrar nenhuma, compile a partir do código-fonte. As interfaces ainda podem mudar. Detalhes por plataforma e recurso: [Status](#status-e-verificação).

> **Não é um produto oficial do Tor Project.** O Cirquora é um projeto independente, sem afiliação, aval ou patrocínio do Tor Project. "Tor" é uma marca registrada do Tor Project, Inc.

## O que é

Muitas ferramentas precisam de um proxy: scrapers, ambientes de teste, navegadores, gerenciadores de download, bots, suítes de QA. O Cirquora oferece **um pool de endpoints de proxy SOCKS5 / HTTP CONNECT locais** (`127.0.0.1:10801`, `127.0.0.1:10802`, ...). Cada endpoint envia seu tráfego pelo Tor e é isolado dos demais, de modo que endpoints diferentes usam circuitos diferentes. Em seguida, o Cirquora **mede o IP de saída de cada endpoint** e, quando dois endpoints caem no mesmo IP de saída, rotaciona um deles até que o pool tenha IPs de saída distintos.

Assim, você pode:

- apontar qualquer software para qualquer endpoint (`socks5h://127.0.0.1:10801`) ou exportar o pool inteiro como uma lista com um clique;
- pressionar **New IP** para obter um novo IP de saída em um endpoint, em uma seleção ou no pool inteiro, enquanto os demais mantêm os seus;
- fixar um endpoint em países de saída (lista de permissão, lista de exclusão, modo estrito ou melhor esforço);
- mantê-lo em execução sem supervisão como daemon (há uma unit do systemd, um instalador de LaunchAgent para macOS e uma imagem Docker; a unit do systemd não foi executada em um host real) e controlá-lo pela CLI, ou usar a interface desktop.

Um único cliente Tor é compartilhado por todos os endpoints: um pool de 1000 endpoints são 1000 listeners locais, não 1000 processos Tor.

**Modo de sistema inteiro (experimental).** Em vez de apontar cada programa para um endpoint, um botão na tela **Home** envia todo o tráfego TCP do computador pelo Tor, responde ao DNS pelo Tor, bloqueia UDP e IPv6 e (com a **IP exposure protection**, ativada por padrão) corta a rede em vez de recorrer a uma conexão direta. Exige um pequeno helper privilegiado (`cirquora-netd`) e executa de 8 a 22 identidades Tor ("lanes") em paralelo. Leia [docs/system-mode.md](system-mode.md) e seus [limites](system-mode.md#limites-o-que-não-protege) antes de usá-lo; ele **não** está verificado no macOS nem no Windows.

## Recursos

| | |
|---|---|
| **Pool de saídas únicas** | IP de saída medido por endpoint, detecção de duplicatas (selo `dup`, coluna `UNIQUE`), rotação automática do mais novo entre dois endpoints em colisão. Melhor esforço; veja [Como a unicidade funciona](#como-a-unicidade-funciona-e-seus-limites). |
| **New IP** | Por endpoint, seleção, grupo ou pool inteiro, pela interface; pela CLI (`cirquora rotate`); um endpoint por vez pela API HTTP opcional. Os demais endpoints mantêm seus circuitos. |
| **Rotação automática e fixa (sticky)** | New IP a cada N segundos (mínimo 30) ou modo "sticky" para manter um IP pelo maior tempo possível (um endpoint sticky também fica isento da rotação por unicidade). |
| **País de saída por endpoint** | Listas de permissão e de exclusão, modo estrito que falha de forma fechada em vez de relaxar a regra. Perfis geográficos salvos, padrões de grupo com substituições por endpoint. |
| **Dois backends Tor** | Arti (Rust puro, padrão) e o binário C Tor, atrás de uma única interface `TorEngine`. Veja [a comparação](#arti-vs-c-tor). |
| **SOCKS5 e HTTP CONNECT** | Loopback por padrão; o DNS é resolvido no relay de saída. Sem fallback silencioso para uma conexão direta. Endereços de destino de loopback e privados são recusados. |
| **Saúde e recuperação** | Máquina de saúde com nove estados, sondas de saída ativas, backoff limitado com circuit breaker. A **recuperação automática** (ativada por padrão, por proxy ou grupo) reinicia um endpoint com falha em um ritmo lento que nunca desiste, e nunca reinicia um que você mesmo parou. Um endpoint com falha não afeta os demais. |
| **Desktop, daemon, CLI** | Interface Tauri 2 + React (tema escuro, claro ou do sistema; inglês e russo; bandeiras de países), `cirquora-daemon` headless, CLI `cirquora` com suporte a scripts e `--json`. |
| **GeoIP local** | País de saída e rede (ASN) resolvidos no seu computador a partir dos dados GeoLite (a cidade é uma opção opcional, cerca de 50 MB). Baixados pelo Tor na primeira execução e atualizados automaticamente; nada é enviado a um serviço de consulta. Veja a [design-notes.md](../../design-notes.md#geoip-database). |
| **Exportação para outros softwares** | Linhas `socks5://127.0.0.1:PORT` ou `host:port`; a interface copia trechos prontos para curl, Firefox, Chrome, Python, Node e proxychains; receitas para Docker estão no [guia](using-with-other-software.md). |
| **Modo de sistema inteiro** (experimental) | "Connect" com um botão na **Home**: todo o TCP do computador pelo Tor, DNS respondido pelo Tor, UDP e IPv6 bloqueados, isenção opcional da LAN. Dispositivo TUN próprio e pilha TCP em espaço de usuário, sem configuração por aplicativo. [Guia](system-mode.md). |
| **Lanes** | De 8 a 22 identidades Tor permanentes, com circuitos próprios; as novas conexões são distribuídas entre elas (sticky ou round robin), lanes mortas são substituídas, IPs de saída duplicados são sinalizados. Tela **Lanes** e `cirquora system lanes`. |
| **IP exposure protection** | Um kill switch no firewall do SO, ativado por padrão no modo de sistema inteiro: se o Tor não puder ser usado, a rede é bloqueada, não vaza. O estado é relido das regras reais. Desativá-lo exige confirmação explícita. `cirquora system restore` devolve a rede, mesmo sem o daemon. |
| **Statistics** | Um registro local e medido dos IPs de saída encontrados e usados, tráfego por hora, endpoint e saída, mudanças de identidade e resultados de sondas, com uma biblioteca de gráficos SVG (área, barras, rosca, mapa de calor, histograma) e exportação JSON/CSV. Nunca destinos nem clientes. [Detalhes](statistics.md). |
| **Seguro por padrão** | Socket de controle local acessível só ao proprietário, listeners apenas em loopback, credenciais no chaveiro do sistema (ou em uma variável de ambiente em hosts headless), sem telemetria. Veja [Modelo de segurança](#modelo-de-segurança). |

## Capturas de tela

<table>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-home.png" alt="Tela Home com Whole system conectado"></td>
    <td width="50%"><img src="../../assets/screenshot-lanes.png" alt="Tela Lanes"></td>
  </tr>
  <tr>
    <td align="center"><sub>Home: um botão, escolha de modo, IP exposure protection</sub></td>
    <td align="center"><sub>Lanes: as identidades Tor do modo de sistema inteiro</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-stats.png" alt="Tela Statistics"></td>
    <td width="50%"><img src="../../assets/screenshot-overview.png" alt="Tela Overview"></td>
  </tr>
  <tr>
    <td align="center"><sub>Statistics (os dados de exemplo aparecem rotulados como "Demo data" no app)</sub></td>
    <td align="center"><sub>Overview</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src="../../assets/screenshot-settings.png" alt="Tela Settings"></td>
    <td></td>
  </tr>
  <tr>
    <td align="center"><sub>Settings</sub></td>
    <td></td>
  </tr>
</table>

<sub>Tema escuro, capturado em 2026-12-04 com o **backend de desenvolvimento da interface (dados simulados e um helper simulado)**, rotulado "Dev backend" na barra de título. Os endereços IP, as lanes e os números exibidos são dados de exemplo, não uma rede Tor real nem uma mudança real de rede. As execuções reais com o Tor estão na saída da linha de comando abaixo.</sub>

## Arquitetura

<p align="center">
  <img src="../../assets/architecture.svg" alt="Arquitetura do Cirquora: seu software se conecta a endpoints de proxy locais; os endpoints abrem fluxos por um único TorEngine compartilhado (Arti ou C Tor) para a rede Tor e os sites de destino; o Manager controla os endpoints e o motor; o app desktop, a CLI e a API HTTP controlam o Manager por IPC" width="100%">
</p>

Um cliente Tor, vários endpoints, uma chave de isolamento por endpoint. Mais detalhes em [architecture.md](architecture.md).

O **modo de sistema inteiro** adiciona um segundo front end ao mesmo engine: o tráfego do sistema operacional entra em um dispositivo TUN, uma pilha TCP em espaço de usuário o transforma em fluxos (streams), e os fluxos são distribuídos entre 8 a 22 lanes no engine compartilhado. O helper privilegiado `cirquora-netd` (um processo separado) instala o kill switch de firewall, o dispositivo TUN, as rotas e as configurações de DNS; o próprio daemon não precisa de direitos de administrador.

<p align="center">
  <img src="../../assets/system-mode-path.svg" alt="Modo de sistema inteiro: todos os aplicativos entram em um dispositivo TUN; uma pilha TCP em espaço de usuário no daemon do Cirquora distribui os fluxos entre as lanes no TorEngine compartilhado e para a rede Tor; o helper privilegiado cirquora-netd cria o dispositivo TUN e instala o kill switch do firewall; o cirquora-restore remove tudo sem o daemon" width="100%">
</p>

Projeto: [docs/system-mode-architecture.md](../../system-mode-architecture.md), [design-notes.md](../../design-notes.md#whole-system-mode), modelo de ameaças [docs/system-mode-threat-model.md](../../system-mode-threat-model.md).

## Como a unicidade funciona e seus limites

O Tor escolhe relays de saída ponderados pela largura de banda e **não promete** que dois circuitos obtenham saídas diferentes. À medida que o pool cresce (o efeito do aniversário) ou quando uma política de país deixa poucas saídas, as colisões se tornam prováveis. Por isso o Cirquora não presume a unicidade: ele a mede e a impõe:

1. Depois que um endpoint fica pronto, o Cirquora envia uma pequena requisição HTTP simples pela chave de isolamento do próprio endpoint e registra o **IP de saída** que observa.
2. Ele mantém um registro `IP de saída -> endpoints` dos endpoints *em serviço*. Se o novo IP de saída já estiver ocupado, o endpoint mais novo recebe uma **nova chave de isolamento** (novos circuitos, sem tocar nos demais endpoints) e é sondado novamente, em até 8 tentativas.
3. Se não conseguir um IP de saída único (por exemplo, o pool é maior que o número de saídas disponíveis para a sua política de país), o endpoint continua ativo, mas é marcado como **degraded** com uma mensagem explícita. Ele nunca finge.
4. `exit_unique` no status é sempre o estado **medido**: único, duplicado ou desconhecido.

Quão bem isso se sustenta depende do tamanho do pool e da política de país: uma política estrita para um país com poucos relays de saída não consegue dar IPs distintos a um pool grande. As taxas esperadas de colisão, os tetos por país e as verificações reais estão em [docs/uniqueness.md](../../uniqueness.md).

O que isso **não** garante:

- Nenhuma garantia. A unicidade é de melhor esforço e pode falhar ou se perder brevemente (por exemplo, quando o Tor substitui por conta própria um circuito expirado).
- As conexões existentes mantêm o circuito antigo quando um endpoint rotaciona; somente as novas conexões usam o novo.
- Dois IPs diferentes podem pertencer ao mesmo operador ou à mesma rede /16. "IP distinto" não é "operador distinto".
- O IP informado pelo daemon é o que a sonda viu, e a sonda é uma requisição HTTP simples, de modo que o relay de saída que a transporta poderia informar um IP falso. Em execuções reais, uma requisição `curl` por um endpoint SOCKS5 às vezes saiu por um IP diferente do último resultado da sonda (veja a captura abaixo; provavelmente uma substituição de circuito entre a sonda e a requisição). Trate a saída informada como uma observação. Veja [docs/arti-backend-notes.md](../../arti-backend-notes.md) para os resultados medidos dos testes de pool.
- Os países de saída vêm de dados de GeoIP (o banco GeoLite local ou, até que seja baixado, a tabela do próprio engine Tor) e podem estar errados.
- Este produto inclui dados GeoLite2 criados pela MaxMind, disponíveis em <https://www.maxmind.com>. Os bancos são baixados em tempo de execução e não fazem parte deste repositório.

## Início rápido

> **Novo por aqui? Siga o [INSTALL.md](INSTALL.md):** instruções passo a passo para baixar uma versão ou compilar a partir do código-fonte no macOS, Linux e Windows, com uma conferência de que funciona. As seções abaixo são a versão curta.

Os **pacotes de versão** (instaladores desktop para macOS, Linux e Windows, e arquivos com CLI + daemon) são anexados à pré-versão do GitHub de cada tag de versão, a partir da `0.9.8`; os nomes dos arquivos, a verificação de checksum e os passos do Gatekeeper/SmartScreen para as compilações não assinadas estão em [installing.md](installing.md). Se ainda não houver versão publicada, compile a partir do código-fonte: Rust stable (pelo menos 1.94, exigido pelas dependências travadas) e, para o aplicativo desktop, Node.js 20.19+ ou 22 LTS e os [pré-requisitos do Tauri 2](https://v2.tauri.app/start/prerequisites/). Detalhes completos: [getting-started.md](getting-started.md) e [docs/building.md](../../building.md).

### Aplicativo desktop

```sh
git clone https://github.com/tnAnGel/Cirquora.git && cd Cirquora
cd apps/desktop/ui && npm ci && cd ../src-tauri
cargo install tauri-cli --version "^2" --locked
cargo tauri dev                      # or: cargo tauri build
```

Crie um proxy em **Proxies -> New proxy**, inicie o engine (**Overview**), inicie o proxy e copie o endpoint dele; ou pressione **Connect** na **Home** com *Proxy pool* selecionado. Com o backend de desenvolvimento (`npm run dev` em `apps/desktop/ui`), a interface mostra apenas dados de exemplo e o modo de sistema inteiro é simulado (rotulado "Dev backend").

### Modo de sistema inteiro (experimental)

Instale o helper privilegiado uma vez (o app o oferece no primeiro Connect; os passos em linha de comando estão em [docs/system-mode-install.md](../../system-mode-install.md)) e depois pressione **Connect** com *Whole system* selecionado na **Home**, ou:

```sh
cirquora system connect            # 12 lanes (the saved count), IP exposure protection ON
cirquora system status
cirquora system disconnect         # or, if anything is stuck:
cirquora system restore            # removes every rule, route, TUN device and DNS override; works without the daemon
```

Leia primeiro [docs/system-mode.md](system-mode.md). O backend Linux foi verificado em um laboratório de vazamentos em Docker e em uma máquina virtual real Debian 12 (arm64) com systemd e Tor real ([linux-verification.md](../../linux-verification.md)); **não confie ainda no macOS nem no Windows** (nunca executados em um sistema real). Não existe uma versão empacotada; o pacote desktop compilado com `scripts/build.sh` traz os binários do helper e o botão **Install background service** os instala ([docs/system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources)).

### Script de build

`scripts/build.sh` (macOS, Linux) e `scripts\build.bat` (Windows) compilam a interface, o app desktop, o daemon e a CLI para uma ou mais plataformas e gravam os artefatos e o `SHA256SUMS` em `dist/<version>/<os>-<arch>/`:

```sh
scripts/build.sh                      # on a terminal: interactive menu; otherwise the host platform
scripts/build.sh --list               # which platforms this host builds natively or by cross-compiling
scripts/build.sh linux-x86_64 --component daemon,cli
scripts/build.sh check                # fmt, clippy, tests, UI lint/typecheck/tests
```

Os instaladores desktop só podem ser compilados nativamente no próprio SO; as outras plataformas recebem os binários de linha de comando por compilação cruzada (no macOS: Linux e Windows exigem zigbuild / xwin instalados). Os builds cruzados da CLI e do daemon para os outros cinco alvos foram produzidos a partir do macOS e os dois de Linux foram executados em contêineres; os de Windows e macOS x86_64 nunca foram executados. Apenas o build macOS arm64 foi executado de ponta a ponta; veja [docs/building.md](../../building.md) e [docs/cross-compilation.md](../../cross-compilation.md). Para o pacote desktop, o script prepara os binários do helper (`cirquora-netd`, `cirquora-restore`, `cirquora-gateway`, `cirquora-daemon`) com `scripts/system/stage-helper-bins.sh` (veja [docs/system-mode-desktop.md](../../system-mode-desktop.md#4-packaging-tauri-resources)).

### Daemon e CLI

```sh
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon &                 # runs in the foreground; use systemd or Docker for a service
target/release/cirquora status
```

### Docker (daemon headless)

```sh
docker build -t cirquora-daemon .
docker run -d --name cirquora --read-only --tmpfs /tmp --cap-drop ALL \
  --tmpfs /run/cirquora:uid=10001,gid=10001,mode=0700 \
  -v cirquora-data:/var/lib/cirquora cirquora-daemon
docker exec cirquora cirquora --socket /run/cirquora/cirquora.sock status
```

Verificado em 2026-12-03 (arm64, OrbStack): a imagem é compilada, o daemon inicia e o engine Arti começa o bootstrap; sem `--tmpfs /tmp`, um contêiner `--read-only` não consegue fazer o bind do seu socket. O tráfego de endpoints por um contêiner não foi testado, nem o linux/amd64. Os endpoints escutam em loopback **dentro** do contêiner. Para alcançá-los a partir do host, é preciso aderir explicitamente ao acesso externo com autenticação (veja [getting-started.md](getting-started.md#docker) e [design-notes.md](../../design-notes.md#security-boundaries)).

## A CLI em ação

Um pool de três endpoints na **rede Tor real** (backend Arti, macOS Apple Silicon, uma execução em 2026-12-03, build release, diretório de dados temporário novo; as portas 45801-45803 foram usadas na captura). A saída é literal, exceto que a saída de `list` exibida é a obtida cerca de 25 segundos após o `start`:

```console
$ cirquora config import pool.json
applied: 3 added, 0 updated, 0 removed
$ cirquora start --all
ok    pool-1 (127.0.0.1:45801) -> ready
ok    pool-2 (127.0.0.1:45802) -> ready
ok    pool-3 (127.0.0.1:45803) -> ready
$ cirquora list
ID  STATUS   NAME    GROUP  LOCAL            EXIT  EXIT IP        UNIQUE  LATENCY  UPTIME
p1  healthy  pool-1  -      127.0.0.1:45801  NL    192.42.116.19  unique  2372ms   27s
p2  healthy  pool-2  -      127.0.0.1:45802  US    23.129.64.174  unique  3847ms   27s
p3  healthy  pool-3  -      127.0.0.1:45803  LU    107.189.8.181  unique  2193ms   27s
$ curl --socks5-hostname 127.0.0.1:45801 https://check.torproject.org/api/ip
{"IsTor":true,"IP":"171.25.193.132"}
$ curl -x http://127.0.0.1:45803 https://check.torproject.org/api/ip
{"IsTor":true,"IP":"107.189.8.181"}
$ cirquora rotate pool-1
ok    pool-1: 192.42.116.19 -> 45.66.35.42 (unique, 1 attempt(s))
$ cirquora daemon stop
daemon stopped
```

Observe a primeira linha do `curl`: o IP de saída (`171.25.193.132`) difere do `192.42.116.19` da sonda para o mesmo endpoint, como discutido acima; o endpoint HTTP CONNECT (`pool-3`) coincidiu com a sonda. Logo após o `start`, `list` mostra os endpoints como `ready` ainda sem saída; eles passam a `healthy` após a primeira sonda de saída. A coluna de latência é o tempo de ida e volta da sonda de saída pelo Tor, não um teste de velocidade.

Modo de sistema inteiro, uma execução em 2026-12-04 com o **engine Arti real na rede pública do Tor**, mas o helper era o **mock** (nenhuma mudança de firewall, rota ou DNS nesta máquina) e o dispositivo TUN estava em memória ([docs/system-mode.md](system-mode.md#status-o-que-está-verificado-e-o-que-não-está)). Mostra lanes e saídas, não uma máquina protegida:

```console
$ cirquora system status
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
Exit countries: AT, DE, FR, NL, SE, UA, US
Latency:      3046 ms (median of live lanes)
Blocked UDP:  0 packet(s) (Tor cannot carry UDP)
$ cirquora system lanes
LANE  STATE    EXIT IP          CC  LATENCY  FLOWS  IN     OUT   IP AGE  DUP
0     healthy  192.42.116.143   NL  3276 ms  0      888 B  56 B  15s     -
1     healthy  185.220.101.169  DE  3088 ms  0      0 B    0 B   15s     -
2     healthy  109.70.100.13    AT  2034 ms  0      0 B    0 B   16s     -
...
```

O arquivo de pool usado acima (`pool.json`) é um perfil (as portas são apenas portas livres); a CLI completa está em [cli.md](cli.md):

```json
{"schema_version":1,"proxies":[
 {"id":"p1","name":"pool-1","listen_ip":"127.0.0.1","listen_port":45801,"protocol":"socks5"},
 {"id":"p2","name":"pool-2","listen_ip":"127.0.0.1","listen_port":45802,"protocol":"socks5"},
 {"id":"p3","name":"pool-3","listen_ip":"127.0.0.1","listen_port":45803,"protocol":"http_connect"}]}
```

## Arti vs C Tor

Os dois backends ficam atrás do mesmo contrato `TorEngine` e ambos são usados pelo mesmo manager. Escolha um em **Settings -> Tor Engine** ou com `cirquora config set engine arti|c_tor`.

| | **Arti** (padrão) | **C Tor** |
|---|---|---|
| Implementação | Biblioteca Rust, no mesmo processo | O binário oficial `tor`, iniciado e controlado pela sua porta de controle (um processo para todo o engine) |
| Instalação | Nada extra (exige Rust 1.94+ para compilar) | É preciso instalar o `tor` >= 0.4.7 (no PATH, ou `CIRQUORA_TOR_BIN`); verificado em execução real apenas com a 0.4.9.17 |
| Países de saída por endpoint | Um país por fluxo (stream); vários países permitidos são emulados escolhendo um; listas de exclusão são emuladas | Listas nativas de permissão e exclusão; o modo estrito é verificado contra o país de saída real, com as violações encerradas |
| Nova identidade por endpoint | Novo token de isolamento | Nova identidade SOCKS e um circuito construído pelo controlador |
| Custo de inicialização com muitos endpoints | Menor | A construção de circuito para cada nova identidade é serializada por engine |
| Bridges, transportes plugáveis, serviços onion | Não habilitados nesta compilação | Possível no Tor, **não integrado** ao Cirquora |
| Maturidade | O Arti é 0.x e sua API muda todo mês | Tor maduro, mas a integração de controle é nova aqui |
| Verificado | Execuções reais no macOS (pool de 20, DE estrito, rotação) | Uma execução real no macOS (52 países de saída, DE estrito, rotação) mais testes offline |

Detalhes e limites: [docs/arti-backend-notes.md](../../arti-backend-notes.md) e [docs/ctor-backend-notes.md](../../ctor-backend-notes.md).

## Números medidos

O que foi medido e como:

- **Overhead do próprio Cirquora** (backend mock, servidor de eco local, Apple M3 Max, 5 execuções por tamanho): 1000 endpoints iniciam em cerca de 27 ms, ficam ociosos com cerca de 48 MiB de RSS e 1015 descritores de arquivo, sem vazamento de descritores ou tarefas após o encerramento. Esses números **não dizem nada** sobre a velocidade do Tor. Método, tabela e ressalvas: [docs/performance.md](../../performance.md).
- **Tor real, Arti, pool de 20** (uma execução, macOS): 20 de 20 endpoints tinham IPs de saída distintos após 73 s (19 após 14 s); "New IP" em um endpoint levou 1,9 s; a rotação automática a 30 s mudou o IP a cada ciclo; 10 endpoints com `DE` estrito convergiram para 10 IPs únicos após 65 s. 10 endpoints sustentaram 240 s de tráfego keep-alive com 0 resets. Fonte e ressalvas: [docs/arti-backend-notes.md](../../arti-backend-notes.md).
- **Rampa de capacidade e mini-soak, Arti real** (uma máquina, 12 a 15 minutos, **não** um resultado de 24 h): 10 e 25 endpoints todos saudáveis com saídas distintas em 12 a 18 s; com 50 endpoints, um endpoint falhou por timeout de saída e o pool precisou de cerca de 10 minutos para chegar a 49 de 50 saídas distintas; cerca de 96 a 100 % das requisições leves tiveram sucesso. Uma execução de 24 horas não foi feita. Constatações e ressalvas: [docs/soak-results.md](../../soak-results.md).
- **Saídas duplicadas esperadas** sem imposição (modelo a partir de um consenso real): cerca de 52 % de chance de pelo menos uma duplicata em um pool de 25, 94 % em 50. Tabela, tetos por país e verificações reais: [docs/uniqueness.md](../../uniqueness.md).
- Os números de uma execução na rede pública variam com o consenso. Não são garantias.

## Modelo de segurança

- **Somente local por padrão.** Os listeners fazem bind em `127.0.0.1`. Um bind fora do loopback exige adesão explícita por endpoint **e** nome de usuário e senha.
- **Falha fechada.** Se o Tor não estiver pronto ou uma política estrita de país não puder ser cumprida, as conexões falham; não há fallback para conexão direta. Os nomes de host são resolvidos no relay de saída, nunca localmente.
- **O modo de sistema inteiro** adiciona um helper privilegiado (`cirquora-netd`) que é o único processo autorizado a alterar firewall, rotas, TUN e DNS; é acessado por um socket local acessível só ao proprietário, valida cada plano e rejeita pedidos que quebrariam a ordem "bloquear primeiro, depois tunelar". O kill switch vive no kernel e sobrevive a falhas do app, do daemon e do helper. Limites honestos e um catálogo de vazamentos: [system-mode-threat-model.md](../../system-mode-threat-model.md).
- **O controle local** é um socket Unix com permissões somente do proprietário (no Windows, um named pipe com ACL restrita, compilado mas nunca executado no Windows). A API HTTP opcional fica atrás da feature `http-api` do cargo (fora das compilações padrão), vem desativada em tempo de execução, apenas em loopback e protegida por token bearer; veja [docs/api.md](../../api.md).
- **Segredos** (senhas dos listeners) ficam no chaveiro do sistema operacional, ou em variáveis de ambiente `CIRQUORA_SECRET_<REF>` em hosts headless; exportações, logs e diagnósticos não contêm nenhum. **Sem telemetria.** As únicas requisições que o Cirquora faz por conta própria são o download do banco GeoIP (pelo Tor por padrão) e, no app desktop, a verificação de atualização, que está inerte (nenhuma requisição é feita) até que uma chave de assinatura seja configurada ([docs/updater.md](../../updater.md)). A interface desktop roda sob uma Content Security Policy estrita ([docs/csp.md](../../csp.md)). As estatísticas ficam no seu computador e nunca registram destinos nem clientes ([docs/statistics.md](statistics.md)).
- Os workflows de CI executam `cargo deny`, `cargo audit` e `npm audit` (noturno), mas **nenhum dos workflows foi executado no GitHub ainda** ([docs/ci.md](../../ci.md)).vulnerabilidades devem ser enviadas conforme [SECURITY.md](../../../SECURITY.md).

**O que o Cirquora não faz:**

- No **modo de pool de proxies**, ele não é uma VPN: somente o software que você aponta para um endpoint é roteado pelo Tor, todo o resto usa a sua conexão normal, e não há kill switch. O **modo de sistema inteiro** muda isso, mas é experimental, verificado apenas em um laboratório de contêineres Linux e em uma máquina virtual Debian 12, e **não é o Tor Browser**: UDP (QUIC, VoIP) não funciona, IPv6 é bloqueado, os aplicativos mantêm suas impressões digitais (fingerprints) e as contas identificam você seja qual for o IP. Veja seus [limites](system-mode.md#limites-o-que-não-protege).
- Não é o Tor Browser e não oferece resistência a fingerprinting de navegador.
- Não garante IPs de saída únicos nem estáveis.
- Não protege o tráfego não criptografado contra o relay de saída que o transporta, e não esconde do seu provedor de internet que você usa o Tor (não há bridges nem transportes plugáveis no Cirquora). Não autentica a sonda de IP de saída (veja acima).
- No modo de pool de proxies, não impede vazamentos de aplicativos que ignoram a configuração de proxy; o modo de sistema inteiro com a proteção ativada é a resposta a isso, dentro dos limites acima.

Leia [security.md](security.md) para o modelo completo.

## Uso responsável

O Tor é um recurso público compartilhado, mantido por voluntários. Use o Cirquora de acordo com as [diretrizes do Tor Project](https://community.torproject.org/): não abuse de serviços de terceiros, não sobrecarregue sites, não colete nem varra endereços IP e respeite os termos dos serviços aos quais você se conecta. Um pool com muitos circuitos multiplica a sua carga sobre a rede; mantenha-o tão pequeno quanto o seu trabalho exigir. O Cirquora não é uma ferramenta para contornar restrições que um serviço impôs a você, e você é responsável pelo que fizer com ele.

## Status e verificação

"Verificado" significa que foi executado, aqui, e a página vinculada na linha explica como. Todo o resto é código que compila e é coberto por testes, ou é apenas raciocinado. Nada foi publicado, assinado nem executado em CI ainda.

**Por plataforma**

| Plataforma | Pool de proxies, daemon, CLI | App desktop | Modo de sistema inteiro |
|---|---|---|---|
| macOS (Apple Silicon) | **Verificado** (Tor real, ambos os engines) | DMG compilado, iniciado, encerramento limpo; assinatura ad hoc ([macos-verification.md](../../macos-verification.md)) | Backend compilado, apenas dry-run e testes unitários; helper nunca instalado nem executado em um sistema real. **Não verificado** ([system-mode-macos.md](../../system-mode-macos.md)) |
| Linux arm64 / x86_64 | Daemon e CLI executados em contêineres Debian 12 com Arti real (x86_64 sob emulação); unit do systemd verificada com `systemd-analyze`, nunca executada em um host real ([linux-verification.md](../../linux-verification.md)) | deb, rpm, AppImage compilados; o binário iniciou sob Xvfb; **nenhuma sessão de desktop real** | **Laboratório e uma VM real**: kill switch nftables, TUN, rotas e DNS verificados em contêineres Docker com um oráculo de captura de pacotes (veja [system-mode-linux.md](../../system-mode-linux.md)), e a cadeia instalada completa (helper, gateway, engine, 12 lanes, Tor real, encerramentos forçados, reinicialização, desinstalação) em uma VM Debian 12 arm64 por cerca de uma hora; sem teste de longa duração, suspensão/retomada, NetworkManager nem placa de rede física |
| Windows | Compilação cruzada e lint apenas, **nunca executado** ([windows-build-notes.md](../../windows-build-notes.md)) | Nunca compilado aqui | Backend WFP e Wintun compilado, apenas testes com fixtures e dry-run. **Não verificado** ([system-mode-windows.md](../../system-mode-windows.md)) |

**Por recurso**

| Recurso | Status |
|---|---|
| Núcleo, abstração de engine, listeners de proxy, saúde, métricas, armazenamento | Implementado e testado |
| Backend Arti | Verificado em execução real no macOS e em contêineres Linux |
| Backend C Tor | Verificado em execução real no macOS com o Tor 0.4.9.17, uma execução. Com a proteção do modo de sistema inteiro ativada, ele é **recusado** porque sua lista de relays é incompleta ([relay-allowlist.md](../../relay-allowlist.md)); o Arti fornece uma lista exata |
| Pool de saídas únicas, New IP, rotação automática, exportação do pool | Implementado; testes com mock mais execuções reais com o Arti |
| Capacidade e soak, Tor real | 10, 25 e 50 endpoints, um mini-soak de 12 a 15 minutos; **sem execução de 24 h** ([soak-results.md](../../soak-results.md)) |
| Daemon, IPC, CLI, chaveiro, `daemon stop` | Implementado; testado no macOS e em contêineres Linux |
| Banco de dados GeoIP local | Implementado; download pelo Tor, País + ASN verificados em execução real em 2026-12-03 |
| Estatísticas (`cirquora stats`, tela Statistics) | Implementado; testes do daemon e da interface; a interface foi vista apenas com seu backend de desenvolvimento ([statistics.md](statistics.md)) |
| Modo de sistema inteiro: orquestração, lanes, DNS, pilha TCP | Implementado; testado com o helper mock, um TUN em memória e um engine mock; uma execução real com o Arti e o helper mock (8 de 8 lanes, um HTTP 200 pela pilha) |
| Helper privilegiado `cirquora-netd`, `cirquora-restore` | Linux: laboratório de vazamentos e uma VM real. macOS, Windows: **nunca executados** em um sistema real. O empacotamento do helper para release não está feito |
| Interface desktop e shell Tauri | Nove telas (Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings); CSP estrita ([csp.md](../../csp.md)); verificações de acessibilidade no chrome da interface ([accessibility.md](../../accessibility.md)); fluxos cobertos por testes de componentes, não conduzidos em uma janela real em todos os SOs |
| Updater | Código e testes existem; **inativo** até que as chaves de assinatura sejam configuradas e uma primeira versão ([updater.md](../../updater.md)) |
| Script de build (`scripts/build.sh`) | macOS arm64 de ponta a ponta; builds cruzados da CLI e do daemon para outros cinco alvos produzidos a partir do macOS; `build.bat` nunca executado no Windows |
| API HTTP opcional (feature do cargo `http-api`) | Parcial (status, proxies, grupos, GeoIP, estatísticas, status do modo de sistema inteiro); veja [docs/api.md](../../api.md) |
| Imagem Docker | Compilada e iniciada em arm64 e amd64; `--read-only` exige `--tmpfs /tmp`; tráfego real pelo Tor através dela não testado |
| Traduções (8 idiomas) | Podem conter erros; o inglês é a versão de referência; correções são bem-vindas |
| Versões publicadas, instaladores assinados, CI em runner hospedado | Nenhum ainda |

Roadmap: [docs/roadmap.md](../../roadmap.md).

## Documentação

Índice completo: [index.md](index.md).

| Documento | O que contém |
|---|---|
| [Instalação passo a passo](INSTALL.md) | Baixar ou compilar, por sistema operacional, para iniciantes |
| [Primeiros passos](getting-started.md) | Instalação, primeiro pool, primeira requisição |
| [Guia do usuário](user-guide.md) | Todas as telas (Home, Lanes, Statistics, ...), IP único e rotação, perfis geográficos, modo de sistema inteiro, restore |
| [Modo de sistema inteiro](system-mode.md) | Guia, proteção explicada, limites, recuperação; [instalação do helper](../../system-mode-install.md), [modelo de ameaças](../../system-mode-threat-model.md), [arquitetura](../../system-mode-architecture.md) |
| [Estatísticas](statistics.md) | O que é registrado, o que nunca é, como o tráfego é atribuído |
| [Usando o pool com outros softwares](using-with-other-software.md) | curl, navegadores, Python, Node, proxychains, aplicativos Docker |
| [Referência da CLI](cli.md) | Comandos (incluindo `system` e `stats`), flags, códigos de saída |
| [API HTTP](../../api.md) e [OpenAPI](../../openapi.yaml) | API local opcional |
| [Referência de configuração](configuration.md) | Todas as configurações (incluindo `system.*` e `stats.*`), campos de endpoint e de grupo, variáveis de ambiente |
| [Solução de problemas](troubleshooting.md) e [FAQ](faq.md) | Porta em uso, bootstrap, EMFILE, chaveiro, bandeja, helper ausente, rede bloqueada, restore |
| [Arquitetura](architecture.md) | Componentes, terminologia, máquina de saúde |
| [Modelo de segurança](security.md) | Limites, checklist de endurecimento |
| [Guia de desenvolvimento](../../development.md) | Build, testes, benchmarks, scripts de teste reais; [building.md](../../building.md) |
| [Processo de release](../../release-process.md), [Instalação](installing.md) | Tagging, CI, matriz de verificação |
| Evidências: [soak](../../soak-results.md), [unicidade](../../uniqueness.md), [desempenho](../../performance.md), [Arti](../../arti-backend-notes.md), [C Tor](../../ctor-backend-notes.md), [Linux](../../linux-verification.md), [macOS](../../macos-verification.md) | Fatos medidos e limites |
| [Notas de design](../../design-notes.md) | O que escolhemos e por quê |
| [CONTRIBUTING](../../../CONTRIBUTING.md), [SECURITY](../../../SECURITY.md), [CODE_OF_CONDUCT](../../../CODE_OF_CONDUCT.md), [CHANGELOG](../../../CHANGELOG.md) | Políticas do projeto |

## Licença

[MIT](../../../LICENSE). As bibliotecas de terceiros, incluindo o Arti, mantêm suas próprias licenças. Os dados GeoLite são criados pela MaxMind e baixados em tempo de execução sob os termos da MaxMind (veja a [design-notes.md](../../design-notes.md#geoip-database)).

## Autor

Maxim Belyakov · Telegram [@Namnes](https://t.me/Namnes) · E-mail: darkzeit00@gmail.com

Atribuições de terceiros: dados GeoLite da MaxMind, bandeiras do flag-icons (MIT). Veja [THIRD_PARTY_NOTICES.md](../../../apps/desktop/ui/THIRD_PARTY_NOTICES.md).
