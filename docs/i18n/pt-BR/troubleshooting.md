> Traduzido do original em inglês; em caso de divergência, prevalece a versão em inglês.

# Solução de problemas

Primeiro os sintomas (perguntas em vez de sintomas: [FAQ](faq.md)), depois as causas prováveis. Tudo o que estiver marcado como *(plataforma não testada)* vem da leitura do código ou da documentação da plataforma, não de uma execução nela; apenas o macOS foi verificado.

## Conteúdo

- [Primeiras verificações](#primeiras-verificações)
- [A CLI diz que o daemon não está em execução (código 3)](#a-cli-diz-que-o-daemon-não-está-em-execução-código-3)
- [Porta em uso](#porta-em-uso)
- [O engine está travado no bootstrap ou falhou](#o-engine-está-travado-no-bootstrap-ou-falhou)
- [C Tor: binário tor não encontrado](#c-tor-binário-tor-não-encontrado)
- [Sem saídas para um país](#sem-saídas-para-um-país)
- [O banco de dados GeoIP está ausente ou não atualiza](#o-banco-de-dados-geoip-está-ausente-ou-não-atualiza)
- [Duplicatas no pool](#duplicatas-no-pool)
- [O IP que eu vejo difere do informado pelo Cirquora](#o-ip-que-eu-vejo-difere-do-informado-pelo-cirquora)
- [Conexões lentas ou com timeout](#conexões-lentas-ou-com-timeout)
- [Too many open files (EMFILE) com pools grandes](#too-many-open-files-emfile-com-pools-grandes)
- [Erros de chaveiro no Linux](#erros-de-chaveiro-no-linux)
- [A janela desaparece e não consigo trazê-la de volta (Linux, GNOME)](#a-janela-desaparece-e-não-consigo-trazê-la-de-volta-linux-gnome)
- [A API HTTP responde 401, 403 ou não responde](#a-api-http-responde-401-403-ou-não-responde)
- [Docker: um contêiner `--read-only` não inicia](#docker-um-contêiner---read-only-não-inicia)
- [Modo de sistema inteiro](#modo-de-sistema-inteiro)
- [Estatísticas](#estatísticas)
- [Notas por plataforma](#notas-por-plataforma)
- [FAQ](#faq)
- [Como relatar um bug](#como-relatar-um-bug)

## Primeiras verificações

```sh
cirquora version            # client and daemon versions, engine
cirquora status             # engine state and endpoint counts
cirquora list               # per-endpoint state, exit, UNIQUE column
cirquora logs -n 50 --level warn
```

Na interface: Activity (filtre por nível) e o campo *Last error* do inspetor. Os endpoints só atendem quando o **engine está Ready**.

## A CLI diz que o daemon não está em execução (código 3)

- Nada está escutando no socket. Inicie o `cirquora-daemon` ou, no modo desktop, lembre-se de que o manager embutido não tem socket: a CLI conversa com um daemon, portanto use o modo de execução Background (ou execute o daemon você mesmo).
- Socket diferente: o daemon, a CLI e o aplicativo precisam concordar. Passe `--socket PATH` ou defina `CIRQUORA_SOCKET` para todos.
- `insecure socket location: directory ... must be owned by you with mode 0700`: o diretório do socket deve ser seu e privado (por exemplo, `chmod 700 /tmp/mydir`). Diretórios compartilhados, como o próprio `/tmp`, são rejeitados.
- `CIRQUORA_SOCKET` é lido pelo daemon, pela CLI e pelo aplicativo desktop. Precedência em todos: a flag `--socket`, depois `CIRQUORA_SOCKET`, depois o padrão por usuário.
- `path must be shorter than SUN_LEN`: os caminhos de socket Unix são limitados a cerca de 104 (macOS) ou 108 (Linux) caracteres. Use um caminho mais curto.
- Um socket obsoleto de um daemon que travou é limpo na próxima inicialização; se outro daemon estiver ativo para o mesmo socket, o novo se recusa a iniciar.

## Porta em uso

Código de erro `port_in_use`, código de saída da CLI 6 ("local port conflict").

- Outro endpoint do Cirquora usa a porta: as portas são únicas por endereço.
- Outro programa a mantém: `lsof -nP -iTCP:10801 -sTCP:LISTEN` (macOS, Linux) ou `netstat -ano | findstr 10801` (Windows).
- Use **Suggest free port** no diálogo do endpoint (IPC `suggest_port`), que varre a partir de 10800 para cima.
- Portas abaixo de 1024 são rejeitadas por design.
- Windows *(plataforma não testada)*: Hyper-V/WSL podem reservar faixas de portas (`netsh int ipv4 show excludedportrange protocol=tcp`); o bind dentro de uma delas falha mesmo que nenhum programa a use, e o Cirquora o informa como um conflito.

## O engine está travado no bootstrap ou falhou

Overview mostra *Bootstrapping NN%* ou *Failed: reason*; `cirquora status` mostra o mesmo.

- A primeira inicialização baixa informações de diretório: de alguns segundos a um minuto é normal (6-8 s a frio nas nossas execuções). O bootstrap tem um timeout de 180 s para o Arti.
- Verifique a conectividade com a rede Tor. Muitas redes corporativas e algumas redes nacionais bloqueiam o Tor; o Cirquora **não tem bridges nem transportes plugáveis**, portanto não consegue contornar isso.
- O desvio de relógio quebra a validação do consenso do Tor: verifique a hora do sistema.
- O Arti mantém seu estado em `<data_dir>/arti`; um diretório de estado só pode ser usado por um cliente de cada vez. Dois daemons no mesmo diretório de dados entram em conflito (`LocalResourceAlreadyInUse`).
- Leia `cirquora logs --component engine` e, para mais detalhes, execute o daemon com `--log debug`.
- Último recurso: pare o daemon, mova `<data_dir>/arti` (ou `ctor`) para o lado e inicie novamente. Isso descarta apenas o estado de diretório em cache do Tor, não os seus endpoints.

## C Tor: binário tor não encontrado

O backend C Tor precisa do executável `tor` (>= 0.4.7): instale-o (Homebrew `brew install tor`, o pacote da sua distribuição) e torne-o localizável pelo `PATH` ou por `CIRQUORA_TOR_BIN=/absolute/path/to/tor`. Se ele não existir, o engine termina em *Failed* com uma mensagem acionável; corrija e inicie o engine novamente. O Cirquora recusa um `tor` que não seja um arquivo regular executável ou que seja gravável por todos. Volte com `cirquora config set engine arti`.

## Sem saídas para um país

`no exit relay available for geo policy` (código `no_exit_for_policy`, código de saída da CLI 8); o endpoint permanece parado ou com falha, e o seu listener nunca é aberto.

- O país pode não ter relays de saída utilizáveis no momento: Locations mostra a disponibilidade informada pelo engine. Alguns códigos simplesmente não têm nenhum (`ZZ` e `VA` falharam assim nos testes reais, que é o comportamento pretendido de falha fechada).
- Países pequenos têm poucas saídas; uma política estrita deixa pouca margem, e a unicidade fica mais difícil.
- Remova **strict** para deixar o engine recorrer a outra saída (ele registra um aviso) ou amplie a lista de permissão.
- O Arti usa um país por endpoint, mesmo que vários sejam permitidos; o C Tor suporta listas de forma nativa.
- O engine precisa estar Ready; antes disso, a disponibilidade é desconhecida, não vazia.

## O banco de dados GeoIP está ausente ou não atualiza

O banco é baixado e atualizado automaticamente; veja `cirquora geoip status` ou Settings -> Network -> GeoIP database.

- "waiting for Tor": o primeiro download passa pelo Tor e começa assim que o cliente Tor estiver pronto (ele é iniciado sob demanda, a menos que você o tenha parado com **Stop engine**). Inicie o engine ou aguarde o bootstrap.
- `error` com uma mensagem de rede: o GitHub (`raw.githubusercontent.com`) pode estar inacessível pelas suas saídas Tor ou bloqueado para você. Ele tenta de novo por conta própria (5 minutos, crescendo até 6 horas). Se o Tor não conseguir alcançá-lo por dias, você pode mudar **Download path** para Direct, ciente de que o GitHub então vê o seu endereço IP.
- "not a valid GeoIP database" / "older than the installed one": o servidor enviou algo inutilizável; o seu banco atual é mantido.
- Para começar do zero, feche o aplicativo e apague `<data dir>/geoip/`.
- Enquanto não houver um banco, os países de saída vêm da tabela do próprio engine Tor; cidade e ASN ficam vazios.

## Duplicatas no pool

O selo `dup` (`DUP` em `cirquora list`) significa que outro endpoint em serviço mediu o mesmo IP de saída.

- É normal por alguns segundos após a inicialização ou após uma mudança de circuito do Tor; o Cirquora rotaciona o endpoint mais novo automaticamente se `unique_exit` estiver ativado (padrão).
- Duplicatas persistentes com `degraded` e *could not obtain a unique exit IP*: o pool é maior que as saídas disponíveis para a política de país do endpoint. Reduza o pool, amplie a política ou aceite o compartilhamento.
- `unique_exit` está desativado para esse endpoint (o inspetor mostra *Unique exit IP: Off*), ou o endpoint é **sticky** (endpoints sticky nunca cedem).
- A unicidade é de melhor esforço; veja os [limites](README.md#como-a-unicidade-funciona-e-seus-limites) no README. Pressione **New IP** para forçar outra tentativa.
- IPs diferentes na mesma /16 não são duplicatas para o Cirquora; se você precisa de redes diferentes, isso está fora do que ele mede.

## O IP que eu vejo difere do informado pelo Cirquora

O IP de saída informado pelo Cirquora vem da sonda dele, uma pequena requisição pela chave de isolamento do próprio endpoint. As conexões da sua aplicação podem usar outro circuito: o Tor substitui circuitos periodicamente, e a rotação afeta apenas as novas conexões. Em uma execução real, um `curl` por um endpoint Arti saiu por um IP diferente do último resultado da sonda, enquanto o endpoint HTTP CONNECT coincidiu. Trate o IP informado como uma observação; confirme com `curl --socks5-hostname 127.0.0.1:PORT https://check.torproject.org/api/ip`. Uma nova sonda ocorre a cada `health_interval_secs`.

## Conexões lentas ou com timeout

O Tor é mais lento que uma conexão direta e varia de circuito para circuito (latências de sonda de 0,7 s a quase 10 s em uma execução real; isso não é um benchmark). Tente **New IP** em um endpoint lento, verifique o país de saída e reduza a concorrência. Clientes `socks5` (não `socks5h`) que resolvem nomes localmente podem falhar em nomes que só o Tor resolve: use `socks5h`. Os limites de conexões (`max_connections_per_endpoint` 512, `max_connections_total` 8192) recusam as conexões além deles. UDP não passa pelo proxy.

## Too many open files (EMFILE) com pools grandes

Cada endpoint é um socket de escuta e cada conexão usa mais descritores. O limite soft padrão é baixo em alguns sistemas (shells e aplicativos GUI do macOS costumam começar em 256, muitos sistemas Linux em 1024), de modo que um pool de várias centenas de endpoints pode falhar com `EMFILE`/"Too many open files". O loop de accept recua (backoff), mas os endpoints podem não conseguir iniciar.

- No Unix, o daemon eleva o limite soft em direção ao limite hard (com teto em 65535) na inicialização e se recusa a iniciar, com uma mensagem clara, se `limits.max_endpoints` não couber. Se o seu limite hard for baixo, eleve-o: `ulimit -n 65536` no shell que inicia o daemon, `LimitNOFILE=` em uma unit do systemd (a unit de exemplo define 65536), `--ulimit nofile=65536:65536` no Docker.
- O macOS limita os descritores por processo em `kern.maxfilesperproc`; pools muito grandes podem exigir `launchctl limit maxfiles`.
- O Windows não tem limite de descritores para sockets *(plataforma não testada)*.
- Medido: 1000 endpoints mock usaram 1015 descritores ociosos ([performance.md](../../performance.md)); o tráfego real adiciona mais.

## Erros de chaveiro no Linux

Salvar um endpoint com senha falha com um erro de chaveiro/Secret Service em sistemas sem um Secret Service em execução (servidores headless, contêineres, gerenciadores de janelas mínimos sem gnome-keyring ou KWallet) *(plataforma não testada)*.

- Instale e desbloqueie um provedor de Secret Service (gnome-keyring, KeePassXC com integração Secret Service, KWallet).
- Para daemons headless, use a variável de ambiente: defina `CIRQUORA_SECRET_<REF>` antes de iniciar o daemon; veja [configuração](configuration.md#segredos).
- Endpoints em loopback sem autenticação não precisam de nenhum segredo.

O Keychain do macOS e o Credential Manager do Windows funcionam sem configuração extra (Windows não testado).

## A janela desaparece e não consigo trazê-la de volta (Linux, GNOME)

Com **Close to tray** ativado, fechar a janela a oculta. O GNOME puro não mostra ícones de bandeja sem a extensão AppIndicator, então pode não haver nada para clicar *(plataforma não testada)*. Instale a extensão "AppIndicator and KStatusNotifierItem Support" ou desative **Close to tray** (vem desativado por padrão). Os eventos de clique esquerdo na bandeja não disparam com libappindicator no Linux; use o menu da bandeja (Show / Hide, Start all, Stop all, Quit).

## A API HTTP responde 401, 403 ou não responde

A [API HTTP](../../api.md) existe apenas em um daemon compilado com a feature `http-api` e só roda quando `api_enabled` é true (reinicie o daemon após `cirquora config set api_enabled true`); o log então diz `local HTTP API enabled`. Ela escuta em `127.0.0.1` (IPv4) em `api_port` (padrão 17650).

- **401** `unauthorized`: `Authorization: Bearer <token>` ausente ou incorreto. O token é `<data_dir>/api-token` ou `CIRQUORA_API_TOKEN` (um valor com menos de 16 caracteres é ignorado e o arquivo é usado).
- **403** `unexpected Host header`: o `Host` deve ser `127.0.0.1:<port>`, `localhost:<port>` ou `[::1]:<port>`, com a porta. Proxies reversos e redirecionamentos de porta que o reescrevem são rejeitados de propósito.
- **404** em um caminho do arquivo OpenAPI: essa operação ainda está planejada (`x-status: planned`).
- **Connection refused**: a feature não está compilada, `api_enabled` está desativado, a porta é diferente, ou você usou `[::1]`.

## Docker: um contêiner `--read-only` não inicia

`cannot bind IPC endpoint: Read-only file system`. A camada de IPC descobre o seu próprio id de usuário criando um pequeno arquivo no diretório temporário, então um sistema de arquivos raiz `--read-only` precisa de um `/tmp` gravável. Adicione `--tmpfs /tmp` (ou `-e TMPDIR=/run/cirquora` com o tmpfs de `/run/cirquora`) ao comando `docker run`; em um arquivo compose, adicione `/tmp` a `tmpfs:`. Os comandos em [getting-started.md](getting-started.md#docker) já fazem isso. Visto em linux/amd64 e linux/arm64 ([linux-verification.md](../../linux-verification.md)). Alcançar os endpoints a partir do host é outro assunto: eles escutam em loopback dentro do contêiner.

## Modo de sistema inteiro

Guia e tabela completa: [system-mode.md](system-mode.md#solução-de-problemas). O modo de sistema inteiro é experimental; verificado apenas em um laboratório de contêineres Linux. As situações mais comuns:

| Sintoma | Causa e ação |
|---|---|
| **Helper ausente**: `helper_missing`, código de saída da CLI 11, "the network helper (cirquora-netd) is not reachable" | O helper privilegiado não está instalado, não está em execução ou o caminho do socket é diferente. Nada foi alterado. Instale-o ([system-mode-install.md](../../system-mode-install.md); a tela Home o oferece), inicie o seu serviço ou aponte `CIRQUORA_NETD_SOCKET` para o socket correto. O helper ainda não é distribuído em nenhum pacote: uma compilação a partir do código-fonte precisa fornecer `cirquora-netd` e `cirquora-restore`. |
| **Rede bloqueada**: a Home diz Blocked, os aplicativos estão sem rede | A proteção está ativada e o Tor não está utilizável (nenhuma lane ativa), ou restaram regras de uma falha ou de um daemon que parou enquanto conectado. É o kill switch funcionando, não um bug. Aguarde alguns segundos para as lanes se recuperarem, tente **Refresh circuits** / `cirquora system refresh`, leia `cirquora logs --component system`. Se você só quer a sua rede de volta: **Restore network** (faixa da Home, Settings, bandeja) ou `cirquora system restore`. |
| **Após uma restauração** | O seu IP real fica exposto a todos os aplicativos até você se conectar novamente. Se algo mais ainda bloquear o tráfego, execute `cirquora system restore --dry-run` para ver o que seria removido e verifique se há uma VPN ou um gerenciador de firewall que readiciona regras. |
| **Restauração sem um daemon** | `cirquora system restore` detecta que o daemon não responde e executa por conta própria o código de restauração independente (exige direitos de administrador: `sudo cirquora system restore --yes` no Linux e no macOS, um prompt elevado no Windows). O binário independente `cirquora-restore` faz o mesmo. Se nenhum dos dois conseguir iniciar, veja o `RESTORE.txt` distribuído com a ferramenta de restauração. |
| **C Tor: lista de relays incompleta**: `relay_list_incomplete` | O kill switch deixa o Tor alcançar seus relays por uma lista que o engine anuncia. O Arti anuncia cada relay antes de contatá-lo (exato); o C Tor não consegue, então, com a proteção ativada, a conexão é recusada. Use o Arti (`cirquora config set engine arti`) ou aceite a permissão mais fraca para essa conexão com `cirquora system connect --accept-incomplete-relay-list` (relays ausentes da lista são bloqueados, então a disponibilidade sofre). Veja [relay-allowlist.md](../../relay-allowlist.md). |
| `direct_egress_feature` | Uma configuração enviaria o tráfego do próprio daemon fora do Tor (`geoip_update_via=direct`). Volte-a para `tor`. |
| `protection_unavailable` (código 12) | O helper não consegue instalar nem verificar o kill switch (falta de `nft` ou `pfctl`, permissões, plataforma sem suporte). A conexão é recusada de propósito. |
| Sem internet depois que o daemon ou o app foi parado | Por projeto, com a proteção ativada: um encerramento normal enquanto conectado deixa o kill switch no kernel. Inicie o daemon e conecte, ou restaure. |
| `engine stop` recusado | O modo de sistema inteiro está conectado: execute `cirquora system disconnect` primeiro. |
| Nada funciona, mas a proteção diz Armed | O Tor está ativo, mas o destino usa UDP (QUIC, VoIP), IPv6, ou bloqueia saídas do Tor. UDP e IPv6 são bloqueados por projeto. Tente o site por HTTPS em outro aplicativo. |
| Impressora ou NAS da LAN inacessível | `system.lan_exempt` está desativado, ou o dispositivo está fora das faixas privadas. |
| macOS ou Windows | Os backends nunca foram executados em um sistema real. Trate qualquer problema ali como esperado e use a ferramenta de restauração; relate o que você viu. |

## Estatísticas

- A tela Statistics diz que a coleta está desativada: `cirquora config set stats.enabled true` (ou o bloco de configurações no fim da tela Statistics).
- Cartões vazios: os IPs de saída aparecem depois que as sondas os medem; aguarde alguns minutos após a primeira inicialização.
- "Tor network now: no data": o engine não informou fatos do consenso (o engine mock e um cliente que ainda não fez o bootstrap não informam).
- O tráfego por IP de saída não soma o total: os bytes de um endpoint sem saída medida são contados apenas no total ([como o tráfego é atribuído](statistics.md#como-o-tráfego-é-atribuído-a-um-ip-de-saída)).

## Notas por plataforma

- **macOS**: uma compilação não assinada ou não notarizada é bloqueada pelo Gatekeeper até que você a permita (System Settings -> Privacy & Security). Nenhuma versão está assinada ainda.
- **Windows** *(nunca executado aqui)*: o aplicativo desktop precisa do runtime WebView2; o SmartScreen alerta sobre compilações não assinadas. O pipe IPC usa uma ACL protegida (usuário atual e SYSTEM); apenas a compilação foi verificada.
- **Linux** *(daemon e CLI executados em contêineres; nenhuma sessão de desktop real)*: a compilação desktop precisa das bibliotecas WebKitGTK 4.1 e appindicator; o AppImage precisa do FUSE (ou de extração).

## FAQ

Movido para [faq.md](faq.md): o que o Cirquora é, garantias de unicidade, limites, backends, segurança e privacidade, plataformas e atualizações.

## Como relatar um bug

Abra uma issue com: SO e versão, a saída de `cirquora version`, o engine (Arti ou C Tor), o que você fez e as linhas relevantes de `cirquora logs` ou do pacote **Export diagnostics** (revise-o primeiro; ele contém o estado do engine, configurações e eventos recentes, mas nenhum tráfego ou senha). Para problemas de segurança, siga [SECURITY.md](../../../SECURITY.md) e não abra uma issue pública.
