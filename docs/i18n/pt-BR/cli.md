> Traduzido do original em inglês; em caso de divergência, prevalece a versão em inglês.

# Referência da CLI

Binário: `cirquora` (`crates/cirquora-cli`). Status: implementada e coberta por testes de integração contra a biblioteca e o binário do daemon no Unix (a suíte de testes é restrita ao Unix; verificada no macOS). Cada comando abaixo também foi executado manualmente contra um daemon real compilado com o engine mock (IPs de saída falsos); o exemplo de `rotate` mais adiante é do Tor real. O transporte por named pipe do Windows não foi testado. As flags e a saída ainda podem mudar antes da primeira versão.

A CLI é um cliente fino do daemon por IPC local ([design-notes.md](../../design-notes.md#ipc-and-daemon-model)); o aplicativo desktop usa os mesmos comandos. Ela **não** inicia um daemon: execute o `cirquora-daemon` primeiro (o código de saída 3 significa que nenhum está acessível).

## Conteúdo

- [Flags globais](#flags-globais) e [códigos de saída](#códigos-de-saída)
- [Comandos](#comandos): status, list, start, stop, rotate, inspect, config, groups, logs, geoip, stats, system, daemon stop, version
- [Exemplos](#exemplos)
- [Comportamento de segurança](#comportamento-de-segurança)

Criar ou excluir endpoints individuais não é um comando da CLI: crie endpoints na interface desktop (um a um, ou N de uma vez com **New group of proxies...**) ou com `cirquora config import` (veja a [configuração](configuration.md#perfis) e [criando um pool](user-guide.md#criando-um-pool)).

## Flags globais

| Flag | Significado |
|---|---|
| `--json` | Saída legível por máquina em stdout (um documento JSON por comando). Quando definida, os erros vão para stderr como JSON. |
| `--socket <path>` | Substitui o caminho do socket/pipe do daemon. Padrão: local de runtime por usuário. Também lido da variável de ambiente `CIRQUORA_SOCKET`. |
| `--timeout <secs>` | Timeout da requisição (padrão 10; 240 para `start`, 120 para `rotate`; `geoip update` e `daemon stop` têm seus próprios padrões mais longos, veja abaixo). |
| `--no-color` | Desativa a cor ANSI. Também respeita `NO_COLOR`. |
| `-q, --quiet` | Suprime a saída não essencial. |
| `-v, --verbose` | Aumenta a verbosidade do log no lado do cliente (repetível). |

## Códigos de saída

| Código | Significado |
|---|---|
| 0 | Sucesso |
| 1 | Falha genérica |
| 2 | Erro de uso (argumentos inválidos) |
| 3 | Daemon não está em execução / não é possível conectar |
| 4 | Não encontrado (proxy, grupo) |
| 5 | Configuração inválida |
| 6 | Conflito de porta |
| 7 | Limite excedido |
| 8 | Nenhuma saída disponível para a política geográfica |
| 9 | Timeout |
| 10 | Operação concluída parcialmente (comandos em lote; detalhes na saída) |
| 11 | `helper_missing`: o helper de rede privilegiado não está instalado ou não está acessível (modo de sistema inteiro; nada foi alterado) |
| 12 | `protection_unavailable`: o helper não consegue instalar nem verificar o kill switch nesta máquina |
| 13 | `wrong_state`: o comando não se aplica ao estado atual (connect já conectado, refresh desconectado, ...) |
| 14 | `unsupported`: o modo de sistema inteiro não está compilado neste daemon |

Os códigos 4 a 9 correspondem aos valores de `CirquoraError::code()` (`not_found`, `invalid_config`, `port_in_use`, `limit_exceeded`, `no_exit_for_policy`, `timeout`).

## Comandos

### `cirquora status`
Mostra o estado do daemon e do engine: tipo de engine, estado do engine (porcentagem de bootstrap), contagem de endpoints por estado de saúde, conexões ativas, vazão agregada.
Código 0 se o daemon responder (mesmo que o engine tenha falhado); 3 caso contrário. A visão em texto chama o engine C Tor de `c-tor`; JSON e configurações usam `c_tor`. `--json` retorna um objeto com `daemon_version`, `engine` (`kind`, `state` como um objeto como `{"state":"ready"}`), `endpoints` (contagens por estado de saúde mais `total`), `connections`, `traffic`.

### `cirquora list`
Lista os endpoints de proxy.
Flags: `--group <name|id>`, `--state <state>` (um dos nove estados de saúde; um valor desconhecido termina com código 2), `--country <cc>`, `--sort <field>` (`id`, `name` (padrão), `status`, `group`, `port`, `country`, `latency`, `uptime`), `--no-header`.
Colunas: id, status, nome, grupo, endpoint local, país de saída, IP de saída, UNIQUE, latência, uptime. Valores desconhecidos são impressos como `-`, nunca como um valor de preenchimento. Um endpoint parado continua mostrando a última saída observada até ser sondado novamente, com UNIQUE `-`.
`UNIQUE` é **medido**: `unique` quando nenhum outro endpoint em serviço tem atualmente o mesmo IP de saída, `DUP` (vermelho em um terminal) quando pelo menos um tem, `-` quando desconhecido. Uma nota em stderr conta as duplicatas. A saída `--json` traz `status.exit_unique` e `status.ip_changed_at` por endpoint.

### `cirquora start <target...>`
Inicia endpoints por id, prefixo único de id ou nome, ou `--group <g>` ou `--all`; sem nenhum deles, o comando termina com código 2. Se o engine estiver parado, ele é iniciado primeiro (é assim que um daemon headless começa a funcionar). Aguarda até que o endpoint saia de Starting/Bootstrapping, a menos que `--no-wait`. A saída é uma linha por endpoint (`ok    pool-1 (127.0.0.1:10801) -> ready`). Código 10 se alguns falharam.

### `cirquora stop <target...>`
Para endpoints (mesmos seletores). Gracioso por padrão; `--force` fecha as conexões ativas imediatamente (o esvaziamento é limitado pelo daemon em qualquer caso). `--all` pede confirmação; sem um terminal, exige `-y/--yes` ou termina com código 2.

### `cirquora rotate <target...>`
Nova identidade: obtém um novo IP de saída para os endpoints indicados (ids, nomes, `--group <g>` ou `--all`), enquanto todos os outros endpoints mantêm seus circuitos. Cada endpoint recebe uma nova identidade de isolamento e sua saída é sondada novamente; se o endpoint tiver `unique_exit` (o padrão) e outro endpoint em serviço compartilhar o novo IP, ele é rotacionado de novo, em até 8 tentativas. O novo IP também é forçado a ser diferente do antigo (melhor esforço). As conexões existentes mantêm o circuito antigo; as novas conexões usam o novo.
Com `--all` / `--group`, apenas os endpoints em serviço são rotacionados; nomear um endpoint parado é um erro. Flag: `--no-wait` (a rotação continua no daemon; os resultados são informados como `pending`).
Saída: `ok    <name>: <old ip> -> <new ip> (unique|DUP, N attempt(s))` por endpoint (`..    <name>: rotating in the background` com `--no-wait`, `FAIL  <name>: <error>` em caso de falha); `--json` imprime `{"results":[{"id","name","ok","old_ip","new_ip","attempts","unique","pending","error"}]}`. Código 10 se alguns endpoints falharam; um único endpoint com falha termina com código 1 e seu erro, por exemplo `could not obtain a unique exit IP (pool larger than available exits for policy?)`.
A unicidade é imposta pelo Cirquora em melhor esforço; o Tor não garante saídas distintas (veja [arti-backend-notes.md](../../arti-backend-notes.md)).

### `cirquora inspect <target>`
Mostra um endpoint em detalhe: configuração (resolvida com herança de grupo), estado, último erro, hora da última verificação, conexões, tráfego, informações de saída observadas (marcadas como observação), se essa saída é única no pool, quando o IP mudou pela última vez, a política de rotação efetiva, eventos recentes.
Flag: `--events <n>` (padrão 10).

### `cirquora config`
Subcomandos:
- `config get [key]` / `config set <key> <value>`: configurações do aplicativo. As chaves são os nomes das [configurações](configuration.md#configurações-do-aplicativo), aninhadas com ponto (`limits.max_endpoints`). O valor é interpretado como JSON quando possível; caso contrário, é tomado como string; os valores de engine são `arti`, `c_tor`, `mock`. Alterações que afetam o engine e os listeners entram em vigor após a reinicialização do engine ou do daemon.
- `config export [--format json|toml] [-o file]`: exportação versionada de perfil (sem segredos).
- `config import <file> [--dry-run] [--replace]`: valida e, a menos que `--dry-run`, aplica; migra `schema_version`s mais antigas. Mescla por padrão (entradas com um id existente são informadas como conflitos, nada é alterado e o código de saída é 5); `--replace` substitui todos os endpoints, grupos e perfis geográficos. As configurações relevantes para a segurança dentro de um arquivo importado não são aplicadas e são listadas em stderr; são impressos avisos para endpoints fora do loopback ou com início automático.
- `config path`: imprime os diretórios de dados e de configuração e o caminho do socket que a CLI usaria.
- `config validate <file>`.
Uma entrada inválida termina com código 5 e imprime os erros de validação.

### `cirquora groups`
- `groups list` (id, nome, endpoints, em serviço)
- `groups show <group>`
- `groups create <name>` / `groups delete <group> [--yes]` (excluir mantém os endpoints, sem grupo; sem um terminal, `--yes` é obrigatório)
- `groups start <group>` / `groups stop <group>` (`nothing to start` / `nothing to stop` quando o grupo não tem endpoints correspondentes)

### `cirquora logs`
Mostra o log de atividade limitado.
Flags: `--level <error|warn|info|debug>`, `--component <name>`, `--since <duration|timestamp>`, `-n, --lines <n>` (padrão 50), `-f, --follow`, `--grep <text>` (sem distinção de maiúsculas). `--since` aceita `30s`, `10m`, `2h`, `1d`, segundos unix ou um timestamp UTC RFC 3339.
Os logs nunca contêm tráfego do usuário, destinos ou segredos; `--follow` roda até ser interrompido.

### `cirquora geoip`
Banco de dados GeoIP local (veja a [configuração](configuration.md#banco-de-dados-geoip)).
- `geoip status`: estado (`missing`, `downloading`, `ready`, `updating`, `error`), data de build, última verificação e última atualização, origem (`tor` ou `direct`), edições instaladas, último erro. `--json` imprime o objeto `GeoipStatus`.
- `geoip update [--no-wait]`: verifica agora se há um banco mais novo e aguarda o resultado (limitado por `--timeout`, padrão 600 s); `--no-wait` apenas dispara a verificação. Se a espera for interrompida por `--timeout`, o comando termina com código 1 ("timed out waiting for the GeoIP check") enquanto o daemon continua. O aplicativo faz isso por conta própria; use para forçar uma verificação ou em scripts. O engine mock não tem rede, então nele o estado permanece `missing`.

### `cirquora stats`
Estatísticas de uso locais (somente medidas, nunca destinos nem clientes; veja [estatísticas](statistics.md)).
- `stats [--range day|week|month|year|all] [--json]`: resumo do intervalo (padrão `week`): tráfego de entrada/saída, conexões, IPs de saída distintos vistos e ativos agora, países e redes, mudanças de identidade, sucesso das sondas, taxa de unicidade, sessões e tempo de prontidão do cliente Tor, fatos da rede Tor (ou "no data from the engine"), os 10 principais IPs de saída por tráfego e os países. `--json` imprime o `StatsReport` completo.
- `stats exits [--sort traffic|used|time|last] [--limit N] [--offset N] [--search TEXT] [--json]`: tabela de IPs de saída (IP, país, rede, vezes usado, tempo mantido, entrada, saída, visto pela última vez). `--limit` 1-1000 (padrão 20); `--search` corresponde a um prefixo de IP, um código de país, um ASN ou uma organização. `--json` imprime `{"rows": [...], "total": n}`.
- `stats export [--format json|csv] [--out FILE]`: a tabela de IPs de saída como JSON ou CSV em stdout, ou em `FILE` (modo 0600). O daemon recusa exportações acima de 48 MiB (use `stats exits --limit/--offset`).
- `stats reset [--yes]`: exclui todas as estatísticas. Pede confirmação em um terminal; sem um terminal, `--yes` é obrigatório (código 2). A coleta continua se estiver ativada.

Coleta e retenção são configurações: `cirquora config set stats.enabled false`, `cirquora config set stats.retention_days 90` (7-3650); as alterações se aplicam imediatamente.

### `cirquora system`
Modo de sistema inteiro: todo o tráfego TCP deste computador pelo Tor com a proteção contra exposição de IP (kill switch). Guia: [system-mode.md](system-mode.md). Exige o helper privilegiado `cirquora-netd` para tudo, exceto `status`, `lanes` e `restore --dry-run`; sem ele, `connect` termina com código 11 e não altera nada.

- `system connect [--mode whole-system|proxy-pool] [--lanes N] [--no-protection] [--accept-incomplete-relay-list] [--no-wait] [--yes]`: conecta o modo (padrão `whole-system`; o modo escolhido é salvo como `system.mode`, que o botão único do aplicativo desktop e o `auto_connect` reutilizam). `--lanes` deve ser 8-22 (um valor fora da faixa, ou que não seja um número, termina com código 2 antes de qualquer requisição; o daemon valida de novo, código 5). `--no-protection` conecta sem o kill switch: o seu IP real fica exposto se o Tor falhar; exige confirmação (`--yes`, ou código 2 quando não interativo) e fica salvo até `system protection on`. `--lanes` e `--no-protection` são armazenados nas configurações. `--accept-incomplete-relay-list` ENFRAQUECE o kill switch (exige confirmação como `--no-protection`): o engine C Tor não consegue listar todos os relays que vai contatar, então por padrão uma conexão protegida com ele é recusada (`relay_list_incomplete`); a flag aceita uma permissão de firewall de melhor esforço para as conexões do Tor somente nesta conexão (nunca salva). Para `whole-system`, o comando aguarda (até `--timeout`, padrão 180 s) até que o estado seja `connected` ou `degraded` e imprime o progresso em stderr; `--no-wait` retorna assim que as regras e o TUN estão instalados e medidos. Código 0 connected/degraded, 9 ainda conectando no timeout (a rede permanece protegida), 11/12/13 veja a tabela acima, 1 falhou. `--mode proxy-pool` inicia o engine e todos os endpoints configurados (sem envolver o helper).
- `system disconnect [--restore-network]`: bloqueia, desmonta, desarma (ordem inversa). `--restore-network` também executa a restauração de emergência sem estado. Os endpoints de proxy não são tocados (use `stop --all`).
- `system status [--json]`: modo, estado (`connected (12/12 lanes)`, `BLOCKED`, ...), proteção (medida: `on (armed)`, `on (BLOCKING since ...)`, `OFF`, `UNAVAILABLE`), lanes ativas, países de saída, latência mediana, fluxos, tráfego, pacotes UDP bloqueados, último erro. `--json` imprime o objeto `SystemStatus`. Código 0 sempre que o daemon responde.
- `system lanes [--json]`: uma linha por lane (LANE, STATE, EXIT IP, CC, LATENCY, FLOWS, IN, OUT, IP AGE, DUP). Todos os valores são medidos; `-` quando desconhecido; `DUP` marca um IP de saída compartilhado com outra lane ativa. `--json` imprime o array de objetos de lane. Vazio (e uma nota) quando não conectado.
- `system refresh [<lane-id>...]`: nova identidade para as lanes indicadas, todas as lanes quando nenhuma é indicada. Código 13 quando não conectado.
- `system restore [--dry-run] [--platform linux|macos|windows] [--yes]`: restauração de emergência, remove todas as regras, rotas, dispositivos TUN e substituições de DNS; idempotente. Pede confirmação (não interativo sem `--yes`: código 2). **Funciona sem o daemon**: se o daemon não estiver em execução (ou não alcançar o seu helper), o comando executa diretamente o mesmo código do binário `cirquora-restore` e informa isso em stderr (exige direitos de administrador). `--dry-run` nunca contata o daemon e não altera nada; imprime os comandos que seriam executados (`--platform` mostra os de outra plataforma; somente com `--dry-run`).
- `system protection on|off [--yes]`: alterna o kill switch em tempo de execução. `off` sempre exige confirmação (`--yes`, ou código 2 quando não interativo) e é recusado enquanto a rede está bloqueada porque o Tor não está saudável (código 13; use `system restore` se precisar da rede de volta).

### `cirquora daemon stop`
Pede ao daemon que pare de forma graciosa (comando IPC `shutdown`): ele para todos os endpoints e o engine, libera as portas e remove o socket. A CLI espera até que o socket deixe de aceitar conexões (limitado por `--timeout`, padrão de 30 s). Código 3 se nenhum daemon estiver em execução, 9 se o daemon aceitou a requisição, mas ainda está em execução. A autorização é a permissão somente do proprietário do socket, como em todos os outros comandos. `--json` imprime `{"stopped": true}`.

### `cirquora version`
Imprime a versão do cliente, a versão do daemon (se acessível), o backend e a versão do engine, o alvo de build. `--json` é suportado. Funciona sem um daemon (código 0; campos do daemon ausentes).

## Exemplos

A saída de `rotate` abaixo é real, de um pool na rede Tor real (Arti). As outras saídas foram produzidas por um daemon com o engine mock (saídas falsas `198.18.x.x`), e por isso a latência é `0ms`:

```console
$ cirquora status
Engine:       mock (ready)
Endpoints:    3 total, 3 serving, 0 with problems
              healthy 3
...
$ cirquora list --country DE
ID  STATUS   NAME    GROUP  LOCAL            EXIT  EXIT IP         UNIQUE  LATENCY  UPTIME
p1  healthy  pool-1  -      127.0.0.1:10801  DE    198.18.63.108   unique  0ms      7s
$ cirquora rotate pool-1
ok    pool-1: 204.8.96.81 -> 147.90.235.20 (unique, 1 attempt(s))
$ cirquora rotate --all --no-wait
..    pool-1: rotating in the background
$ cirquora inspect pool-1 --events 5
$ cirquora logs -f --level warn
$ cirquora --json list | jq '.[].status.exit'
{ "country": "DE", "ip": "198.18.96.38" }
$ cirquora config export --format toml -o backup.toml
exported to backup.toml
$ cirquora config set unique_exit_default false
unique_exit_default updated
$ cirquora config import pool.json --dry-run
would apply: 3 added, 0 updated, 0 removed
$ cirquora daemon stop
daemon stopped
```

Modo de sistema inteiro (daemon com o engine mock e o helper mock, como nos testes; saídas falsas `198.18.x.x`):

```console
$ cirquora system connect --lanes 8
connecting (0/8 lanes up)
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
$ cirquora system lanes
LANE  STATE    EXIT IP        CC  LATENCY  FLOWS  IN      OUT     IP AGE  DUP
0     healthy  198.18.40.17   DE  0 ms     0      0 B     0 B     -       -
...
$ cirquora system restore --dry-run --platform linux
DRY RUN: nothing was changed. Commands that would run:
...
```

Scripts: com `--json`, o código de saída ainda carrega a classe do erro, então `cirquora rotate p1 || echo "rc=$?"` funciona (rotacionar um endpoint parado termina com código 1 e `endpoint is not running`, um nome desconhecido termina com código 4). A inicialização de muitos endpoints retorna código 10 se apenas alguns deles iniciaram. Os objetos de `--json list` têm o formato `{config, effective, status}`; a porta de escuta é `.config.listen_port`.

## Comportamento de segurança

- Os comandos destrutivos pedem confirmação, a menos que `--yes`; em modo não interativo sem `--yes`, eles falham com código 2.
- Habilitar a escuta fora do loopback não está disponível por uma única flag; exige a adesão explícita e os campos de autenticação definidos na configuração e imprime um aviso.
