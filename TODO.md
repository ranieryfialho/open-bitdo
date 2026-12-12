# Pendências do open-8bitdo

O que falta, em ordem. Atualizado em 2026-12-12.
Os detalhes técnicos estão em [docs/protocol/ultimate2.md](docs/protocol/ultimate2.md).

Situação atual: no **Ultimate 2 Wireless** (cabo e receptor 2.4G), o app lê e
grava perfis, mapeamento, analógicos, gatilhos, vibração, macros, luzes,
giroscópio e nome, cria e apaga perfis e mostra a bateria.

## 1. Instalação

- [ ] **Flatpak** (começar por ele): gerar `packaging/flatpak/cargo-sources.json`
  com o `flatpak-cargo-generator.py`, rodar `make flatpak` e conferir o acesso
  ao controle no modo normal e no D-input, o seletor de arquivo (portal
  `FileChooser`) e o botão "Configurar acesso".
- [ ] AppImage: instalar o `appimagetool` e rodar `make appimage`.
- [ ] Instalar e testar o `.deb`, o `.rpm`, o `.apk` e o pacote do Arch.
- [ ] AUR: testar `packaging/aur/PKGBUILD` com `makepkg`.

## 2. Publicação

- [ ] Decidir o nome: o repositório é `open-bitdo` e o projeto é `open-8bitdo`.
  Se renomear o repositório, atualizar as URLs (Cargo.toml, nfpm, PKGBUILD, metainfo).
- [ ] Escolher o ID final do app (hoje `io.github.open8bitdo.Open8BitDo`; o padrão do
  Flathub seria `io.github.ranieryfialho.…`) e renomear os arquivos em
  `packaging/` e no `Makefile`.
- [ ] Criar a primeira release (tag `v*`). O `release.yml` nunca rodou.

## 3. Conferir no controle (só o dono consegue)

- [ ] Botões traseiros L4, R4, PL e PR remapeados, e a posição de cada um no desenho.
- [ ] Efeito dos ajustes de gatilho, e o que "início" faz nos analógicos e gatilhos.
- [ ] Luzes: aparência, intensidade e qual LED da tela é qual no anel.
- [ ] Macros: repetições "Sem parar", "Vezes" e o intervalo.
- [ ] D-input: vibração, mapeamento na tela, direções do giroscópio e bateria.
- [ ] Modo normal: mirar segurando o L4 com o giroscópio como analógico.

## 4. Extras para depois

- [ ] Bluetooth (o modelo Bluetooth usa outro ID, 0x600f, e outro código no app oficial).
- [ ] Macros: reordenar passos e salvar em arquivo.
- [ ] "Restaurar padrão" por seção inteira (falta saber o flag que o controle espera).
- [ ] Combos: saber se o controle aceita Turbo, Home, Menu ou Captura junto com um botão.
- [ ] Faixa XInput da vibração (`x_rumble`, que o app oficial também grava).
- [ ] Temas (`readUltimate2theme` / `writeUltimate2theme` no app oficial).
- [ ] Carregando ou não no modo normal (hoje não se sabe).
- [ ] Lembrar a escolha de corpo claro ou grafite; um cache por controle.
- [ ] Testar com o mouse a janela de "Procurar…".
- [ ] Atualizar os textos de ajuda do `o8 write` (ainda dizem que só há analógicos
  e que só foi testado no simulador).
- [ ] Visual baseado no site da 8BitDo (ultimate-2-wireless-controller): o dono
  gosta da identidade; falta obter cores e fontes.
- [ ] Traduzir o resto da documentação (`docs/`, CLAUDE.md, mensagens do `o8`).

---

## Regras

- Nunca versionar nem redistribuir nada de `ref/` ou `refs/`.
- Toda gravação no controle faz cópia antes, relê e desfaz se não conferir (ver CLAUDE.md).

## Onde está cada coisa

| O quê | Onde |
|---|---|
| Protocolo do Ultimate 2 (formato, comandos, endereços no DLL) | `docs/protocol/ultimate2.md` |
| Formato dos perfis | `crates/protocol/src/ultimate2/image.rs` |
| Leitura e gravação | `crates/protocol/src/ultimate2/config.rs` |
| Fluxos usados pelo app e pelo terminal | `crates/service/src/lib.rs` |
| Comandos do terminal | `crates/cli/src/main.rs` |
| Interface | `app/ui/*.slint`, `app/src/` |
| Scripts da análise | `tools/re/` (ver o README) |
