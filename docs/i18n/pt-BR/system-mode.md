> Traduzido do original em inglês; em caso de divergência, prevalece a versão em inglês.

# Modo de sistema inteiro (guia do usuário)

O modo de sistema inteiro (whole-system mode) envia **todo o tráfego TCP deste computador** pelo Tor, responde ao DNS pelo Tor e, com a
**IP exposure protection** (proteção contra exposição de IP) ligada, bloqueia a rede em vez de recorrer a uma conexão direta.
Ele fica ao lado do modo mais antigo de **pool de proxies** (endpoints de proxy locais que os aplicativos optam por usar).

Projeto: [system-mode-architecture.md](../../system-mode-architecture.md).
O que ainda pode vazar: [system-mode-threat-model.md](../../system-mode-threat-model.md). Instalação do helper:
[system-mode-install.md](../../system-mode-install.md).

## Conteúdo

- [Status: o que está verificado e o que não está](#status-o-que-está-verificado-e-o-que-não-está)
- [Como funciona](#como-funciona)
- [Ativando](#ativando)
- [A IP exposure protection explicada](#a-ip-exposure-protection-explicada)
- [Lanes](#lanes)
- [Configurações](#configurações)
- [Linha de comando e API](#linha-de-comando-e-api)
- [Limites: o que não protege](#limites-o-que-não-protege)
- [Solução de problemas](#solução-de-problemas)
- [Recuperação: como reaver a rede](#recuperação-como-reaver-a-rede)

## Status: o que está verificado e o que não está

| Parte | Verificado por execução | Não verificado |
|---|---|---|
| Daemon, IPC, integração com a CLI (connect, lanes, estatísticas com fontes `lane:N`, bloqueio/recuperação, restore, validação das configurações, `helper_missing`, desligamento, auto-connect) | Sim: testes do daemon com o backend de helper **mock**, um TUN em memória e um engine Tor mock (sem nenhuma mudança real de rede) | - |
| Tor real (Arti) pelo orquestrador com o helper mock e um TUN em memória | Sim, uma execução cuidadosa (veja as notas de desenvolvimento) | Um soak longo |
| Firewall/roteamento/DNS do Linux (nftables, roteamento por política) | Sim, em um laboratório de contêineres (veja [system-mode-linux.md](../../system-mode-linux.md)) | Prova por captura de pacotes para cada caminho de vazamento; corridas na inicialização/atualização |
| Backends de macOS (pf, utun, `networksetup`) e Windows (WFP, Wintun) | Apenas compilados, dry-run e testes unitários | **Nunca executados contra um sistema real**. Não confie neles ainda |
| Entrega do dispositivo TUN do helper ao daemon | Sim (unix): os testes do daemon usam o `NetdClient` real sobre um socket unix real contra o servidor do helper com o backend mock: o descritor chega como `SCM_RIGHTS`, é adotado e é obtido de novo depois que o helper recriou o TUN | Um daemon com o helper privilegiado real em uma máquina real (nunca executado); o provedor de data pipe do Windows (`HelperPipeProvider`) compila, mas nunca foi executado |

Uma execução real (RUN, 2026-12-04): o engine Arti real na rede pública do Tor, o helper netd **mock** (sem mudança de firewall, rota ou DNS
na máquina), um TUN em memória, a CLI `cirquora` contra o daemon em processo
(`cargo run -p cirquora-daemon --example live_system_cli`). Oito lanes estavam todas ativas cerca de 16 s depois do comando connect, o
estado passou por `degraded (2/8)` e depois `connected`, uma requisição HTTP buscada por TUN -> pilha -> lane -> Tor respondeu `HTTP/1.1 200 OK`,
o helper mock estava limpo após `disconnect`. Saída da CLI ao final da execução (os IPs de saída são saídas reais do Tor):

```console
$ cirquora system status
Mode:         whole-system
State:        connected
Protection:   on (armed, traffic flows through Tor)
Lanes:        8 alive of 8
Exit countries: AT, DE, FR, NL, SE, UA, US
Latency:      3046 ms (median of live lanes)
Flows:        0 active
Traffic:      in 888 B, out 56 B
Blocked UDP:  0 packet(s) (Tor cannot carry UDP)
$ cirquora system lanes
LANE  STATE    EXIT IP          CC  LATENCY  FLOWS  IN     OUT   IP AGE  DUP
0     healthy  192.42.116.143   NL  3276 ms  0      888 B  56 B  15s     -
1     healthy  185.220.101.169  DE  3088 ms  0      0 B    0 B   15s     -
2     healthy  109.70.100.13    AT  2034 ms  0      0 B    0 B   16s     -
3     healthy  203.55.81.1      FR  2324 ms  0      0 B    0 B   16s     -
4     healthy  204.8.96.168     US  3005 ms  0      0 B    0 B   16s     -
5     healthy  193.218.118.128  UA  3460 ms  0      0 B    0 B   12s     -
6     healthy  171.25.193.132   SE  4768 ms  0      0 B    0 B   15s     -
7     healthy  45.66.35.40      NL  1671 ms  0      0 B    0 B   14s     -
```

"Suportado" significa que um relatório de testes o comprova. No momento da escrita, nenhuma plataforma está comprovada para uso diário. Trate o modo
de sistema inteiro como **experimental**.

## Como funciona

```
 applications ──TCP──▶ TUN device ──▶ userspace TCP stack ──▶ lane (one of 8-22 Tor identities) ──▶ Tor ──▶ exit
      │                                   │
      └──DNS (port 53)─────────────────▶ answered by Cirquora through Tor (the exit resolves names)
```

* O **daemon** roda sem direitos de administrador. Toda mudança de rede (regras de firewall, TUN, rotas, resolvedor)
  é feita pelo pequeno **helper** privilegiado `cirquora-netd`, o único processo que pode fazê-lo. O daemon o alcança por
  um socket local (padrão `/run/cirquora-netd/netd.sock` no Linux, `/var/run/cirquora-netd/netd.sock` no macOS,
  `\\.\pipe\cirquora-netd` no Windows; substitua com a variável de ambiente `CIRQUORA_NETD_SOCKET`).
* **A ordem é um invariante**: as regras de bloqueio são instaladas primeiro, depois o TUN e as rotas, e só então
  o tráfego passa pelo Tor. A desconexão é o inverso. Não há nenhum momento intermediário em que o tráfego direto
  seja permitido.
* O UDP não pode ser transportado pelo Tor e é bloqueado (o contador "Blocked UDP" no status mostra quanto). O IPv6 é
  bloqueado por padrão.
* A saída vê nomes, não endereços IP: quando um aplicativo resolveu um nome pelo Cirquora, a conexão é
  feita ao **nome** na saída.

## Ativando

1. **Instale o helper uma vez** (exige direitos de administrador; o app explica isso na primeira conexão). Veja
   [system-mode-install.md](../../system-mode-install.md). Sem ele, todo comando de sistema falha com o erro
   `helper_missing` e **nada é alterado**.
2. Inicie o daemon (`cirquora-daemon`, ou o app desktop, que o embute).
3. Conecte:

   ```console
   $ cirquora system connect              # whole-system, 12 lanes (or the saved count), protection ON
   $ cirquora system connect --lanes 16
   $ cirquora system status
   ```

   O `connect` retorna quando as regras e o TUN estão instalados **e medidos**, e então aguarda as lanes. A tela inicial
   do app desktop faz o mesmo com o seu grande botão único.
4. Opcional: `auto_connect` (configuração `system.auto_connect`) restaura o modo de sistema inteiro quando o daemon inicia, se
   o sistema inteiro foi o último modo em que você se conectou.

O modo salvo (`system.mode`) é o último modo em que você se conectou (o botão do desktop e o `auto_connect` o reutilizam; o comando IPC `system_connect` sem um modo também); `cirquora system connect --mode proxy-pool` inicia o
engine e todos os endpoints de proxy configurados (sem necessidade de helper).

## A IP exposure protection explicada

A proteção é um **kill switch** no firewall do sistema operacional. Enquanto o modo de sistema inteiro está ligado e a
proteção está **ligada** (o padrão):

* o único tráfego autorizado a sair diretamente da máquina é o loopback, o dispositivo TUN, a rede local (se
  `lan_exempt`) e as próprias conexões do Cirquora com os relays do Tor;
* quando o Tor não está utilizável (iniciando, travou, todas as lanes mortas), o helper **bloqueia o túnel também**. Os seus aplicativos
  ficam então simplesmente sem rede ("Blocked"). Isso é a proteção funcionando, não um bug. O seu endereço IP real não é
  mostrado a ninguém;
* o estado é **medido** a partir das regras reais, nunca presumido. Se as regras não puderem ser instaladas ou verificadas, a conexão
  falha e não afirma sucesso;
* as regras vivem no kernel do sistema operacional. Elas **sobrevivem a uma falha do app, do daemon ou do helper** e (por
  projeto) a um encerramento normal do daemon enquanto conectado: a máquina permanece bloqueada até você conectar de novo, desconectar ou
  executar `cirquora system restore`. O daemon registra isso ao parar e o status mostra a proteção como `blocking`.

Com a proteção **desligada**: as falhas do Tor não bloqueiam nada; você vê um aviso e, após um período de tolerância, o túnel
é derrubado para que o tráfego direto funcione. **O seu endereço IP real fica então exposto sempre que o Tor estiver fora do ar.** Desligá-la
exige sempre uma confirmação explícita (`--yes` na CLI, um diálogo no app) e é recusado enquanto a rede está
bloqueada porque o Tor não está saudável (restaure a rede em vez disso).

As mudanças enquanto conectado se aplicam sem intervalo: ligar a proteção arma as regras primeiro; desligá-la as remove
com o túnel ainda transportando tráfego.

## Lanes

Uma **lane** é uma identidade Tor permanente deste modo: seus próprios circuitos e, na medida em que o Tor permite, seu próprio IP de saída. Você escolhe
de **8 a 22** lanes (padrão 12); valores fora da faixa são rejeitados em todo lugar (configurações, IPC, CLI, interface). As novas conexões TCP
são distribuídas entre as lanes ativas (`sticky`: o mesmo destino mantém a mesma lane; ou `round_robin`). Uma lane morta
é substituída por uma nova identidade com uma pausa exponencial. As lanes são vigiadas por sondas ativas; todo campo exibido
(IP de saída, país, latência) é medido.

Estado: **Connected** = todas as lanes ativas, **Degraded** = algumas ativas, **Blocked** = nenhuma ativa (a proteção bloqueia).
`cirquora system refresh [lane...]` ("New IP") dá uma nova identidade às lanes escolhidas ou a todas; duas lanes ainda podem acabar com
o mesmo IP de saída, o que é sinalizado como `DUP` (o Tor decide as saídas; a unicidade é de melhor esforço).

## Configurações

`cirquora config get system` / `cirquora config set system.<field> <value>` (ou a tela Settings). Perfis importados
nunca as alteram.

| Campo | Padrão | Significado |
|---|---|---|
| `mode` | `proxy_pool` | Último modo escolhido |
| `ip_protection` | `true` | O kill switch |
| `lanes` | 12 | 8-22 |
| `dispatch` | `sticky` | `sticky` ou `round_robin` |
| `lane_rotation_secs` | nenhum | Substitui a identidade de cada lane com esta frequência (no mínimo 60) |
| `lan_exempt` | `true` | Faixas privadas contornam o Tor e o bloqueio |
| `ipv6` | `block` | `block` ou `route` |
| `udp` | `block` | Somente `block` |
| `exit_countries` | vazio | Lista de permissão de países de saída para todas as lanes |
| `auto_connect` | `false` | Conecta na inicialização do daemon |

Aplicados **ao vivo** enquanto conectado: `lanes`, `dispatch`, `lane_rotation_secs` (um novo pool é iniciado e trocado quando
passa a atender; sem intervalo). Aplicados na **próxima conexão**: `ipv6`, `udp`, `lan_exempt`, `exit_countries`. `ip_protection` muda
por `system protection on|off` (edições de configuração que a desligariam enquanto conectado são recusadas).

### Outro uso de rede do daemon

Tudo o mais que o daemon faz na rede também passa pelo Tor neste modo. A única exceção é a atualização do banco de dados GeoIP
quando você mesmo define `geoip_update_via` como `direct`: isso conectaria **diretamente** (o helper permite o tráfego do próprio daemon) e
mostraria o seu IP real ao host do GeoIP. Com a proteção **ligada**, o daemon, portanto, **recusa**: o `connect` falha com
`direct_egress_feature` (nada é instalado), alterar a configuração enquanto conectado mostra o mesmo erro no status, e a
própria conexão do atualizador é recusada. Com a proteção **desligada**, ele apenas avisa no log de atividade a cada conexão e a cada atualização
desse tipo. Deixe no padrão `tor`.

### Engines Tor com uma lista de relays incompleta (C Tor)

O kill switch permite as próprias conexões do Tor por identidade de processo e por uma lista de endereços de relays que o engine anuncia
([relay-allowlist.md](../../relay-allowlist.md)). O engine Arti anuncia cada endereço antes de contatá-lo (lista exata). O engine C Tor
não consegue: sua lista é de melhor esforço. Com a proteção ligada, uma conexão com um engine assim é **recusada** (`relay_list_incomplete`).
`cirquora system connect --accept-incomplete-relay-list` (ou `accept_incomplete_relay_list` no comando IPC
`system_connect`) a aceita para aquela conexão: **isso enfraquece o kill switch** (as conexões do Tor com relays ausentes da
lista são bloqueadas pelo firewall, então a disponibilidade sofre; onde a plataforma não consegue identificar o engine por identidade, a permissão é
apenas por destino). Ela nunca é salva e é registrada como aviso; o `auto_connect` nunca a usa.

## Linha de comando e API

```console
cirquora system connect [--mode whole-system|proxy-pool] [--lanes N] [--no-protection] [--accept-incomplete-relay-list] [--no-wait] [--yes]
cirquora system disconnect [--restore-network]
cirquora system status [--json]
cirquora system lanes [--json]
cirquora system refresh [<lane-id>...]
cirquora system restore [--dry-run] [--platform linux|macos|windows] [--yes]
cirquora system protection on|off [--yes]
```

Referência completa: [cli.md](cli.md#cirquora-system). Comandos IPC locais: `system_status`, `system_connect{mode?, accept_incomplete_relay_list?}`,
`system_disconnect{restore_network?}`, `system_restore`, `system_set_protection{enabled, confirmed?}`,
`system_refresh_lanes{ids?}`; eventos (tópico `system`): `system` (`SystemStatus` completo, no máximo 4 por segundo) e
`system_blocked`. Códigos de erro: `helper_missing`, `protection_unavailable`, `confirmation_required`, `wrong_state`,
`netd_failed`, `unsupported`, `relay_list_incomplete`, `direct_egress_feature`, além do usual `invalid_config`. A API HTTP opcional em loopback tem uma rota somente leitura,
`GET /v1/system/status` ([api.md](../../api.md)); a conexão e a chave de proteção deliberadamente não são expostas por HTTP.

### Entrega do TUN e drift

O helper cria a interface TUN (`prepare`); o daemon então recebe o dispositivo de pacotes do helper com a requisição netd
`tun_handoff` (unix: o descritor de arquivo viaja como `SCM_RIGHTS` em uma conexão dedicada, enquadramento `Utun` no macOS e
`Raw` no Linux; `HelperFdSource` em `crates/cirquora-daemon/src/system.rs`). No Windows, o helper mantém a sessão Wintun e
oferece um data pipe autenticado; o daemon o adota com `HelperPipeProvider` (`into_pipe`, apenas verificado em compilação, nunca executado no
Windows). Os testes em memória o substituem por um `MemTun`; um teste do daemon também conduz o cliente real sobre um socket unix real contra
o servidor do helper (backend mock).

O descritor é solicitado novamente sempre que o helper informa um TUN recriado: o controlador executa o `reconcile` do helper
periodicamente (`Timing::reconcile_interval`, 30 s), após um despertar do repouso (salto do relógio) e em
`Manager::system_network_changed()` (para um observador de rede da plataforma, como o shell desktop), repara rotas, DNS e o kill
switch e, após `tun_recreated`, interrompe a pilha e obtém um novo descritor. O helper também executa o seu próprio
laço (`reconcile_secs` em `netd.json`, gravado pelos instaladores como 10 s, com `engine_uids` fixando a conta do engine). No macOS,
o daemon nomeia o dispositivo `utun9` em seu plano (o kernel nomeia os dispositivos utun; o helper recusa um `utun` sem número). Uma chave
de proteção em tempo de execução é lembrada pelo helper, de modo que um reparo posterior funciona também com a proteção desligada.

## Limites: o que não protege

Versão curta; a lista completa está em [system-mode-threat-model.md](../../system-mode-threat-model.md#9-honest-limits-what-whole-system-mode-does-not-do).

* **Não é o Tor Browser.** Os aplicativos mantêm seus fingerprints (user agent, fontes, canvas, TLS, fuso horário, idioma).
  O WebRTC ainda pode revelar endereços de interfaces locais a uma página. Contas conectadas e cookies identificam você seja qual for o IP.
* **Os relays de saída veem destinos e tráfego não criptografado.** Use HTTPS ou outra criptografia de ponta a ponta.
* A **correlação de tráfego** por um adversário que observe as duas pontas não é defendida; mais lanes não mudam isso.
* **O UDP não funciona** (QUIC/HTTP3, VoIP, jogos, NTP fora da LAN) e o **IPv6 é bloqueado** por padrão. Serviços que bloqueiam saídas do Tor
  bloqueiam você.
* **Não protegidos:** máquinas virtuais em modo bridge, outros dispositivos (celulares com tethering neste computador, o roteador) e qualquer coisa
  que não use o caminho de pacotes deste computador. Um administrador local ou um processo executado como a conta do engine
  pode contornar a proteção.
* O seu provedor pode ver que você usa o Tor (as bridges ajudam, mas não o escondem totalmente).

## Solução de problemas

| Sintoma | Causa e ação |
|---|---|
| `helper_missing` / código de saída 11 | O helper de rede não está instalado ou não está em execução, ou o caminho do socket é diferente. Instale-o ([system-mode-install.md](../../system-mode-install.md)) ou defina `CIRQUORA_NETD_SOCKET`. Nada foi alterado. |
| `relay_list_incomplete` | O engine (C Tor) não consegue listar todos os relays que contata e a proteção está ligada. Use o engine Arti ou aceite a permissão mais fraca para uma conexão com `--accept-incomplete-relay-list`. |
| `direct_egress_feature` | Uma configuração enviaria o tráfego do próprio daemon fora do Tor (`geoip_update_via=direct`). Volte-a para `tor` ou desligue a proteção. Nada foi alterado. |
| `protection_unavailable` / código 12 | O helper não consegue instalar nem verificar o kill switch aqui (permissões, falta de `nft`/`pfctl`, plataforma sem suporte). A conexão é recusada de propósito; a mensagem indica a causa. |
| Erro `tun: ...` ao conectar | O dispositivo TUN não pôde ser recebido do helper (a entrega do descritor falhou). A rede permanece bloqueada quando a proteção está ligada; execute `cirquora system restore` ou corrija o helper e conecte de novo. |
| Status `BLOCKED`, aplicativos sem rede | O Tor não está utilizável (nenhuma lane ativa). Isso é a proteção. Aguarde a recuperação (alguns segundos de Tor estável), tente `cirquora system refresh`, verifique `cirquora logs --component system`. Uma rede alterada (novo Wi-Fi) pode levar um momento. |
| O status permanece `connecting (0/N lanes up)` | O cliente Tor está fazendo bootstrap ou não tem rede. Redes bloqueadas podem precisar de bridges (ainda não cobertas por este modo). |
| `wrong_state` / código 13 | O comando não se aplica ao estado (connect já conectado, refresh desconectado, alternar a proteção enquanto ela está mudando). |
| Não é possível parar o cliente Tor | `engine stop` é recusado enquanto o modo de sistema inteiro está conectado: execute `cirquora system disconnect` primeiro. |
| Sem internet depois que o daemon foi parado | Por projeto: com a proteção ligada, um encerramento normal deixa o kill switch no lugar. Inicie o daemon e conecte, ou `cirquora system restore`. |
| Impressora/NAS da LAN inacessível | `system.lan_exempt` está desligado, ou o dispositivo está fora das faixas privadas. |
| Uma VPN está em execução | Não combine dois produtos de túnel; veja o modelo de ameaças V8. |

Logs: `cirquora logs --component system`; com o daemon em primeiro plano, defina `RUST_LOG=debug`.

## Recuperação: como reaver a rede

Em ordem de preferência:

1. `cirquora system disconnect` (o modo normal; ordem inversa, seguro).
2. `cirquora system restore` (emergência): remove todas as regras, rotas, dispositivos TUN e substituições de DNS do Cirquora. É seguro executá-lo a qualquer
   momento, repetidamente. **O seu IP real fica exposto a todos os aplicativos depois disso.** Ele pede confirmação (`--yes` para pular).
   Funciona **sem o daemon**: quando o daemon não responde, o comando executa diretamente o mesmo código da ferramenta independente
   `cirquora-restore` e informa isso (ele então exige direitos de administrador). `--dry-run` imprime o que seria removido e
   não altera nada, sem contatar nada (`--platform` mostra os comandos de outra plataforma).
3. O binário independente `cirquora-restore` (sem daemon, sem precisar do estado do helper; veja [system-mode-install.md](../../system-mode-install.md#5-the-emergency-binary-cirquora-restore)).
4. O app desktop: o botão **Restore network** na faixa de bloqueio e no menu da bandeja.
5. Último recurso, se a máquina não conseguir iniciar a ferramenta de forma alguma: as notas de modo seguro em `RESTORE.txt`, distribuídas com o binário
   de restauração.

Desinstalar o app e o helper também remove todas as regras, rotas e drivers.
