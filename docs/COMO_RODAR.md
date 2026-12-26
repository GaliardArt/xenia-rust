# Como rodar um jogo

```
cargo build --release -p xenia-rust
target/release/xenia-rust run CAMINHO [opções]
```

`CAMINHO` pode ser um XEX, um pacote STFS (XBLA / Games on Demand) ou uma imagem de disco (XISO). `run` liga o recompilador (`--jit`), o renderizador Vulkan (`--renderer`), o som (`--audio`, ALSA), a janela (X11/XWayland), o controle, um perfil local e a pasta de saves. Opções depois do caminho são repassadas ao `probe-title`. O programa só termina quando a janela é fechada ou o jogo para.

**Chaves retail** não ficam no repositório: uma chave de 32 dígitos hex por linha em `~/.config/xenia-rust/xex-keys.txt` (ou em `$XENIA_KEYS`).

**Saves** ficam em `~/.local/share/xenia-rust/content` (ou em `--content-dir DIR`) e são gravados cerca de um segundo depois que o jogo termina de escrever.

## Controles

Um controle de Xbox 360 em `/dev/input/js0` funciona direto. No teclado, com a janela em foco:

| Xbox 360 | Teclado |
|---|---|
| Analógico esquerdo / direito | WASD / setas |
| Direcional | IJKL |
| A, B, X, Y | Espaço, F (ou Backspace), E, Q |
| LB / RB | 1 / 3 |
| LT / RT | Shift esquerdo / direito |
| Start / Back | Enter / Tab |
| Apertar os analógicos | Z / C |

## O que funciona hoje (medido)

- **RoboBlitz** (XBLA, pacote STFS): menus, abertura e jogo com imagem, som e controle, a 30 quadros por segundo num Ryzen 5 5600GT com RX 580.
- **Grand Theft Auto IV** (disco, ISO): logotipos, abertura e a primeira missão jogável (andar, câmera, entrar no carro). Na mesma máquina, cerca de 27 quadros por segundo na abertura e 12 em jogo. Só o começo do jogo foi testado.
- `triangle.xex` (XSDK): quadro idêntico ao de referência, sha256 `d3bcf5ae…a4f30`.

Outros jogos ainda não foram verificados com o renderizador novo.

## Limitações conhecidas

- Os arquivos de um disco (XISO) são lidos direto da imagem, sem limite de tamanho; os de um pacote ficam na memória.
- As conquistas não são guardadas.
- Só Linux.
