# Auditoria do código (dezembro de 2026)

Pedida pelo usuário: ler o código todo, inclusive o anterior ao agente atual, e procurar o que está errado ou ineficiente. Este documento diz o que foi lido, o que foi encontrado e o que ainda falta. "Corrigido" significa que há commit na branch `rust-rewrite`, com teste ou medição.

## Cobertura

| Parte | Lido |
|---|---|
| `cpu.rs` (interpretador), `jit.rs`, `guest_arena`, `address_space`, `physical_memory` | quase tudo |
| `loader.rs`, `vfs.rs`, `stfs.rs`, `xiso.rs`, `apu.rs`, `xma.rs`, `input.rs` | tudo, menos os testes |
| `gpu.rs` (processador de comandos) | a maior parte |
| `kernel.rs` | escalonador, esperas, interrupções, DPC/APC, chamadas de sistema, áudio, relógio, critical sections e parte dos exports |
| `kernel/title_exports.rs`, `xenia-vulkan/src/renderer/`, `present_xlib.rs` | o que está no caminho do jogo |
| `gpu_draw_bridge.rs`, `shader.rs`, CLI | parcialmente |
| **Não lido:** o resto de `kernel.rs`, `lzx.rs`, `security.rs`, `pe.rs`, as tabelas de `kernel_exports.rs` e os módulos antigos de desenho de `xenia-vulkan` (`pm4_*`, `guest_*`, `edram_*`, `*_proof`, `diagnostic_pipeline`) | |

A CPU também foi comparada com 141.720 vetores externos: o interpretador diverge em 258. O recompilador diverge em 7.652, quase só em casos de ponto flutuante aceitos de propósito (denormais e bits de NaN).

## Erros encontrados e corrigidos

**Memória e CPU**
- O espelho físico `0xC0000000` não existia, e clonar a memória perdia o espelho do kernel.
- Resultados errados em várias instruções da CPU. Alguns testes antigos afirmavam o comportamento errado.
- `lwarx`/`stwcx.` podiam ter sucesso depois de uma troca de thread.

**Kernel**
- `RtlEnterCriticalSection` ocupada devolvia um erro que o jogo não verifica: duas threads entravam na seção e corrompiam o heap.
- O relógio relia e regravava o objeto de thread inteiro em paralelo com o jogo, e podia desfazer o que ele escrevesse no meio.
- `XamWriteGamerTile` respondia na hora. No RoboBlitz isso levava a uma dupla liberação de memória, e o jogo morria ao apertar Start em cerca de 1 a cada 30 partidas.
- Formatos errados em `XamUserReadProfileSettings`, `XamContentCreateEx` e `XamEnumerate`.
- Frequência do relógio 20 vezes maior que a real, o que deixava o jogo lento.
- O som podia atrasar a interrupção de vídeo.
- `run` parava sozinho depois de 100 bilhões de instruções (cerca de 90 segundos de jogo).
- Os saves só chegavam ao disco quando o emulador terminava normalmente, e os apagados voltavam.

**GPU e som**
- O XMA era um esqueleto que não decodificava nada. Hoje é um decodificador completo (`xenia-xma`, LGPL-2.1+, porte do WMA Pro do FFmpeg).
- Havia uma corrida entre testes do Vulkan.

## Ineficiências corrigidas

| Antes | Depois |
|---|---|
| Cada acesso à memória passava por trava, mapa e alocação | memória plana com tabela de páginas |
| Só interpretador | recompilador (Cranelift), compilando em segundo plano |
| 80 KB de registradores da GPU copiados ~4 vezes por desenho | cópia só na escrita |
| Estado da CPU copiado 5 vezes por chamada de sistema | uma vez |
| GPU executada dentro da escrita do jogo no registrador | thread própria |
| Imports procurados em lista a cada chamada; SipHash em chaves inteiras | mapa por endereço; hash simples |
| Shaders clonados, vértices copiados duas vezes, texturas resolvidas verificadas a cada uso | referência, uma cópia, uma verificação por quadro |
| Registradores recarregados e páginas verificadas a cada bloco | mantidos entre blocos com uma só entrada |

Resultado medido no RoboBlitz, em jogo: de ~14 para 30 quadros por segundo, que é o limite do próprio jogo.

## O que continua pendente

- **Caminho antigo de desenho.** Sem `--renderer`, a GPU ainda usa `gpu_draw_bridge.rs` e os módulos de prova, que copiam a EDRAM inteira a cada desenho. São mais de 15 mil linhas só para casos fixos. O `triangle.xex` de referência ainda depende delas; a recomendação é migrar esse teste para o renderizador novo e apagá-las.
- Os pacotes do ring e dos indirect buffers têm tratadores duplicados em `gpu.rs`, e o do ring não conhece `LOAD_ALU_CONSTANT`.
- `kernel.rs` tem quase 29 mil linhas num arquivo só, metade testes. Cerca de 76 acessores de `kernel_abi.rs` não são usados.
- `ProcessTable::process()` clona a memória do processo inteira; serve só para testes e diagnósticos.
- O VFS copia os dados a cada leitura, e `is_directory` percorre todos os arquivos.
- STFS: arquivos fragmentados em pacotes de leitura e escrita não são suportados.
- Falta o espelho físico `0xE0000000`.
- Conquistas e configurações do perfil não são guardadas. Cerca de 8 imports do RoboBlitz não têm implementação; o jogo não os chamou nos testes.
