# Como rodar um jogo

```
cargo build --release -p xenia-rust
target/release/xenia-rust run CAMINHO [opções]
```

`CAMINHO` pode ser um XEX, um pacote STFS (XBLA / Games on Demand) ou uma imagem de disco (XISO). `run` liga o recompilador (`--jit`), o renderizador Vulkan (`--renderer`), o som (`--audio`, ALSA), a janela (X11/XWayland), o controle, um perfil local e a pasta de saves. Opções depois do caminho são repassadas ao `probe-title`. O programa só termina quando a janela é fechada ou o jogo para.

**Versão mais rápida (opcional):** `scripts/build-guided.sh train` compila uma versão que registra o que executa; jogue alguns minutos com ela e feche a janela. Depois `scripts/build-guided.sh build` compila `target/release/xenia-rust` arrumado conforme esse uso. Cenas com milhares de objetos ficam ~6 % mais rápidas. Os registros ficam em `~/.cache/xenia-rust/profile` e continuam valendo depois de atualizar o código; um `cargo build --release` comum volta à versão sem eles. Precisa de `llvm-profdata` (pacote `llvm`).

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

Quando o jogo faz uma pergunta numa caixa do console (salvar por cima, continuar sem conexão), ela aparece sobre a imagem: direcional ou analógico esquerdo escolhe, A confirma, B cancela.

## O que funciona hoje (medido)

- **RoboBlitz** (XBLA, pacote STFS): menus, abertura e jogo com imagem, som e controle, a 30 quadros por segundo num Ryzen 5 5600GT com RX 580.
- **Grand Theft Auto IV** (disco, ISO): logotipos, abertura, a primeira missão, o apartamento e a rua em volta (andar, câmera, entrar no carro). Na mesma máquina, 60 quadros por segundo no apartamento e 30 a 48 na rua (médias de 10 segundos, em 10 minutos a pé). Na primeira vez que algo aparece, pode surgir com um instante de atraso: os shaders são compilados em segundo plano e ficam guardados em `~/.cache/xenia-rust/shaders`. O resto do jogo não foi testado.
- **Forza Horizon** (disco, ISO): filme de abertura, menus, as duas primeiras corridas e o começo do mundo aberto (festival), a 30 quadros por segundo dirigindo; o filme e as cargas ficam entre 15 e 30. O resto do mapa e os eventos seguintes ainda não foram testados.
- **Minecraft: Xbox 360 Edition** (disco, ISO): menus, criar um mundo, andar, salvar e reabrir, a 60 quadros por segundo. Sessões longas ainda não foram testadas.
- `triangle.xex` (XSDK): quadro idêntico ao de referência, sha256 `d3bcf5ae…a4f30`.

Outros jogos ainda não foram verificados com o renderizador novo.

## Se algo der errado

- A primeira abertura de um jogo, e a primeira depois de atualizar o emulador, é mais pesada: o código do jogo é traduzido e guardado em `~/.cache/xenia-rust/code` (algumas centenas de MB por jogo, no máximo 1 GB). A pasta pode ser apagada; ela é refeita.
- `XENIA_ONE_CPU=1` faz as seis threads de hardware do jogo se revezarem numa só do computador, como antes. É mais lento; serve para saber se um defeito vem da execução em paralelo.
- `XENIA_RENDER_STATS=1` e `XENIA_RENDER_GPU_TIMES=1` mostram, a cada 60 quadros, quanto foi desenhado e onde a placa de vídeo gastou o tempo.
- `XENIA_STALLS=1` mostra o que segurou o emulador por mais de 8 ms (disco, shaders, espera pela placa) e, a cada 5 segundos, os totais, incluindo as falhas de som.
- Se o jogo parar de mostrar quadros novos por 8 segundos, o estado de todas as threads é mostrado e guardado em `~/.cache/xenia-rust/freeze.log`: é o arquivo a mandar quando um jogo congela.
- `XENIA_INPUT_FILE=arquivo` lê o controle de um arquivo, relido o tempo todo: `botões[:lx:ly:rx:ry[:lt:rt]]`, com os botões em hexadecimal, os analógicos de −100 a 100 e os gatilhos de 0 a 100.

## Limitações conhecidas

- Os arquivos de um disco (XISO) são lidos direto da imagem, sem limite de tamanho; os de um pacote ficam na memória.
- As conquistas não são guardadas.
- Só Linux.
