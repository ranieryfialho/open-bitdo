# open-8bitdo

Gerenciador de código aberto para controles 8BitDo no Linux. Mostra os
controles conectados e o nível de bateria; mapeamento de botões, perfis e
ajustes de analógicos e gatilhos estão em desenvolvimento. Projeto da
comunidade, **sem vínculo com a 8BitDo**.

> Situação: início do projeto. A detecção de controles funciona; o protocolo
> proprietário do Ultimate 2 ainda está sendo decifrado (veja
> [docs/protocol/ultimate2.md](docs/protocol/ultimate2.md)). A bateria só
> aparece hoje onde o kernel do Linux já a informa. Nada foi testado ainda
> no controle real, por isso o programa só edita arquivos de perfil.

## Controles suportados

| Controle | Detecção | Bateria | Mapeamento |
|---|---|---|---|
| Ultimate 2 | ✅ | 🚧 | 🚧 |

## Instalação

| Distribuição | Pacote |
|---|---|
| Debian, Ubuntu, Mint, Pop!_OS | `.deb` em Releases |
| Fedora, openSUSE | `.rpm` em Releases |
| Arch, Manjaro | AUR `open-8bitdo`, ou `.pkg.tar.zst` em Releases |
| Alpine | `.apk` em Releases |
| Qualquer distribuição | `.AppImage`, Flatpak ou `.tar.gz` |

Os pacotes `.deb`, `.rpm`, Arch e Alpine já configuram o acesso ao controle.
Com AppImage, Flatpak ou tarball, o app mostra um botão **Configurar acesso**
na primeira vez e pede a senha uma única vez.

## Linha de comando

```sh
o8 list               # uma linha por controle
o8 list --interfaces  # todas as interfaces HID (útil em relatos de erro)
o8 battery
```

Diagnóstico do protocolo do Ultimate 2 (somente leitura, nada é gravado no
controle):

```sh
o8 probe battery                  # resposta bruta à consulta de bateria
o8 probe config --save u2.bin     # lê os perfis e guarda uma cópia
o8 config show u2.bin             # decodifica uma cópia salva, sem o controle
```

No app, abra um arquivo salvo com `o8 probe config --save` (ou inicie
`open-8bitdo u2.bin`) e edite nome, mapa de botões, analógicos, gatilhos e
vibração de cada um dos 3 perfis; depois salve. O app edita só o arquivo:
por enquanto nada é enviado ao controle. A primeira gravação sobre um arquivo
cria uma cópia `.bak`.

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
make flatpak    # precisa do flatpak-builder e de packaging/flatpak/cargo-sources.json
```

Sem OpenGL utilizável (máquinas virtuais, sessões remotas)? O app reinicia
sozinho com o renderizador por CPU; para forçar:
`SLINT_BACKEND=winit-software open-8bitdo`.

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
