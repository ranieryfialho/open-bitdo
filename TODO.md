# Pendências do open-8bitdo

Tudo o que ficou para depois, em ordem. Atualizado em 2026-12-07 (fim do dia).
Os detalhes técnicos estão em [docs/protocol/ultimate2.md](docs/protocol/ultimate2.md).

Situação atual: o app detecta controles 8BitDo. O formato dos perfis do
Ultimate 2 e a forma de ler e gravar já estão no código, mas **nada foi testado
no controle real**. Por isso o terminal só oferece comandos de leitura.

**Lembretes rápidos**
- [x] 2026-12-07: leitura de perfis **confirmada** no Ultimate 2 Wireless (USB, PID 0x310b, interface 2, `ff7a`, enquadramento Direct). Cópia em `~/open-8bitdo-backup/u2-original.bin`. `KNOWN_PIDS` já tem o 0x310b. Falta: bateria (sem resposta) e Bluetooth. **Receptor 2.4G confirmado** em 2026-12-12 (ler e gravar; aparece como 0x310b).
- [ ] **Feedback ao vivo** (`app/src/live.rs`): agora acende pela posição física que o kernel informa (confirmado em 2026-12-07: baixo=SOUTH, direita=EAST, esquerda=WEST, cima=NORTH), sem usar a tabela de botões do perfil. Testar de novo com o controle. L4/R4/PL/PR e Menu não aparecem no evdev.
- [x] Tabela de botões **explicada** com o REA (2026-12-07): Home e R2 usam bits trocados (`0x20000`=Home, `0x8000`=R2) e o padrão do modo 3 é A B X Y. Detalhes em `docs/protocol/ultimate2.md`. Falta saber se P1/P2 (posições 18/19) = R3/L3 é padrão de fábrica.
- [ ] **Sincronização ao abrir** (feita, falta você testar): o app mostra `~/.local/share/open-8bitdo/ultima-leitura.bin` na hora e lê o controle em segundo plano (~1 s), com spinner. "Salvar" sobre esse arquivo grava em `meu-perfil.bin` (a leitura sobrescreve o cache). Sem controle, mostra o último perfil. Ideia futura: um cache por controle (vários controles).
- [ ] Testar o app com o mouse: "Procurar…", "Combinar botões", vista Traseira (L4/R4/PL/PR), corpo claro/grafite.
- [x] Botões extras: a ordem é 18=PR, 19=PL, 20=L4, 21=R4 (app oficial, `getKeyMapString`); de fábrica PR=R3 e PL=L3. Falta conferir apertando os botões.
- Regra: nada de gravar no controle pela CLI até a leitura ser confirmada no hardware (itens 2.3 a 2.5).
- Nunca versionar nada de `ref/` (binários, imagens, firmware da 8BitDo).

---

## 1. Levar o projeto para o outro PC

- [ ] Copie a pasta **sem** `target/` (6 GB, é gerada de novo) e sem `dist/`:
  ```sh
  cd ~/Documentos/"RAFI DEV"
  tar --exclude=open-8bitdo/target --exclude=open-8bitdo/dist -czf ~/open-8bitdo.tar.gz open-8bitdo
  ```
  A pasta `ref/` (programa oficial da 8BitDo, 260 MB) vai junto: só serve para
  a análise e **nunca** pode ir para o git nem ser distribuída (já está no `.gitignore`).
- [x] O projeto já está no git. Ver o item 4.
- [ ] Instale as dependências (no Bluefin/Silverblue, dentro de uma toolbox):
  ```sh
  toolbox create open-8bitdo-dev && toolbox enter open-8bitdo-dev
  sudo dnf install gcc fontconfig-devel libxkbcommon-devel   # + Rust estável (rustup ou dnf install cargo)
  make test lint      # confirma que está tudo certo: 22 testes devem passar
  ```
  O Node 24 só é necessário para repetir a análise com o REA (`npx -y rea-agents@latest`).
- [ ] Permita que seu usuário acesse o controle (uma vez só, fora da toolbox):
  ```sh
  sudo install -m644 packaging/udev/60-open-8bitdo.rules /etc/udev/rules.d/
  sudo udevadm control --reload && sudo udevadm trigger
  ```
  Depois tire o controle e conecte de novo.
- [ ] Compile o comando `o8`: `cargo build --release -p o8-cli`. O binário fica em `target/release/o8`.

As anotações que o Claude guardou na memória **ficam neste PC**. No outro PC, o
Claude vai se orientar por este arquivo e pelo `CLAUDE.md`.

---

## 2. Com o controle em mãos (nesta ordem)

