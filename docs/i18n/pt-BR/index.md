> Traduzido do original em inglês; em caso de divergência, prevalece a versão em inglês.

[English](../../README.md) · [简体中文](../zh-CN/README.md) · [Русский](../ru/README.md) · [Español](../es/README.md) · **Português (Brasil)** · [Français](../fr/README.md) · [Deutsch](../de/README.md) · [日本語](../ja/README.md) · [한국어](../ko/README.md)

# Documentação do Cirquora

O Cirquora é um orquestrador multiplataforma para um pool de proxies Tor locais (SOCKS5 e HTTP CONNECT) com IPs de saída distintos, um "New IP" com um clique e controle de país de saída por endpoint, além de um modo de sistema inteiro (whole-system mode) experimental com kill switch. Está em pré-alfa: o pool de proxies foi verificado no macOS (e, sem interface, em contêineres Linux); o modo de sistema inteiro é experimental e foi verificado apenas em um laboratório de contêineres Linux. Comece pelo [README do projeto](README.md) para a visão geral, o diagrama de arquitetura e os limites honestos.

> Nota: no original em inglês este índice é `docs/README.md`; nesta tradução ele se chama `index.md`, porque `README.md` neste diretório é a tradução do README da raiz do projeto.

## Leia nesta ordem

| Se você quer... | Leia |
|---|---|
| Compilar e executar pela primeira vez | [Primeiros passos](getting-started.md) |
| Conhecer todas as telas (Home, Lanes, Overview, Proxies, Groups, Locations, Statistics, Activity, Settings), IPs únicos, rotação, perfis geográficos | [Guia do usuário](user-guide.md) |
| Enviar o computador inteiro pelo Tor (experimental), entender a proteção, recuperar a rede | [Modo de sistema inteiro](system-mode.md), [instalação do helper](../../system-mode-install.md), [aplicativo desktop](../../system-mode-desktop.md) |
| Ver o que o Cirquora registra sobre o seu uso (e o que nunca registra) | [Estatísticas](statistics.md) |
| Ligar o pool a curl, navegadores, Python, Node, proxychains, aplicativos Docker | [Usando o pool com outros softwares](using-with-other-software.md) |
| Automatizar com scripts | [Referência da CLI](cli.md), [API HTTP](../../api.md), [OpenAPI](../../openapi.yaml) |
| Consultar uma configuração ou um campo de perfil | [Referência de configuração](configuration.md) |
| Resolver um problema | [Solução de problemas](troubleshooting.md) |
| Obter respostas rápidas (unicidade, limites, backends, privacidade, atualizações, modo de sistema inteiro) | [FAQ](faq.md) |
| Entender como funciona | [Arquitetura](architecture.md), [arquitetura do modo de sistema](../../system-mode-architecture.md), [design-notes.md](../../design-notes.md) |
| Avaliar a segurança | [Modelo de segurança](security.md), [modelo de ameaças do modo de sistema](../../system-mode-threat-model.md), [SECURITY.md](../../../SECURITY.md) |
| Contribuir | [Guia de desenvolvimento](../../development.md), [Building](../../building.md), [Compilação cruzada](../../cross-compilation.md), [Fuzzing](../../fuzzing.md), [CONTRIBUTING](../../../CONTRIBUTING.md) |
| Publicar uma versão | [Processo de release](../../release-process.md), [Instalação e matriz de verificação](installing.md), [CI](../../ci.md), [Updater](../../updater.md), [Notas de build do Windows](../../windows-build-notes.md) |
| Ver o que está pronto e o que falta | [Roadmap](../../roadmap.md) |

## Modo de sistema inteiro (experimental)

