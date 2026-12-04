# Instalando o Cirquora

Original em inglês: [INSTALL.md](../../../INSTALL.md)

Há dois caminhos: baixar um arquivo pronto na página de Releases (o mais fácil) ou compilar você mesmo a partir do código-fonte. Escolha um.

> O Cirquora está em beta (0.9.8). Os instaladores não são assinados, então o macOS e o Windows vão mostrar um aviso na primeira execução. Isso é esperado, e o passo 3 do primeiro caminho mostra como contornar.

## Conteúdo

- [Caminho 1 baixar uma versão](#caminho-1-baixar-uma-versão)
- [Caminho 2 compilar a partir do código-fonte](#caminho-2-compilar-a-partir-do-código-fonte)
  - [macOS](#macos)
  - [Linux](#linux)
  - [Windows](#windows)
- [Execute e confira se funciona](#execute-e-confira-se-funciona)
- [Somente linha de comando (sem janela)](#somente-linha-de-comando-sem-janela)
- [Algo deu errado](#algo-deu-errado)
- [Desinstalar](#desinstalar)

## Caminho 1 baixar uma versão

1. Abra a [página de Releases](https://github.com/tnAnGel/Cirquora/releases) e pegue a versão mais recente. Se a página estiver vazia, ainda não há versão publicada: use o [Caminho 2](#caminho-2-compilar-a-partir-do-código-fonte).
2. Em **Assets**, baixe o arquivo para o seu sistema:

   | Sistema | Arquivo |
   |---|---|
   | macOS, Apple Silicon (M1 em diante) | `cirquora-<version>-macos-arm64.dmg` |
   | macOS, Intel | `cirquora-<version>-macos-x86_64.dmg` |
   | Windows 10/11 | `cirquora-<version>-windows-x86_64-setup.exe` |
   | Linux, Debian/Ubuntu | `cirquora-<version>-linux-x86_64.deb` (ARM: `linux-arm64`) |
   | Linux, Fedora/openSUSE | `cirquora-<version>-linux-x86_64.rpm` |
   | Linux, qualquer | `cirquora-<version>-linux-x86_64.AppImage` |

   Não sabe qual é o seu Mac? Menu Apple → **Sobre Este Mac**: "Apple M1/M2/M3…" significa arm64, "Intel" significa x86_64.
3. Instale. Como o arquivo não é assinado, o sistema pede uma confirmação, só uma vez:
   - **macOS:** abra o DMG, arraste o Cirquora para Aplicativos e tente abri-lo. Quando o macOS recusar, vá em **Ajustes do Sistema → Privacidade e Segurança**, role para baixo e clique em **Abrir Mesmo Assim**. Se ele disser que o app está "danificado", execute isto uma vez no Terminal e abra de novo:
     ```sh
     xattr -dr com.apple.quarantine /Applications/Cirquora.app
     ```
   - **Windows:** execute o instalador. Quando aparecer "O Windows protegeu o computador", clique em **Mais informações → Executar assim mesmo**.
   - **Linux:** para um `.deb`, execute `sudo apt install ./cirquora-<version>-linux-x86_64.deb`. Para um `.rpm`, execute `sudo dnf install ./cirquora-<version>-linux-x86_64.rpm`. Para um AppImage, torne-o executável e inicie-o:
     ```sh
     chmod +x cirquora-<version>-linux-x86_64.AppImage
     ./cirquora-<version>-linux-x86_64.AppImage
     ```
4. Opcional: confira o download. Coloque o `SHA256SUMS` da mesma versão ao lado do arquivo e execute `shasum -a 256 -c SHA256SUMS --ignore-missing` (macOS) ou `sha256sum -c SHA256SUMS --ignore-missing` (Linux). Os detalhes e o método para Windows estão em [docs/installing.md](../../installing.md).

## Caminho 2 compilar a partir do código-fonte

Você vai usar um terminal. No macOS é o **Terminal** (Aplicativos → Utilitários), no Windows o **Prompt de Comando** ou o PowerShell, no Linux o que você tiver. Copie os comandos um a um; linhas que começam com `#` são comentários.

### O que você precisa antes

| Ferramenta | Versão | Como obter |
|---|---|---|
| Git | qualquer | macOS: vem com as Command Line Tools abaixo. Linux: `sudo apt install git`. Windows: `winget install Git.Git`. |
| Rust | 1.94 ou mais recente | [rustup.rs](https://rustup.rs): execute o instalador de uma linha mostrado lá e abra um novo terminal. Confira com `rustc --version`. |
| Node.js | 20.19 ou mais recente, ou 22 LTS | [nodejs.org](https://nodejs.org) (o botão LTS). Confira com `node --version`. O Node 18 não funciona. Só o aplicativo desktop precisa dele. |

Depois, as partes de sistema de cada SO.

### macOS

```sh
xcode-select --install            # compiladores e git; pule se disser que já está instalado
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
scripts/build.sh --yes
```

O `--yes` deixa o script instalar sozinho as ferramentas de build que faltam (a ferramenta do Tauri e as dependências web). A primeira compilação demora, porque tudo é compilado do zero (15 a 30 minutos é normal). O script mostra uma barra de progresso em vez da saída da compilação; o log completo de cada etapa fica em `dist/logs/`.

Resultado: `dist/<version>/macos-<arch>/` contém o app (`Cirquora.app` e um `.dmg`), a ferramenta de linha de comando `cirquora` e o `cirquora-daemon`. Abra o app com um duplo clique ou pelo terminal:

```sh
open dist/*/macos-*/Cirquora.app
```

### Linux

Instale primeiro os pacotes de compilação (Debian/Ubuntu; para outras distribuições veja [docs/building.md](../../building.md)):

```sh
sudo apt update
sudo apt install -y git curl build-essential pkg-config libwebkit2gtk-4.1-dev \
  libayatana-appindicator3-dev librsvg2-dev libgtk-3-dev libssl-dev libxdo-dev patchelf
```

Depois compile:

```sh
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
scripts/build.sh --yes
```

Resultado: `dist/<version>/linux-<arch>/` contém `.deb`, `.AppImage` (e `.rpm` se o `rpm` estiver instalado), `cirquora` e `cirquora-daemon`. Instale o `.deb` como no Caminho 1 ou execute o AppImage.

Não precisa de janela (um servidor, por exemplo)? Então não precisa dos pacotes GTK nem do Node. Veja [Somente linha de comando](#somente-linha-de-comando-sem-janela).

### Windows

O Windows ainda não foi testado, então este caminho pode precisar de pequenos ajustes. Avise se algo falhar.

1. Instale o **Visual Studio Build Tools** com a carga de trabalho "Desenvolvimento para desktop com C++":
   ```bat
   winget install Microsoft.VisualStudio.2022.BuildTools
   ```
   O Windows 11 já tem o runtime do WebView2; o Windows 10 pode precisar obtê-lo da [Microsoft](https://developer.microsoft.com/microsoft-edge/webview2/).
2. Instale o Rust (use a toolchain MSVC, que é a padrão) e o Node.js como na tabela acima, e abra um **novo** Prompt de Comando.
3. Compile:
   ```bat
   git clone https://github.com/tnAnGel/Cirquora.git
   cd Cirquora
   scripts\build.bat --yes
   ```
   Resultado: `dist\<version>\windows-<arch>\` com o instalador (`.exe`, `.msi`), `cirquora.exe` e `cirquora-daemon.exe`. As compilações para Windows não têm o modo de sistema inteiro, só o pool de proxies.

Se a compilação parar com o erro "caminho muito longo", ative os caminhos longos uma vez com `git config --global core.longpaths true` e clone em uma pasta curta, como `C:\src`.

### Outras opções de compilação

```sh
scripts/build.sh --list                          # o que este computador consegue compilar
scripts/build.sh --component daemon,cli          # só as partes de linha de comando (sem Node, sem pacotes de GUI)
scripts/build.sh linux-x86_64 --component daemon,cli   # compilação cruzada para outro sistema
scripts/build.sh check                           # formatação, lint e todos os testes
```

Mais: [docs/building.md](../../building.md) e [docs/cross-compilation.md](../../cross-compilation.md).

## Execute e confira se funciona

1. Inicie o app. Em **Proxies → New proxy**, crie um proxy e inicie-o (ou clique em **Connect** em **Home**). Espere até o status ser *Running* e ele mostrar um IP de saída e um país.
2. Copie o endereço dele (por exemplo `127.0.0.1:45801`) e teste no terminal:
   ```sh
   curl --proxy socks5h://127.0.0.1:45801 https://check.torproject.org/api/ip
   ```
   A resposta deve conter `"IsTor":true`. O `h` em `socks5h` é importante: ele faz a resolução de nomes também passar pelo Tor.
3. Para usá-lo em um navegador ou em qualquer outro programa, configure o mesmo endereço SOCKS5 nas configurações de proxy desse programa. Veja [docs/using-with-other-software.md](../../using-with-other-software.md).

O **modo de sistema inteiro** (todo o tráfego do computador) é experimental e exige a instalação única de um helper com senha de administrador. Leia antes [docs/system-mode.md](../../system-mode.md). Ele foi verificado só no Linux; não conte com ele no macOS nem no Windows por enquanto.

## Somente linha de comando (sem janela)

Para um servidor ou um teste rápido, você não precisa do app desktop:

```sh
git clone https://github.com/tnAnGel/Cirquora.git
cd Cirquora
cargo build --release --locked -p cirquora-daemon -p cirquora-cli
target/release/cirquora-daemon &         # inicia em segundo plano neste terminal
target/release/cirquora status
```

Para executá-lo como serviço: [systemd e Docker em docs/getting-started.md](../../getting-started.md).

## Algo deu errado

| Sintoma | Solução |
|---|---|
| `command not found: cargo` ou `rustc` | Abra um **novo** terminal depois de instalar o Rust, ou execute `source ~/.cargo/env`. |
| `rustc` antigo demais, "requires rustc 1.94" | `rustup update stable` |
| Erros do Node ou do Vite como `styleText is not a function` | O Node é antigo demais. Instale o Node 20.19+ ou o 22 LTS. |
| Linux: `Package webkit2gtk-4.1 was not found` | Faltam os pacotes GTK/WebKit do passo do Linux. |
| macOS: o app "está danificado" ou "não pode ser aberto" | O comando `xattr` ou **Abrir Mesmo Assim**, no Caminho 1, passo 3. |
| A compilação falhou no meio | Abra o log indicado no erro, `dist/logs/<step>.log`; as últimas linhas mostram o motivo. Execute o script de novo: as partes concluídas são reaproveitadas. |
| Falta de memória durante a linkedição | Feche outros programas; com menos de 8 GB de RAM, compile só `--component daemon,cli`. |

Mais: [docs/troubleshooting.md](../../troubleshooting.md). Se continuar travado, abra uma [issue](https://github.com/tnAnGel/Cirquora/issues) com o SO, o comando e as últimas linhas do log.

## Desinstalar

Apague o app do jeito habitual (Aplicativos no macOS, *Aplicativos* no Windows, `sudo apt remove cirquora` no Linux). Se você instalou o serviço em segundo plano do modo de sistema inteiro, remova-o antes em **Settings** no app, ou execute `cirquora system restore` e veja os passos exatos em [docs/installing.md](../../installing.md#uninstalling). Seus dados (proxies e estatísticas) ficam na pasta de dados do usuário indicada ali; apague-a para uma limpeza completa.
