> Traduzido do original em inglês; em caso de divergência, prevalece a versão em inglês.

# Perguntas frequentes

Respostas curtas com um ponteiro para a página que traz o detalhe. Para sintomas e correções, veja a [solução de problemas](troubleshooting.md). O Cirquora está em pré-alfa e foi verificado apenas no macOS.

## Conteúdo

- [O que é](#o-que-é)
- [IPs de saída e rotação](#ips-de-saída-e-rotação)
- [Pools e limites](#pools-e-limites)
- [Backends: Arti e C Tor](#backends-arti-e-c-tor)
- [Segurança e privacidade](#segurança-e-privacidade)
- [Modo de sistema inteiro e estatísticas](#modo-de-sistema-inteiro-e-estatísticas)
- [Usando](#usando)
- [Plataformas e atualizações](#plataformas-e-atualizações)

## O que é

**O que o Cirquora faz?** Ele executa um pool de endpoints de proxy locais (SOCKS5 ou HTTP CONNECT em `127.0.0.1:PORT`) que enviam o tráfego pelo Tor, tenta dar a cada endpoint um IP de saída diferente e permite obter um novo IP para um endpoint com um clique ou comando. Veja o [README](README.md).

**Isto é uma VPN?** No modo padrão de pool de proxies, não: somente os programas que você aponta para um endpoint usam o Tor, nada mais é tocado e não há kill switch. O **modo de sistema inteiro** (whole-system mode) experimental envia todo o tráfego TCP do computador pelo Tor com um kill switch, mas é verificado apenas em um laboratório de contêineres Linux, nunca no macOS nem no Windows, e não é o Tor Browser ([system-mode.md](system-mode.md), [modelo de segurança](security.md)).

**É o Tor Browser?** Não. Ele não tem resistência a fingerprinting de navegador; é um pool de proxies para programas. Veja [usando com outros softwares](using-with-other-software.md).

**É um produto oficial do Tor Project?** Não. "Tor" é uma marca registrada do Tor Project, Inc.

## IPs de saída e rotação

**Os IPs de saída têm unicidade garantida?** Não. O Tor não garante saídas distintas. Com **unique exit** ativado (o padrão), o Cirquora mede o IP de saída de cada endpoint e, se outro endpoint em serviço o compartilhar, rotaciona esse endpoint (até 8 tentativas). Se não conseguir, o endpoint é marcado como **Degraded** e informa isso. Veja o [guia do usuário](user-guide.md#ips-de-saída-únicos-e-rotação).

**Como obtenho um novo IP?** **New IP** em uma linha, no inspetor, no menu de ações em massa ou na paleta de comandos; `cirquora rotate <name|id>`, `--group <g>` ou `--all`; `POST /v1/proxies/{id}/rotate` na [API HTTP](../../api.md). Apenas os endpoints escolhidos mudam. As conexões existentes mantêm o circuito antigo; as novas conexões usam o novo.

**Um endpoint pode rotacionar por conta própria?** Sim: defina um intervalo de **IP rotation** (de 30 s a uma semana) no endpoint ou no seu grupo. Os endpoints **Sticky** nunca rotacionam sozinhos e nunca cedem em um conflito de unicidade.

**O IP que o meu programa vê difere do que o Cirquora mostra.** O IP exibido é o resultado da própria sonda do Cirquora pela chave de isolamento do endpoint; o Tor pode usar outro circuito para as suas conexões. Veja a [solução de problemas](troubleshooting.md#o-ip-que-eu-vejo-difere-do-informado-pelo-cirquora).

**Posso escolher o país de saída?** Sim, por endpoint ou grupo (lista de permissão, lista de exclusão, **strict**). O Arti usa um país por endpoint; o C Tor suporta listas de forma nativa. Veja a [política geográfica](configuration.md#política-geográfica-e-perfis-geográficos).

**De onde vêm país, cidade e ASN?** De bancos de dados MaxMind GeoLite2 que o Cirquora baixa na primeira execução e mantém atualizados por conta própria, pelo Tor por padrão. As consultas são locais; nenhum serviço de consulta é contatado. Veja o [banco de dados GeoIP](configuration.md#banco-de-dados-geoip).

## Pools e limites

**Quantos endpoints posso executar?** O limite padrão é 1000 (`limits.max_endpoints`, 1-10000). Todo endpoint com tráfego usa circuitos na rede pública do Tor, e as saídas nos países escolhidos são finitas; portanto, use o mínimo de que precisar. Medições: [performance.md](../../performance.md).

**Como crio muitos endpoints?** Desktop: a seta ao lado de **New proxy** -> **New group of proxies...** (1-200 de uma vez, portas atribuídas em ordem). Headless: escreva um [perfil](configuration.md#perfis) e execute `cirquora config import`. Veja [criando um pool](user-guide.md#criando-um-pool).

**Como entrego o pool inteiro a outro programa?** Proxies -> Actions -> **Export pool as list...** (linhas URL ou `host:port`, copiar ou salvar como arquivo). Veja [usando com outros softwares](using-with-other-software.md#obtendo-a-lista).

## Backends: Arti e C Tor

**Arti ou C Tor?** O Arti vem compilado, não precisa de nada instalado e é o padrão. O C Tor controla um binário `tor` instalado separadamente (0.4.7 ou mais recente) e suporta listas de permissão e exclusão de vários países de forma nativa. Comparação: [Arti vs C Tor](README.md#arti-vs-c-tor) no README.

**Como uso o C Tor?** Instale o `tor` (`brew install tor`, o pacote da sua distribuição), deixe-o localizável no `PATH` ou defina `CIRQUORA_TOR_BIN=/absolute/path/to/tor` (flag do daemon `--tor-bin`), depois `cirquora config set engine c_tor` (ou Settings -> Tor Engine) e reinicie o engine. Veja [primeiros passos](getting-started.md#escolhendo-um-backend) e a [solução de problemas](troubleshooting.md#c-tor-binário-tor-não-encontrado).

**Posso usar bridges ou obfs4?** Hoje, não no Cirquora. **Serviços onion (.onion)?** Não habilitado nesta compilação.

## Segurança e privacidade

**Ele registra o meu tráfego?** Não. O log de atividade contém apenas eventos do Cirquora, nunca destinos ou conteúdo, e as exportações de diagnóstico não contêm segredos.

**Ele "liga para casa"?** Não há telemetria nem analytics. A atividade de rede é o tráfego do Tor, a sonda de saída (uma requisição HTTP simples a um serviço de eco de IP pelo Tor) e o download do banco de dados GeoIP (pelo Tor por padrão). Quando o updater estiver ativo (veja [plataformas e atualizações](#plataformas-e-atualizações)), o app desktop também busca um pequeno manifesto de atualização por HTTPS, na inicialização e diariamente, a menos que você o desative em Settings -> About; o daemon e a CLI nunca fazem isso.

**Onde as senhas são armazenadas?** As senhas dos listeners nunca são gravadas no banco de dados, nos perfis nem nos logs. Elas ficam no chaveiro do SO (serviço `dev.cirquora.app`) ou, para daemons headless, em variáveis de ambiente `CIRQUORA_SECRET_<REF>`. Veja [segredos](configuration.md#segredos).

**Posso acessar os endpoints a partir de outra máquina?** Somente com a adesão explícita a **Allow external access** mais nome de usuário e senha, e você deve adicionar uma regra de firewall. O padrão é apenas loopback.

**A API HTTP está ligada?** Não. Ela vem desativada por padrão e existe apenas em daemons compilados com a feature `http-api`. Veja [api.md](../../api.md).

## Modo de sistema inteiro e estatísticas

**O que é o modo de sistema inteiro?** Um botão na Home que envia todo o tráfego TCP do computador pelo Tor, responde ao DNS pelo Tor e bloqueia UDP e IPv6, sem configurar cada programa. Ele executa de 8 a 22 identidades Tor ("lanes") e exige um pequeno helper privilegiado. Experimental. [Guia](system-mode.md).

**O que é a IP exposure protection?** Um kill switch no firewall do sistema operacional, ativado por padrão: se o Tor parar de funcionar, os seus aplicativos ficam sem rede em vez de usar a sua conexão real. Ela é medida a partir das regras reais, sobrevive a falhas e desativá-la exige uma confirmação. [Detalhes](system-mode.md#a-ip-exposure-protection-explicada).

**A minha internet sumiu.** Provavelmente a proteção: o Tor está inutilizável, ou o daemon parou enquanto conectado. Pressione **Restore network** (ou `cirquora system restore`, que funciona sem o daemon). [Recuperação](system-mode.md#recuperação-como-reaver-a-rede).

**Posso usá-lo com o C Tor?** Com a proteção ativada, uma conexão com o C Tor é recusada porque a sua lista de relays é incompleta; use o Arti ou aceite uma permissão mais fraca para uma conexão ([relay-allowlist.md](../../relay-allowlist.md)).

**É seguro usar no macOS ou no Windows?** Ainda não. Esses backends compilam e passam em testes com fixtures, mas nunca foram executados em um sistema real.

**O que o Statistics registra?** Os IPs de saída que os seus endpoints e lanes usaram, tráfego por hora e por saída, mudanças de identidade e resultados de sondas, localmente. Nunca destinos, portas nem endereços de clientes. Você pode desativá-lo, encurtar a retenção, exportar e limpar ([statistics.md](statistics.md)).

## Usando

**Por que `socks5h` e não `socks5`?** O `socks5h` envia o nome do host ao proxy, de modo que o DNS é resolvido no relay de saída. Veja [regras que importam](using-with-other-software.md#regras-que-importam).

**O UDP funciona?** Não. Os endpoints fazem proxy apenas de TCP (SOCKS5 CONNECT; sem UDP ASSOCIATE nem BIND). No modo de sistema inteiro, o UDP (QUIC, VoIP, jogos) é bloqueado e o IPv6 é bloqueado por padrão.

**O que acontece quando fecho a janela?** No modo de execução **Desktop**, todos os endpoints param. No modo **Background**, um daemon os mantém em execução; Settings -> General tem **Stop background service**. **Close to tray** (desativado por padrão) oculta a janela em vez de encerrar. Veja os [modos de execução](user-guide.md#modos-de-execução-desktop-e-background).

**Posso automatizar com scripts?** Sim: a [CLI](cli.md) (`--json` em todos os comandos) e, opcionalmente, a [API HTTP](../../api.md).

## Plataformas e atualizações

**Quais plataformas funcionam?** O macOS (Apple Silicon) está totalmente verificado para o pool de proxies. No Linux, o daemon e a CLI foram executados em contêineres (arm64 e x86_64 emulado) e o app desktop iniciou sob Xvfb; não há teste em um desktop real. O Windows foi compilado de forma cruzada e nunca executado. Modo de sistema inteiro: apenas o laboratório de contêineres Linux; os backends de macOS e Windows nunca foram executados em um sistema real. Relatos são bem-vindos; veja [CONTRIBUTING.md](../../../CONTRIBUTING.md).

**Como as atualizações são entregues?** Hoje você recompila a partir do código-fonte; nenhuma versão foi publicada. O app desktop contém um updater assinado (Settings -> About -> Updates: **Check now**, verificação automática, canal Stable ou Beta) que nunca instala sem a sua confirmação e verifica uma assinatura contra uma chave embutida no app. Ele permanece inativo até a primeira versão assinada (então informa "Updates are not available in this build"), portanto trate-o como **chegando com a 1.0**. O daemon e a CLI nunca verificam atualizações. Detalhes: [configuração](configuration.md#atualizações-aplicativo-desktop), [installing.md](installing.md), [changelog](../../../CHANGELOG.md).
