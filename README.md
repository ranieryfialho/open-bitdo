# Open BitDo

Gerenciador de código aberto para controles 8BitDo no Linux, inspirado no
*8BitDo Ultimate Software V2* (que só existe para Windows). Projeto da
comunidade, **sem vínculo com a 8BitDo**.

Testado em um **8BitDo Ultimate 2 Wireless** por **cabo USB, receptor 2.4G e
Bluetooth**. Outros modelos ainda não são suportados.

| Conexão | Configurar | Bateria | Botões e analógicos ao vivo | Giroscópio e vibração |
|---|---|---|---|---|
| Cabo USB e receptor 2.4G | ✅ | ✅ | ✅ | ✅ |
| Bluetooth | ❌ o controle não responde | ✅ | ✅ | ✅ |

![As telas do Open BitDo: mapeamento, analógicos, gatilhos, vibração, macros, iluminação, movimento e dispositivos](docs/img/tour.gif)

## O que o app faz

| Tela | Recursos |
|---|---|
| Perfis | Os 3 perfis do controle: ler, renomear, criar (copiando outro ou do padrão) e apagar |
| Mapeamento | Função de cada botão, inclusive L4, R4, PL e PR, combinações e turbo |
| Analógicos e gatilhos | Início e fim do curso de cada lado, com visualização ao vivo |
| Vibração | Força de cada motor, com teste |
| Macros | Gravar a partir do controle, editar os passos, repetição, e gravar no controle |
| Iluminação | Modo, cores, intensidade, comportamento ao apertar e velocidade |
| Movimento | Giroscópio como analógico (botão, sensibilidade, zona morta) e alvo para testar |
| Dispositivos | Controles conectados e nível de bateria |

O app lê o controle assim que ele é ligado, mesmo que já esteja aberto.
As mudanças são gravadas no controle assim que você as faz (as macros, ao clicar
em **Gravar no controle**). Antes de cada gravação o app guarda uma cópia em
`~/.local/share/open-bitdo/backups/`, relê o que gravou e desfaz se não
conferir. O botão **Voltar ao que era ao abrir** desfaz os ajustes da sessão.

Temas do app oficial e atualização de firmware não estão implementados.

## Telas

| Botões traseiros | Macros |
|---|---|
| ![Mapeamento dos botões L4, R4, PL e PR](docs/img/traseira.png) | ![Edição dos passos de uma macro](docs/img/macros.png) |
| **Iluminação** | **Movimento** |
| ![Cores e intensidade das luzes dos analógicos](docs/img/iluminacao.png) | ![Giroscópio como analógico, com alvo para testar](docs/img/movimento.png) |

## Como ligar o controle

| Como ligar | Modo | Para que serve |
|---|---|---|
| **Home**, no cabo ou no receptor | Normal (Xbox) | Jogar e configurar pelo app |
| Segurar **B** e apertar **Home** | D-input | Giroscópio bruto, como no Switch (a Steam usa o sensor) |
| Bluetooth | Como o D-input | Jogar sem fio, com giroscópio |

Por Bluetooth o controle não responde aos comandos de configuração (testado), e
no D-input também não há como configurar: o app mostra a
bateria, os botões, os analógicos e o movimento, e testa a vibração. Para
configurar, use o cabo ou o receptor e ligue só com **Home**.

## Instalação

Baixe o arquivo da sua distribuição na página de
[**Releases**](https://github.com/ranieryfialho/open-bitdo/releases/latest):

| Distribuição | Arquivo | Como instalar |
|---|---|---|
| Debian, Ubuntu, Mint, Pop!_OS | `.deb` | `sudo apt install ./open-bitdo_*.deb` |
| Fedora, openSUSE | `.rpm` | `sudo dnf install ./open-bitdo-*.rpm` |
| Arch, Manjaro | `.pkg.tar.zst` | `sudo pacman -U open-bitdo-*.pkg.tar.zst` |
| Alpine | `.apk` | `sudo apk add --allow-untrusted ./open-bitdo_*.apk` |
| Qualquer distribuição | `.AppImage` | `chmod +x` no arquivo e execute |
| Qualquer distribuição | `.flatpak` | `flatpak install ./open-bitdo.flatpak` |
| Qualquer distribuição | `.tar.gz` | extraia e copie `usr/` |

Os pacotes `.deb`, `.rpm`, Arch e Alpine já configuram o acesso ao controle.
No AppImage, no Flatpak e no `.tar.gz`, o app mostra o botão **Configurar
acesso** (pede a senha uma única vez). À mão, é o mesmo que:

```sh
sudo install -m644 packaging/udev/60-open-bitdo.rules /etc/udev/rules.d/
sudo udevadm control --reload && sudo udevadm trigger
```

## Linha de comando

```sh
o8 list               # uma linha por controle
o8 list --interfaces  # todas as interfaces HID (útil em relatos de erro)
o8 battery            # nível de bateria
```

Para diagnóstico e cópias de segurança:

```sh
o8 probe config --save u2.bin     # lê os perfis e guarda uma cópia
o8 config show u2.bin             # decodifica uma cópia salva, sem o controle
```

`o8 write` grava analógicos e a memória de macros pelo terminal; leia o
`--help` de cada comando antes de usar. O app também abre um arquivo `.bin`
salvo (`open-bitdo u2.bin`): nesse caso só o arquivo muda, e a primeira
gravação sobre ele cria uma cópia `.bak`.

## Compilar a partir do código

Precisa de Rust (estável) e dos arquivos de desenvolvimento de fontconfig e xkbcommon:

| Distribuição | Comando |
|---|---|
| Fedora | `sudo dnf install fontconfig-devel libxkbcommon-devel` |
| Debian/Ubuntu | `sudo apt install libfontconfig-dev libxkbcommon-dev` |
| Arch | `sudo pacman -S fontconfig libxkbcommon` |

Em sistemas imutáveis (Bluefin, Silverblue, Bazzite), compile dentro de uma toolbox.

```sh
make run        # build de desenvolvimento do app
make test lint
make packages   # .deb .rpm .pkg.tar.zst .apk em dist/ (usa nfpm ou podman)
make appimage   # precisa do appimagetool
make tarball
make flatpak    # precisa do flatpak-builder (baixa as dependências durante o build)
```

Sem OpenGL utilizável (máquinas virtuais, sessões remotas)? O app reinicia
sozinho com o renderizador por CPU; para forçar:
`SLINT_BACKEND=winit-software open-bitdo`.

## Estrutura

```
crates/core       tipos de domínio e a porta Transport (sem E/S)
crates/protocol   comandos HID por modelo, apoiados em capturas documentadas
crates/hid        adaptador hidraw + bateria via kernel
crates/service    fluxos compartilhados entre CLI e interface
crates/cli        `o8`
app/              interface gráfica em Slint (ui/*.slint)
packaging/        regra udev, atalho, nfpm, AppImage, Flatpak, AUR
docs/protocol/    notas do protocolo
```

As dependências apontam para dentro: `core` ← `protocol`/`hid` ← `service` ← `cli`/`app`.

## Pendências

A lista completa do que falta fazer está em [TODO.md](TODO.md).

## Aviso legal

O protocolo é estudado para interoperabilidade. Este repositório não contém
código, imagens nem firmware da 8BitDo; não adicione nenhum. "8BitDo" é marca
registrada de seu titular e é usada apenas para indicar com qual hardware o
projeto funciona.

## Licença

GPL-3.0-or-later.