### 2.1 Descobrir como o controle aparece no Linux
- [ ] Conecte de cada jeito: cabo USB, receptor 2.4G e Bluetooth. Em cada um, rode:
  ```sh
  lsusb | grep -i 2dc8
  o8 list --interfaces
  for d in /sys/class/hidraw/hidraw*; do
    echo "$d: $(grep HID_NAME $d/device/uevent)"; xxd "$d/device/report_descriptor"
  done
  ```
- [ ] Preencha a tabela "Device identity" em `docs/protocol/ultimate2.md`.
- [ ] Coloque os IDs confirmados em `KNOWN_PIDS`, em `crates/core/src/device.rs`
  (hoje está vazia; 0x6012 e 0x6013 estão em `REFERENCE_PIDS`, como "não confirmados").
- [ ] Confirme qual é o seu modelo: Ultimate 2 **Wireless** (com receptor 2.4G)
  ou Ultimate 2 **Bluetooth**. O Bluetooth usa outro ID (0x600f) e outro
  código no app oficial, e aí a análise feita até agora não vale direto para ele.

### 2.2 Bateria
- [ ] Rode `o8 battery`, `o8 probe battery` e `ls /sys/class/power_supply/`,
  testando cada modo de conexão.
- [ ] Anote o resultado na seção "Battery" do documento do protocolo. O app
  oficial **não** mostra a bateria do Ultimate 2, então os caminhos que restam são:
  o kernel (modo Switch via Bluetooth), um byte dentro do relatório normal do
  controle (precisa de captura) ou o comando 0x06.

### 2.3 Ler os perfis (sem gravar nada)
- [x] (feito em USB, ver topo) Rode:
  ```sh
  o8 probe config --save u2.bin
  o8 config show u2.bin
  ```
- [ ] Confira se os valores fazem sentido: nomes legíveis, sticks entre 0 e 128,
  gatilhos entre 0 e 255. Se fizerem, a leitura está confirmada.
- [ ] Se o controle não responder:
  - tente com outro modo de conexão;
  - para o receptor (0x6013), teste o formato `Framing::Legacy` em `crates/protocol/src/ultimate2/config.rs`;
  - se nada funcionar, faça uma captura (item 2.6).
- [ ] Guarde o `u2.bin` original: é a cópia de segurança da configuração de fábrica.

### 2.4 Entender cada campo
É preciso o app oficial no Windows: uma máquina virtual com o controle passado
por USB, ou outro PC com Windows.
- [ ] Mude **uma** opção no app oficial, leia de novo (`o8 probe config --save depois.bin`)
  e compare com `cmp -l u2.bin depois.bin`. Repita uma opção por vez.
- [ ] Descubra qual posição da tabela de botões corresponde a cada botão físico,
  principalmente os 4 extras (P1 a P4). Hoje é suposição: veja `default_keys` em
  `crates/protocol/src/ultimate2/image.rs`.
  O Ultimate 2 tem os "extra bumpers" **L4/R4** (botões pequenos atrás, junto
  aos gatilhos) e **2 paddles** traseiros. A interface chama as posições 18 e 19 de
  L4 e R4 e as 20 e 21 de PL e PR (`tag_for` em `app/src/profile.rs`); troque se o
  teste mostrar outra ordem. O desenho de cada botão também é aproximado.
- [ ] Descubra o que significa cada valor de `gamepad_mode` (0, 1, 2…) e de `cur_slot`.
- [ ] Confirme os campos de giroscópio, vibração, "special" e luzes.
- [ ] Atualize o documento do protocolo trocando "Derived, unverified" por "Confirmed" onde for o caso.

### 2.5 Gravar (só depois de 2.3 e 2.4)
- [x] Comando `o8 write sticks` criado (2026-12-07): `--slot N --left A..B --right A..B` ou `--from-file backup.bin` para desfazer. Faz backup, grava só os 8 bytes dos sticks, relê e compara, desfaz se divergir; pede confirmação (ou `--yes`). Testado no simulador e nos caminhos sem gravação no controle real.
- [x] **Primeira gravação real** (USB, slot 2, `--left 0..120`): o controle aceitou; relido depois, só mudaram bytes dos 8 do registro (0xa8..0xaf), sem atualizar o CRC. O desfazer (`--from-file`) também funcionou: a imagem voltou idêntica à original.
- [x] Efeito no controle **confirmado** (slot 0, esquerdo `17..70`): o analógico chega ao máximo com cerca de metade do curso, então "fim" é o ponto de saturação. Desfeito depois. Falta confirmar o "início" (provável zona morta).
- [x] `o8 write sticks` recusa slot vazio (o desfazer continua permitido).
- [ ] (original) Crie um comando de gravação no `o8`, começando por **uma seção só**
  (sugestão: sticks, que é pequena e fácil de desfazer). A biblioteca já tem
  `Session::write_range` e `ConfigImage::update_crc`.