| Documento | Conteúdo |
|---|---|
| [system-mode.md](system-mode.md) | Guia do usuário: como funciona, ativação, proteção, lanes, configurações, limites, recuperação. Começa com o que está e o que não está verificado |
| [system-mode-install.md](../../system-mode-install.md) | Instalação do helper em cada SO, privilégios, rearmamento na inicialização, a ferramenta de emergência `cirquora-restore` |
| [system-mode-desktop.md](../../system-mode-desktop.md) | Tela Home, bandeja, notificações, regras de encerramento, empacotamento do helper |
| [system-mode-architecture.md](../../system-mode-architecture.md) | O orquestrador: máquina de estados, ordem de conexão, laço da allow-list de relays, tratamento de drift, invariantes |
| [system-mode-threat-model.md](../../system-mode-threat-model.md) | Catálogo de vazamentos, invariantes, limites honestos |
| [system-mode-linux.md](../../system-mode-linux.md) | Backend Linux e o laboratório Docker de vazamentos (a única plataforma verificada por execução) |
| [system-mode-macos.md](../../system-mode-macos.md), [system-mode-windows.md](../../system-mode-windows.md) | Backends de macOS (pf, utun) e Windows (WFP, Wintun): apenas compilados e testados em dry-run; checklists de aceitação |
| [relay-allowlist.md](../../relay-allowlist.md) | Quais relays o engine informa ao firewall (Arti exato, C Tor parcial) |

## Referência e evidências

| Documento | Conteúdo |
|---|---|
| [Notas do backend Arti](../../arti-backend-notes.md) | Capacidades, limites, resultados de testes reais e as medições do pool de saídas únicas |
| [Notas do backend C Tor](../../ctor-backend-notes.md) | Modelo de processo, seleção de saída por endpoint, limites, verificação real |
| [Soak results](../../soak-results.md) | Rampa de capacidade com Tor real (10, 25, 50 endpoints) e um mini-soak de 12 a 15 minutos; bugs encontrados. Sem resultado de 24 h |
| [Unicidade](../../uniqueness.md) | Modelo e medições de quão bem se sustentam os "IPs de saída distintos" |
| [Desempenho](../../performance.md) | Metodologia de benchmark e resultados com backend mock (não é desempenho do Tor) |
| [Estatísticas](statistics.md) | Descrição do recurso de estatísticas |
| [Verificação no Linux](../../linux-verification.md) | Build x86_64 (emulado), pacotes, instalações em contêineres limpos, imagem Docker, systemd |
| [Verificação no macOS](../../macos-verification.md) | DMG, assinatura, instância única |
| [notas de build do Windows](../../windows-build-notes.md) | O Windows é apenas compilado de forma cruzada; nunca foi executado |
| [Acessibilidade](../../accessibility.md) | Verificações WCAG 2.2 AA e problemas em aberto da interface desktop |
| [CSP](../../csp.md) | Content Security Policy da interface desktop |
| [Updater](../../updater.md) | Design de atualização automática assinada; inativo até que as chaves sejam configuradas |
| [Roadmap](../../roadmap.md) | Fases, o que está pronto, o que falta |
| [Changelog](../../../CHANGELOG.md) | O que mudou |



## Terminologia

Estes termos nunca são intercambiáveis no código, na interface nem nos documentos do Cirquora: **endpoint de proxy** (proxy endpoint; um listener local), **cliente Tor** (Tor client; a instância compartilhada do engine), **circuito** (circuit; um caminho por relays do Tor), **fluxo** (stream; uma conexão com proxy), **relay de saída** (exit relay; o último relay), **IP de saída** (exit IP; o que o destino enxerga; uma observação). Veja [architecture.md](architecture.md#terminologia).

## Traduções

O inglês é a fonte. As traduções espelham esta árvore em `docs/i18n/<code>/` para `zh-CN`, `ru`, `es`, `pt-BR`, `fr`, `de`, `ja`, `ko`; elas podem ficar defasadas em relação ao texto em inglês, que prevalece em qualquer diferença. As capturas de tela em `docs/assets/` são compartilhadas.

## Convenções

- Os fatos medidos são rotulados com o que foi medido, onde e como; as plataformas não testadas dizem isso.
- As capturas de tela vêm do backend de desenvolvimento da interface e mostram dados de exemplo, a menos que uma legenda diga o contrário.
- Não é um produto oficial do Tor Project; "Tor" é uma marca registrada do Tor Project, Inc.
