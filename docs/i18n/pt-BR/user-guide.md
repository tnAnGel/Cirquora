> Traduzido do original em inglês; em caso de divergência, prevalece a versão em inglês.

# Guia do usuário

Este guia percorre o aplicativo desktop tela por tela e explica as ideias por trás de um pool de proxies com IPs de saída distintos, e o modo de sistema inteiro (whole-system mode) experimental. As mesmas operações existem na [CLI](cli.md). As capturas de tela são feitas com o backend de desenvolvimento da interface (dados simulados e um helper simulado) e são rotuladas como tal.

## Conteúdo

- [Conceitos em um minuto](#conceitos-em-um-minuto)
- [Layout, atalhos, paleta de comandos](#layout-atalhos-paleta-de-comandos)
- [Home](#home)
- [Lanes](#lanes)
- [Overview](#overview)
- [Proxies](#proxies)
- [Criando um pool](#criando-um-pool)
- [IPs de saída únicos e rotação](#ips-de-saída-únicos-e-rotação)
- [Grupos](#grupos)
- [Locais e perfis geográficos](#locais-e-perfis-geográficos)
- [Statistics](#statistics)
- [Activity](#activity)
- [Settings](#settings)
- [Modo de sistema inteiro, proteção e restauração](#modo-de-sistema-inteiro-proteção-e-restauração)
- [Exportando o pool](#exportando-o-pool)
- [Modos de execução: desktop e background](#modos-de-execução-desktop-e-background)

## Conceitos em um minuto

| Termo | Significado |
|---|---|
| **Endpoint de proxy** (proxy endpoint) | Um listener local (`127.0.0.1:PORT`, SOCKS5 ou HTTP CONNECT) ao qual o seu software se conecta. A interface o chama de "proxy". |
| **Cliente Tor** (Tor client) / engine | Uma instância de implementação do Tor (Arti ou C Tor) compartilhada por todos os endpoints. Você a inicia e a para em **Overview**. |
| **Circuito** (circuit) | Um caminho por três relays do Tor, construído pelo engine. Não é exibido por endpoint. |
| **Fluxo** (stream) | Uma conexão TCP com proxy, transportada por um circuito. |
| **Relay de saída** (exit relay) | O último relay de um circuito; ele se conecta ao destino. |
| **IP de saída** (exit IP) | O endereço que o destino enxerga. O Cirquora o mede com uma pequena sonda; é uma observação, não uma promessa. |
| **Chave de isolamento** (isolation key) | Valor por endpoint; fluxos com chaves diferentes nunca compartilham um circuito. "New IP" dá ao endpoint uma nova chave. |

Um endpoint só pode atender tráfego quando o engine está **Ready**. Estados do endpoint: Stopped, Starting, Bootstrapping, Ready, Healthy, Degraded, Recovering, Failed, Stopping. "Em serviço" (serving) significa Ready, Healthy ou Degraded.

## Layout, atalhos, paleta de comandos

Uma barra lateral com nove telas (Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings), uma barra de status (estado do engine, endpoints em execução/total, problemas, conexões, vazão) e uma barra de título com a paleta de comandos, a lista de atalhos e os seletores de tema e idioma. Uma etiqueta amarela "Dev backend" na barra de título indica que a interface está rodando com dados simulados.

| Atalho (Cmd no macOS, Ctrl nos demais) | Ação |
|---|---|
| `Mod+1` ... `Mod+9` | Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings |
| `Mod+K` | Paleta de comandos (navegar, iniciar/parar todos, New IP, exportar pool, tema, idioma, ações do engine) |
| `?` | Lista de atalhos |
| `Mod+N` | New proxy |
| `Mod+B` | Recolher ou expandir a barra lateral |

A interface está disponível em inglês e russo (o idioma segue o do SO na primeira inicialização; altere-o em Settings -> General ou na barra de título). Tema: sistema, claro ou escuro.

## Home

<img src="../../assets/screenshot-home.png" alt="Home" width="720">

*Captura de tela do backend de desenvolvimento: dados simulados e um helper simulado.*

A primeira tela. Ela responde a uma pergunta: "meu tráfego está passando pelo Tor e como eu ligo ou desligo isso?".

- **O que conectar.** Dois cartões: **Whole system** (todo o tráfego TCP deste computador passa pelo Tor, o DNS é resolvido pelo Tor, UDP e IPv6 são bloqueados; exige o helper privilegiado) e **Proxy pool** (inicia seus endpoints de proxy locais; apenas os programas que você aponta para um proxy usam o Tor, nada mais muda). A escolha é salva e reutilizada pelo botão, pela bandeja e por `auto_connect`. Fica bloqueada enquanto há conexão: desconecte para alterá-la.
- **O botão.** Um grande botão **Connect** / **Disconnect** com o estado abaixo: Disconnected, Connecting (com as lanes subindo), Connected, Degraded (algumas lanes fora), Blocked (veja abaixo), Failed. **Options** abre Settings -> Whole-system mode (lanes, proteção e as demais [configurações](configuration.md#configurações-do-modo-de-sistema-inteiro)); **Refresh circuits** dá aos circuitos uma nova identidade (disponível enquanto conectado).
- **Três cartões.** Proxies em execução (ou lanes ativas), países de saída, latência mediana. Todos os valores são medidos.
- **IP exposure protection.** Uma chave (On por padrão) com uma explicação. **Off** pede uma confirmação e diz o que isso expõe. Aplica-se apenas ao modo de sistema inteiro; o modo de pool de proxies nunca altera a sua rede.
- **Primeiro Connect sem o helper.** Um diálogo explica que um pequeno helper privilegiado precisa ser instalado, pede ao sistema operacional direitos de administrador ("Install helper and connect") e não faz nada até você concordar. Veja [instalação do helper](../../system-mode-install.md). Com um backend de desenvolvimento, isso é simulado.
- **Faixa Blocked.** Quando a rede está bloqueada (proteção ativada e Tor inutilizável, ou regras deixadas por uma falha), a faixa informa isso, com **Retry** e **Restore network**. Veja a [recuperação](#recuperação-como-reaver-a-rede).

Fechar a janela nunca desconecta o modo de sistema inteiro. Sair enquanto a proteção está armada é recusado uma vez com um aviso, porque o kill switch permanece no sistema até você desconectar ou restaurar.

## Lanes

<img src="../../assets/screenshot-lanes.png" alt="Lanes" width="720">

*Captura de tela do backend de desenvolvimento: lanes simuladas.*

A tela **Lanes** mostra o modo de sistema inteiro por dentro. Uma **lane** é uma identidade Tor permanente deste modo: seus próprios circuitos e, na medida em que o Tor permite, seu próprio IP de saída. As novas conexões TCP são distribuídas entre as lanes ativas (**sticky**: o mesmo destino mantém a sua lane, ou **round robin**). Cinco cartões: lanes ativas do total, países de saída, latência mediana, pacotes UDP bloqueados (o Tor não consegue transportar UDP) e o estado da proteção lido das regras do firewall. A tabela tem uma linha por lane: estado (Healthy, Starting, Recovering, Failed, Stopped), IP de saída, país, latência, fluxos ativos, bytes de entrada e saída, quando a última sonda foi bem-sucedida, há quanto tempo o IP de saída é mantido, o último erro e um botão **New IP** para aquela lane. Filtros: All, Live, Starting, Failed, Stopped e uma busca por número da lane, IP ou país. **Refresh all** (e o **New IP** por lane) dá novas identidades às lanes; **as conexões em uma lane renovada são encerradas** e precisam se reconectar, e o app pergunta antes de substituir todas as lanes. Uma lane que compartilha seu IP de saída com outra lane ativa é sinalizada como duplicada: o Tor escolhe as saídas, então a unicidade é de melhor esforço aqui também. A tela fica vazia (com uma dica) enquanto o modo de sistema inteiro não está conectado. Os mesmos dados estão em `cirquora system lanes`.

## Overview

<img src="../../assets/screenshot-overview.png" alt="Overview" width="720">

*Captura de tela do backend de desenvolvimento com dados de exemplo.*

Cinco blocos: estado do engine (com a porcentagem de bootstrap), endpoints em execução do total, endpoints com problemas, conexões ativas, vazão (download e upload). Abaixo: **Start engine / Stop engine** e **Refresh circuits** (novos circuitos para novas conexões; as conexões existentes continuam em execução), um pequeno gráfico de tráfego, a saúde dos grupos e os eventos importantes mais recentes com um link para Activity.

Parar o engine para primeiro todos os endpoints.

## Proxies

<img src="../../assets/screenshot-proxies.png" alt="Proxies com o inspetor" width="720">

*Captura de tela do backend de desenvolvimento com dados de exemplo.*

A tabela principal (virtualizada, para continuar responsiva com pools grandes). Colunas: status, nome, grupo, país, endpoint local, IP de saída, latência, uptime, ações da linha; o menu **Columns** adiciona protocolo, conexões, tráfego e última verificação. Um selo **dup** ao lado do IP de saída significa que outro endpoint em serviço tem atualmente o mesmo IP de saída (medido); uma marca de verificação significa único.

- A **busca** corresponde a nome, porta ou IP. Filtros: status (all / running / problems / stopped), país, grupo.
- **Ações da linha**: iniciar ou parar, **New IP** e um menu (reiniciar, editar, copiar endpoint, copiar IP de saída, excluir).
- **Selecione** linhas com as caixas de seleção ou a barra de espaço; o menu **Actions** atua sobre a seleção: iniciar, parar, reiniciar, **New IP for selected**, excluir, **Export selected as list**; e sobre o pool inteiro: **Start all**, **Stop all**, **New IP for all running**, **Export pool as list**.
- **Inspetor** (clique em uma linha): detalhes da conexão, latência, uptime, conexões ativas, tráfego, país e IP de saída, se o IP de saída é único, quando mudou pela última vez, a política geográfica (própria ou herdada), protocolo, grupo, vinculação (binding), início automático, configurações de saída única e de rotação, eventos recentes deste endpoint, e Stop / Restart / New IP / Edit / Delete.
- Teclado: setas para mover, Espaço para selecionar, Enter para editar.

Campos do diálogo de edição: nome, protocolo, porta local (com **Suggest free port**), grupo, endereço de escuta, países de saída (permitir, excluir, estrito), iniciar automaticamente, IP de saída único, rotação de IP e **Allow external access** (veja [Modelo de segurança](security.md); exige credenciais e uma confirmação explícita).

## Criando um pool

**Um a um.** Proxies -> **New proxy** (`Mod+N`; a parte principal do botão dividido cria um proxy, a seta abre **New proxy...** e **New group of proxies...**). Use **Suggest free port** a cada vez; as portas vão de 1024 a 65535 e devem ser únicas.

**Um grupo inteiro de uma vez.** Use a seta ao lado de **New proxy** (ou a paleta de comandos) -> **New group of proxies...**, ou mude o diálogo para **Multiple**. Escolha quantos (1-200, dentro do limite de endpoints), um prefixo de nome, a primeira porta (as portas são atribuídas em ordem, pulando as já usadas), o protocolo, as configurações de saída e de rotação e, opcionalmente, um grupo (nenhum, existente ou novo). Os endpoints em lote são sempre criados em `127.0.0.1` (use um proxy individual para acesso externo). A criação ocorre um a um, com progresso, e pode ser interrompida; se algo falhar, você é informado de quantos foram criados e por quê, e pode mantê-los ou **Delete the created ones**.

**Vários de uma vez a partir de um arquivo.** Escreva um [perfil](configuration.md#perfis) com N endpoints e importe-o: Settings -> Advanced -> **Import...**, ou `cirquora config import pool.json`. Um gerador para 20 portas sequenciais:

```sh
python3 - > pool.json <<'EOF'
import json
print(json.dumps({"schema_version": 1, "proxies": [
    {"id": f"p{i}", "name": f"pool-{i}", "listen_ip": "127.0.0.1",
     "listen_port": 10800 + i, "protocol": "socks5", "auto_start": True}
    for i in range(1, 21)]}))
EOF
cirquora config import pool.json --dry-run && cirquora config import pool.json && cirquora start --all
```

As importações validam primeiro e não alteram nada em caso de erro. Arquivos importados nunca alteram configurações relevantes para a segurança (engine, API, limites, modo de execução); entradas que fazem bind fora do loopback ou que iniciam automaticamente geram avisos.

Depois, use **Start all** (menu Actions) ou `cirquora start --all`. Os endpoints ficam Healthy quando a sonda de saída é bem-sucedida. Com **IPs de saída únicos** ativados (o padrão), o pool converge para IPs de saída distintos nos segundos seguintes até cerca de um minuto; um pool de 20 levou até 73 s no teste real ([medições](../../arti-backend-notes.md)).

Dimensionamento prático: cada endpoint é uma carga real de circuitos na rede Tor. Comece com o que você precisa, não com 1000. Se você precisar de mais endpoints do que as saídas disponíveis para a sua política de país, a unicidade não se sustenta (veja abaixo).

## IPs de saída únicos e rotação

**IP de saída único** (por endpoint, ativado por padrão; o padrão para novos endpoints fica em Settings -> Network). Quando ativado, o Cirquora mede o IP de saída do endpoint e, se outro endpoint em serviço o compartilhar, dá a este endpoint uma nova chave de isolamento e sonda novamente (até 8 tentativas). Se não conseguir um IP único, o endpoint continua ativo, mas passa a **Degraded** com a mensagem "could not obtain a unique exit IP (pool larger than available exits for policy?)".

Isso é de **melhor esforço**. O Tor não garante saídas distintas; veja os limites no [README](README.md#como-a-unicidade-funciona-e-seus-limites).

**New IP.** Disponível em uma linha, no inspetor, nas ações em massa, na paleta de comandos, na CLI (`cirquora rotate <name|id>|--group|--all`) e na API HTTP. Ele dá ao endpoint uma identidade nova, sonda a saída e, se a saída única estiver ativada, repete até que o novo IP seja diferente de todos os outros endpoints em serviço (e do antigo, em melhor esforço). Espera por aproximadamente um minuto; os endpoints que não convergiram são informados como *pending* e continuam em segundo plano. Apenas os endpoints escolhidos mudam; os outros mantêm seus circuitos. As conexões existentes pelo endpoint rotacionado continuam no circuito antigo; as **novas** conexões usam o novo.

**Política de rotação de IP** (endpoint, ou padrão do grupo):

| Modo | Comportamento |
|---|---|
| On demand (padrão) | Muda somente quando você pressiona New IP (ou quando o Tor substitui por conta própria um circuito expirado). |
| Every N seconds | New IP automático por temporizador. Mínimo de 30 s, máximo de uma semana. |
| Sticky | Mantém o IP atual pelo maior tempo possível: nunca é rotacionado pelo Cirquora por conta própria e nunca cede em um conflito de unicidade. O Tor ainda pode substituir um circuito expirado. Um endpoint sticky não pode ter também um intervalo. |

## Grupos

Um grupo compartilha padrões entre endpoints: **política geográfica**, **configurações de recuperação**, **política de rotação** e um valor sugerido de *saída única* usado para preencher previamente novos endpoints. A configuração própria de um endpoint substitui a do grupo (a interface marca as substituições). Cada grupo mostra quantos de seus endpoints estão em execução ou com problemas, com **Start all** e **Stop all** para o grupo. Você pode adicionar endpoints existentes a um grupo, movê-los ou removê-los, renomear ou excluir o grupo; excluir um grupo tira os endpoints do grupo (eles mantêm suas próprias configurações e continuam em execução, mas perdem os padrões do grupo).

Configurações de recuperação: recuperação automática ligada ou desligada, máximo de tentativas (1-100), backoff inicial (no mínimo 100 ms), backoff máximo (no mínimo o inicial). Após o máximo de tentativas, o endpoint permanece **Failed** (circuit breaker) até que você o reinicie.

## Locais e perfis geográficos

**Locations** lista os países de saída, com quantos relays de saída o engine informa no momento e quantos dos seus endpoints saem por lá. A disponibilidade vem do engine; nada é presumido. Se o engine não estiver pronto, a tela informa que a disponibilidade é desconhecida.

Uma **política geográfica** tem uma lista de permissão, uma lista de exclusão e um sinalizador **strict**:

- Permissão vazia = qualquer país (exceto os excluídos).
- **Strict**: se nenhuma saída corresponder, o endpoint falha (código de erro `no_exit_for_policy`, código de saída da CLI 8) em vez de relaxar a regra. Nunca recorre silenciosamente a outra saída.
- Não estrito: o engine pode usar outra saída e registra um aviso.

Um **perfil geográfico** é uma política nomeada e salva. Crie um do zero ou a partir de países selecionados e depois use **Apply** nos endpoints selecionados ou como padrão de um grupo (ele copia a política; edições posteriores no perfil não alteram os endpoints que já o usam).

As diferenças entre backends importam aqui: o Arti suporta um país por fluxo (vários países permitidos são emulados escolhendo um, de modo que um endpoint permanece em um único país) e emula listas de exclusão; o C Tor suporta listas de permissão e exclusão de forma nativa. Veja o [README](README.md#arti-vs-c-tor).

**Dica.** Com uma política estrita de um único país, o número de IPs de saída distintos é limitado pelas saídas disponíveis nesse país. Um teste real com 10 endpoints em `DE` estrito convergiu para 10 IPs únicos (`DE` estrito, uma execução). Um pool maior que o número de saídas no país escolhido não pode ser único; os endpoints excedentes ficam degraded.

## Statistics

<img src="../../assets/screenshot-stats.png" alt="Statistics" width="720">

*Captura de tela do backend de desenvolvimento: dados de exemplo, rotulados "Demo data" no app.*

Um registro local e medido de como você usou o Tor (detalhes e regras exatas: [statistics.md](statistics.md)). Nada sai do seu computador, e destinos e endereços de clientes nunca são registrados.

- **Intervalo:** 24 hours, 7 days, 30 days, Year, All time.
- **Cartões** (alguns com uma pequena tendência): tráfego de entrada e saída, IPs de saída encontrados (distintos, medidos por sondas) com os relays e relays de saída do consenso atual quando o engine consegue informar, países, redes (ASN), conexões, mudanças de identidade (toda vez que um endpoint ou lane recebeu uma nova saída), uptime do cliente Tor, sucesso das sondas, IPs de saída ativos.
- **Gráficos** (SVG, com detalhes ao passar o mouse e uma alternativa **View as table** para cada gráfico): tráfego ao longo do tempo (intervalos de hora, dia ou semana), tráfego por país de saída e por rede (ASN), principais IPs de saída, tráfego por endpoint e lane, a distribuição de latência das sondas, unicidade de IP (mudanças de identidade que terminaram únicas versus uma duplicata remanescente), um mapa de calor de atividade por dia da semana e hora no seu horário local e IPs de saída por período.
- **Tabela de IPs de saída** (todos os IPs de saída desde o início da coleta): ordene por tráfego, vezes usado, tempo mantido ou visto pela última vez; busque por prefixo de IP, país, ASN ou organização; copie um IP; exporte como JSON ou CSV.
- **Configurações e limpeza** ficam em um bloco no fim da tela Statistics: coletar estatísticas ligado ou desligado, retenção em dias (7 a 3650), **Clear statistics**.

O tráfego por IP de saída é aproximado: o Tor não informa qual saída cada conexão usou, então os bytes de um endpoint são atribuídos ao IP de saída que ele tinha na última sonda bem-sucedida. Os totais são exatos. Os mesmos dados: `cirquora stats`, `cirquora stats exits`, `cirquora stats export`.

## Activity

Um log de eventos do Cirquora ao vivo e limitado (engine, proxy, saúde, rotação, armazenamento): nível, componente, mensagem. Busca, filtro de nível (all, info e acima, avisos e erros, somente erros), filtro de componente, pausar e retomar, ir para o mais recente, copiar um evento. **Export diagnostics** gera um pacote sem segredos (estado do engine, configurações, eventos recentes) para relatórios de bug; leia-o antes de compartilhar. O log nunca contém o seu tráfego, destinos ou senhas. O número de linhas mantidas é `limits.log_retention_rows`.

## Settings

Dez seções. Cada campo está documentado na [referência de configuração](configuration.md).

| Seção | Conteúdo |
|---|---|
| General | Idioma, modo de execução, iniciar minimizado, notificações, fechar para a bandeja (desativado por padrão; armazenado pelo app, não no banco de configurações), parar o serviço em segundo plano |
| Appearance | Tema, barra lateral recolhida (aplicados imediatamente) |
| Network | País de saída padrão, IPs de saída únicos por padrão, DNS pelo Tor (veja o aviso abaixo), informações de bind local, **GeoIP database** (status, Check now, atualização automática, caminho de download, ASN e City) |
| Whole-system mode | Lanes (8-22), distribuição (dispatch), rotação de lanes, IP exposure protection, isenção da LAN, IPv6, países de saída, conexão automática (auto-connect) e **Restore network** ([referência de configurações](configuration.md#configurações-do-modo-de-sistema-inteiro)) |
| Tor Engine | Arti, Tor (C) ou Mock, estado do engine, o que o engine escolhido suporta |
| Health Monitoring | Intervalo de verificação, reconexão automática |
| Privacy & Security | Telemetria (desativada de forma permanente), segredos, o modelo de segurança e seus limites |
| Integrations | API HTTP local opcional: ligada/desligada e porta |
| Advanced | Limites de recursos, exportação de perfil (JSON ou TOML) e importação |
| About | Versão, **Updates** (verificar agora, verificação automática, canal Stable ou Beta; inativo até a primeira versão assinada, veja a [configuração](configuration.md#atualizações-aplicativo-desktop)), licença, uso responsável, aviso de produto não oficial, atribuição do GeoLite2 |

As alterações na maioria das seções ficam pendentes: use **Save changes**, **Discard changes** ou **Reset to defaults** no rodapé. Aparência e idioma são aplicados instantaneamente.

### Banco de dados GeoIP

País, rede e (opcionalmente) cidade de cada IP de saída vêm de bancos MaxMind GeoLite2 armazenados no seu computador; nada é consultado online. **Você não precisa fazer nada:** na primeira execução o aplicativo baixa o banco (a barra de status mostra "Downloading GeoIP database…" e Locations diz o mesmo), depois verifica se há um mais novo a cada inicialização e uma vez por dia, instala em segundo plano e avisa uma única vez com uma pequena notificação ("GeoIP database updated automatically", mais uma notificação do sistema se as notificações estiverem ativadas). Settings -> Network -> GeoIP database mostra a data de build, a última verificação e um botão **Check now**. Por padrão o download passa pelo Tor, de modo que o GitHub nunca vê o seu endereço IP; **Direct** é uma adesão explícita que o expõe (a tela avisa você). Se um download falhar, o aplicativo informa o motivo, mantém o banco antigo e tenta de novo por conta própria; enquanto isso, os países de saída vêm do engine Tor. Os dados de GeoIP são estatísticos e podem estar errados, principalmente para cidades.

## Modo de sistema inteiro, proteção e restauração

O modo de sistema inteiro (experimental) envia **todo o tráfego TCP deste computador** pelo Tor sem nenhuma configuração por programa. Guia completo: [system-mode.md](system-mode.md). O essencial:

1. **Instale o helper uma vez.** Tudo o que altera a rede (regras de firewall, dispositivo TUN, rotas, resolvedor) é feito pelo pequeno helper privilegiado `cirquora-netd`; o app e o daemon rodam sem direitos de administrador. O primeiro Connect na **Home** oferece instalá-lo. Sem ele, o Connect falha com `helper_missing` e nada é alterado. Os pacotes do helper ainda não fazem parte de nenhuma versão, veja [system-mode-install.md](../../system-mode-install.md).
2. **Connect** na **Home** (escolha *Whole system*), ou `cirquora system connect`. As regras são instaladas e medidas primeiro, depois o túnel inicia e então o app aguarda as lanes. Estados: *connected* (todas as lanes ativas), *degraded* (algumas), *blocked* (nenhuma, a proteção corta a rede).
3. **IP exposure protection** (ativada por padrão) é um kill switch no firewall do sistema operacional. Se o Tor parar de funcionar, os seus aplicativos ficam **sem rede** em vez de usar silenciosamente a sua conexão real. Isso é a proteção funcionando, não um bug. As regras vivem no kernel: sobrevivem a uma falha do app, do daemon ou do helper, e um encerramento normal do daemon enquanto conectado deixa a máquina bloqueada até você conectar de novo, desconectar ou restaurar. Com a proteção **desativada**, uma falha do Tor expõe o seu endereço IP real; o app pede confirmação todas as vezes.
4. **O que ainda não funciona.** UDP (QUIC, VoIP, jogos, NTP fora da LAN) é bloqueado; IPv6 é bloqueado por padrão; serviços que bloqueiam saídas do Tor bloqueiam você; os aplicativos mantêm seus fingerprints e contas conectadas identificam você seja qual for o IP; outros dispositivos e máquinas virtuais em modo bridge não são cobertos. Veja [os limites](system-mode.md#limites-o-que-não-protege).
5. **Plataformas.** Verificado por execução apenas em um laboratório de contêineres Linux. Os backends de macOS e Windows existem, mas **nunca foram executados em um sistema real**; não confie neles.
6. **C Tor.** Com a proteção ativada, uma conexão com o engine C Tor é recusada (`relay_list_incomplete`) porque ele não consegue listar todos os relays que contata; use o Arti, ou aceite uma permissão de firewall mais fraca para uma conexão na linha de comando ([por quê](../../relay-allowlist.md)).

### Recuperação: como reaver a rede

Em ordem de preferência:

1. **Disconnect** na Home (ordem inversa, seguro).
2. **Restore network**: o botão na faixa Blocked da Home, em Settings -> Whole-system mode e no menu da bandeja, ou `cirquora system restore`. Remove todas as regras, rotas, dispositivos TUN e substituições de DNS instalados pelo Cirquora, pede confirmação, é seguro repetir e **funciona sem o daemon** (o comando então executa por conta própria o código independente do `cirquora-restore` e exige direitos de administrador). Depois disso, o seu IP real fica exposto a todos os aplicativos. `cirquora system restore --dry-run` mostra o que seria removido e não altera nada.
3. A ferramenta independente `cirquora-restore` e as notas de modo seguro `RESTORE.txt` que a acompanham ([system-mode-install.md](../../system-mode-install.md#5-the-emergency-binary-cirquora-restore)).

Desinstalar o app e o helper também remove as regras, rotas e drivers. Sintomas e correções: [solução de problemas](troubleshooting.md#modo-de-sistema-inteiro).

## Exportando o pool

Proxies -> Actions -> **Export pool as list...** (ou a paleta de comandos, ou **Export selected as list...**). Escolha **URL** (`socks5://127.0.0.1:10801`; endpoints HTTP CONNECT são listados como `http://127.0.0.1:10803`), **host:port** (`127.0.0.1:10801`) ou **For apps** e depois copie ou use **Save as file**. As linhas são ordenadas por porta. **For apps** mostra trechos prontos para copiar para curl, Python requests, Node.js, Firefox, Chrome / Edge e proxychains, montados a partir do endpoint com a menor porta (troque a porta para usar outro). Os endpoints que exigem nome de usuário e senha são listados sem credenciais; o diálogo informa quantos, e o trecho traz um espaço reservado `USER:PASS`. As receitas para usar a lista estão em [using-with-other-software.md](using-with-other-software.md).

## Modos de execução: desktop e background

| Modo | Onde o manager é executado | Quando você fecha a janela |
|---|---|---|
| Desktop | Dentro do aplicativo | Os endpoints param |
| Background | Um `cirquora-daemon` iniciado pelo aplicativo | Os endpoints continuam em execução; Settings -> General tem **Stop background service** |

O uso headless é o daemon e a CLI sem o aplicativo. A mudança de modo de execução vale na próxima vez que o aplicativo for iniciado. **Close to tray** oculta a janela em vez de encerrar; no Linux/GNOME a bandeja pode não estar visível, veja a [solução de problemas](troubleshooting.md#a-janela-desaparece-e-não-consigo-trazê-la-de-volta-linux-gnome).
