# Arquitetura do Content Manager

| Módulo | Função |
|---|---|
| `format` | reconhece ISO, STFS, GOD e XEX pelo conteúdo, nunca pela extensão |
| `catalog` | metadados, separados dos arquivos dos jogos |
| `storage` | pastas, cópia, hash e gravação segura |
| `provider` | trait `ContentProvider`: lista arquivos locais a importar (pasta, manifesto) |
| `queue` | operações salvas em disco |
| `manager` | une as partes e executa uma operação por vez |
| `api` | contrato versionado ([`API.md`](API.md)) |

## Pasta da biblioteca

```
catalog.json  queue.json  library.lock
icons/<id>.png
games/<title id>/<título>-<id>/game.iso
games/<title id>/<título>-<id>/package  [+ package.data/Data0000…]
.staging/<operação>/
```

O `id` são os 16 primeiros dígitos do SHA-256 do conteúdo. Em GOD, o hash cobre o cabeçalho seguido dos arquivos de dados, em ordem.

## Garantias

- **Originais:** nunca são alterados, movidos ou apagados.
- **Sem cópias pela metade:** a cópia é feita em `.staging` e só vai para `games` completa e gravada no disco.
- **Sem sobrescrever:** se o destino já existir com outro conteúdo, a importação falha com `conflict`.
- **Sem duplicar:** o mesmo conteúdo entra uma única vez, mesmo com outro nome.
- **Interrupção:** fechar ou travar no meio devolve a operação à fila. Ao continuar, a parte já copiada é comparada com o original e só o resto é escrito.
- **Catálogo:** é trocado de forma atômica. Se estiver danificado ou for de uma versão mais nova, a biblioteca não abre, em vez de recomeçar vazia.
- **Caminhos:** um catálogo editado à mão não consegue apontar uma cópia para fora de `games`.

## Limites conhecidos

- Os leitores de pacotes foram testados só com arquivos sintéticos; falta conferir com pacotes STFS e GOD reais.
- A verificação compara com o hash calculado na importação. Um arquivo que já entrou danificado, mas com a estrutura correta, só é detectado se o `sha256` for informado. A árvore de hashes interna de STFS e SVOD não é conferida.
- Em jogo extraído, só o `default.xex` é verificado, não o resto da pasta.
- ISO e XEX não têm nome legível fora da parte cifrada; o título vem do nome do arquivo ou é informado.
- Pausar uma verificação faz com que ela recomece do início.
