> Traduzido do original em inglês; em caso de divergência, prevalece a versão em inglês.

# Referência de configuração

Tudo o que você pode configurar: configurações do aplicativo, campos de endpoint e de grupo, perfis, variáveis de ambiente e flags do daemon. Os nomes dos campos são os nomes JSON/TOML usados nos perfis, em `cirquora config get|set` e nas interfaces IPC e HTTP.

## Conteúdo

- [Onde a configuração é armazenada](#onde-a-configuração-é-armazenada)
- [Configurações do aplicativo](#configurações-do-aplicativo)
- [Configurações do modo de sistema inteiro](#configurações-do-modo-de-sistema-inteiro)
- [Configurações de estatísticas](#configurações-de-estatísticas)
- [Banco de dados GeoIP](#banco-de-dados-geoip)
- [Limites de recursos](#limites-de-recursos)
- [Campos do endpoint](#campos-do-endpoint)
- [Padrões de grupo e herança](#padrões-de-grupo-e-herança)
- [Política geográfica e perfis geográficos](#política-geográfica-e-perfis-geográficos)
- [Política de rotação](#política-de-rotação)
- [Configurações de recuperação](#configurações-de-recuperação)
- [Perfis](#perfis)
- [Atualizações (aplicativo desktop)](#atualizações-aplicativo-desktop)
- [Segredos](#segredos)
- [Variáveis de ambiente](#variáveis-de-ambiente)
- [Flags do daemon](#flags-do-daemon)
- [Regras de validação](#regras-de-validação)

## Onde a configuração é armazenada

As configurações, os endpoints, os grupos e os perfis geográficos ficam no banco de dados SQLite `cirquora.db`, no diretório de dados ([locais](getting-started.md#onde-ficam-os-dados)). Não há arquivo de configuração editado à mão: altere-os na interface, com `cirquora config set` ou importando um perfil. O shell desktop também mantém preferências exclusivas do shell no mesmo diretório: `shell.json` (`{"close_to_tray": false}`; **Close to tray**, desativado por padrão) e `update.json` (preferências de atualização, veja [Atualizações](#atualizações-aplicativo-desktop)). Elas não fazem parte da tabela de configurações abaixo e não são exportadas com os perfis.

## Configurações do aplicativo

`cirquora config get [key]` as exibe; `config set <key> <value>` altera uma (chaves aninhadas com ponto, por exemplo `limits.max_endpoints`). Os padrões são os de uma instalação nova.

| Chave | Tipo | Padrão | Significado |
|---|---|---|---|
| `language` | `"en"` \| `"ru"` | `"en"` | Idioma da interface. |
| `theme` | `"system"` \| `"light"` \| `"dark"` | `"system"` | Tema da interface. |
| `run_mode` | `"desktop"` \| `"background"` | `"desktop"` | Desktop: o aplicativo hospeda o manager e fechá-lo para os endpoints. Background: o aplicativo inicia e usa o `cirquora-daemon`; os endpoints sobrevivem ao fechamento da janela. Vale a partir da próxima inicialização do aplicativo. |
| `engine` | `"arti"` \| `"c_tor"` \| `"mock"` | `"arti"` | Backend Tor. `c_tor` precisa de um `tor` instalado separadamente (>= 0.4.7). `mock` é um engine falso para desenvolvimento e só está disponível em compilações feitas com o recurso `mock-engine`. Entra em vigor quando o engine é (re)iniciado. |
| `default_exit_country` | ISO 3166-1 alpha-2 ou `null` | `null` | Quando um **novo** endpoint não tem política geográfica própria nem padrão geográfico de grupo, este país é definido como uma lista de permissão não estrita. |
| `unique_exit_default` | bool | `true` | Padrão de `unique_exit` para novos endpoints. |
| `auto_reconnect` | bool | `true` | Armazenado e exibido em Settings -> Health Monitoring. A recuperação dos endpoints é, na prática, regida pelas [configurações de recuperação](#configurações-de-recuperação); este sinalizador não tem efeito separado no código atual. |
| `dns_via_tor` | bool | `true` | Exposto por transparência. Os endpoints de proxy sempre resolvem nomes no relay de saída; não existe nenhum caminho de código que resolva localmente. Não o desative. |
| `health_interval_secs` | inteiro | `60` | Segundos entre as sondas de saída ativas de cada endpoint. Válido de 5 a 86400 (a interface oferece 5-3600). |
| `notifications` | bool | `true` | Notificações do desktop para falhas do engine e dos endpoints. |
| `start_minimized` | bool | `false` | O aplicativo desktop inicia oculto (bandeja/barra de tarefas). |
| `limits` | objeto | veja abaixo | [Limites de recursos](#limites-de-recursos). |
| `api_enabled` | bool | `false` | Inicia a [API HTTP](../../api.md) opcional (somente em um daemon compilado com o recurso `http-api`). |
| `api_port` | inteiro | `17650` | Porta de loopback da API HTTP; no mínimo 1024. |
| `telemetry` | bool | `false` | Sempre falso; `true` é rejeitado. O Cirquora não tem telemetria. |
| `geoip_auto_update` | bool | `true` | Mantém o [banco de dados GeoIP](#banco-de-dados-geoip) atualizado automaticamente (verifica na inicialização e depois diariamente). |
| `geoip_update_via` | `"tor"` \| `"direct"` | `"tor"` | Caminho de download do banco GeoIP. `direct` revela seu endereço IP ao GitHub; nunca é tomado de um perfil importado. |
| `geoip_asn` | bool | `true` | Mantém também o banco ASN (cerca de 9 MB). |
| `geoip_city` | bool | `false` | Mantém também o banco City (cerca de 50 MB). |
| `system` | objeto | veja abaixo | [Configurações do modo de sistema inteiro](#configurações-do-modo-de-sistema-inteiro) (`system.mode`, `system.lanes`, ...). |
| `stats` | objeto | veja abaixo | [Configurações de estatísticas](#configurações-de-estatísticas) (`stats.enabled`, `stats.retention_days`). |

O `config set` armazena um valor como JSON quando ele é interpretável como JSON; assim, `config set unique_exit_default false` é um booleano e `config set engine c_tor` é uma string.

## Configurações do modo de sistema inteiro

O bloco `system` das configurações ([guia](system-mode.md)). Exiba com `cirquora config get system`, altere um campo com `cirquora config set system.<field> <value>` ou use Settings -> Whole-system mode. Perfis importados nunca alteram estas configurações (o importador ignora o bloco inteiro). Tudo é validado de forma idêntica na interface, na CLI, no IPC e no shell desktop; um valor fora da sua faixa é rejeitado com `invalid_config` e nada é salvo.

| Chave | Tipo | Padrão | Válido | Significado |
|---|---|---|---|---|
| `system.mode` | `"proxy_pool"` \| `"whole_system"` | `"proxy_pool"` | | O último modo em que você se conectou. O botão da Home, `auto_connect` e `system_connect` sem um modo o reutilizam. `cirquora system connect` o armazena. |
| `system.ip_protection` | bool | `true` | | O kill switch. Desative-o com `cirquora system protection off` (exige confirmação), não editando a configuração enquanto conectado (recusado). Com ele desativado, o seu IP real fica exposto sempre que o Tor estiver fora do ar. |
| `system.lanes` | inteiro | `12` | **8-22** | Número de lanes (identidades Tor). Aplicado ao vivo enquanto conectado (um novo pool é trocado sem intervalo). `connect --lanes N` o armazena. |
| `system.dispatch` | `"sticky"` \| `"round_robin"` | `"sticky"` | | Como as novas conexões TCP escolhem uma lane (sticky: o mesmo destino mantém a sua lane). Ao vivo. |
| `system.lane_rotation_secs` | inteiro ou `null` | `null` | no mínimo 60 | Substitui a identidade de cada lane com esta frequência. Ao vivo. |
| `system.lan_exempt` | bool | `true` | | Faixas de endereços privados contornam o Tor e o bloqueio (impressoras, NAS, o roteador). Na próxima conexão. |
| `system.ipv6` | `"block"` \| `"route"` | `"block"` | | O IPv6 é bloqueado ou roteado para dentro do túnel. Na próxima conexão. `route` não foi executado ao vivo em nenhuma plataforma. |
| `system.udp` | `"block"` | `"block"` | somente `block` | O Tor não consegue transportar UDP; ele é descartado e contado. |
| `system.exit_countries` | lista de códigos ISO | `[]` | no máximo 64 | Lista de permissão de países de saída para todas as lanes. Na próxima conexão. |
| `system.auto_connect` | bool | `false` | | Reconecta o modo de sistema inteiro quando o daemon inicia, se ele foi o último modo conectado. Nunca usa `--accept-incomplete-relay-list`. |

Localização do helper: `CIRQUORA_NETD_SOCKET` (variável de ambiente) substitui o socket padrão do helper (`/run/cirquora-netd/netd.sock` no Linux, `/var/run/cirquora-netd/netd.sock` no macOS, `\\.\pipe\cirquora-netd` no Windows); `CIRQUORA_NETD_STATE_DIR` substitui o diretório de estado do helper (Linux, padrão `/var/lib/cirquora-netd`). O helper lê o seu próprio arquivo `netd.json`, de propriedade do root (gravado pelos instaladores: `reconcile_secs`, `engine_uids`, ...); ele não faz parte das configurações do aplicativo e não é exportado ([system-mode-install.md](../../system-mode-install.md)).

## Configurações de estatísticas

O bloco `stats` ([estatísticas](statistics.md)). As alterações se aplicam imediatamente.

| Chave | Tipo | Padrão | Válido | Significado |
|---|---|---|---|---|
| `stats.enabled` | bool | `true` | | Registra estatísticas localmente. Desativá-lo interrompe o registro imediatamente; os dados existentes permanecem até você limpá-los (`cirquora stats reset --yes`, ou o bloco de configurações no fim da tela Statistics). |
| `stats.retention_days` | inteiro | `365` | 7-3650 | Por quanto tempo os dados são mantidos. As linhas mais antigas são excluídas na inicialização, uma vez por dia e imediatamente quando você encurta o período. |

As estatísticas ficam no mesmo `cirquora.db`. Elas nunca contêm destinos, portas nem endereços de clientes.

## Banco de dados GeoIP

Os IPs de saída são resolvidos para país, rede (ASN) e cidade **localmente** com os bancos MaxMind GeoLite2; nenhum serviço de consulta é contatado. Você nunca precisa gerenciá-los: eles são baixados na primeira execução e atualizados automaticamente ([design-notes.md](../../design-notes.md#geoip-database)).

* Local: `<data dir>/geoip/` com `GeoLite2-Country.mmdb`, `GeoLite2-ASN.mmdb` e `GeoLite2-City.mmdb` opcionais, uma cópia `.prev` do arquivo anterior de cada um (reserva) e `meta.json` (ETag por arquivo, datas de build, última verificação, última atualização, origem). Apague o diretório para forçar um novo download limpo.
* Origem: `https://raw.githubusercontent.com/P3TERX/GeoLite.mmdb/download/<file>` (um espelho do MaxMind GeoLite2). A verificação de versão é uma requisição condicional (`If-None-Match` com o ETag armazenado); um `304` custa algumas centenas de bytes.
* Agenda: primeira verificação cerca de 5 segundos após o início (aguarda o cliente Tor ficar pronto; o cliente é iniciado sob demanda, a menos que você o tenha parado), depois a cada 24 horas com jitter; as falhas são repetidas com backoff (de 5 minutos até 6 horas). `cirquora geoip update` ou **Check now** em Settings verifica imediatamente.
* Caminho: pelo cliente Tor por padrão (chave de isolamento `sys:geoip`). `geoip_update_via: direct` baixa a partir deste computador e mostra ao GitHub o seu endereço IP.
* Segurança: cada arquivo tem tamanho limitado, é validado (mmdb real, edição correta, data de build plausível, verificação completa de integridade, não mais antigo que o instalado) e substituído de forma atômica; um download ruim nunca substitui um banco bom.
* Atribuição: este produto inclui dados GeoLite2 criados pela MaxMind, disponíveis em <https://www.maxmind.com> (EULA do GeoLite2, CC BY-SA 4.0). Os bancos não são distribuídos junto; são baixados em tempo de execução.

## Limites de recursos

Aplicados pelo manager e pela camada de proxy. `cirquora config set limits.<name> <n>`.

| Chave | Padrão | Válido | Significado |
|---|---|---|---|
| `max_endpoints` | 1000 | 1-10000 | Criar além disso falha com `limit_exceeded`. |
| `max_connections_total` | 8192 | >= 1 | Conexões de clientes simultâneas em todos os endpoints; além disso, novas conexões são recusadas. |
| `max_connections_per_endpoint` | 512 | >= 1 | Conexões simultâneas por endpoint. |
| `max_parallel_health_checks` | 4 | >= 1 | Sondas de saída simultâneas. |
| `max_parallel_starts` | 16 | >= 1 | Endpoints iniciando ao mesmo tempo (`start --all`). |
| `event_queue_capacity` | 1024 | 16-1000000 | Fila de eventos limitada; o estouro é informado aos assinantes como um evento lagged. |
| `log_retention_rows` | 10000 | 100-1000000 | Linhas do log de atividade mantidas no banco de dados. |

O limite de arquivos abertos do sistema operacional também limita o pool; veja a [solução de problemas](troubleshooting.md#too-many-open-files-emfile-com-pools-grandes).

## Campos do endpoint

Uma entrada de `proxies` em um perfil (`ProxyConfig`).

| Campo | Tipo | Padrão | Significado |
|---|---|---|---|
| `id` | string | (obrigatório em perfis) | Identificador estável; qualquer string única (a interface gera UUIDs). Os comandos da CLI aceitam um id, um prefixo único de id ou o nome. |
| `name` | string | (obrigatório) | 1-64 caracteres imprimíveis, sem caracteres de controle. |
| `group` | id de grupo ou `null` | `null` | Grupo ao qual o endpoint pertence. |
| `listen_ip` | endereço IP | `127.0.0.1` na interface | Endereço de escuta. Loopback, a menos que `allow_external`. |
| `listen_port` | inteiro | (obrigatório) | 1024-65535. Deve ser único por endereço; um endereço curinga conflita com todos os endereços nessa porta. |
| `protocol` | `"socks5"` \| `"http_connect"` | (obrigatório) | SOCKS5 (somente CONNECT; sem UDP, sem BIND) ou HTTP CONNECT. |
| `overrides` | objeto | `{}` | Substituições por endpoint dos padrões do grupo: `geo`, `recovery`, `rotation`, `unique_exit`. Veja [herança](#padrões-de-grupo-e-herança). |
| `allow_external` | bool | `false` | Adesão explícita para um `listen_ip` fora do loopback. Exige `auth`. |
| `auth` | `{username, secret_ref}` ou `null` | `null` | Usuário/senha do listener. Somente uma **referência** à senha é armazenada; veja [Segredos](#segredos). |
| `auto_start` | bool | `false` | Inicia junto com o engine. |
| `unique_exit` | bool | `true` | Impõe, em melhor esforço, IPs de saída únicos para este endpoint. |
| `rotation` | política de rotação ou `null` | `null` | Rotação automática ou sticky; `null` herda o padrão do grupo (caso contrário, apenas sob demanda). |

## Padrões de grupo e herança

Um grupo (`groups` em um perfil) tem `id`, `name` (1-64 caracteres) e `defaults`: `geo`, `recovery`, `rotation`, `unique_exit`. Para um endpoint, o valor efetivo é: o valor próprio do endpoint, se definido; senão o do grupo; senão o padrão do aplicativo (sem restrição geográfica, configurações de recuperação padrão, rotação sob demanda). O `unique_exit` em um grupo é apenas uma **sugestão** usada para preencher previamente novos endpoints na interface; o sinalizador que conta é o de cada endpoint. `cirquora inspect` mostra os valores resolvidos.

## Política geográfica e perfis geográficos

| Campo | Significado |
|---|---|
| `allow` | Países de saída permitidos (ISO alpha-2, armazenados em maiúsculas). Vazio = qualquer. |
| `exclude` | Países de saída excluídos. |
| `strict` | `true`: falha (`no_exit_for_policy`) quando nenhuma saída corresponde; nunca relaxa. `false`: o engine pode usar outra saída e registra um aviso. |

Um país não pode estar nas duas listas. Um **perfil geográfico** (`geo_profiles` em um perfil) é `{id, name, policy}`: uma política salva que a interface copia para endpoints ou grupos. O suporte varia conforme o backend (veja a [comparação](README.md#arti-vs-c-tor) do README).

## Política de rotação

| Campo | Significado |
|---|---|
| `interval_secs` | New IP automático a cada N segundos; 30-604800; `null` = sob demanda. |
| `sticky` | Nunca rotaciona automaticamente e nunca cede em um conflito de unicidade. Não pode ser combinado com `interval_secs`. |

## Configurações de recuperação

| Campo | Padrão | Significado |
|---|---|---|
| `enabled` | `true` | Recuperação automática de um endpoint degraded ou failed. |
| `max_attempts` | 5 | Tentativas consecutivas antes de o endpoint permanecer `failed` (circuit breaker). Interface: 1-100. |
| `base_backoff_ms` | 1000 | Backoff exponencial inicial (com jitter). Interface: no mínimo 100. |
| `max_backoff_ms` | 60000 | Teto do backoff; no mínimo o valor inicial. |

## Perfis

Um perfil é o documento portátil e versionado para backup e criação em massa. Formatos: JSON ou TOML.

```json
{
  "schema_version": 1,
  "settings": { "...": "optional; only the safe subset is applied on import" },
  "groups": [
    {"id": "g-de", "name": "germany", "defaults": {"geo": {"allow": ["DE"], "strict": true}}}
  ],
  "proxies": [
    {"id": "p1", "name": "pool-1", "listen_ip": "127.0.0.1", "listen_port": 10801,
     "protocol": "socks5", "auto_start": true, "group": "g-de"}
  ],
  "geo_profiles": [
    {"id": "gp1", "name": "EU", "policy": {"allow": ["DE", "NL", "SE"], "exclude": [], "strict": false}}
  ]
}
```

- `schema_version` é obrigatório; versões mais antigas são migradas na importação.
- Exportação: `cirquora config export [--format json|toml] [-o file]`, ou Settings -> Advanced. As exportações **não contêm segredos**.
- Importação: `cirquora config validate <file>`, `config import <file> [--dry-run] [--replace]`, ou Settings -> Advanced -> Import (limite de 8 MB na interface). A validação cobre todas as entradas; nada é aplicado se algo for inválido. A mesclagem informa conflitos de id; `--replace` substitui todos os endpoints, grupos e perfis geográficos.
- As **configurações** relevantes para a segurança dentro de um arquivo importado (`engine`, `api_enabled`, `api_port`, `run_mode`, `limits`, `dns_via_tor`, `telemetry`, `system`) nunca são aplicadas; o importador as lista. Endpoints importados que fazem bind fora do loopback ou que iniciam automaticamente geram avisos.
- `settings` no exemplo é um espaço reservado: omita a chave ou forneça um objeto de configurações completo (`cirquora config export` mostra o formato). Endpoints e grupos no formato mostrado foram verificados importando-os em um daemon em execução.

## Atualizações (aplicativo desktop)

O shell desktop contém um updater assinado (Settings -> About -> Updates: versão atual, **Check now**, **Check for updates automatically**, **Update channel** Stable ou Beta). As preferências são armazenadas em `update.json` (`auto_check`, padrão `true`; `channel`, padrão `stable`). Ele verifica 45 segundos após a inicialização e depois a cada 24 horas, só oferece versões estritamente mais novas (o canal stable nunca oferece pré-lançamentos), verifica uma assinatura minisign contra a chave pública embutida no app e só instala depois que você pressiona **Install update** (o banco de dados recebe antes um backup como `cirquora.db.pre-update-<version>`). **Status:** o código está na árvore, mas a chave de assinatura e a primeira versão ainda não existem, então uma compilação sem uma chave pública real informa "Updates are not available in this build" e não faz nenhuma requisição de rede; isso fica inativo até que as chaves de assinatura sejam configuradas, previsto com a primeira versão ([updater.md](../../updater.md)). O daemon e a CLI nunca verificam atualizações.

## Segredos

As senhas dos endpoints (para `auth`) nunca são gravadas no banco de dados, nos perfis, nos logs nem nos diagnósticos. `auth.secret_ref` é um nome usado para localizar a senha:

1. **Chaveiro do SO**, nome de serviço `dev.cirquora.app`, conta = `secret_ref` (Keychain do macOS, Credential Manager do Windows, Secret Service no Linux). O aplicativo desktop a grava quando você salva um endpoint com credenciais.
2. **Variável de ambiente** `CIRQUORA_SECRET_<REF>` para daemons headless: `<REF>` é o `secret_ref` em maiúsculas, com cada caractere não alfanumérico substituído por `_` (`pool-1` vira `CIRQUORA_SECRET_POOL_1`). O daemon tenta primeiro o chaveiro e depois o ambiente.

No Linux sem Secret Service (servidores headless, desktops mínimos), o chaveiro não está disponível; use a variável de ambiente. Veja a [solução de problemas](troubleshooting.md#erros-de-chaveiro-no-linux).

## Variáveis de ambiente

| Variável | Usada por | Significado |
|---|---|---|
| `CIRQUORA_DATA_DIR` | daemon, CLI, desktop | Diretório de dados (padrão por SO). |
| `CIRQUORA_SOCKET` | daemon, CLI, desktop (a flag `--socket` prevalece) | Caminho do socket IPC ou nome do pipe do Windows. O diretório deve pertencer a você com modo 0700; o caminho deve ser mais curto que o limite de caminho de socket do SO (cerca de 104 caracteres no macOS, 108 no Linux). |
| `CIRQUORA_ENGINE` | shell desktop | Substituição para desenvolvimento: `arti`, `ctor` ou `mock` (`mock` exige uma compilação com o recurso `mock-engine`). |
| `CIRQUORA_TRAY` | shell desktop | `1` ou `0` força a suposição de que "o ícone da bandeja está visível" usada por **Close to tray** no Linux (caso contrário, deduzida de `XDG_CURRENT_DESKTOP`). |
| `CIRQUORA_DAEMON_BIN` | shell desktop | Caminho do binário `cirquora-daemon` a iniciar no modo background. |
| `CIRQUORA_TOR_BIN` | backend C Tor | Caminho do binário `tor` (caso contrário, `PATH`). Deve ser um caminho absoluto para um executável não gravável por todos. |
| `CIRQUORA_API_TOKEN` | daemon com `http-api` | Token bearer (no mínimo 16 caracteres) em vez de `<data_dir>/api-token`. Um valor mais curto é ignorado silenciosamente e o arquivo de token é usado. |
| `CIRQUORA_UPDATE_ENDPOINT` | shell desktop | Substitui a URL do manifesto de atualização (somente https); veja [Atualizações](#atualizações-aplicativo-desktop). |
| `CIRQUORA_NETD_SOCKET` | daemon, CLI, shell desktop | Socket (no Windows: pipe) do helper privilegiado `cirquora-netd`; veja as [configurações do modo de sistema inteiro](#configurações-do-modo-de-sistema-inteiro). |
| `CIRQUORA_NETD_STATE_DIR` | helper (Linux) | Diretório de estado do helper (plano, época, marcadores). |
| `CIRQUORA_SECRET_<REF>` | daemon | Senha do listener; veja [Segredos](#segredos). |
| `RUST_LOG` | daemon | Filtro de log (substitui `--log`). |
| `NO_COLOR` | CLI | Desativa as cores. |

## Flags do daemon

`cirquora-daemon [run] [--data-dir <dir>] [--engine <arti|ctor>] [--tor-bin <path>] [--socket <path>] [--log <filter>]` (`--log` aceita a sintaxe RUST_LOG, padrão `info`). Sem `--engine`, o daemon usa o engine das configurações armazenadas. Observe a grafia: o valor da flag é `ctor`, enquanto o valor da configuração armazenada é `c_tor`. `--engine mock` só existe em compilações com o recurso `mock-engine`. `--tor-bin` (ou `CIRQUORA_TOR_BIN`, depois `PATH`) indica o binário `tor` para o C Tor; deliberadamente, não é uma configuração armazenada. O daemon roda em primeiro plano; pare-o com `cirquora daemon stop`, SIGTERM ou Ctrl-C. No Unix, na inicialização ele eleva o limite soft de arquivos abertos em direção ao limite hard (com teto em 65535) e se recusa a iniciar, com uma mensagem clara, se `limits.max_endpoints` não couber.

## Regras de validação

Aplicadas de forma idêntica em todas as fronteiras (interface, CLI, IPC, importação, API):

- Nome: 1-64 caracteres imprimíveis.
- Porta: 1024-65535 (portas privilegiadas são rejeitadas), sem dois endpoints no mesmo endereço e porta.
- Um `listen_ip` fora do loopback exige `allow_external: true` e `auth`.
- Intervalo de rotação de 30-604800 s, não junto com `sticky`.
- Os códigos de país são duas letras ASCII; um país não pode ser ao mesmo tempo permitido e excluído.
- Configurações do modo de sistema inteiro: lanes 8-22, rotação de no mínimo 60 s, no máximo 64 países de saída, `udp` somente `block`.
- Estatísticas: `stats.retention_days` 7-3650.
- Configurações: `language` é `en` ou `ru`; `health_interval_secs` 5-86400; `api_port` >= 1024; `telemetry` deve ser falso; limites dentro das faixas acima.