- [ ] Antes de gravar, faça sempre uma cópia (`probe config --save`). Depois de
  gravar, leia de novo e compare.
- [ ] Descubra se o controle rejeita uma imagem com o CRC errado.
- [ ] Depois libere as outras seções, uma por vez.

### 2.6 Captura USB (se algo não bater)
- [ ] No Linux: `sudo modprobe usbmon` e capture com o Wireshark enquanto o app
  oficial roda na máquina virtual. Faça uma ação por vez e anote o horário de cada uma.
- [ ] Salve as capturas em `docs/protocol/captures/`, sem dados pessoais, e use-as
  nos testes (há um controle simulado, o `FakePad`, em `config.rs`).

---

## 3. Dá para fazer sem o controle

- [x] **Interface nova** (`app/ui/*.slint`, lógica em `app/src/profile.rs`):
  tema escuro, barra lateral com o controle conectado, os 3 perfis e as seções;
  mapeamento com o controle desenhado e um painel lateral para escolher a função
  de cada botão (com "restaurar padrão"); analógicos e gatilhos com visualização
  e slider de duas pontas; vibração em %; tudo em português. Conferida por prints
  (`tools/ui-shot.sh`), mas ainda não usada com o mouse por você.
- [x] Feitos depois: seletor de arquivo ("Procurar…", janela do sistema via
  portal XDG), botões combinados (modo "Combinar botões" no painel; vale para
  A, B, X, Y, L1, R1, L2, R2, L3, R3, Select, Start e direcionais), corpo claro
  ou grafite no desenho do controle, desenho que acompanha o tamanho da janela,
  e o código de print só existe no build de desenvolvimento (`cfg(debug_assertions)`).
- [ ] **Interface, o que falta:**
  - [x] giroscópio, macros e luzes: cada um tem a sua tela (2026-12-12). Giroscópio: modo, ativação, botão, sensibilidade e compensação, testados pela interface e relidos; **falta ver o movimento no controle**;
  - [x] Giroscópio bruto como no Switch: ligar com B+Home (D-input, 0x6012); a Steam usa o sensor, e a tela Movimento do app mostra um alvo para testar. **Falta o dono conferir as direções**; nesse modo o app só lê. No modo normal a mesma mira aparece, alimentada pelo analógico emulado.
  - "restaurar padrão" para uma seção inteira (não sei qual valor de flag o
    controle espera para "padrão"; por botão já existe);
  - combos: não sei se o controle aceita Turbo junto com um botão, nem Home,
    Menu ou Captura dentro de um combo (hoje ficam de fora do modo "Combinar");
  - confirmar onde cada um dos 22 botões fica no desenho, principalmente os 4
    traseiros (depende do item 2.4; hoje é pela ordem padrão);
  - confirmar o que "início" significa nos analógicos e gatilhos, e estudar a faixa XInput
    da vibração (`x_rumble`, o original também grava);
  - [x] "Ler do controle" (tela inicial; guarda cópia em `~/.local/share/open-8bitdo/`). Falta testar com o mouse;
  - [x] Gravação automática como no original: analógicos e gatilhos (testados pela interface com eventos sintéticos e releitura do controle; o **efeito físico nos gatilhos não foi conferido**) são gravados ao soltar o controle deslizante, com backup, releitura e "Voltar ao que era ao abrir". Início limitado a 50% e fim 10% acima dele. As telas mostram o analógico/gatilho ao vivo. Teste de ponta a ponta: `O8_SCRIPT` (ver `app/src/dev_snapshot.rs`). Botões também (gravam ao escolher a função; escolher, combinar, restaurar e voltar testados pela interface em 2026-12-12; **falta conferir o efeito apertando o botão**, e os extras da vista Traseira). Vibração também (grava ao soltar; 0–100% em 6 níveis, como o original; testada pela interface pelo receptor; teste como no original: segurar L2/R2 na tela, ou o botão "Testar vibração" (`app/src/rumble.rs`); vibração sentida no controle pelo receptor; baixar o nível diminui a força: **confirmado**). Nome do perfil (UTF-16BE, grava com Enter ou ao sair do campo; testado pela interface). Luzes (modo, cor dinâmica, hotwheel com velocidade, 24 LEDs; no dinâmico e no hotwheel, cor de resposta e cor de fundo, com os atalhos "Acender ao apertar" e "Apagar ao apertar"; intensidade de 5 a 100% (escala a própria cor); testadas pela interface; **falta ver no controle**, inclusive qual LED da tela é qual no anel). Para testar a interface sem a janela aparecer, rode com `xvfb-run` e sem `WAYLAND_DISPLAY`;. Depois: chaves "special", nome, luzes;
  - testar com o mouse a janela de "Procurar…" (só foi compilada; os prints não
    abrem janelas do sistema) e lembrar a escolha de corpo claro/grafite entre usos.
