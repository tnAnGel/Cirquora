> Traduzido do original em inglês; em caso de divergência, prevalece a versão em inglês.

# Estatísticas

O Cirquora mantém um pequeno registro local de como você usou o Tor: quais endereços IP de saída (exit IP) ele encontrou e usou, quanto tráfego passou pelo programa e por qual saída, e com que frequência as identidades mudaram. Ele aparece na tela **Statistics** do aplicativo e por meio de `cirquora stats` ([CLI](cli.md#cirquora-stats)). Nada jamais sai da sua máquina.

Esta página descreve o recurso do ponto de vista do usuário.

## O que é coletado

Apenas fatos que foram medidos:

- **Endereços IP de saída do Tor**, encontrados pelas sondas periódicas de saída dos seus endpoints, com país, rede (ASN e organização) e cidade a partir do banco de dados GeoIP local. Para cada saída: primeira e última vez em que foi vista, quantas vezes um endpoint caiu nela, por quanto tempo um endpoint a manteve, bytes de entrada/saída e conexões atribuídos a ela.
- **Tráfego**: bytes de entrada e saída e o número de conexões de clientes, por hora, por endpoint e por IP de saída.
- **Mudanças de identidade**: toda vez que a saída de um endpoint mudou ou a sua identidade foi rotacionada ("New IP", rotação automática, substituição de uma saída duplicada, uma mudança natural de circuito vista por uma sonda).
- **Resultados das sondas**: sucessos, falhas e faixas de latência (até 350 ms, até 800 ms, mais lento).
- **Cliente Tor**: quantas vezes ele ficou pronto e por quantos segundos ficou pronto.
- **Duplicatas**: quantas buscas por saída única terminaram com uma saída duplicada não resolvida.
- **Fatos da rede Tor**, somente quando o engine consegue informar: relays e relays de saída (exit relays) no consenso atual. Caso contrário, a tela diz "no data".

## O que nunca é coletado

- Destinos: nenhum domínio, URL ou endereço IP dos sites que você visita, e nenhuma porta.
- Clientes: nenhum endereço dos programas ou dispositivos que usam o seu proxy.
- Conteúdo do tráfego.
- Qualquer coisa sobre o usuário, a máquina ou a rede fora dos endereços de saída do Tor.

O banco de dados não tem coluna para nenhum desses itens e nenhuma API os aceita. A suíte de testes verifica o arquivo do banco de dados, as exportações, os relatórios e o log de atividade quanto aos endereços de destino e de cliente do tráfego de teste real.

## Como o tráfego é atribuído a um IP de saída

O Tor não informa ao Cirquora qual relay de saída cada conexão individual usou. Por isso, o Cirquora atribui os bytes de um endpoint ao **IP de saída que esse endpoint tinha na última sonda bem-sucedida** (a sonda usa a mesma chave de isolamento do tráfego do endpoint, então mede os mesmos circuitos). Trate o tráfego por IP como "atribuído aproximadamente à última saída medida":

- Logo antes de a saída de um endpoint mudar, os bytes movimentados até então são repassados, de modo que permanecem com a saída antiga.
- Os circuitos podem mudar entre duas sondas; os bytes desse intervalo vão para a saída medida por último.
- Os bytes de um endpoint que ainda não tem uma saída medida (por exemplo, logo após uma inicialização, antes da primeira sonda) são contados nos totais e em um contador separado de *não atribuídos* (unattributed). As somas por IP, portanto, são iguais ao total menos exatamente essa quantidade; nada é adivinhado.
- Os totais são exatos: são iguais aos contadores dos endpoints. Os poucos bytes da verificação local de atividade do próprio daemon em um endpoint estão incluídos nos totais de bytes (cerca de cinco bytes por verificação), mas não na contagem de conexões, que conta apenas conexões de clientes.

"Exit IPs found" é o número de **IPs de saída distintos observados pelas sondas**. O número de relays e de relays de saída no consenso atual é exibido ao lado como informação de contexto, quando o engine a fornece.

## Controles

Na parte inferior da tela **Statistics** (ou com `cirquora config set`):

| Configuração | Padrão | Significado |
|---|---|---|
| `stats.enabled` | ligado | Coleta estatísticas localmente. Desativá-lo interrompe o registro imediatamente; os dados existentes permanecem até você limpá-los. |
| `stats.retention_days` | 365 | Por quanto tempo os dados são mantidos (7 a 3650 dias). As linhas mais antigas são excluídas automaticamente (na inicialização, uma vez por dia e imediatamente quando você encurta o período). |

- **Export** (JSON ou CSV): a tabela de IPs de saída, `cirquora stats export --format csv --out exits.csv`. As células CSV que poderiam ser interpretadas como fórmulas de planilha são neutralizadas.
- **Clear statistics**: exclui tudo (`cirquora stats reset --yes`). O tamanho do banco de dados é limitado pelo período de retenção e por tetos rígidos de linhas, seja qual for o tráfego.

## Para integradores

As estatísticas são agregadas (linhas por hora e por dia), não eventos. O daemon as grava em lotes, sem tocar o caminho do tráfego.

- Comandos IPC (veja `crates/cirquora-ipc/src/proto.rs`): `stats_report {range, exit_sort, limit, tz_offset_minutes}`, `stats_overview`, `stats_exit_ips {sort, limit, offset, search}` (responde `{rows, total}`), `stats_export {format}` (responde `{format, text}`; o daemon recusa exportações acima de 48 MiB), `stats_reset`. Tópico de evento `stats`: `stats_updated`, no máximo uma vez a cada 5 s e somente quando algo foi registrado.
- Comandos do aplicativo desktop: `stats_report`, `stats_overview`, `stats_exit_ips` (somente linhas), `stats_export` (texto), `stats_reset`; evento `cirquora://stats-updated`.
- API HTTP (somente leitura): `GET /v1/stats/overview`, `GET /v1/stats/report?range=` ([API](../../api.md#statistics)).
- Intervalos de tempo: day (intervalos de hora), week (6 horas), month (diário), year (semanal), all (meses do calendário). O mapa de calor usa o deslocamento UTC de quem visualiza (`tz_offset_minutes`; UTC por HTTP).
- As fontes de eventos são os ids dos endpoints e, no modo de sistema, `lane:N`; todas passam pelo registrador único do daemon (`Manager::stats_recorder()`).
