> Traduzido do original em inglês; em caso de divergência, prevalece a versão em inglês.

# Modelo de segurança

O que o Cirquora protege, o que não protege, como as interfaces locais são protegidas e os requisitos de endurecimento com o respectivo status de revisão. Para relatar uma vulnerabilidade: [SECURITY.md](../../../SECURITY.md). Decisões e não objetivos: [design-notes.md](../../design-notes.md#security-boundaries). O catálogo de vazamentos do modo de sistema inteiro: [system-mode-threat-model.md](../../system-mode-threat-model.md).

## Conteúdo

- [O que é e o que não é](#o-que-é-e-o-que-não-é)
- [Ativos e limites de confiança](#ativos-e-limites-de-confiança)
- [Modo de sistema inteiro](#modo-de-sistema-inteiro)
- [Exposição de rede](#exposição-de-rede)
- [Controle local: IPC e API HTTP](#controle-local-ipc-e-api-http)
- [Segredos e privacidade](#segredos-e-privacidade)
- [O shell desktop](#o-shell-desktop)
- [Sondas de saída e o que elas podem e não podem provar](#sondas-de-saída-e-o-que-elas-podem-e-não-podem-provar)
- [Lacunas conhecidas](#lacunas-conhecidas)
- [Requisitos de endurecimento e status](#requisitos-de-endurecimento-e-status)

## O que é e o que não é

O Cirquora executa **endpoints de proxy locais** que enviam tráfego pelo Tor e, como um segundo modo experimental, pode rotear o computador inteiro pelo Tor ([abaixo](#modo-de-sistema-inteiro)). No modo de pool de proxies, ele protege o tráfego dos programas que você configura para usar um endpoint, do modo como o Tor faz: o destino vê o IP de um relay de saída em vez do seu, e o seu provedor de internet vê tráfego Tor em vez do destino.

Ele **não é**:

- (no modo de pool de proxies) uma VPN ou um túnel para todo o sistema; não há kill switch nem proteção contra vazamentos para programas que não usam um endpoint ou que ignoram a configuração de proxy. O modo de sistema inteiro acrescenta ambos, com os limites abaixo;
- o Tor Browser: sem resistência a fingerprinting de navegador, sem isolamento de first-party;
- proteção contra o relay de saída lendo ou alterando tráfego não criptografado (use HTTPS/TLS de ponta a ponta);
- uma forma de esconder da sua rede que você usa o Tor (sem bridges nem transportes plugáveis);
- uma garantia de IPs de saída únicos ou estáveis (melhor esforço; veja os [limites](README.md#como-a-unicidade-funciona-e-seus-limites) no README);
- uma defesa contra malware executado como o seu próprio usuário, ou contra uma máquina comprometida.

## Ativos e limites de confiança

Ativos: o seu IP real (em relação aos destinos), a configuração dos endpoints, as credenciais dos listeners, o canal de controle local. Limites de confiança: outras máquinas na rede; outros usuários locais; páginas web no seu navegador que conseguem alcançar o loopback; a própria rede Tor; os arquivos importados ou compartilhados que você carrega. A tabela de ameaças com mitigações e riscos residuais está em [architecture.md](architecture.md#modelo-de-ameaças-e-limites-de-segurança).

## Modo de sistema inteiro

Decisão e compromissos: [design-notes.md](../../design-notes.md#whole-system-mode). Catálogo de vazamentos, invariantes e limites honestos: [system-mode-threat-model.md](../../system-mode-threat-model.md). Visão do usuário: [system-mode.md](system-mode.md). **Status: experimental.** O backend Linux passou em um laboratório de vazamentos com captura de pacotes em contêineres Docker; os backends de macOS e Windows **nunca foram executados em um sistema real**. Nenhuma revisão de segurança independente cobriu este modo ainda.

- **Separação de privilégios.** O daemon e o app rodam sem privilégios. O único processo privilegiado é o helper `cirquora-netd` (root no Linux, um LaunchDaemon no macOS, um serviço no Windows). Ele escuta em um socket local acessível só ao proprietário (named pipe no Windows), verifica o peer, valida estritamente cada campo do plano, limita a taxa das requisições (operações de emergência são isentas), audita o que faz e roda com um conjunto reduzido de capabilities sob o systemd. A instalação do helper a partir do app desktop não recebe argumentos, verifica o SHA-256 de cada arquivo empacotado contra um hash embutido no executável assinado e eleva privilégios por `pkexec`, `osascript` ou UAC com arrays de argumentos ([system-mode-desktop.md](../../system-mode-desktop.md)).
- **Invariante de ordem.** Primeiro as regras de bloqueio, depois o dispositivo TUN e as rotas, depois o tráfego; a desconexão é o inverso. O motor de planos recusa um plano que viole a ordem. O estado é medido a partir das regras reais (nunca presumido) e uma conexão que não consegue verificar o kill switch falha.
- **Persistência do kill switch.** As regras vivem no kernel e sobrevivem a uma falha do app, do daemon ou do helper; o helper rearma o plano persistido na inicialização e, se não conseguir, instala um default-deny de emergência (falha fechada). O estado persistido traz uma versão de formato e uma época monotônica, de modo que um estado revertido ou de formato mais novo é recusado.
- **Identidade do engine.** O firewall permite as conexões do engine para os relays por identidade de processo (e por uma lista de relays quando não há identidade). Um processo executado como a conta do engine pode contornar a proteção; um administrador local também.
- **Lista de relays.** O Arti anuncia cada relay antes de contatá-lo (exato). O C Tor não consegue, então uma conexão protegida com ele é recusada, a menos que o usuário aceite uma permissão mais fraca para aquela conexão ([relay-allowlist.md](../../relay-allowlist.md)).
- **Sem saída direta.** Com a proteção ativada, configurações que enviariam o tráfego do próprio daemon fora do Tor (a atualização do GeoIP definida como `direct`) fazem o `connect` falhar.
- **Recuperação da rede.** `cirquora system restore` e `cirquora-restore` removem todas as regras, rotas, dispositivos TUN e substituições de DNS e funcionam sem o daemon.
- **O que não oferece.** Sem resistência a fingerprinting de navegador; UDP e IPv6 bloqueados; os relays de saída veem tráfego não criptografado; sem defesa contra correlação de tráfego; outros dispositivos, máquinas virtuais em modo bridge e uma segunda VPN não são cobertos; o uso do Tor é visível ao seu provedor.

## Exposição de rede

- Os endpoints fazem bind em **loopback** por padrão. Fazer bind em outro lugar exige `allow_external: true` **e** autenticação (nome de usuário e senha), aplicada na validação e novamente no momento do bind. A interface pede uma confirmação explícita. As credenciais trafegam em texto claro pela LAN (a senha do SOCKS5 e o HTTP Basic não são criptografados); portanto, use o acesso externo apenas em redes em que você confia e adicione uma regra de firewall.
- Os endpoints em loopback **não são autenticados** por padrão: qualquer usuário ou processo local na máquina pode usá-los e gastar os seus circuitos Tor. Em máquinas compartilhadas, habilite a autenticação no endpoint ou não execute o Cirquora ali.
- Portas abaixo de 1024 são rejeitadas.
- **Falha fechada:** se o engine não estiver Ready, ou se uma política geográfica estrita não puder ser satisfeita, as conexões falham. Não há fallback para conexão direta no código do proxy nem do daemon.
- **Sem DNS local:** os nomes de host são passados ao Tor e resolvidos no relay de saída. Os clientes devem enviar nomes de host (`socks5h`); veja [uso com outros softwares](using-with-other-software.md).
- Os limites de conexões, endpoints e taxa são aplicados com filas limitadas ([configuração](configuration.md#limites-de-recursos)). O servidor SOCKS5 aceita apenas CONNECT; o servidor HTTP aceita apenas CONNECT e rejeita construções de request smuggling.

## Controle local: IPC e API HTTP

- **IPC** entre daemon, CLI e aplicativo: um socket de domínio Unix em um diretório que pertence a você com modo 0700, o socket com modo 0600, uma verificação de uid do peer no accept; no Windows, um named pipe (ACL padrão, **não endurecido**; veja as [lacunas conhecidas](#lacunas-conhecidas)). As mensagens são JSON delimitado por quebras de linha, com tamanho limitado, desserializadas em comandos tipados e validadas com os mesmos validadores de todos os outros pontos de entrada. A autorização é a permissão do SO sobre o socket: qualquer pessoa que consiga abri-lo pode controlar o daemon, inclusive com `shutdown`.
- **API HTTP** (opcional, [api.md](../../api.md)): desativada por padrão e fora das compilações padrão; somente loopback; token bearer com comparação em tempo constante; lista de permissão do cabeçalho `Host` contra DNS rebinding; sem cabeçalhos CORS; corpos JSON limitados e campos desconhecidos rejeitados. O token é um arquivo no diretório de dados (0600 no Unix) ou uma variável de ambiente; enquanto a API estiver ligada, qualquer programa local que possua o token controla os seus endpoints.

## Segredos e privacidade

- As senhas dos listeners ficam no chaveiro do SO (serviço `dev.cirquora.app`) ou, para daemons headless, em variáveis de ambiente `CIRQUORA_SECRET_<REF>` ([configuração](configuration.md#segredos)). Elas nunca aparecem no banco de dados, nas exportações, nos logs, nos diagnósticos nem nos payloads de IPC; um segredo ausente faz o endpoint falhar ao iniciar em vez de iniciar sem autenticação.
- Os logs e o feed de atividade registram apenas eventos do Cirquora. Destinos e conteúdo do tráfego nunca são registrados; padrões de segredos conhecidos são ocultados nos logs e diagnósticos.
- **Sem telemetria**, sem analytics. A única atividade de rede é o tráfego do Tor, a sonda de saída, o download do banco de dados GeoIP (pelo Tor por padrão) e, no app desktop, a verificação de atualização, que fica **inerte até que uma chave de assinatura seja configurada** (nenhuma requisição é feita; [updater.md](../../updater.md)). As estatísticas ficam no banco de dados local e nunca contêm destinos nem endereços de clientes ([statistics.md](statistics.md)). Esta é uma declaração de projeto respaldada por revisão de código; uma captura de pacotes contra um release candidate não foi feita.
- Os perfis importados não podem alterar configurações relevantes para a segurança (engine, API, limites, modo de execução, sinalizador de DNS, telemetria); o importador informa o que ignorou e alerta sobre endpoints que fazem bind externo ou iniciam automaticamente. Mesmo assim, trate perfis de terceiros como não confiáveis.

## O shell desktop

Tauri 2 com um conjunto de capabilities restrito (sem permissão de shell, sistema de arquivos, HTTP, diálogo ou opener para a webview), uma CSP estrita ([csp.md](../../csp.md): `default-src 'none'`, scripts apenas do aplicativo, conexões apenas ao IPC do Tauri), sem conteúdo remoto, argumentos de comando tipados e validados em Rust. Cada comando do app tem a sua própria permissão `allow-<command>`, e um teste mantém a lista de permissões, o arquivo de capabilities e o tratador de comandos em sincronia. O plugin de atualização está compilado, mas inativo até que uma chave pública real seja configurada. A interface é React puro, sem injeção de HTML bruto. Pontos mais fracos conhecidos: a CSP permite um estilo inline com hash, o instalador do helper privilegiado depende do prompt de elevação do sistema operacional (o SMAppService do macOS e o empacotamento assinado não estão implementados), e os comandos do modo de sistema inteiro na webview são tão seguros quanto a própria webview (um XSS equivaleria ao controle do app e, com o helper instalado, da chave de proteção; nenhum foi encontrado).

## Sondas de saída e o que elas podem e não podem provar

Para descobrir o IP e o país de saída de cada endpoint, o Cirquora faz uma pequena requisição **HTTP simples** por esse endpoint a um serviço de eco de IP. Um relay de saída (ou qualquer um depois dele) pode ver e forjar essa resposta; portanto, o IP de saída exibido, o valor medido de `exit_unique` e as decisões baseadas nele são observações, não provas. O país é derivado de GeoIP (o banco MaxMind GeoLite2 local, baixado pelo Tor por padrão; veja a [design-notes.md](../../design-notes.md#geoip-database)) e pode estar errado. As políticas geográficas estritas são impostas pelo engine (e, no C Tor, verificadas contra a saída real do circuito), não pela sonda.

## Lacunas conhecidas

Riscos aceitos e pontos em aberto:

- Named pipe do Windows: uma DACL protegida (usuário atual e SYSTEM) e uma verificação de identidade do servidor (SID) no lado do cliente estão implementadas e compiladas de forma cruzada para x86_64 e arm64, mas nunca foram executadas no Windows.
- O tratamento do diretório do socket Unix aceitava diretórios compartilhados com sticky bit na versão revisada, e o cliente não verifica o uid do servidor.
- A camada de proxy bloqueia por conta própria alvos de loopback, privados, link-local e não especificados (`target_blocked`), além do engine e das políticas de saída; está coberta por testes, mas só é configurável em testes.
- Os listeners em loopback não são autenticados por padrão (hosts multiusuário).
- O Windows nunca foi executado, e o Linux foi executado apenas sem interface em contêineres; o Linux sem Secret Service não consegue armazenar credenciais em um chaveiro.
- Modo de sistema inteiro: backends de macOS e Windows nunca executados em um sistema real; ainda sem revisão independente do modo; resíduos listados no modelo de ameaças (por exemplo, a saída do engine é baseada em processo e não limitada à lista de relays).
- Avisos de dependências: duas vulnerabilidades RustSec em crates transitivos exclusivos do Arti (baixa exposição) e vários avisos de crates sem manutenção são acompanhados em `deny.toml`.

## Requisitos de endurecimento e status

"Revisado" significa que o item foi verificado lendo o código; não é uma prova nem um resultado de teste. Os itens sem essa marca não foram verificados de forma independente. As correções estão listadas no [changelog](../../../CHANGELOG.md).

| Requisito | Status |
|---|---|
| Os endpoints fazem bind em loopback por padrão; o bind externo exige adesão e autenticação, na validação e no bind | Revisado; existem testes unitários |
| Sem fallback para conexões diretas em caso de falha do engine | Revisado |
| Nomes de host nunca resolvidos localmente | Revisado |
| API HTTP opcional desativada por padrão, loopback, token bearer, verificação de Host, sem CORS | Revisado; exercitado ao vivo contra o daemon (401 sem token, 404 para id desconhecido) |
| Limites de conexões, endpoints, paralelismo e filas limitadas | Revisado; teste de flood com backend mock em [performance.md](../../performance.md) |
| Diretório do socket Unix 0700 e socket 0600; tratamento de socket obsoleto; verificação de uid do peer | Revisado (com a lacuna do diretório sticky acima) |
| ACL do pipe do Windows limitada ao usuário atual | Implementado (DACL protegida), apenas verificado em compilação, nunca executado no Windows |
| Requisições IPC tipadas, com tamanho limitado e validadas | Revisado |
| O daemon roda sem privilégios; unit systemd de exemplo com sandbox | `systemd-analyze verify` e uma inicialização em um contêiner Debian 12 com systemd; **não executada** em um host real |
| Modo de sistema inteiro: kill switch medido e não presumido, ordem bloquear-primeiro, falha fechada, sobrevive a falhas, restauração sem o daemon | Linux: verificado por execução em um laboratório de vazamentos em contêineres com um oráculo de captura de pacotes ([system-mode-linux.md](../../system-mode-linux.md)); macOS e Windows: apenas dry-run e testes com fixtures |
| Helper privilegiado: verificação do peer, validação estrita, sem shell, hashes dos arquivos do instalador | Testes unitários e de integração com um backend mock; instalações reais no Linux apenas em contêineres; macOS e Windows apenas raciocinados |
| Tauri: capabilities mínimas, ACL por comando, CSP estrita, sem conteúdo remoto, comandos tipados | Revisado e verificado por testes (sincronia das ACLs, CSP em [csp.md](../../csp.md)); veja os pontos mais fracos acima |
| Segredos no chaveiro, ocultação nos logs e exportações | Revisado |
| Sem telemetria | Revisado no código; nenhuma captura de rede feita |
| Importação: limite de tamanho, verificação de schema, validação antes de aplicar, sem execução de código | Revisado; lista de bloqueio de configurações para campos relevantes à segurança |
| Arrays de argumentos para processos filhos; torrc apenas a partir de valores validados (C Tor) | Descrito em [ctor-backend-notes.md](../../ctor-backend-notes.md); testes offline |
| `unsafe` em Rust somente com justificativa | Nenhum `unsafe` nos crates do repositório no momento da revisão |
| `cargo deny`, `cargo audit`, `npm audit --omit=dev` na CI; Dependabot; lockfiles versionados | Configurado; a CI não rodou em um runner hospedado, as ferramentas foram executadas localmente |
| Artefatos de release com checksums e SBOMs; assinatura quando houver credenciais | Workflow escrito, nunca executado ([release-process.md](../../release-process.md)); ainda não existem certificados nem chaves de atualização |
| Teste de regressão de segurança para cada vulnerabilidade corrigida | Regra de processo |