- [x] 2026-12-12: **Macros** (tela própria: gravar do controle ou montar toques, tempos, botão que dispara, repetição; lê, grava e apaga no controle). Testado pela interface com eventos sintéticos e releitura. Macro **rodando no controle: confirmado** pelo dono. Falta conferir o que "Sem parar", "Vezes" e o intervalo fazem. Não há reordenar passos nem salvar macros em arquivo.
- [x] 2026-12-12: **Criar e apagar perfis** nos espaços 2 e 3 (copiar um existente, com macros, ou com o padrão). Testado pela interface e relido. Troca de perfil pelo controle **confirmada** pelo dono.
- [x] 2026-12-12: **Bateria** na tela (byte 0 da resposta de versão; no D-input, byte 14 do relatório). Confirmada subindo no cabo (80 → 98). No modo normal não se sabe se está carregando.
- [ ] **Temas**: ainda não foram analisados. Funções do app oficial:
  `ReadMacro`, `WriteMacro`, `EraseMacro`, `writeUltimate2MacroName`, `readUltimate2theme`
  e `writeUltimate2theme` (tabela "Configuration functions" no documento).
- [x] **Endereço do projeto**: `OWNER` já foi trocado (ver item 4). Resta decidir o ID do app (item 4).
- [ ] **Pacotes ainda não testados**:
  - AppImage: instale o `appimagetool` e rode `make appimage`;
  - Flatpak: gere `packaging/flatpak/cargo-sources.json` com o
    `flatpak-cargo-generator.py` (de novo: a dependência `rfd` do seletor de
    arquivo trouxe crates novas) e rode `make flatpak`. Confira se o seletor
    funciona dentro do sandbox (precisa do portal `org.freedesktop.portal.FileChooser`);
  - AUR: teste o `packaging/aur/PKGBUILD` com `makepkg` (num Arch ou numa toolbox Arch);
  - o `.deb`, o `.rpm`, o `.apk` e o pacote do Arch foram gerados em `dist/`,
    mas não foram instalados para testar.
- [ ] **CI**: `.github/workflows/ci.yml` e `release.yml` nunca rodaram. Vão rodar
  no primeiro push para o GitHub.

---

## 4. Git
- [x] Repositório criado localmente (branch `main`) com o primeiro commit, conferido
  sem `ref/`, `target/`, `dist/`, binários nem imagens.
- [x] `OWNER` trocado por `ranieryfialho/open-bitdo` (Cargo.toml, nfpm, PKGBUILD, metainfo).
- [x] Repositório: https://github.com/ranieryfialho/open-bitdo.git (remoto `origin`). README em português.
- [ ] Conferir a primeira execução do CI no GitHub (Actions) e corrigir o que falhar.
- [ ] O nome do repositório (`open-bitdo`) difere do nome do projeto (`open-8bitdo`): decidir se renomeia
  o repositório ou mantém. Se renomear, atualizar as URLs de novo.
- [ ] Escolher o ID final do app (`io.github.open8bitdo.Open8BitDo`) agora que o usuário é conhecido
  (o padrão do Flathub seria `io.github.ranieryfialho.…`); renomear os arquivos em `packaging/` e no `Makefile`.
- [ ] Traduzir o resto da documentação em inglês, se desejado (`docs/`, CLAUDE.md, mensagens do `o8`).
- [ ] Visual do site da 8BitDo (ultimate-2-wireless-controller): o usuário gosta da identidade;
  falta obter cores e fontes (print do site ou CSS) e aplicar ao tema.

---

## Onde está cada coisa

| O quê | Onde |
|---|---|
| Protocolo do Ultimate 2 (formato, comandos, endereços no DLL) | `docs/protocol/ultimate2.md` |
| Formato dos perfis | `crates/protocol/src/ultimate2/image.rs` |
| Leitura e gravação | `crates/protocol/src/ultimate2/config.rs` |
| Comandos do terminal | `crates/cli/src/main.rs` |
| Scripts da análise | `tools/re/` (ver o README) |
