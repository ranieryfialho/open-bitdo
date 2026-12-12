# open-8bitdo

Gerenciador de código aberto para controles 8BitDo no Linux, inspirado no
*8BitDo Ultimate Software V2* (que só existe para Windows). Projeto da
comunidade, **sem vínculo com a 8BitDo**.

Testado em um **8BitDo Ultimate 2 Wireless**, por cabo USB e pelo receptor
2.4G. Outros modelos e o Bluetooth ainda não são suportados.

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

As mudanças são gravadas no controle assim que você as faz (as macros, ao clicar
em **Gravar no controle**). Antes de cada gravação o app guarda uma cópia em
`~/.local/share/open-8bitdo/backups/`, relê o que gravou e desfaz se não
conferir. O botão **Voltar ao que era ao abrir** desfaz os ajustes da sessão.

Temas do app oficial, atualização de firmware e Bluetooth não estão
implementados.

## Como ligar o controle

| Como ligar | Modo | Para que serve |
|---|---|---|
| **Home** | Normal (Xbox) | Jogar e configurar pelo app |
| Segurar **B** e apertar **Home** | D-input | Giroscópio bruto, como no Switch (a Steam usa o sensor) |

No modo D-input o controle não aceita configuração: o app mostra os botões, os
analógicos, o movimento e testa a vibração. Desligue e ligue só com **Home**
para voltar a configurar.

## O que ainda não foi conferido no controle

As gravações são relidas e conferidas, mas estes efeitos físicos ainda não
foram confirmados: botões traseiros remapeados, ajustes dos gatilhos, aparência
das luzes, repetições "Sem parar" e "Vezes" das macros, e vibração e direções
do giroscópio no modo D-input.

## Instalação

Ainda não há versão publicada: por enquanto,
[compile a partir do código](#compilar-a-partir-do-código). Os pacotes (`.deb`,
`.rpm`, Arch, Alpine, AppImage, Flatpak e `.tar.gz`) estão preparados, mas ainda
não foram instalados e testados.

Para o seu usuário acessar o controle, o app mostra o botão **Configurar
acesso** (pede a senha uma única vez). À mão, é o mesmo que:

```sh
sudo install -m644 packaging/udev/60-open-8bitdo.rules /etc/udev/rules.d/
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
salvo (`open-8bitdo u2.bin`): nesse caso só o arquivo muda, e a primeira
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
