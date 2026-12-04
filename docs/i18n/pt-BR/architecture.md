> Traduzido do original em inglês; em caso de divergência, prevalece a versão em inglês.

# Arquitetura

Status: pré-alfa. O pool de proxies é verificado no macOS (e, sem interface, em contêineres Linux); o modo de sistema inteiro é experimental e verificado apenas em um laboratório de contêineres Linux ([system-mode.md](system-mode.md#status-o-que-está-verificado-e-o-que-não-está)). Implementados e testados: núcleo, abstração de engine, backend Arti (verificado em execução real), backend C Tor (verificado em execução real uma vez com o Tor 0.4.9.17), listeners de proxy, saúde e métricas, armazenamento SQLite, o manager e o daemon, IPC (socket Unix; pipe do Windows não testado), a CLI, o pool de saídas únicas com rotação, a API HTTP opcional (recurso cargo `http-api`, parcial), o resolvedor de segredos do chaveiro do SO e a interface desktop e o shell Tauri (incluindo um updater assinado, inativo até que as chaves de assinatura sejam configuradas), estatísticas de uso e o modo de sistema inteiro (lanes, TUN com uma pilha TCP em espaço de usuário, DNS pelo Tor, o helper privilegiado e o kill switch). Veja o [roadmap.md](../../roadmap.md), as notas dos backends ([Arti](../../arti-backend-notes.md), [C Tor](../../ctor-backend-notes.md)) e as [notas de design](../../design-notes.md).

## Conteúdo

- [Componentes](#componentes)
- [Terminologia](#terminologia)
- [Fluxo de dados](#fluxo-de-dados)
- [Modo de sistema inteiro](#modo-de-sistema-inteiro)
- [Estatísticas](#estatísticas)
- [Máquina de estados de saúde](#máquina-de-estados-de-saúde)
- [Modelos de processo](#modelos-de-processo)
- [Modelo de ameaças e limites de segurança](#modelo-de-ameaças-e-limites-de-segurança)

## Componentes

<p align="center">
  <img src="../../assets/components.svg" alt="Componentes do Cirquora: os clientes acessam o daemon por IPC ou o app desktop embute o Manager; o Manager controla os listeners de proxy, o monitor de saúde e as métricas, com armazenamento SQLite, um banco GeoIP local e o cirquora-core; os listeners chamam a trait TorEngine (Arti, C Tor ou um mock apenas para testes) rumo à rede Tor" width="100%">
</p>

Os limites dos crates e as fusões (por exemplo, o pool dentro do manager, os dados geográficos vindos do engine) estão na [design-notes.md](../../design-notes.md#workspace-layout).

### Crates

| Crate | Função |
|---|---|
| `cirquora-core` | Modelos de domínio, configurações, validação, códigos de erro, enums de estado de saúde e de engine |
| `cirquora-engine` | O trait `TorEngine`, opções de fluxo de isolamento e de política geográfica, engine mock (somente desenvolvimento) |
| `cirquora-engine-arti` | Backend Arti |
| `cirquora-engine-ctor` | Backend C Tor (um processo filho `tor`, attacher da porta de controle) |
| `cirquora-proxy` | Listeners SOCKS5 e HTTP CONNECT, relay, limites de conexões |
| `cirquora-health` | Máquina de estados de saúde por endpoint e supervisor |
| `cirquora-metrics` | Métricas agregadas e lotes de status com taxa limitada |
| `cirquora-storage` | Armazenamento SQLite, migrações, importação e exportação de perfis |
| `cirquora-geo` | GeoIP local: leitor GeoLite2 (`maxminddb`) com troca a quente, atualizador atômico com validação, serviço de atualização autônomo ([design-notes.md](../../design-notes.md#geoip-database)) |
| `cirquora-ipc` | Protocolo versionado em JSON delimitado por quebras de linha, transporte por socket Unix / named pipe, cliente e servidor |
| `cirquora-lanes` | Modo de sistema inteiro: o pool de 8 a 22 lanes (identidades Tor persistentes com sondas, substituição com backoff, sinalizadores de saída duplicada) e o despachante (sticky ou round robin) |
| `cirquora-tunstack` | Modo de sistema inteiro: pilha TCP/IP em espaço de usuário sobre um dispositivo TUN; cada fluxo TCP vai para um tratador de fluxo (lane mais engine), o DNS na porta 53 para um tratador de DNS, e todo o resto é política (UDP e IPv6 bloqueados) |
| `cirquora-dns` | Modo de sistema inteiro: responde a mensagens DNS brutas resolvendo pelo engine Tor (`TorEngine::resolve`), nunca pelo resolvedor do sistema; sobre UDP e TCP |
| `cirquora-netd` | O helper privilegiado `cirquora-netd`, o `cirquora-restore` independente, o motor de planos que impõe a ordem, o protocolo de rede, o cliente e os backends de Linux (nftables, roteamento por política), macOS (pf, utun) e Windows (WFP, Wintun) |
| `cirquora-system` | O orquestrador do modo de sistema inteiro (`SystemController`): máquina de estados, ordem de conexão, tratamento de Tor fora do ar, laço da allow-list de relays, reparo de drift, gancho de estatísticas |
| `cirquora-stats` | Registro de estatísticas em lotes e com preservação de privacidade (agregados por hora e por dia) e consultas de relatório limitadas |
| `cirquora-daemon` | A biblioteca do manager e o binário headless `cirquora-daemon`; API HTTP opcional em loopback (feature `http-api`: token bearer, verificação de `Host`, [api.md](../../api.md)); fábrica de engines (`arti`, `ctor`, `mock` por feature); resolvedor de segredos por chaveiro / variáveis de ambiente; lógica de saída única e rotação; ligação do serviço GeoIP; hospedagem do controlador de sistema e do registrador de estatísticas |
| `cirquora-cli` | O comando `cirquora` |
| `apps/desktop` | Shell Tauri 2 (`src-tauri`: backend embutido ou de daemon em segundo plano, bandeja, fechar para a bandeja, gravador do chaveiro, updater assinado (inativo até existirem as chaves), comandos de instalação do helper, bandeja) e interface React (`ui`: nove telas e uma biblioteca de gráficos SVG) |

### Banco de dados GeoIP

O manager mantém um `GeoDb` (sem locks, com troca a quente) e um `GeoService`. O engine entregue a cada consumidor é encapsulado de modo que cada saída sondada seja enriquecida localmente com país (somente quando o engine não informou nenhum), cidade e ASN. O serviço baixa e atualiza os arquivos GeoLite2 pelo cliente Tor (chave de isolamento `sys:geoip`) ou, como adesão explícita, diretamente; veja a [design-notes.md](../../design-notes.md#geoip-database) para a verificação de versão, a validação, a substituição atômica e as notas de licença.

## Terminologia

Estes termos não são intercambiáveis no código, na interface nem na documentação.

| Termo | Significado no Cirquora | Pertence a |
|---|---|---|
| **Endpoint de proxy** (proxy endpoint) | Um listener local (`ProxyConfig`: IP, porta, protocolo) que aceita clientes SOCKS5 ou HTTP CONNECT. Um "endpoint lógico". | `cirquora-proxy` / manager |
| **Cliente Tor** (Tor client) | Uma instância do engine (`TorEngine`): faz o bootstrap, mantém o estado de diretório/guards, constrói circuitos. Compartilhado por todos os endpoints. | backend do engine |
| **Circuito** (circuit) | Um caminho por relays do Tor construído pelo cliente. Interno ao engine; não exposto por endpoint. | backend do engine |
| **Fluxo** (stream) | Uma conexão TCP com proxy transportada por um circuito. Aberta via `TorEngine::connect`. | backend do engine |
| **Chave de isolamento** (isolation key) | Valor por endpoint; fluxos com chaves diferentes não devem compartilhar um circuito. | manager / engine |
| **Relay de saída** (exit relay) | O último relay de um circuito, que se conecta ao destino. | rede Tor |
| **IP de saída** (exit IP) | O endereço que o destino enxerga. Uma observação de `probe_exit`; o Tor nunca promete que seja único ou estável. O Cirquora impõe a unicidade dentro do pool em melhor esforço (veja abaixo), não a presume. | `ExitInfo` |

1000 endpoints lógicos não são 1000 circuitos independentes nem 1000 IPs únicos.

### Saídas únicas e rotação (melhor esforço)

O Tor escolhe saídas ponderadas pela largura de banda e não evita dar a duas chaves de isolamento a mesma saída; por isso as colisões crescem com o tamanho do pool (efeito do aniversário) e com uma política geográfica restritiva. O manager mantém, então, um registro limitado `IP de saída -> endpoints` dos endpoints *em serviço*, preenchido apenas a partir de sondas medidas (a sonda usa a mesma chave de isolamento do tráfego do endpoint). Quando um endpoint com `unique_exit` fica pronto, muda de saída ou é o mais novo de dois endpoints que compartilham uma saída, o manager chama `TorEngine::rotate_isolation(key)` (um novo token de isolamento somente para esse endpoint; os outros endpoints mantêm seus circuitos), sonda novamente e repete até 8 vezes, com um pequeno atraso com jitter, sob um limite global de concorrência (4). Se não conseguir convergir, o endpoint é mantido `Degraded` com um `last_error` claro; `exit_unique` em `ProxyStatus` é sempre o estado medido. Endpoints sticky nunca cedem e nunca são rotacionados automaticamente; um temporizador rotaciona os endpoints com `rotation.interval_secs` (mínimo de 30 s).

## Fluxo de dados

<p align="center">
  <img src="../../assets/data-flow.svg" alt="Fluxo de dados em sete passos: aplicação, listener de proxy, TorEngine connect, circuito e fluxo Tor com bytes copiados nos dois sentidos, depois atualizações de saúde, métricas e armazenamento; sem conexão direta de reserva" width="100%">
</p>

1. Um aplicativo se conecta a `127.0.0.1:<port>` e fala SOCKS5 ou HTTP CONNECT.
2. O listener de proxy verifica os limites (limites de conexões por endpoint e global) e, em seguida, analisa a requisição. Os nomes de domínio permanecem sem resolver.
3. Ele chama `engine.connect(target, StreamOptions { isolation, geo })`. O engine seleciona ou constrói um circuito consistente com a chave de isolamento e a política geográfica, ou falha.
4. Em caso de sucesso, os bytes são copiados nos dois sentidos; os contadores de bytes e conexões alimentam o agregador de métricas. Em caso de falha, o cliente recebe um erro apropriado ao protocolo. Não há fallback para conexão direta.
5. As contagens passivas de erros e as sondas ativas de baixa taxa (`probe_exit`) alimentam a máquina de estados de saúde, que atualiza o estado do endpoint.
6. O agregador de métricas publica snapshots com taxa limitada; a interface/CLI/API recebem apenas agregados e mudanças de estado, nunca eventos por conexão.
7. O armazenamento recebe as mudanças de configuração, as entradas limitadas do log de atividade e as estatísticas agregadas.

## Modo de sistema inteiro

Um segundo front end para o mesmo `TorEngine`. Em vez de um listener local por endpoint, o tráfego do sistema operacional entra em um dispositivo TUN; a pilha em `cirquora-tunstack` termina cada fluxo TCP e o entrega a uma lane; o DNS é respondido pelo Tor por `cirquora-dns`; UDP e IPv6 são bloqueados. O daemon roda sem direitos de administrador: o único processo privilegiado é o helper `cirquora-netd`, que instala primeiro o kill switch, depois o dispositivo TUN, as rotas e o resolvedor, e entrega o descritor do TUN ao daemon por um socket local. A ordem "bloquear primeiro, depois tunelar" é imposta pelo motor de planos do helper, não por convenção.

<p align="center">
  <img src="../../assets/system-mode-path.svg" alt="Caminho do modo de sistema inteiro: aplicativos, dispositivo TUN, pilha TCP em espaço de usuário, lanes, TorEngine compartilhado, rede Tor; o helper privilegiado cirquora-netd cria o dispositivo TUN e o kill switch do firewall; o cirquora-restore remove tudo sem o daemon" width="100%">
</p>

Detalhes: [system-mode-architecture.md](../../system-mode-architecture.md) (máquina de estados, ordem de conexão, laço da allow-list de relays, reparo de drift, invariantes), [system-mode-sequence.svg](../../assets/system-mode-sequence.svg) e [system-mode-states.svg](../../assets/system-mode-states.svg), a decisão [design-notes.md](../../design-notes.md#whole-system-mode) e o catálogo de vazamentos [system-mode-threat-model.md](../../system-mode-threat-model.md). O pool de proxies e o modo de sistema inteiro podem ser selecionados na **Home**; são modos separados (`system.mode`) sobre um único engine. Verificação: apenas o laboratório de contêineres Linux; os backends de macOS e Windows nunca foram executados em um sistema real.

## Estatísticas

O daemon mantém um único registrador (`Manager::stats_recorder()`); as fontes são os ids dos endpoints e, no modo de sistema inteiro, `lane:N`. Os eventos (saída vista, mudança de identidade, resultado de sonda, contadores de tráfego) são agrupados em agregados por hora e por dia no SQLite sem tocar o caminho do tráfego, com um período de retenção e limites rígidos de linhas. Destinos e endereços de clientes não têm coluna nem API. Os relatórios são consultas limitadas (`stats_report`, `stats_overview`, `stats_exit_ips`) usadas pela tela Statistics, por `cirquora stats` e por duas rotas HTTP somente leitura. Veja [statistics.md](statistics.md).

## Máquina de estados de saúde

Nove estados (`HealthState` em `cirquora-core`). A implementação está em `cirquora-health` (`machine.rs`); o diagrama mostra as transições implementadas ali, não um esboço de projeto anterior: `Recovering` volta a `Starting` no temporizador de recuperação (ou a `Failed` quando as tentativas se esgotam), `Failed` só sai por um `start` manual, uma falha do engine move os endpoints para `Recovering`, um erro fatal para `Failed`, e `stop` é aceito de qualquer estado em execução.

<p align="center">
  <img src="../../assets/health-states.svg" alt="Máquina de estados de saúde do endpoint com nove estados: Stopped, Starting, Bootstrapping, Ready, Healthy, Degraded, Recovering, Failed, Stopping, e as transições entre eles" width="100%">
</p>

Propriedades exigidas pela especificação: tentativas limitadas, backoff exponencial com jitter, um circuit breaker que impede loops de reinicialização, um teto de sondas simultâneas e isolamento (um endpoint com falha não deve afetar os outros). `is_serving()` abrange Ready, Healthy e Degraded; `is_problem()` abrange Degraded, Recovering e Failed.

Observação: o estado do engine (`EngineState`: stopped, bootstrapping, ready, failed, stopping) é separado do `HealthState` por endpoint.

## Modelos de processo

| Modo | Onde o manager é executado | Quando a GUI fecha |
|---|---|---|
| Desktop | Embutido no processo Tauri | Os endpoints param |
| Background | `cirquora-daemon` | Os endpoints continuam em execução |
| Headless / CLI | `cirquora-daemon`, controlado pela CLI | n/d |

Canal de controle: socket de domínio Unix (verificado no macOS) ou named pipe do Windows (implementado, nunca executado no Windows) com permissões somente do proprietário, requisições/respostas em JSON delimitado por quebras de linha ([design-notes.md](../../design-notes.md#ipc-and-daemon-model)). O comando `shutdown` para o daemon de forma graciosa (`cirquora daemon stop` e o "Stop background service" do desktop).

As senhas dos listeners ficam no chaveiro do SO (serviço `dev.cirquora.app`, conta = o `secret_ref` do endpoint). O shell desktop as grava; o manager embutido e o `cirquora-daemon` as leem (daemon: chaveiro e depois variáveis de ambiente `CIRQUORA_SECRET_<REF>`). A configuração do modo de execução entra em vigor na próxima inicialização do aplicativo; ela não é alternada ao vivo.

## Modelo de ameaças e limites de segurança

Ativos: o IP real do usuário (em relação aos destinos), as configurações dos endpoints, as credenciais dos listeners, o canal de controle local.

| Ameaça | Mitigação | Risco residual |
|---|---|---|
| Outras máquinas alcançam um endpoint local | Bind em loopback por padrão; o bind externo exige adesão, autenticação e aviso | Firewall mal configurado quando há adesão |
| Outros usuários locais controlam o daemon | Socket/pipe somente do proprietário | Malware na mesma conta está fora do escopo |
| Página web maliciosa fala com o proxy local ou com a API | API desativada por padrão, loopback, autenticação por token; o proxy exige handshake explícito de protocolo; sem permissão CORS | Ataques baseados em navegador contra serviços em loopback são uma classe conhecida; veja [security.md](security.md) |
| Entrada malformada de configuração/IPC (injeção, path traversal) | Validação tipada em todas as fronteiras | Bugs; cobertos por testes de regressão de segurança (planejados) |
| Vazamento de segredos | Chaveiro, logs com dados ocultados, sem segredos nas exportações | A disponibilidade do chaveiro varia conforme a plataforma |
| Conexão direta silenciosa | Contrato de `TorEngine::connect`: falha fechada | Aplicativos que contornam o proxy não são gerenciados pelo Cirquora |
| Esgotamento de recursos | Limites de endpoints, conexões, inicializações/sondas paralelas; filas limitadas | Capacidade real não medida |
| Dependências vulneráveis | cargo-deny, cargo-audit, npm audit na CI | Zero-days |

Fora do escopo no modo de pool de proxies (veja a [design-notes.md](../../design-notes.md#security-boundaries); o modo de sistema inteiro supera em parte os itens 1, 2 e 7 para si mesmo, veja a [design-notes.md](../../design-notes.md#whole-system-mode) e seu [modelo de ameaças](../../system-mode-threat-model.md)): proteção contra vazamentos em todo o sistema, aplicativos que ignoram o proxy, fingerprinting de aplicativos, UDP, saídas únicas garantidas (a unicidade é imposta apenas em melhor esforço), proteção contra a observação, pelo relay de saída, de tráfego não criptografado.
