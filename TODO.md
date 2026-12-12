# Pendências do Open BitDo

O que falta, em ordem. Atualizado em 2026-12-12.
Os detalhes técnicos estão em [docs/protocol/ultimate2.md](docs/protocol/ultimate2.md).

Situação atual (1.0.0): no **Ultimate 2 Wireless**, por cabo e receptor 2.4G, o
app lê e grava perfis, mapeamento, analógicos, gatilhos, vibração, macros,
luzes, giroscópio e nome, cria e apaga perfis e mostra a bateria. Por Bluetooth,
mostra bateria, entradas e movimento e testa a vibração. O dono conferiu as
funções no controle em 2026-12-12.

## 1. Publicação

- [ ] AUR: publicar `packaging/aur/PKGBUILD` (precisa de uma conta no AUR; testar com `makepkg`).
- [ ] Flathub: trocar `--share=network` por um `cargo-sources.json`.

## 2. Extras para depois

- [ ] O modelo Ultimate 2 **Bluetooth** (outro controle, ID 0x600f).
- [ ] Configurar por Bluetooth (o controle não expõe o canal de configuração).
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
