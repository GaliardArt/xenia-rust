# Xenia Content Manager

Biblioteca local de jogos do Xenia Rust, escrita só em Rust. Cataloga, importa, verifica e organiza os jogos que já estão no computador, e informa ao Dashboard e ao Core o que existe e como abrir.

Ainda não está ligado ao Dashboard nem ao Core, e não acessa a internet.

```
cargo build --release

target/release/xenia-content scan ~/jogos
target/release/xenia-content import ~/jogos/jogo.iso
target/release/xenia-content import ~/jogos/jogo.iso --reference
target/release/xenia-content list
target/release/xenia-content verify --all
target/release/xenia-content launch ID
```

`import` copia o jogo para a biblioteca e deixa o original como está. Com `--reference`, o jogo só é catalogado onde já fica, sem ocupar mais espaço. `xenia-content --help` mostra todos os comandos.

A biblioteca fica em `~/.local/share/xenia-rust/library` (Linux) ou `%LOCALAPPDATA%\xenia-rust\library` (Windows). `--root PASTA` ou a variável `XENIA_CONTENT_DIR` escolhem outra.

## Formatos

| Formato | Importar | Abrir no Core (`rust-rewrite`) |
|---|---|---|
| ISO (XISO, XGD1, XGD2, XGD3) | copiar ou referenciar | sim |
| Pacote STFS (Arcade, demos) | copiar ou referenciar | sim |
| Games on Demand (cabeçalho + pasta `.data`) | copiar ou referenciar | ainda não: o Core não lê SVOD |
| Jogo extraído (`default.xex`) | só referenciar | sim |

"Sim" quer dizer que o Core tem leitor para o formato, não que todo jogo funcione. DLC, atualizações e saves são catalogados, mas não podem ser iniciados.

## Manifesto

Um JSON pode descrever vários arquivos locais de uma vez, para `xenia-content import-manifest jogos.json`:

```json
{
  "version": 1,
  "games": [
    {
      "path": "discos/jogo.iso",
      "title": "Nome exibido",
      "title_id": "58411234",
      "sha256": "…64 dígitos…",
      "mode": "reference"
    }
  ]
}
```

Só `path` é obrigatório; caminhos relativos partem da pasta do manifesto. `mode` é `copy` (padrão) ou `reference`. Se `title_id` ou `sha256` forem informados e não baterem, o jogo não é importado. Endereços de internet são recusados.

## Documentação

- [`docs/API.md`](docs/API.md): contrato para o Dashboard e outros programas.
- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md): módulos, garantias e limites conhecidos.
- [`docs/BRANCH_SCOPE.md`](docs/BRANCH_SCOPE.md): escopo da branch.
