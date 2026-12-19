# Como abrir um título para teste

```
cargo build --release -p xenia-rust
target/release/xenia-rust run CAMINHO [opções]
```

`CAMINHO` pode ser um XEX, um pacote STFS (XBLA / Games on Demand) ou uma imagem de disco (XISO). `run` liga 6 CPUs, Vulkan, **janela de apresentação (X11/XWayland)**, interrupções de vídeo e a tolerância `--lenient-edram` (um resolve de EDRAM nunca escrito é pulado e relatado, sem inventar pixels). Opções depois do caminho são repassadas ao `probe-title` (por exemplo `--diagnostic-instruction-limit N`, `--game-dir DIR`, `--diagnostic-audio-callbacks`).

**Chaves retail** não ficam no repositório: uma chave de 32 dígitos hex por linha em `~/.config/xenia-rust/xex-keys.txt` (ou em `$XENIA_KEYS`).

## O que funciona hoje (medido)
- `triangle.xex` (XSDK): abre a janela e apresenta o triângulo (quadro idêntico ao de referência, sha256 `d3bcf5ae…a4f30`).
- Yu-Gi-Oh! 5D's Decade Duels (pacote STFS retail): carrega, monta 1960 arquivos, roda 300 M instruções sem erro de CPU/kernel e emite ~6800 pacotes PM4. Nenhum quadro é apresentado ainda: a GPU recusa um draw (`depth-read-after-unmodeled-write`).

## O que ainda não existe
- Teclado/controle do host, saída de áudio no Linux, arquivos de disco acima de 16 MiB na VFS, quadros de jogos comerciais (tradução genérica de shaders e EDRAM).
- `--diagnostic-audio-callbacks` (thread de áudio) ainda derruba o Yu-Gi-Oh!, por isso não é padrão do `run`.
