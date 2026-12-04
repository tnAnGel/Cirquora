> Traduzido do original em inglês; em caso de divergência, prevalece a versão em inglês.

# Primeiros passos

O Cirquora está em **pré-alfa e ainda não tem versões publicadas**: você o compila a partir do código-fonte. Esta página leva você de um checkout limpo até um proxy local funcionando. Apenas o macOS (Apple Silicon) foi verificado para o aplicativo desktop; o daemon e a CLI também foram executados em contêineres Linux; para os outros sistemas, os passos são o que a documentação das ferramentas de build indica, marcados como não testados.

## Conteúdo

- [O que você precisa](#o-que-você-precisa)
- [Instalação por sistema operacional](#instalação-por-sistema-operacional)
- [Caminho 1: aplicativo desktop](#caminho-1-aplicativo-desktop)
- [Caminho 2: daemon e CLI](#caminho-2-daemon-e-cli)
- [Docker](#docker)
- [Executar como serviço (systemd)](#executar-como-serviço-systemd)
- [Sua primeira requisição](#sua-primeira-requisição)
- [Onde ficam os dados](#onde-ficam-os-dados)
- [Desinstalação](#desinstalação)
- [Próximos passos](#próximos-passos)

## O que você precisa

| Ferramenta | Versão | Para |
|---|---|---|
| Rust | stable (veja `rust-toolchain.toml`); MSRV 1.94 | tudo |
| Node.js | LTS atual | interface desktop |
| Tauri CLI | `^2` (`cargo install tauri-cli --version "^2" --locked`) | aplicativo desktop |
| binário `tor`, >= 0.4.7 | opcional | somente se você escolher o backend C Tor |
| `curl` | qualquer | testar o proxy |

O backend padrão é o **Arti**, que já vem compilado; não é necessário instalar o Tor separadamente.

## Instalação por sistema operacional

| SO | Status | Observações |
|---|---|---|
| macOS (Apple Silicon) | **Verificado** (plataforma de desenvolvimento) | Xcode Command Line Tools. O daemon, a CLI e uma compilação debug do desktop foram executados. macOS Intel: não testado. |
| Linux (x86_64, ARM64) | Daemon e CLI executados em contêineres Debian 12 (Arti real; x86_64 sob emulação); aplicativo desktop iniciado sob Xvfb; **nenhuma sessão de desktop real** | Uma toolchain C e `pkg-config`; o aplicativo desktop também precisa dos pacotes de desenvolvimento WebKitGTK 4.1, libsoup 3, librsvg e appindicator (veja os [pré-requisitos do Tauri 2](https://v2.tauri.app/start/prerequisites/)). O daemon e a CLI não precisam de pacotes de GUI. |
| Windows 10/11 (x86_64, ARM64) | Apenas compilação cruzada, **nunca executado** | MSVC Build Tools e o runtime WebView2 para o aplicativo desktop. O transporte IPC por named pipe nunca foi executado no Windows. |

Os instaladores pré-compilados (DMG, NSIS, MSI, AppImage, DEB, RPM) são alvo do workflow de release, mas **nenhuma versão foi publicada**. Veja [installing.md](installing.md) para a matriz de verificação e [release-process.md](../../release-process.md).

Obtenha o código-fonte:

```sh
git clone <repository-url> Cirquora
cd Cirquora
```

## Caminho 1: aplicativo desktop

```sh
cd apps/desktop/ui && npm ci          # once
cd ../src-tauri
cargo install tauri-cli --version "^2" --locked   # once
cargo tauri dev                       # development window
cargo tauri build                     # platform bundle (see docs/building.md)
```

0. Opcional: a primeira tela é a **Home**. Escolha *Proxy pool* e pressione **Connect** para iniciar o engine e os seus proxies em um único passo. *Whole system* exige o helper privilegiado e é experimental ([system-mode.md](system-mode.md)).
1. Abra **Overview** e pressione **Start engine**. O Arti faz o bootstrap em alguns segundos a menos de um minuto na primeira execução.
2. Abra **Proxies -> New proxy**, dê um nome, pressione **Suggest free port** e crie. Para um pool inteiro, use a seta ao lado de **New proxy** -> **New group of proxies...** e crie até 200 de uma vez (veja [criando um pool](user-guide.md#criando-um-pool)).
3. Pressione o ícone de play na linha dele. O status passa por Starting, Ready, Healthy; o IP de saída e o país aparecem após a primeira sonda.
4. Copie o endpoint (`127.0.0.1:PORT`) do menu da linha ou do inspetor e use-o como proxy SOCKS5 ou HTTP.

Modo de execução (Settings -> General): **Desktop** para todos os endpoints quando você fecha a janela; **Background** inicia um daemon que os mantém em execução, e a janela passa a conversar com ele por IPC. A mudança vale a partir da próxima inicialização. Para o tour completo, veja o [guia do usuário](user-guide.md).

## Caminho 2: daemon e CLI

```sh
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon          # foreground; Ctrl-C or `cirquora daemon stop` to stop
```

Em outro terminal:

```sh
alias cirquora=target/release/cirquora
cirquora status
cirquora config import pool.json        # create endpoints from a profile (see below)
cirquora start --all                    # also starts the Tor engine if it is stopped
cirquora list
```

`start --all` imprime uma linha por endpoint (`ok    pool-1 (127.0.0.1:10801) -> ready`); alguns segundos depois, `list` os mostra como `healthy` com país de saída, IP de saída e `unique`. Rotacione um com `cirquora rotate pool-1`. Os comandos desta seção e da [referência da CLI](cli.md) foram executados contra um daemon real (engine mock, IPs de saída falsos).

A CLI não tem um comando "criar endpoint": os endpoints são criados na interface ou importando um perfil. Um perfil mínimo com três endpoints:

```json
{"schema_version":1,"proxies":[
 {"id":"p1","name":"pool-1","listen_ip":"127.0.0.1","listen_port":10801,"protocol":"socks5"},
 {"id":"p2","name":"pool-2","listen_ip":"127.0.0.1","listen_port":10802,"protocol":"socks5"},
 {"id":"p3","name":"pool-3","listen_ip":"127.0.0.1","listen_port":10803,"protocol":"http_connect"}]}
```

Valide-o antes com `cirquora config validate pool.json` ou `config import pool.json --dry-run`. Os campos do perfil estão na [referência de configuração](configuration.md). As portas devem ser 1024 ou maiores.

As flags do daemon são `--data-dir`, `--engine`, `--tor-bin`, `--socket`, `--log` (sintaxe RUST_LOG). O daemon, a CLI e o aplicativo desktop respeitam todos o `CIRQUORA_SOCKET` (precedência: a flag `--socket`, depois a variável, depois o padrão por usuário), de modo que uma única variável exportada mantém os três de acordo. O engine usa por padrão o que está salvo nas configurações (Arti em uma instalação nova). Para usar o backend C Tor, veja [Escolhendo um backend](#escolhendo-um-backend).

### Escolhendo um backend

```sh
cirquora config set engine c_tor     # or: arti
```

O C Tor precisa de um binário `tor` instalado separadamente (0.4.7 ou mais recente; `brew install tor`, `apt install tor`, ...). O Cirquora o procura, nesta ordem, em `cirquora-daemon --tor-bin PATH` (use com `--engine ctor`, que escreve o engine sem o sublinhado), na variável de ambiente `CIRQUORA_TOR_BIN` (um caminho absoluto para um executável que não seja gravável por todos) e depois no `PATH`. Se ele não existir, o engine termina em *Failed* ao iniciar, por exemplo `engine error: tor binary /nonexistent/tor: No such file or directory`, e o `cirquora status` mostra isso; os endpoints permanecem parados até você corrigir e iniciar o engine novamente. Pare e inicie o engine (ou reinicie o daemon) depois de alterá-lo. O C Tor mantém seu estado em `<data_dir>/ctor`. As diferenças estão na [comparação](README.md#arti-vs-c-tor) do README.

## Docker

```sh
docker build -t cirquora-daemon .
docker run -d --name cirquora --read-only --cap-drop ALL \
  --tmpfs /run/cirquora:uid=10001,gid=10001,mode=0700 \
  --tmpfs /tmp \
  -v cirquora-data:/var/lib/cirquora cirquora-daemon
docker exec cirquora cirquora --socket /run/cirquora/cirquora.sock status
```

A imagem roda como uid 10001, usa `/var/lib/cirquora` como diretório de dados e `/run/cirquora/cirquora.sock` como socket, e tem um `HEALTHCHECK` que executa `cirquora status`. Um exemplo de arquivo Compose é [`deploy/docker-compose.example.yml`](../../../deploy/docker-compose.example.yml).

**Acessando os endpoints a partir do host.** Os endpoints escutam em `127.0.0.1` *dentro do contêiner*, que o host não alcança. Para usá-los a partir do host, você precisa dar ao endpoint um endereço de escuta fora do loopback com `allow_external: true` e uma entrada `auth` (a senha é lida do chaveiro ou de `CIRQUORA_SECRET_<REF>`, veja [configuração](configuration.md#segredos)), publicar a porta e **vincular a porta publicada ao loopback do host** (`-p 127.0.0.1:10801:10801`). Não publique portas de proxy em todas as interfaces. A imagem Docker foi compilada e testada em smoke test uma vez com o engine mock (agora apenas para desenvolvimento); executá-la contra o Tor real em um contêiner não foi verificado aqui.

## Executar como serviço (systemd)

[`deploy/cirquora.service`](../../../deploy/cirquora.service) é uma unit de exemplo endurecida: usuário dedicado `cirquora`, `StateDirectory`, um `RuntimeDirectory` para o socket, opções de sandboxing. Ela **não foi executada em um host systemd real**. Revise-a, instale o binário no caminho usado em `ExecStart` e ajuste.

## Sua primeira requisição

Use `socks5h` (o `h` faz o curl enviar o nome do host ao proxy, de modo que o DNS seja resolvido no relay de saída):

```sh
curl --socks5-hostname 127.0.0.1:10801 https://check.torproject.org/api/ip
# {"IsTor":true,"IP":"..."}
```

Para um endpoint HTTP CONNECT: `curl -x http://127.0.0.1:10803 https://api.ipify.org`. Mais receitas (navegadores, Python, Node, proxychains, contêineres) estão em [using-with-other-software.md](using-with-other-software.md).

## Onde ficam os dados

| SO | Diretório de dados padrão |
|---|---|
| macOS | `~/Library/Application Support/Cirquora` |
| Linux | `$XDG_DATA_HOME/cirquora` (geralmente `~/.local/share/cirquora`) |
| Windows | `%APPDATA%\Cirquora` |

Substitua com `CIRQUORA_DATA_DIR` ou com o `--data-dir` do daemon. Ele contém `cirquora.db` (configurações, endpoints, grupos, log de atividade limitado), o estado do engine (`arti/` ou `ctor/`), `api-token` (somente se a API estiver habilitada) e, no aplicativo desktop, `shell.json`. O socket IPC fica em um local de runtime por usuário (ou em `--socket`). `cirquora config path` mostra a visão da CLI sobre esses caminhos; observe que ela não conhece um daemon iniciado com um `--data-dir` personalizado.

## Desinstalação

Pare o daemon (`cirquora daemon stop`), apague o aplicativo e o diretório de dados. As senhas dos listeners armazenadas no chaveiro do SO usam o nome de serviço `dev.cirquora.app`; apague essas entradas separadamente.

## Próximos passos

- [Guia do usuário](user-guide.md): todas as telas (Home, Lanes, Statistics, ...), IPs de saída únicos e rotação, perfis geográficos.
- [Modo de sistema inteiro](system-mode.md) (experimental): envia o computador inteiro pelo Tor com um kill switch. Exige um helper privilegiado; verificado apenas em um laboratório de contêineres Linux, nunca no macOS nem no Windows.
- [Usando o pool com outros softwares](using-with-other-software.md).
- [Solução de problemas e FAQ](troubleshooting.md).
