# TRACKER — Xenia Rust / planejamento ativo

> Linux exclusivamente | Revisão 2026-12-15 | [Contrato de execução](CONTRATO_EXECUCAO.md) · [CHANGELOG](CHANGELOG.md)

## Objetivo

Boot de homebrew Xbox 360 legal, com loop/menu e frame **guest real** na GPU física Linux. Windows está integralmente **fora do escopo ativo**: sem jobs, tarefas ou critérios de aceite. A portabilidade já existente não será removida.

## Regra: um objetivo até o fim

O trabalho ativo possui objetivo observável, critério de aceite e escopo fechado. Corrigir apenas dependências diretamente bloqueadoras. Todo problema lateral é backlog, sem aumentar a quantidade de tarefas durante a entrega. Validar localmente antes do push, integrar mudança funcional em vez de microcommits, e encerrar como **CONCLUÍDO**, **BLOQUEADO** ou **SUBSTITUÍDO**, sempre com evidência. CI verde não equivale a boot. Sem bypass, no-op inventado, fence fictício ou RPTR adiantado.

## Marcos — indicador principal

| Marco | Resultado verificável | Pacotes legados | Situação |
| --- | --- | --- | --- |
| M0 — Processo | Contrato, histórico arquivado, checagens locais e CI Linux enxuto | Organização | **CONCLUÍDO** |
| M1 — RPTR 769 | Estado real VS/PS/RT/PM4, diferencial Canary e primeiro draw concluído **por semântica fiel** | P17, P18, P29 | **CONCLUÍDO** |
| M2 — Xenos/SPIR-V | VS/PS reais traduzidos e diferencial CPU×GPU aprovado | P19–P22, P24 | **CONCLUÍDO para o XEX homebrew observado** |
| M3 — Pixels guest | Raster/RT/readback Vulkan de comandos guest com estado fiel | P26–P29 | **CONCLUÍDO — M3.5 (3.5.1–3.5.6) e M3.6 (3.6.1–3.6.9); prova física: `docs/evidence/m3.6.9-rx580.txt`** |
| M4 — Frame | Primeiro frame guest apresentado, capturado e reproduzido em GPU física Linux | P30–P32 | **CONCLUÍDO — XE_SWAP guest frame 1280×720 validado na RX 580 (fixture, 2026-12-17) e do XEX autêntico `triangle.xex` apresentado (`accepted=1`), capturado e reproduzido (2026-12-18, `docs/evidence/m4-authentic-rx580.txt`)** |
| M5 — CPU/kernel | Runtime contínuo, traps, callbacks, exceções e temporização do XEX real | P02–P09 | EM ANDAMENTO (modo determinístico opt-in medido com 1 thread de guest) |
| M6 — Serviços | Loader, memória, VFS/NT I/O e serviços mínimos reais | P10–P16 | EM ANDAMENTO (AES/LZX, VFS, NT I/O, XAM, APU parciais) |
| M7 — Diferencial | Divergências bloqueadoras do caminho real classificadas/resolvidas contra Canary | P03, P33–P34 | **CONCLUÍDO** pelo critério trocado a pedido do usuário (ver "M7 — critério trocado"): anarch360 do boot à jogabilidade, frames idênticos ao Canary onde o estado coincide (30, 120; 100–140 com movimento), nenhum import sem handler chamado em 12G instruções, divergência dos frames 150–180 classificada (tempo do jogo, hipótese com evidência) e transferida para M8 |
| M8 — Boot Linux | Homebrew sem bypass, menu/loop, frame e trace no Linux | P35–P36 | **EM ANDAMENTO** — `anarch360.xex` (homebrew real) carrega e executa; 68 imports sem handler |
| M9 — Primeiro jogo real | Um título simples e conhecido, escolhido por critério objetivo, de ISO real até o menu e um save persistente, com som e entrada de controle | P37–P45 | **EM ANDAMENTO** — título escolhido: Yu-Gi-Oh! 5D's Decade Duels (XBLA retail, fornecido pelo usuário); o XEX decodifica e executa até o primeiro import sem handler; falta STFS no VFS e os imports |

## Decomposição fixa do M3 — M3.5 e M3.6

**Regra de congelamento:** os dois escopos abaixo são a checklist fixa de encerramento do M3. Não adicionar etapas, requisitos ou critérios durante a execução. Um item só pode ser dividido internamente para implementação, sem alterar o resultado esperado. Dependências diretamente bloqueadoras podem ser corrigidas dentro do item ativo; melhorias laterais vão para o backlog.

### M3.5 — trace autêntico e estado guest de draw pronto para execução

**Objetivo fechado:** obter, do XEX upstream autêntico e com SHA-256 registrado, um trace reproduzível de um draw guest elegível com render target válido, e materializar um snapshot completo derivado do guest — sem substituir dados por valores da fixture.

- [x] **3.5.1 — Proveniência imutável:** origem, identidade, SHA-256 do XEX original e receita reproduzível de build/execução Linux registrados abaixo. A fixture customizada RECTANGLE_LIST não satisfaz este item.
- [x] **3.5.2 — Execução autêntica reproduzível:** executar o mesmo XEX original no probe Linux, guardar log bruto e resultado com SHA, e demonstrar que o processo alcança o percurso de GPU relevante. Scanout/flip/frames apresentados, isoladamente, não contam como draw PM4 rasterizado.
- [x] **3.5.3 — Captura do primeiro draw elegível:** registrar o pacote PM4 e o estado guest imediatamente anterior à execução: ring/RPTR/WPTR, tipo/primitiva/contagem/índices, vertex fetch e memória referenciada, microcódigos VS/PS e constantes, registradores de RT (incluindo RB_SURFACE_INFO/RB_COLOR_INFO/RB_MODECONTROL), viewport/scissor e demais estados efetivamente consumidos pelo draw.
- [x] **3.5.4 — RT válido comprovado:** demonstrar, a partir dos registradores e da memória guest, base/formato/pitch/dimensões/alias e faixa de memória válidos; não inferir RT de scanout, de uma superfície sintética ou de estado default.
- [x] **3.5.5 — Semântica e snapshot:** comparar os campos relevantes com a implementação de referência Canary e classificar divergências; produzir um snapshot tipado e reproduzível consumido pela bridge, preservando a proveniência de cada campo.
- [x] **3.5.6 — Gate automatizado:** adicionar verificador e testes positivos/negativos que aceitem o trace autêntico válido e rejeitem hash incorreto, ausência de draw, RT inválido, shader/geometry ausentes ou valores não derivados do guest.

### Evidência de M3.5.1 — proveniência fixada (2026-12-17)

**Identidade do executável autêntico**
- Projeto upstream: [xenosworks/xsdk](https://github.com/xenosworks/xsdk).
- Commit imutável do SDK: [`9e6de98f6b5d737bce0fecd2864edae94bdd2637`](https://github.com/xenosworks/xsdk/commit/9e6de98f6b5d737bce0fecd2864edae94bdd2637).
- Sample original: `samples/triangle`; artefato gerado: `build/samples/triangle/triangle.xex`.
- Binário: XEX2, 413696 bytes.
- SHA-256: `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`.
- Origem de distribuição: build reproduzível do código-fonte upstream fixado; não é fixture RECTANGLE_LIST nem binário reempacotado.

**Receita de geração Linux registrada no workflow histórico**
- Workflow: [`.github/workflows/m3-xsdk-triangle-xex.yml`](../.github/workflows/m3-xsdk-triangle-xex.yml), versão executada no commit Rust `25ba5f279662606eb1e04b103e5fbe04a9748058`.
- Runner: GitHub Actions `ubuntu-latest`; toolchain Rust `1.100.1`; dependências Linux instaladas por APT; compilador PPC XSDK construído pelo script upstream `bash tools/toolchain/build.sh`, com `JOBS=4`.
- Compilação do sample:
  ```bash
  make -j4 TOOLCHAIN="${XSDK_TOOLCHAIN}/bin/powerpc-xsdk-elf-"
  make samples TOOLCHAIN="${XSDK_TOOLCHAIN}/bin/powerpc-xsdk-elf-"
  ```
- Gate de identidade executado após build: confirmar cabeçalho `XEX2`, imprimir SHA-256 e tamanho; o resultado corresponde exatamente aos valores acima.
- Execução de inspeção e probe Linux usada na reexecução posterior:
  ```bash
  target/release/xenia-rust inspect-xex "$XEX"
  target/release/xenia-rust probe-title "$XEX" --diagnostic-instruction-limit 10000000
  ```
  Para a captura de scanout diagnóstico no workflow Xlib/Vulkan, o limite registrado foi `50000000`, com `--diagnostic-trace-hot-loop --diagnostic-gpu-vulkan --diagnostic-gpu-present` sob Xvfb/lavapipe. Isso é evidência de execução/scanout, não prova de draw PM4 rasterizado.

**Artefatos e rastreabilidade**
- Build/proveniência: [run 49680294324](https://github.com/GaliardArt/xenia-rust/actions/runs/49680294324), commit Rust `25ba5f279662606eb1e04b103e5fbe04a9748058`; job concluiu build do toolchain e XEX com sucesso, mas a etapa de probe falhou no gate de draw. O workflow fez upload do binário mesmo assim.
- Artifact `m3-authentic-xsdk-triangle-provenance-linux`, ID `16947547214`, SHA-256 do ZIP `83b359f20ddb4cf31b57536f81edba6addcb13d115a699349905870b71bdaa00`; contém o XEX e logs. Artifact expirável; a origem permanente é o commit upstream + hash do XEX, não a retenção do ZIP.
- Reexecução de inspeção/probe: [run 49610900045](https://github.com/GaliardArt/xenia-rust/actions/runs/49610900045); o binário passou inspeção, mas o gate de draw/RT falhou corretamente.
- Reexecuções posteriores validaram scanout CRTC do mesmo XEX original; isso não altera o hash nem transforma scanout em draw PM4 elegível.

**Limite da conclusão:** M3.5.1 está aceito porque origem, identidade, hash, receita Linux e comandos de execução estão fixados e rastreáveis. Isso **não** aceita M3.5.2–M3.5.6: a captura de draw PM4 com RT válido, snapshot completo e gate positivo/negativo continuam pendentes.

**Aceite M3.5:** todos os seis itens concluídos; trace e snapshot do XEX autêntico reproduzíveis e versionados como artefato/evidência. Nenhuma rasterização artificial pode substituir esse aceite.

### Evidência de M3.5.2 — execução autêntica e percurso PM4 (2026-12-17)

- Commit Rust validado: `f23b53869231c872c2445d7eb2c0f559c5a08698`, branch `rust-rewrite`.
- GitHub Actions: [run 50129937966](https://github.com/GaliardArt/xenia-rust/actions/runs/50129937966), job `authentic-display-probe`, conclusão **success** no SHA exato.
- Artifact `m3-authentic-display-mmio-probe-linux`, ID `17149929344`, ZIP SHA-256 `b111088fc2f84ad3db52a76ca458fa5e9d868340c18cdcca6e6d94afa4db7bd9`.
- Manifesto confirma SHA do XEX esperado e real idênticos: `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`; código SHA, branch, runner Linux, Rust 1.100.1, comandos e hashes dos logs/PPM/XEX foram selados em `m3-evidence-manifest.txt` e `m3-evidence.sha256`.
- `m3-display-probe.log`: ring físico `0x00000000`, 214 pacotes executados, 862 DWORDs submetidos, VS 24 DWORDs, PS 9 DWORDs; 24 draws PM4 surface-less concluídos e capturados, `truncated=false`, `stalled=None`. O resumo exigido pelo gate foi `count=24 captured=24`.
- `m3-window-probe.log`: 5 solicitações de scanout Vulkan aceitas, zero falhas; imagem PPM incluída no artifact.
- **Classificação:** execução autêntica chega ao command processor/PM4 e captura draws surface-less; isso satisfaz o percurso GPU relevante de 3.5.2. Os draws têm `RB_MODECONTROL=0x4`, `RB_SURFACE_INFO=0`, `RB_COLOR_INFO=0`, `pitch=0`; portanto não são elegíveis para rasterização e não provam RT válido, EDRAM, pixels de draw ou writeback. Scanout CRTC permanece evidência distinta.
- Checksums do artifact foram preservados e inspecionados; o manifesto declara explicitamente que a evidência não é prova de draw com RT nem rasterização.

**Limite:** M3.5.2 aceito. Próximo item: **M3.5.3 — capturar o primeiro draw elegível e todo o estado guest consumido**. O estado observado atualmente é surface-less; não relaxar o critério nem promover os 24 draws a draw elegível.

### Atualização de M3.5.3 — splash identificado e bloqueio de input removido (2026-12-17)

- Probe de 50M no XEX original: PPM contém o logo do splash; scanout aceitou cinco flips. Trace de CPU guest mostrou gravações em endereços físicos do buffer de imagem, incluindo PC `0x8204395C`. A origem é o caminho CPU `draw_logo` + CRTC, não prova de draw PM4.
- A mensagem de banner do triângulo ocorre antes de `xsdk_splash_show(2000)`; não a usar como evidência de que o loop de desenho foi alcançado.
- Probe de 300M no commit `e457933`: execução parou em 141.906.130 instruções no import `xam.xex:0x0191` (`XamInputGetState`), PC `0x820303B0`, LR `0x82030C9C`. O caminho de apresentação já havia sido inicializado; o último frame observado era preto em `0x007E0000`.
- HLE `XamInputGetState` implementado com retorno `0x48F` (controle desconectado) e sem escrita no buffer guest. Teste de resolução por ordinal e não mutação adicionado.
- Probe agora usa trace opt-in de CPU writes e quanta single-step/batched (5M single-step; depois até 1024 instruções), limite de 300M, sem modificar o XEX.
- CI Linux no commit `f503273`: format, Clippy, workspace tests, SPIR-V validation e Vulkan/Xvfb/lavapipe smoke aprovados.

**Estado:** M3.5.3 continua em execução/validação. O próximo aceite exige capturar o primeiro `TRIANGLE_LIST` de 3 índices depois do input poll, inspecionar o estado completo de RT e demonstrar a separação entre draw PM4, resolve e scanout. M3.6 permanece bloqueada.

### M3.6 — rasterização Vulkan guest fiel, EDRAM e writeback físico

**Objetivo fechado:** consumir o snapshot aprovado em M3.5 pela rota real PM4 → Vulkan e comprovar pixels guest coerentes, persistência EDRAM, resolve/readback e writeback físico atômico na GPU física Linux.

- [x] **3.6.1 — Integração PM4 real:** conectar o dispatcher do draw ao snapshot M3.5 e à bridge Vulkan; todos os parâmetros de draw, recursos, shaders e estados devem vir do guest. A fixture customizada permanece regressão, não fonte de estado para o aceite.
- [x] **3.6.2 — Execução de shaders/geometry:** executar a semântica guest VS/PS e a geometria/primitiva observadas no trace, com tradução SPIR-V e interpolação corretas; rejeitar explicitamente qualquer opcode, formato ou estado fora da cobertura implementada.
- [x] **3.6.3 — RT e EDRAM persistentes:** aplicar os registradores guest ao render target; preservar conteúdo entre draws; demonstrar LOAD/STORE e endereçamento/tiling correspondentes ao estado observado. Não substituir EDRAM por framebuffer host independente.
- [x] **3.6.4 — Rasterização Vulkan física:** submeter o draw derivado do PM4 em GPU física Linux (RX 580/RADV ou outra GPU física identificada), com pipeline, viewport, scissor, depth/blend e demais estados que o trace exigir.
- [x] **3.6.5 — Resolve e readback:** resolver EDRAM para o destino guest indicado pelos registradores; ler de volta os pixels e verificar conteúdo coberto e não coberto, pitch, formato, tiling e endianness contra uma referência CPU independente.
- [x] **3.6.6 — Writeback físico atômico:** gravar o lote completo na memória física guest real, com preflight e rollback em falha; demonstrar que memória e EDRAM não mudam parcialmente em erro.
- [x] **3.6.7 — Causalidade PM4:** só aposentar o draw/avançar RPTR após submissão Vulkan concluída, readback validado e commit físico atômico; nenhuma fence/IRQ pode ser simulada ou liberada sem a condição causal correspondente.
- [x] **3.6.8 — Diferencial e regressões:** comparar estado e pixels com referência CPU e Canary; cobrir casos positivos e negativos para estado válido/inválido, persistência, resolve, alias, rollback e sincronização.
- [x] **3.6.9 — Prova final:** executar o XEX autêntico em GPU física Linux, guardar SHA do código, SHA do XEX, identidade do dispositivo, logs/readback/hash dos pixels e CI Linux verde; repetir o resultado sem depender da fixture.

**Aceite M3.6:** todos os nove itens concluídos e prova física reproduzível do mesmo XEX autenticado em M3.5. O aceite não declara suporte Xenos geral nem compatibilidade com jogos arbitrários.

**Ordem fixa:** M3.5 inteiro → M3.6 inteiro. Enquanto M3.5 estiver aberto, M3.6 não pode trocar a fonte de estado por fixture. O M3 só fecha quando ambos forem aceitos.

M5/M6 podem avançar em paralelo **somente** em outro fluxo isolado, sem expandir o objetivo corrente. M7 ocorre continuamente, não apenas ao fim da GPU.

## Critério do primeiro objetivo pós-M0: M1

O primeiro `DRAW_INDX_2` do homebrew no RPTR 769 é primitiva **1 (ponto)**, count 1, AutoIndex, VS 24 dwords e PS 9 dwords. A tarefa não é inventar um triângulo fullscreen. Capturar dump de estado real (PM4, registradores RT/raster, constantes e microcódigo), comparar o comportamento do mesmo XEX com Canary e decidir **com prova** se o comando é no-op legítimo ou produz pixels. Ultrapassar RPTR 769 apenas após implementar a semântica correspondente; RPTR/fence causalmente coerentes. Tradutor genérico, EDRAM avançada e UI ficam fora de M1.

## Evidência M1 concluído — Linux (2026-12-15)

- XEX homebrew público: `Homebrew-App-Store-Xbox360-0.1.0.0` (XSDK), executado no probe Rust sem bypass.
- Estado capturado antes da correção: `DRAW_INDX_2`, primitiva 1, 1 índice AutoIndex, `RB_MODECONTROL=0x4`, `RB_SURFACE_INFO=0`, `RB_COLOR_INFO=0`, `RB_COLOR_MASK=0`, VS 24 DWORDs, PS 9 DWORDs, RPTR=769 e fence=0.
- Semântica comparada com código da branch `canary_experimental`: tanto `VulkanCommandProcessor::IssueDraw` quanto `D3D12CommandProcessor::IssueDraw` retornam sem rasterizar quando `surface_pitch==0` e o modo COPY não está ativo. **Comparação de código-fonte**, não trace dinâmico de execução do mesmo título no Canary; esta limitação é explícita.
- Condição implementada de forma restrita ao point-list AutoIndex de 1 índice em Color/Depth com pitch zero; modo COPY e draw com pitch válido continuam falhando fechados.
- Evidência autêntica no SHA `9af5cd55`: **24** draws sem superfície concluídos, `RPTR engine=826`, writeback guest `RPTR=826`, `fence=0`, `206` pacotes executados. Primeiro DRAW em 769 foi ultrapassado sem clear, draw Vulkan ou efeito EDRAM artificial. [Execução Linux com artefato de prova](https://github.com/GaliardArt/xenia-rust/actions/runs/49588535092).
- Próximo bloqueio **fora do M1**: pacote `0xC0043C00` no RPTR **826**, classificado `UnsupportedPacket`. Nenhuma nova tarefa foi iniciada.
- CI Linux do código SHA `9af5cd55`: [run 49588535005](https://github.com/GaliardArt/xenia-rust/actions/runs/49588535005), verde (fmt, Clippy, testes Rust, SPIR-V).

## Medição legada — rastreabilidade apenas

**2/36** pacotes aceitos (P01, P25), **1/12** frentes (B01), **0/8** objetivos finais, **0 frames** guest demonstrados. Esses denominadores não medem progresso diário e não serão ampliados por bugs.

## Checklist legado congelado — 36 pacotes

Marcar `[x]` apenas com evidência de aceitação do pacote; testes parciais permanecem `[ ]`.

### A. CPU / kernel / runtime
- [x] **P01** — Bootstrap MSR/FPU/VMX, prova negativa (B01).
- [ ] **P02** — ISA PPC 64-bit, FP/FPSCR, VMX/VMX128, CR/XER e atomização multicore (B02/B05).
- [ ] **P03** — Traces diferenciais PPC, TB/TBU, regressões por causa/forma/opcode (B02/B05).
- [ ] **P04** — Traps, SRR0/SRR1/MSR, DAR/DSISR, alinhamento, decrementer e retorno (B09).
- [ ] **P05** — Exports e ABI kernel/XAM, dispatcher, objetos, callbacks e ciclo de vida (B03).
- [ ] **P06** — APC rundown, DPC, IPI, IRQL, FIFO e shutdown anormal (B03/B09).
- [ ] **P07** — Tempo monotônico, timers, boost/decay, quantum e preempção (B03/B08).
- [ ] **P08** — Runtime persistente, seis threads, traps, yield e shutdown (B08).
- [ ] **P09** — Integração runtime/frontend e ciclo de vida do processo (B08).

### B. Loader / memória / serviços
- [ ] **P10** — XEX: compressão/encriptação, módulos, patches, relocations, imports e rollback (B06).
- [ ] **P11** — Reserva/commit/decommit, protect, aliases, física, MMIO e coerência (B04).
- [ ] **P12** — VFS: montagens, paths, volumes, diretórios, dispositivos, handles e limpeza (B07).
- [ ] **P13** — NT I/O: query, seek, offset, overlapped/async, status e ABI (B07).
- [ ] **P14** — HID, controles, entrada e eventos guest (B11).
- [ ] **P15** — APU e áudio funcional sincronizado ao runtime (B11).
- [ ] **P16** — XAM, perfis, conteúdo, serviços e efeitos reais (B03/B11).

### C. GPU Xenos
- [ ] **P17** — PM4 real: registradores, indiretos, DMA, waits, eventos, writes e IRQ (B10).
- [ ] **P18** — Índices, vertex buffers, fetch, endian, formatos/tiling e memória (B10).
- [ ] **P19** — Fluxo de shader: branch, loop, predicação, call/return e terminação (B10).
- [ ] **P20** — ALU escalar/vetorial, constantes, máscaras, clamp e exports (B10).
- [ ] **P21** — Vertex shader funcional (B10).
- [ ] **P22** — Pixel shader funcional (B10).
- [ ] **P23** — Texturas, samplers, mipmaps e formatos (B10).
- [ ] **P24** — Tradutor Xenos -> SPIR-V, validação, cache e invalidation (B10).
- [x] **P25** — Bootstrap Vulkan, clear/readback offscreen inicial e build Linux (**infraestrutura somente**).
- [ ] **P26** — Vulkan: recursos, uploads, buffers/imagens, barriers e sync (B10).
- [ ] **P27** — EDRAM, render targets, resolve, depth/stencil e memória guest (B10).
- [ ] **P28** — Pipeline de rasterização: assembly, viewport, scissor, depth/blend/cull (B10).
- [ ] **P29** — DRAW_INDX / DRAW_INDX_2 com efeitos renderizados (B10).
- [ ] **P30** — RPTR/fences/writeback/eventos/IRQ somente após trabalho real (B10).
- [ ] **P31** — Swapchain, framebuffer, present e primeiro frame guest (B10).
- [ ] **P32** — Vulkan físico Linux, device loss, frame e sync (B10).

### D. Integração / evidências
- [ ] **P33** — Diferencial dinâmico CPU/kernel/loader contra Canary (objetivo 6).
- [ ] **P34** — Diferencial GPU contra Canary: estado, pixels, erros e sincronização (B10).
- [ ] **P35** — Título end-to-end: XEX, syscalls, callbacks, dispositivos, GPU, loop e shutdown (objetivo 7).
- [ ] **P36** — Homebrew legal real, sem bypass, menu/loop, frame, SHA, traces e vídeo/imagem em Linux (B12).

**Total estático: 2/36 pacotes aceitos.** Subtarefas técnicas não alteram o número de pacotes.

## Aceite e relatório

- Testes positivos e negativos proporcionais ao comportamento, com falha explícita quando não suportado.
- `sh scripts/check.sh` e CI Linux verde no SHA final; diferencial Canary quando necessário.
- Captura de GPU **física Linux** para aceitar raster, readback e frame guest. Nenhuma prova diagnóstica externa substitui efeito guest real.
- Preservar causalidade de EDRAM, RPTR e fences. `instruction_limit` não equivale a boot.
- Relatório: SHA, objetivo, evidência do resultado, estado de encerramento, CI Linux e próximo objetivo somente depois da conclusão/encerramento.

## Backlog (não ampliar o objetivo ativo)

EDRAM avançada, texturas/formats não usados, JIT, refatoração grande de `cpu.rs`/`kernel.rs`, apresentação gráfica não pertinente ao bloqueio atual. Windows está suspenso por decisão de escopo, sem acompanhamento ativo.

- Testes `xenia-vulkan` que falham em GPU física e são pulados no CI sem ICD (pré-existentes no HEAD `5dc0e78f`, fora do caminho do triângulo): `physical_pm4_target_guard_rejects_rptr_alias_before_shader_or_read` (`InvalidCopyDestination` antes de `ReadPointerOverlap`) e `two_physical_guest_draws_preserve_edram_and_commit_real_pixels` (`MismatchedTargetExtent` em vez de `MissingSample`). O CI verde não exercita esses testes.
- Caminho pós-binding de `execute_draw_with_physical_memory_and_rptr` ainda retorna `UnsupportedState` sem rótulo (não é o caminho do triângulo in-IB).

[CPU](CPU.md) · [GPU](GPU.md) · [KERNEL](KERNEL.md)

## Continuidade observada após M1 (objetivo fechado)

- **WAIT_REG_MEM no RPTR 826 — CONCLUÍDO** em código `2aaf7ac8`, com leitura de `COHER_STATUS_HOST=0x01000000`, bit31 limpo, igualdade com referência zero sob máscara `0x80000000`. O Canary retorna de MakeCoherent sem efeitos nesse estado; sem cache fictício, o Rust avalia o wait, mantendo condição e tratamento de status31 ativo fail-closed.
- Homebrew real Linux: `RPTR engine=873`, writeback `RPTR=873`, 217 pacotes, fence final 1 produzido no lote posterior; testes confirmam que o wait isolado escreve apenas RPTR. [Prova XEX](https://github.com/GaliardArt/xenia-rust/actions/runs/49590485345) · [CI Linux](https://github.com/GaliardArt/xenia-rust/actions/runs/49590485216).
- **Próximo bloqueio para uma nova entrega:** RPTR 873, `INDIRECT_BUFFER 0x3F` com destino físico `0x00440000` e comprimento `0x70` DWORDs. Não incluído nesta entrega; a próxima execução deverá tratar somente a chamada indireta real e seus comandos, mantendo RPTR/fence fail-closed.

## Objetivo focado após M1 — RPTR 873 / INDIRECT_BUFFER — CONCLUÍDO

- Conteúdo original do XEX em `0x00440000`: 112 DWORDs, 54 Type-0 + EVENT_WRITE_SHD. Fixture fiel integrada ao teste com ring físico `0x00420000`, offset 873; o teste executa os 112 DWORDs, grava o evento `0x00430020=2`, e confirma RPTR físico 876 sem alterar fence não relacionado.
- Execução Linux real: após reinicialização do ring pelo guest, a lista ativa foi observada em `0x00020000`, evento em `0x00010020=2`. Resultado `RPTR=876`, `stalled=None`, 273 pacotes. **Não confundir as localizações**: teste da fixture no endereço original + execução autêntica na lista realocada. [Prova XEX](https://github.com/GaliardArt/xenia-rust/actions/runs/49594484296) · [CI](https://github.com/GaliardArt/xenia-rust/actions/runs/49594484160).
- Executor não faz skip: transação atômica de evento e RPTR depois da validação de todos os pacotes, sem aceitar conteúdo desconhecido. Testes de memória não mapeada e indireto aninhado preservam RPTR e registradores. Workflow temporário removido após a prova.
- O objetivo PM4 está encerrado; **M2 ainda não foi iniciado**. Não inflar o placar histórico de 36 pacotes por esta fatia.

## 2026-12-15 — M2, primeira entrega: VS XSDK autêntico — CONCLUÍDO

- **Objeto fechado:** somente o primeiro vertex shader de **24 DWORDs** observado no XEX Homebrew App Store no `DRAW_INDX_2` do RPTR 769. Os DWORDs são iguais ao dump do [run 49587952076](https://github.com/GaliardArt/xenia-rust/actions/runs/49587952076), fixados em `rust/xenia-vulkan/src/xsdk_first_vertex.rs`.
- **Diferencial semântico:** interpretação estrutural das 6 instruções CF (`EXEC, ALLOC, EXEC, ALLOC, EXEC, EXEC_END`) e das quatro cláusulas ALU conforme `ucode.h` e `shader_translator.cc` da branch Canary. Em todas, vector opcode `MAXv=2` e scalar opcode `RETAIN_PREV=50`. Nenhum resultado independente das ALUs é gravado, porque os masks são zero ou se sobrepõem. Seguindo exatamente `GetConstant0WriteMask` e `GetConstant1WriteMask` do Canary, o VS escreve **export0=(0,0,0,0)** e **export62/gl_Position=(0,0,0,1)**. A referência CPU calcula as lanes a partir desses masks (não de um triângulo inventado).
- **SPIR-V 1.0 produzido:** shader de vértices com os dois outputs de interface; `gl_PerVertex.Position` com BuiltIn e `Location 0` para interpolator0. Tradução é **estrita aos 24 DWORDs**: microcódigo diferente, predicação, máscaras diferentes e CF alterado são rejeitados; não se afirma suporte geral a shaders Xenos. O caminho gera módulo válido, **sem renderizar, submeter draws ou avançar RPTR/fence**.
- **Prova XEX Linux:** [workflow 49597200495](https://github.com/GaliardArt/xenia-rust/actions/runs/49597200495) executou o XEX original e registrou `guest_dwords=24 spirv_dwords=110 checksum=0x18D57426D86BC382 structure=Ok(()) canary_position=Ok([0.0, 0.0, 0.0, 1.0])`. O workflow também validou o shader pelo `spirv-val --target-env vulkan1.0`.
- **CI Linux:** [run 49597502623](https://github.com/GaliardArt/xenia-rust/actions/runs/49597502623), código `56be6f90`, aprovado (formatação, Clippy, testes do workspace e SPIR-V). Testes negativos exercitam alterações de ALU, CF e tamanho. Workflow temporário de probe removido após a prova.
- **Limite explícito da comparação Canary:** diferencial baseado em regras e fórmulas do **código-fonte do Canary**, não trace dinâmico do mesmo shader executado no Canary. Validar SPIR-V via `spirv-val` não é validar saída de raster Vulkan.
- Esta **entrega única está CONCLUÍDA**. O **marco M2 completo permanece EM ANDAMENTO**, pois exige outros shaders VS/PS e diferencial CPU×GPU. Checklist formal de pacotes permanece **2/36**. Não incluir PS, EDRAM ou outras frentes neste escopo.

## 2026-12-15 — M2: primeiro Pixel Shader XSDK — CONCLUÍDO

- Escopo: microcódigo PS autêntico de **9 DWORDs** capturado no homebrew XEX, RPTR 769, [run 49587952076](https://github.com/GaliardArt/xenia-rust/actions/runs/49587952076): `00000000 1001C400 22000000 C80F8000 00000000 C2000000 00000000 00000000 00000000`.
- Diferencial do código Canary `ucode.h`: CF `ALLOC, EXEC_END`; cláusula ALU `MAXv=2` / `RETAIN_PREV=50`, exportação de 4 lanes para PS color0, fontes temporárias **r0 e r0**, swizzle identidade. `MAXv(x,x)` seleciona um operando idêntico, inclusive para NaN ou zero com sinal; o resultado é o interpolador r0, **não** uma cor fixa.
- Novo módulo `xsdk_first_pixel.rs`: tradução estrita dos 9 DWORDs para SPIR-V 1.0 Fragment, `Location 0` de entrada e saída, carga e gravação do vetor sem reinterpretar seus bits. Microcódigo alterado é rejeitado; o caminho não executa renderização, nem modifica EDRAM, RPTR ou fence.
- Testes: caso positivo com bits IEEE-754 (incluindo NaN payload e -0.0); negativos de CF, máscaras, fonte, opcode e tamanho; verificação do módulo com `spirv-val --target-env vulkan1.0`; prova do XEX Linux e CI **concluídos**.
- Limite: comparação **semântica baseada no código-fonte Canary**, não execução diferencial do shader no binário Canary; o M2 completo requer ainda outras traduções e diferencial CPU×GPU. O placar formal de 36 pacotes não muda.
### Resultado verificado do primeiro PS

- **XEX real Linux:** [Actions 49599323142](https://github.com/GaliardArt/xenia-rust/actions/runs/49599323142) concluiu `probe-title: M2 first-pixel translated guest_dwords=9 spirv_dwords=72 checksum=0x950364CA46EC525E structure=Ok(()) canary_max_bits=Ok([1065353216, 2147483648, 2143294004, 3204448256])`. No mesmo workflow, o `spirv-val --target-env vulkan1.0` aceitou o módulo gerado.
- **CI Rust Linux:** [run 49599434800](https://github.com/GaliardArt/xenia-rust/actions/runs/49599434800), SHA `2048a16a`: rustfmt, Clippy, testes workspace e validação SPIR-V **aprovados**. Testes negativos recusam alteração de CF, máscara, fonte e microcódigo incompleto.
- **Semântica:** `MAXv(r0,r0)` equivale à cópia exata do interpolador 0 para o color export 0; caso NaN, a comparação seleciona a segunda entrada, que contém o mesmo padrão binário, e `-0.0` também é preservado. O módulo SPIR-V usa `OpLoad` seguido de `OpStore`; não inventa cor.
- **Ressalvas:** não houve execução diferencial binária no Canary, execução gráfica em GPU física, rasterização ou pixel lido da EDRAM. A saída foi validada por semântica do código-fonte, referência CPU bit-exata e pelo validador SPIR-V, não por captura de pixels.
- **Status da entrega: CONCLUÍDO.** M2 completo **permanece EM ANDAMENTO** até diferencial CPU×GPU e cobertura dos demais shaders. Nenhum pacote legado adicional foi aceito; **2/36**.

## 2026-12-15 — M2 diferencial CPU×GPU dos primeiros VS/PS — BLOQUEADO (GPU física ausente)

- **Objetivo fechado:** executar *os módulos SPIR-V autênticos* de VS (24 DWORDs) e PS (9 DWORDs), não shaders de diagnóstico substitutos, no Vulkan Linux; fazer readback independente e confrontar a posição do VS e o export de cor do PS com a semântica estabelecida pelo Canary e pelas referências CPU.
- **Código implementado:** `VulkanBackend::draw_first_xsdk_shader_pair_diagnostic` valida os dois microcódigos reais, usa os módulos gerados por `translate_first_xsdk_vertex` e `translate_first_xsdk_pixel`, submete `POINT_LIST` com um vértice (o VS exporta posição constante, portanto um triângulo seria degenerado), e permite readback RGBA8 no alvo de diagnóstico. A regressão exige um único ponto central RGBA=(0,0,0,0), fundo preservado; referência CPU deriva a posição `(0,0,0,1)` e a cor da saída constante zero do VS seguida da cópia `MAXv(r0,r0)` do PS. Qualquer pixel fora da cobertura ou cor divergente reprova. Este fluxo não modifica RPTR, fence ou EDRAM guest.
- **Proteção fail-closed:** a regressão de hardware só aceita dispositivos Vulkan `DISCRETE_GPU` ou `INTEGRATED_GPU`. Microcódigos alterados são recusados. Nenhuma validação apenas de SPIR-V, CPU ou llvmpipe conta como prova de execução física.
- **Bloqueio reproduzido:** [Actions 49600365738](https://github.com/GaliardArt/xenia-rust/actions/runs/49600365738), runner `ubuntu-latest`: `vulkaninfo` identificou somente `llvmpipe (LLVM 22.1.2, 256 bits)`, `deviceType=PHYSICAL_DEVICE_TYPE_CPU`; o teste de hardware falhou intencionalmente **antes da submissão**: `BLOCKED: Vulkan device is not a physical discrete/integrated GPU`. Ambiente de execução deste agente também não expõe `/dev/dri`.
- **Resultado real:** **BLOQUEADO**, sem execução GPU física, readback físico ou prova de saída rasterizada. O resultado não encerra o marco M2 nem aceita pacote extra; placar legado permanece 2/36.
- **Reprodução em Linux com GPU física:** `XENIA_REQUIRE_PHYSICAL_XSDK_DIFFERENTIAL=1 cargo test --locked -p xenia-vulkan authentic_xsdk_pair_requires_physical_vulkan_and_readback -- --nocapture`. Exigir o nome/tipo da GPU no log e leitura sincronizada verificável, não somente compilação ou `spirv-val`. Se o dispositivo físico falhar na rasterização, tratar o erro real no mesmo objetivo, sem ampliar escopo.
- **Referência diferencial:** `MAXv(r0,r0)` do PS copia os bits do interpolador 0; `gl_Position=(0,0,0,1)` e export0 zero vêm dos masks Canary do primeiro VS. Isso é uma referência derivada do código Canary, **não** uma captura diferencial do binário Canary.

## 2026-12-15 — Atualização: primeiro diferencial VS/PS em GPU física Linux — CONCLUÍDO

- **Evidência fornecida pelo desenvolvedor**, executada localmente na máquina Linux com `XENIA_REQUIRE_PHYSICAL_XSDK_DIFFERENTIAL=1 cargo test --locked -p xenia-vulkan authentic_xsdk_pair_requires_physical_vulkan_and_readback -- --nocapture`. Transcript publicado na conversa; não é log de GitHub Actions nem execução remotamente atestada pelo agente.
- Dispositivo identificado pelo próprio teste Vulkan: `AMD Radeon RX 580 2048SP (RADV POLARIS10)`, `vendor=1002`, `device=6fdf`, GPU discreta real (diferente do `llvmpipe` da CI).
- Resultado reportado: `XSDK physical differential PASS: one center pixel rgba=00000000; background intact` e `test diagnostic_pipeline::tests::authentic_xsdk_pair_requires_physical_vulkan_and_readback ... ok`, **1 passed, 0 failed**, em 0.55 s de execução do teste. O teste submete o **primeiro VS real de 24 DWORDs** e o **primeiro PS real de 9 DWORDs** como SPIR-V no pipeline diagnóstico `POINT_LIST`, sincroniza Vulkan e compara readback RGBA8 com as saídas CPU esperadas (posição central, cor zero e fundo inalterado).
- **A entrega previamente BLOQUEADA está agora CONCLUÍDA** com base no transcript real recebido. O runner GitHub permanece sem GPU física; [bloqueio original](https://github.com/GaliardArt/xenia-rust/actions/runs/49600365738) é histórico, não o estado atual desta entrega.
- CI de código no SHA `237923dc`: [Linux CI 49600641128](https://github.com/GaliardArt/xenia-rust/actions/runs/49600641128) **verde**, independentemente do teste físico local. A edição atual apenas documenta a prova do hardware.
- **Limite mantido:** a prova física é do par de shaders no **pipeline diagnóstico isolado**, não é execução PM4 do DRAW do homebrew, frame real, EDRAM guest ou trace dinâmico do binário Canary. O marco M2 geral permanece **EM ANDAMENTO** para cobertura de outros microcódigos e diferencial abrangente; nenhum pacote legado inteiro adicional foi aceito (**2/36**).

## 2026-12-15 — M2: inventário de microcódigos reais do XEX — CONCLUÍDO

**Objetivo fechado:** determinar se o percurso real do XEX Homebrew App Store carrega outros VS/PS além dos dois já traduzidos e validados na RX 580. A execução PM4 agora preserva, em histórico limitado a 64 registros, os `IM_LOAD_IMMEDIATE` **somente após commit de RPTR**. Cada registro contém estágio, endereço físico do ring, RPTR do pacote e todos os DWORDs de microcódigo. Os registros persistem à reinicialização do ring; truncamento é sinalizado e não pode ser confundido com cobertura completa. Esse diagnóstico não modifica o efeito dos shaders, RPTR, fence nem EDRAM.

**Prova no XEX original:** [Actions 49602828368](https://github.com/GaliardArt/xenia-rust/actions/runs/49602828368) — **4 uploads PM4, 4 capturados, 2 shaders únicos, 0 não suportados, nenhum truncamento**. A sequência real foi VS 24 DWORDs, PS 9 DWORDs, VS 24 DWORDs repetido, PS 9 DWORDs repetido. Ambos traduzem pelos módulos já testados: VS para 110 DWORDs SPIR-V, PS para 72 DWORDs SPIR-V. O inventário percorreu o probe de 5.000.000 de instruções e **não demonstra que outros títulos ou outros percursos do XEX não usem shaders adicionais**.

**Regressões:** teste positivo confirma estágios, DWORDs e provenance dos dois uploads, RPTR associado e preservação após reinicialização do ring; testes negativos recusam uploads inválidos e não registram efeitos sem writeback. [CI Linux 49603119804](https://github.com/GaliardArt/xenia-rust/actions/runs/49603119804), código `965421cc`: rustfmt, Clippy, testes do workspace e validação SPIR-V verdes. O workflow temporário do XEX foi retirado após aprovação, mantendo seus logs no Actions.

**Aceite do marco:** **M2 CONCLUÍDO estritamente para os shaders observados neste percurso do homebrew**: os dois microcódigos distintos foram traduzidos, o par foi executado na RX 580 RADV com readback e confronto com a referência CPU (transcript fornecido pelo desenvolvedor, registrado anteriormente), e o inventário não encontrou outras variantes. **Não alegar** tradutor Xenos genérico, diferencial binário com Canary, EDRAM/raster guest ou primeiro frame. Novos shaders em outros percursos/títulos ficam fora deste escopo. Checklist histórica de 36 pacotes permanece **2/36**, sem somar pacotes completos fictícios.

## 2026-12-15 — M3, primeira operação PM4 com render target — BLOQUEADO por ausência de superfície guest

- **Objetivo:** identificar a primeira operação efetivamente rasterizável do homebrew, verificar render target EDRAM guest antes de qualquer submissão Vulkan e produzir efeitos guest causalmente demonstráveis. **Não há draw rasterizável no percurso real observado**; não foi criado RT fictício, EDRAM inicial artificial, RPTR/fence antecipado ou pixel sintético.
- **Prova autenticada:** [Actions 49604024113](https://github.com/GaliardArt/xenia-rust/actions/runs/49604024113), XEX Homebrew App Store original, probe Linux com 5.000.000 de instruções. **48 DRAW_INDX_2 com escrita RPTR concluída, 48 evidências capturadas, sem truncamento, `stalled=None`**. São duas sequências de 24 draws, RPTR 769..815 de dois em dois. Em todas: `raw_initiator=0x00010081`, `RB_MODECONTROL=4`, `RB_SURFACE_INFO=0`, `RB_COLOR_INFO=0`, `surface_pitch=0`. Nenhum desses comandos configura uma superfície EDRAM renderizável. A ausência refere-se **somente** ao percurso executado, não a outros XEX/paths. O Canary `src/xenia/gpu/draw_util.cc`, `IsRasterizationPotentiallyDone`, e `src/xenia/gpu/vulkan/vulkan_command_processor.cc` retornam sem raster quando `surface_pitch=0`.
- **Código e testes:** `GpuSurfaceLessDrawEvidence` captura ring, RPTR, iniciador e registradores *somente após retorno bem-sucedido do writeback PM4*. Histórico persistente a resets de ring, limitado a 64 eventos com sinalização de truncamento, disponível no `probe-title`. Teste positivo verifica superfície vazia e persistência; negativos verificam que sem RPTR escrito não há prova causal e COPY mode/RT válido não recebe falsamente a classificação de surface-less. Nenhum efeito novo na GPU física é reivindicado.
- **CI Linux:** [Actions 49604135445](https://github.com/GaliardArt/xenia-rust/actions/runs/49604135445), código `0f4251e4`: fmt, Clippy, testes workspace e validação SPIR-V **aprovados**. [Prova XEX 49604024113](https://github.com/GaliardArt/xenia-rust/actions/runs/49604024113) aprovada. Workflow de probe temporário removido após capturar resultado.
- **Guest real escolhido para desbloquear M3, ainda não executado:** projeto público de código-fonte [`xenosworks/xsdk/samples/triangle`](https://github.com/xenosworks/xsdk/tree/main/samples/triangle) (`main.c`, `triangle.vert`, `triangle.frag`, `CMakeLists.txt`). A rotina `draw()` chama `xsdk_gpu_set_target(width,height)`, configura shaders e vértices, `xsdk_gpu_draw(XSDK_PRIMITIVE_TRIANGLE_LIST,3)` e `xsdk_gpu_resolve(...)`. O autor indica que o fundo do primeiro frame pode conter EDRAM anterior indefinida; nenhuma inicialização implícita é permitida. É **candidato real reproduzível a compilar e instrumentar**, não prova de que o Xenia Rust já o carrega ou desenha. Antes de qualquer raster, obter XEX autêntico desse sample, executá-lo no probe e verificar os registradores guest, geometria, conteúdos e efeitos de memória/EDRAM, comparando com Canary. Não criar novo shader/pipeline para um trace ainda não capturado.
- **Estado desta entrega: BLOQUEADO para rasterização guest, diagnóstico real CONCLUÍDO.** M3 permanece aberto; M0–M2 concluídos; checklist formal **2/36**. A validação anterior de VS/PS na RX 580 usa pipeline diagnóstico e **não substitui o render guest PM4**.

## 2026-12-15 — M3: tentativa de obter XEX do XSDK triangle — BLOQUEADO (sem artefato executado)

- **Objetivo:** obter um .xex real de [xenosworks/xsdk/samples/triangle](https://github.com/xenosworks/xsdk/tree/main/samples/triangle), executá-lo no probe Linux e somente depois de comprovar RT/EDRAM guest implementar rasterização causal. O homebrew anterior permanece com 48 draws de pitch=0, sem superfície. **Nenhum primeiro quadro guest foi comprovado.**
- **Proveniência:** upstream XSDK fixado no SHA `9e6de98f6b5d737bce0fecd2864edae94bdd2637`. Não há `samples/triangle/triangle.xex` pré-compilado no repositório. O build oficial requer GCC 15.3, binutils 2.47 e newlib 4.6 modificados para `powerpc-xsdk-elf`; não substituir por um cross-compiler comum. `.github/workflows/m3-xsdk-triangle-xex.yml` compila esse toolchain e o sample, valida XEX2 e SHA-256, executa `inspect-xex`/`probe-title` em Linux e exporta artefatos/logs.
- **Tentativas:** [run 49605076647](https://github.com/GaliardArt/xenia-rust/actions/runs/49605076647) falhou antes de compilar, pois o script do XSDK não tinha permissão de execução; a invocação foi corrigida para `bash` em `3cabc1af`. [run 49605426749](https://github.com/GaliardArt/xenia-rust/actions/runs/49605426749) chegou à construção da toolchain oficial e **ainda estava em execução na última inspeção desta entrega**. Não existe prova nesta data de que o novo XEX tenha sido criado ou executado.
- **Código fail-closed:** `tools/verify_xsdk_triangle_trace.py` verifica cabeçalho XEX2/hash e classifica um draw apenas como **CANDIDATE** se houver estado guest real, primitiva triangle-list com 3 vértices, modo 4 e `RB_SURFACE_INFO.surface_pitch > 0`. Ausência de snapshot, pitch=0, COPY mode ou primitiva incorreta é **BLOCKED**. Mesmo CANDIDATE **não** demonstra EDRAM, pixels, RPTR ou fence. `tools/tests/test_triangle_trace.py` contém seis testes positivos/negativos; [CI Linux 49605834637](https://github.com/GaliardArt/xenia-rust/actions/runs/49605834637) aprovado. Fixtures do parser não são trace guest.
- **Estado da entrega: BLOQUEADO.** Nenhum XEX triangle executado, nenhum RT guest válido comprovado, nenhum draw Vulkan/EDRAM implementado. O job de compilação oficial poderá produzir outro resultado, mas não será declarado como sucesso sem logs. Próxima ação do mesmo objetivo: inspecionar resultado desse run, executar o XEX real se construído e só então avaliar o menor caminho causal. M3 aberto, 2/36 pacotes legados aceitos.


## M3 — dependência direta do XSDK triangle (2026-12-15)

O [run 49605426749](https://github.com/GaliardArt/xenia-rust/actions/runs/49605426749) terminou em falha **após** compilar toolchain XSDK upstream e o `triangle.xex` XEX2 autêntico (413696 bytes, SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`). `inspect-xex` passou; `probe-title` falhou na inicialização com `missing variable backing xboxkrnl.exe ordinal=0x0158` / `ExportNotFound`. Correção isolada: backing real de `XboxKrnlVersion` com layout 8 bytes BE u16 e versão padrão Canary `2.0.1888.0`, teste positivo de memória de processo e negativo de ordinal vizinho não respaldado. Novo CI necessário para conhecer a próxima operação guest; por enquanto M3 permanece **BLOQUEADO** e RPTR/fence/EDRAM continuam fail-closed. Nenhum pacote do checklist 36 foi aceito.


## 2026-12-15 — M3 triangle: limite comprovado do controlador de vídeo

- [Run 49610900045](https://github.com/GaliardArt/xenia-rust/actions/runs/49610900045): compilação PPC e `triangle.xex` autêntico bem-sucedidas; SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90` (413696 bytes). `inspect-xex` **exit=0**; `probe-title` **exit=0**, mas o gate do workflow rejeita corretamente a ausência de captura de draw com RT.
- Trace guest: `unresolved unique kernel imports=0`, `unbacked kernel variables=0`, processo com 83 imports e 69092 instruções até `guest_process_terminated`. Log do próprio título: `display: no display controller`; `xsdk_splash_show failed: 0xC00000BB`; `xsdk_present_open failed: 0xC00000BB`; `exit: status 1`.
- Origem upstream confirmada em `xenosworks/xsdk@9e6de98f`, `src/display.c::xsdk_display_open`: a leitura de `gpu_registers[0x1961]` (AVIVO_D1MODE_VIEWPORT_SIZE) retorna zero, e o XSDK retorna `STATUS_NOT_SUPPORTED` **antes** de configurar o alvo; o sample termina sem chamar seu `draw()`. O estado inicial do MMIO Rust é zero; o ring PM4 não inicializa hardware de display.
- PM4 observado: 273 pacotes, 48 `DRAW_INDX_2` sem superfície, `RB_SURFACE_INFO=0`, pitch 0 e `stalled=None`. `gpu ring physical=0` e leitura pós-término retornou `AddressSpace(UnmappedAddress)`; não é evidência de RT válido.
- Não é lícito estabelecer `AVIVO_D1MODE_VIEWPORT_SIZE` a 1280x720 arbitrariamente, simular vblank/LUT ou tratar `probe-title exit=0` como sucesso gráfico. Próxima dependência direta: inicialização causal e verificável do controlador de vídeo e seus estados associados, sem injeção artificial de registradores. M3 **BLOQUEADO**, nenhum frame, pixel, RPTR ou fence adicional declarado.
- Regressão positiva/negativa: sem estado de hardware evidenciado, viewport MMIO é zero inclusive após configuração do ring; somente uma escrita explícita altera bytes lidos. CI Linux continua obrigatório.


## M3 — rastreio da origem do controlador de vídeo Xenos (2026-12-15)

- [Canary `graphics_system.cc::GraphicsSystem::ReadRegister`](https://github.com/GaliardArt/xenia-rust/blob/canary_experimental/src/xenia/gpu/graphics_system.cc) trata `0x1961` retornando literalmente `0x050002D0` (1280x720). **É resposta fixa do emulador**, sem derivação de configuração efetiva do controlador guest; não serve como prova de inicialização causal. Esse valor não foi transplantado para o Rust.
- [XSDK upstream `src/display.c::xsdk_display_open`](https://github.com/xenosworks/xsdk/blob/9e6de98f6b5d737bce0fecd2864edae94bdd2637/src/display.c) lê `AVIVO_D1MODE_VIEWPORT_SIZE (0x1961)`, falha com `STATUS_NOT_SUPPORTED` se zero; em seguida executa `fill_lut` gravando `DC_LUT_AUTOFILL (0x1928)=1` e espera o bit `AUTOFILL_DONE=2`, e depende ainda de `D1CRTC_DOUBLE_BUFFER_CONTROL (0x183B)`, scaler e vblank para a apresentação. Não é correto preencher só viewport e declarar display funcional.
- [Canary `xboxkrnl_video.cc::VdQueryVideoMode`](https://github.com/GaliardArt/xenia-rust/blob/canary_experimental/src/xenia/kernel/xboxkrnl/xboxkrnl_video.cc) usa configuração XConfig para reportar modo; este resultado **não** alimenta o valor fixo de `0x1961` no caminho MMIO do Canary. Não presumir equivalência.
- No trace `triangle.xex` genuíno do run [49610900045](https://github.com/GaliardArt/xenia-rust/actions/runs/49610900045), `probe-title exit=0` apenas significa que o diagnóstico terminou; `xsdk_display_open` ainda falha e não há `GuestRenderTargetBinding` nem operação PM4 com RT válido. O binário já foi compilado e reexecutado; não houve mudança causal que justificasse repetir a custosa toolchain nesta entrega.
- Teste de regressão positivo/negativo limita o contrato: escritas explícitas de viewport e LUT são legíveis pelo guest, mas o banco MMIO não cria o bit de conclusão da LUT, flip nem eventos de display. Esta é uma **prova de ausência de efeitos inventados**, não implementação do controlador. M3 permanece **BLOQUEADO** até existir origem observável e transação temporal correta para estado de display, LUT e sinais; nenhum RPTR/fence foi liberado.


## M3 — observação direta de MMIO guest (2026-12-15)

- O Canary responde a `GraphicsSystem::ReadRegister(0x1961)` com `0x050002D0` fixo, não derivado do XConfig ou de uma escrita guest. Não há evidência para inicializar viewport no Rust dessa forma.
- Instrumentação estritamente passiva adicionada a `GuestGpuState::read_mmio_bytes/write_mmio_bytes`: conta leituras/escritas diretas, e registra o último valor dos registradores `0x1961`, `0x1928`, `0x183B`, `0x1951` e `0x194C`. `probe-title` imprime a captura **antes** de suas próprias leituras diagnósticas. Contadores não representam estados de hardware, podem ignorar alterações por PM4 e não geram efeitos.
- Testes positivos verificam contadores e leitura fiel do valor escrito no LUT, sem produzir `AUTOFILL_DONE`; testes negativos verificam rejeição de acesso MMIO fora do aperture sem observações. Ring, RPTR, fence e EDRAM permanecem inalterados pela instrumentação.
- A reexecução do `triangle.xex` autêntico foi habilitada no workflow Linux ao alterar arquivos de observação. Gate do workflow continua exigindo draw guest com RT válido e reprova o encerramento prematuro do título. Sem origem autenticada para viewport/LUT/flip/vblank, **M3 permanece BLOQUEADO**; nenhuma resolução, conclusão de hardware ou pixel foi inventado.


## M3 — reexecução Linux do XEX autêntico sem recompilar a toolchain (2026-12-15)

O workflow `.github/workflows/m3-xsdk-display-probe.yml` reutiliza somente o `triangle.xex` de `run 49610900045`, validando SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90` antes de `inspect-xex` e `probe-title`. Executa o core atual com instrumento passivo MMIO para registrar leituras e escritas efetivas de viewport, LUT, flip, vblank e contador de linha. O resultado `M3_BLOCKED_DIAGNOSTIC` significa diagnóstico executado, **não** rasterização aprovada. Se houver draw pendente, ainda é obrigatório demonstrar RT guest válido e prova causal; RPTR/fence seguem fechados. O workflow foi criado para obter evidência sem a recompilação de 20+ minutos do compilador PPC. 


## M3 — resultado conclusivo do probe de display guest (2026-12-15)

- [Workflow Linux 49618055643](https://github.com/GaliardArt/xenia-rust/actions/runs/49618055643) **SUCCESS exclusivamente como diagnóstico**, no código `34bfc39d`, reexecutou o `triangle.xex` original do artifact `49610900045`. O binário passou pelo gate SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90` antes de `inspect-xex`/`probe-title`. Artefato `m3-authentic-display-mmio-probe-linux`, id `16917955634`, contém logs completos.
- **Observação MMIO guest (antes das leituras diagnósticas):** `0x1961 viewport reads=2 writes=0 last_read=0`; `0x1928 LUT reads=0 writes=0`; `0x183B flip reads=0 writes=0`; `0x1951 interrupt reads=0 writes=0`; `0x194C line reads=0 writes=0`. Assim, a origem imediata do bloqueio é a **leitura guest de viewport zero**; os demais registradores nem chegam a ser consultados porque `xsdk_display_open` retorna primeiro.
- Execução encerrou com `instructions=69309`, `reason=guest_process_terminated`. Log guest confirma duas mensagens `display: no display controller`, `xsdk_splash_show failed: 0xC00000BB` e `xsdk_present_open failed: 0xC00000BB`. Capturados `48` draws sem superfície, `stalled=None`, mas **nenhum DRAW com RT válido**. O resultado `M3_BLOCKED_DIAGNOSTIC` descreve corretamente o gate ainda não atingido.
- Comparação diferencial: o Canary devolve `0x050002D0` diretamente na leitura de `0x1961`, sem origem física demonstrada, logo não constitui modelo causal que se possa simplesmente copiar para o Rust. O XSDK exige inicialização posterior de LUT, controle de flip e sinais temporais, que não podem ser marcados como completos sem prova. **M3 BLOQUEADO**. Nenhum pixel, render target, alteração fictícia de RPTR ou fence foi adicionada. Os contadores MMIO demonstram somente acessos diretos, não conclusões de hardware.


## M3 — origem física comprovada, boot guest ainda ausente (2026-12-15)

- Inspeção direta dos resultados públicos do XSDK upstream (`xenosworks/xsdk@9e6de98f6b5d737bce0fecd2864edae94bdd2637`): `results/2026-10-10-probe-swap-3/xsdk.log` relata na **entrada do título em console real**: `D1GRPH enable=1`, `control=2`, `surface=0`, `pitch=0x280`, `x end=0x280`, `y end=0x1E0`, `viewport=0x028001E0`, `scaler enable=1`. A mesma linha de log relata **saída de vídeo 1280x720**, distinta do viewport/front-buffer **640x480**. Esses valores foram **medidos no console**, não derivados de uma escrita do triangle.
- `results/2026-10-10-probe-guide-2/xsdk.log` registra os valores iniciais e o handoff do Guide/XAM. `docs/HARDWARE.md` confirma que `VdInitializeEngines` transfere posse da GPU e que XAM já possuía seu display/scanout, enquanto `src/display.c` espera viewport não nulo. A fonte física desses valores é portanto o **estado pré-existente do subsistema de display do console na entrada do título**. **Não** há, porém, sequência de boot firmware/XAM reproduzida no Rust que constitua o mesmo estado com causalidade.
- No Canary `graphics_system.cc::ReadRegister(0x1961)` retorna fixamente `0x050002D0` (1280x720), desacoplado de `VdQueryVideoMode`/XConfig. Não confundir saída física, front buffer, viewport e artefato do emulador.
- Teste negativo/positivo novo: criar `GuestGpuState` e inicializar somente o ring deixa viewport/LUT/flip a zero; escrever explicitamente o valor de viewport **medido** torna esse valor legível, sem produzir LUT, flip, fence ou evento de vblank. Esta escrita ocorre **somente no teste**, não na inicialização da GPU nem durante o `triangle.xex`.
- Já foi reexecutado o `triangle.xex` autêntico SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90` no run Linux **49618055643**, com `0x1961 reads=2 writes=0 last_read=0`, nenhum acesso LUT/flip/vblank, 48 draws sem RT. Não repetir o mesmo XEX sem alteração causal da origem do estado. Sem implementação comprovada do boot/XAM de display, **M3 BLOQUEADO**, RPTR/fence e Vulkan/EDRAM permanecem fail-closed.


## M3 — audit da transferência boot/XAM -> título (2026-12-15)

- `KernelRuntime::with_clock_config` cria `ProcessTable`, MMIO GPU default zero e registra export shims; **não** executa firmware Xbox 360 ou uma sessão XAM que produza estado de scanout antes do XEX. `load_xex_process` instancia diretamente o processo do título. Assim, a ausência do viewport não decorre de uma escrita perdida: falta uma etapa anterior de boot/handoff no runtime.
- `register_default_video_query_shims` fornece respostas fixas para `VdInitializeEngines=1` e `VdShutdownEngines=0`, mas não constrói estado do display. Novo teste positivo/negativo chama ambos os exports com contexto de processo e verifica que viewport/LUT/flip continuam zero e writeback não é modificado; uma escrita guest explícita de `0x028001E0` deve, em contraste, ser visível sem ativar LUT ou flip. Não se confundem sucesso do export e configuração real do dispositivo.
- Evidência externa: `xenosworks/xsdk@9e6de98f`, `results/2026-10-10-probe-swap-3/xsdk.log` mostra D1GRPH=640x480 e viewport `0x028001E0` já no início do título; o mesmo log distingue saída 1280x720. `src/xenia/gpu/graphics_system.cc` do Canary retorna `0x050002D0` fixo, não uma derivação do handoff. A origem anterior ao título é comprovada; sua sequência detalhada de inicialização no firmware/XAM ainda não foi capturada.
- XEX autêntico de SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90` já reexecutado pelo workflow Linux `49619209357`: viewport lido duas vezes com zero, sem escrita, sem LUT/flip/vblank, nenhum RT válido; gate `M3_BLOCKED_DIAGNOSTIC`. Como nenhum estado causal novo foi ativado, o re-probe é controle negativo e não demonstra progresso de rasterização.
- **M3 BLOQUEADO** enquanto não houver reprodução do bootstrap de vídeo XAM/kernel/firmware. Nenhum snapshot inicial foi injetado, nenhuma conclusão de LUT/vblank foi inventada, nenhum RPTR, fence, RT ou Vulkan/EDRAM foi liberado.


## M3 — origem do handoff e cronologia observável (2026-12-15)

- O XSDK upstream `src/gpu.c::xsdk_gpu_open` chama `VdInitializeEngines` antes de configurar ring e writeback; `xsdk_gpu_close` chama `VdShutdownEngines` apenas após sua espera de GPU. `docs/HARDWARE.md` relata uma transferência de posse real de XAM para o título nessas chamadas no console, mas não fornece execução do firmware anterior em nosso runtime.
- No Rust, ambas as exports continuam sendo **shims de retorno**. Instrumentação nova registra somente a cronologia de despacho dos dois exports; `probe-title` apresenta `M3 engine handoff export requests` com `verified_handoff=false`. Não se infere transferência de posse do fato de um syscall ter retornado sucesso.
- Testes positivos/negativos demonstram cronologia exata das chamadas, estado inicialmente vazio e preservação do viewport nulo e writeback sem configuração apesar do resultado positivo de `VdInitializeEngines`. Não foi inserido snapshot do console ou dado valor artificial a `0x1961`.
- Necessidade pendente: guest real do boot/XAM, ou outra fonte reproduzível da programação inicial do display, incluindo a ordem causal e eventos de LUT/scanout. Sem isso, apenas os eventos de chamada são observáveis; o `triangle.xex` ainda não demonstra RT guest válido. RPTR/fence e Vulkan/EDRAM permanecem fail-closed. M3 **BLOQUEADO**.


## M3 — dois ciclos reais de exports no triangle.xex (2026-12-15)

- Reexecução Linux do XEX autêntico e SHA-256 conferido: [run 49621145316](https://github.com/GaliardArt/xenia-rust/actions/runs/49621145316) **SUCCESS apenas para a captura diagnóstica**. Saída concreta: `probe-title: M3 engine handoff export requests count=4 ordered=["VdInitializeEngines", "VdShutdownEngines", "VdInitializeEngines", "VdShutdownEngines"] verified_handoff=false`.
- O título efetivamente chama os exports em **dois ciclos**; cada despacho pode retornar sucesso sem que o emulador tenha executado bootstrap do scanout no firmware/XAM. Este é o primeiro trace objetivo da ordem dessas chamadas no XEX original; não é prova de handoff físico.
- MMIO guest continua `0x1961 reads=2 writes=0 last_read=0`, sem acessos a LUT/flip/vblank; nenhum PM4 com render target válido. O novo workflow exige **exatamente** a cronologia documentada e `verified_handoff=false`, além do controle negativo do viewport, até que uma implementação causal real torne apropriado revisar esses gates. Não se fabrica pixel, evento de controlador, RPTR ou fence.
- Artefato: `m3-authentic-display-mmio-probe-linux` no run 49621145316. O teste positivo de cronologia e o negativo de ausência de inicialização automática estão no `kernel.rs`. **M3 BLOQUEADO**.


## M3 — evidência do estado de scanout durante chamadas de Vd (2026-12-15)

A referência em `xenosworks/xsdk@9e6de98f`, `docs/HARDWARE.md`, observa que `VdInitializeEngines` transfere o controle do *command processor* de XAM para o título, porém não alterou os registradores de display no teste físico `probe-guide-2`. O Guide/XAM efetivamente altera `D1GRPH_PRIMARY_SURFACE_ADDRESS` (0x1844), `D1GRPH_PITCH` (0x1848), viewport (0x1961) e controle de aplicação (0x183B), além de estado da LUT (0x1928). A configuração preexistente antes do título não é criada pelo XEX.

O core Rust passou a registrar uma **amostra read-only do banco MMIO** em cada despacho dos exports `VdInitializeEngines`/`VdShutdownEngines`: viewport, superfície física, pitch, LUT e flip. A amostragem não chama `read_mmio_bytes`, logo não contamina a contagem de leituras do guest. O `probe-title` publica essas amostras ao lado da ordem já verificada; nenhuma delas prova que o hardware aceitou o controle ou mostrou pixels. Testes positivos demonstram que **somente uma escrita MMIO explícita** altera a amostra subsequente, sem aplicar LUT, avançar RPTR/fence ou criar RT; negativos comprovam amostras inicialmente nulas, sem leitura guest artificial.
A ausência de bootstrap XAM/firmware no Rust permanece o bloqueio de M3. Nenhum snapshot de 640x480, valor fixo Canary, LUT_DONE ou sinal de vblank foi implantado.


## M3 — prova diferencial nos quatro handoffs do XSDK (2026-12-15)

O [run Linux 49632365741](https://github.com/GaliardArt/xenia-rust/actions/runs/49632365741), usando o XEX oficial autêntico validado pelo SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`, capturou na entrada de **cada um** dos quatro exports: viewport `0x00000000`, superfície primária `0x00000000`, pitch `0`, LUT `0x00000000`, flip `0x00000000`. Ordem observada: Initialize, Shutdown, Initialize, Shutdown; `verified_handoff=false`. Telemetria de acesso guest separada confirma duas leituras de `0x1961` devolvendo zero, sem escrita.

A evidência física XSDK `docs/HARDWARE.md` (`probe-guide-2`) afirma que `VdInitializeEngines` não modificou os registradores do display de console já inicializado, embora tenha transferido o processador de comandos de XAM para o título. Consequentemente, o modelo Rust **não pode** implementar um fake de viewport em `VdInitializeEngines` nem atribuir a `VdShutdownEngines` a criação retroativa do estado de boot. O componente ausente é a programação anterior, por XAM/firmware, não observada em um bootstrap Rust. Novo gate assertivo em Linux fixa os cinco valores nulos **para cada export** até que uma implementação causal válida exija atualizar o teste e prove a nova origem. Nenhum evento LUT/flip/vblank, RT, RPTR ou fence declarado. **M3 BLOQUEADO**.


## M3 — auditoria de escrita dos registradores que realmente alimentam o scanout (2026-12-15)

- `xenosworks/xsdk@9e6de98f6b5d737bce0fecd2864edae94bdd2637`, `docs/HARDWARE.md` (seções *How XAM switches the display* e *What XAM writes to show the Guide*), identifica as transições reais do display: `D1GRPH_PRIMARY_SURFACE_ADDRESS` índice `0x1844`, pitch `0x1848`, X_END `0x184D`, Y_END `0x184E` e o par em `0x0A10/0x0A11` (endereços em bytes 0x2840/0x2844), além de viewport `0x1961` e flip `0x183B`. Esses valores são escritos por XAM ao exibir o Guide; o trace físico de `VdInitializeEngines` não mostrou a criação deles.
- A observabilidade MMIO direta do core foi ampliada de cinco para **onze registradores**, cobrindo os dois caminhos de endereço/pitch do scanout. O novo gate do `triangle.xex` exige que o guest não tenha gerado nenhuma leitura/escrita desses seis índices extras antes do retorno prematuro. Assim se distingue *bootstrap ausente* de *escrita guest que deixou de ser observada*; a instrumentação continua passiva e não rastreia operações internas de firmware inexistente.
- Testes positivos verificam observação de escrita explícita do pitch. Testes negativos verificam que o despacho de `VdInitializeEngines` não insere uma escrita falsa, não cria superfície, LUT ou writeback. O trace do XEX autenticado permanece obrigatório; RPTR/fence e Vulkan/EDRAM só podem avançar após RT real. M3 **BLOQUEADO** até existir programação causal do estado de display anterior ao título.


## M3 — cronologia causal limitada de MMIO e exports (2026-12-15)

- O XSDK upstream `docs/HARDWARE.md` registra scanout ativo antes da execução do título e uma transição real de posse do command processor em `VdInitializeEngines`, mas **não** entrega uma sequência completa de firmware/XAM inicializando o display que o Rust possa executar. O Canary devolve resolução fixa em `0x1961`; esse comportamento não foi copiado.
- `GuestGpuState` agora armazena até 256 eventos de acesso direto MMIO a registradores de display e despacho de `VdInitializeEngines`/`VdShutdownEngines` em uma única ordem de observação. O limite explícito informa truncamento; **não** altera registradores, LUT, vblank, ring, RT, RPTR ou fence. A ordem observada não é prova de firmware boot: o diagnóstico imprime `firmware_boot_verified=false`.
- Testes positivos com leitura MMIO zero, export, escrita explícita e segundo export comprovam a cronologia. Negativos cobrem endereço inválido, limite de eventos e impossibilidade de usar telemetria como conclusão de GPU. O workflow SHA-verificado do `triangle.xex` valida a ausência de escrita guest e a cronologia intercalada, mantendo M3 **BLOQUEADO** enquanto não houver código de boot/XAM com origem demonstrada.


## M3 — sequência intercalada comprovada pelo XEX original (2026-12-15)

- [Run 49635584706](https://github.com/GaliardArt/xenia-rust/actions/runs/49635584706): XEX autêntico confirmado por SHA-256; `M3 causal timeline count=6 truncated=false firmware_boot_verified=false`. Os seis eventos são, nesta ordem: `VdInitializeEngines`; leitura direta MMIO `0x1961=0`; `VdShutdownEngines`; `VdInitializeEngines`; leitura `0x1961=0`; `VdShutdownEngines`. Quatro exports, duas leituras e nenhuma escrita direta monitorada. O gate Linux agora compara a **sequência completa exata** como controle negativo, não como boot demonstrado.
- Contraste factual: o XSDK documenta que o display já está configurado no console real quando o título começa e que os exports transferem o processador de comandos, não inicializam o scanout. O Rust não executa a sequência anterior de firmware/XAM; os eventos atuais, portanto, não autorizam assumir viewport, superfície, LUT, flip ou vblank. `M3_BLOCKED_DIAGNOSTIC` continua correto; nenhum RT com pitch guest válido, pixel, RPTR ou fence concluído.


## M3 — amostra do scanout antes da criação do processo guest (2026-12-15)

- A investigação do XSDK físico demonstra estado preexistente em console real, porém não identifica uma sequência de firmware/XAM que o Rust execute. O Canary responde com valor fixo para `0x1961` e não fornece uma fonte de boot para transplante.
- Agora `probe-title` registra os valores de viewport, superfície primária, pitch, LUT, flip e superfície pareada **imediatamente após criar KernelRuntime e antes de carregar o XEX**. A amostragem é read-only do banco de registradores e não conta acessos guest ou events da linha do tempo. O campo `firmware_boot_verified=false` não se confunde com execução autêntica do firmware.
- Teste positivo/negativo verifica banco inicial zerado, leitura sem efeitos, ausência de preenchimento por `VdInitializeEngines` e observação de escrita de pitch explícita; esse último controle não afirma RT válido nem scanout funcional. A primeira execução autenticada do `triangle.xex` com essa nova amostra deverá ser confirmada pelo CI Linux. O objetivo M3 segue **BLOQUEADO** por falta de programação anterior do display, não por tradução Vulkan; RPTR/fence permanecem fechados.

## M3 — decisão de bootstrap de scanout, com fontes executáveis e hardware (2026-12-15)

**Estado: BLOQUEADO. Nenhuma alteração de estado gráfico está autorizada a partir dessas fontes isoladamente.**

1. **Início do título, console Xbox 360 real:** [XSDK probe-swap-3](https://github.com/xenosworks/xsdk/blob/9e6de98f6b5d737bce0fecd2864edae94bdd2637/docs/HARDWARE.md) observa D1GRPH habilitado, viewport `0x028001E0` (640×480), front buffer endereço 0 e saída física 1280×720. É amostra do estado existente, **não** registro das transações de firmware que o criaram.
2. **XAM/Guide, console real:** probes `probe-guide` e `probe-guide-2` identificam mudanças em `0x6110/0x2840` (endereço), `0x6120/0x2844` (pitch), `0x6584` (viewport), scaler, `0x60EC` (commit) e LUT. São diferenças amostradas durante o Guide, **não** uma captura ordenada de todas as escritas no boot. `VdInitializeEngines` não alterou o display no probe, embora transfira o command processor.
3. **Causalidade de exibição de pixels em hardware:** `probe-display` do XSDK só mostrou pixels após programar superfície/pitch e executar a sequência real de autofill da LUT; o bit de conclusão do hardware foi observado. Isso demonstra dependências de scanout e LUT, **não** autoriza sintetizar `AUTOFILL_DONE` sem uma operação implementada.
4. **Bootstrap alternativo reproduzível:** [Free60Project/libxenon `xenos.c`](https://github.com/Free60Project/libxenon/blob/master/libxenon/drivers/xenos/xenos.c) implementa `xenos_init`, `xenos_set_mode_f1/f2` e `xenos_set_mode`: detecta modelo, seleciona modo por configuração/EDID, configura ANA/SMC e temporização, programa front buffer, pitch, viewport e scaler, e espera `DC_LUT_AUTOFILL_DONE`. É **uma implementação independente de inicialização libxenon**, não a ROM/firmware/XAM Microsoft que inicia o XEX. Copiar seus valores ou ativá-la na inicialização do `KernelRuntime` não provaria o handoff original.
5. **Canary:** `GraphicsSystem::ReadRegister(0x1961)` retorna constante `0x050002D0` (1280×720); esse retorno emulado também **não** reproduz transações anteriores ao título.
6. **Rust observado:** [run Linux 49636614347](https://github.com/GaliardArt/xenia-rust/actions/runs/49636614347), XEX original SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`: todos os seis registradores essenciais na amostra pré-título são zero; seis eventos alternam chamadas Vd e leituras de `0x1961=0`; não há escrita guest de display nem RT válido. O kernel Rust cria diretamente o processo XEX, sem carregar/executar firmware XAM que inicialize o scanout.

**Critério objetivo para desbloquear:** obter um trace de boot/driver XAM que identifique a origem, a ordem e os valores das escritas que criam o estado de scanout **antes do título**, incluindo seleção de modo e sincronização do controlador; ou implementar explicitamente outro ambiente de boot guest com a mesma cadeia reproduzível, claramente distinto do XAM original. Só então implementar transições verificáveis e testar contra o trace positivo e um teste negativo sem essa origem. É indispensável observar depois no triangle.xex um PM4 com RT guest válido e provar rasterização Vulkan/EDRAM/readback antes de aceitar draw, RPTR ou fence.

**Decisão de engenharia:** não adicionar mais telemetria genérica nem preencher a GPU com estado observado em snapshot; o bloqueio é a ausência de um **produtor causal de estado pré-título**, não a falta de saber o valor do viewport. Permanecem válidos os testes positivos/negativos de MMIO explícito e do fail-closed, com execução XEX e CI Linux. **M3 BLOQUEADO; zero pixels comprovados.**

## M3 — delimitação do bootstrap original: kernel POST 0x70, antes de XAM POST 0x79 (2026-12-15)

**Decisão de escopo que corrige a hipótese anterior:** o primeiro produtor do estado de vídeo preexistente ao título é prioritariamente o **driver de vídeo durante a inicialização do kernel**, não o handoff `VdInitializeEngines` e não necessariamente XAM. Segundo [Free60Project/wiki, Boot_Process.md, seção Kernel](https://github.com/Free60Project/wiki/blob/master/docs/System-Software/Boot_Process.md), a ordem de inicialização é **INIT_POWER_MODE → INIT_VIDEO_DRIVER → INIT_AUDIO_DRIVER → INIT_BOOT_ANIMATION → ... → LOAD_XAM**. A tabela de POST registra **0x70 INIT_VIDEO_DRIVER** e **0x79 LOAD_XAM** (consulte [POST](https://github.com/Free60Project/wiki/blob/master/docs/POST.md)). Essa evidência é sobre sequência de estágios, **não** sobre as instruções internas ou as escritas MMIO do driver. A documentação descreve inicialização em devkits; não assumir variante/modelo ou modo sem prova.

**Confronto com fontes de implementação:**
- [xenosworks/xsdk, HARDWARE.md](https://github.com/xenosworks/xsdk/blob/9e6de98f6b5d737bce0fecd2864edae94bdd2637/docs/HARDWARE.md): no início do título, `0x1961=0x028001E0` e front buffer 640×480, saída 1280×720. `VdInitializeEngines` transfere CP para o título, mas o teste em console real **não** mostrou esse export criando estado D1GRPH/LUT; XAM altera scanout ao mostrar Guide. Logo, o bootstrap anterior é uma dependência separada do handoff.
- [xenia-canary, xboxkrnl_video.cc](https://github.com/xenia-canary/xenia-canary/blob/canary_experimental/src/xenia/kernel/xboxkrnl/xboxkrnl_video.cc) deixa `VdInitializeEngines` como shim retornando 1; `graphics_system.cc::ReadRegister(0x1961)` retorna valor fixo `0x050002D0`. Não há boot original reproduzido.
- [xenon-emu/xenon, XenosState.h](https://github.com/xenon-emu/xenon/blob/main/Xenon/Core/XGPU/XenosState.h) inicializa `modeViewportSize=0x050002D0`, `dcLutAutofill=0x02000000` e `vblankStatus=0x1000`; [XenosState.cpp](https://github.com/xenon-emu/xenon/blob/main/Xenon/Core/XGPU/XenosState.cpp) gera resposta de LUT/autofill e vblank a partir de valores/temporizador simulados. O README do projeto lista XeLL, Linux e LK como programas funcionais, não boot kernel/XAM até o título. **Não utilizar esse emulador como prova causal do bootstrap.**
- [libxenon `xenos.c`](https://github.com/Free60Project/libxenon/blob/master/libxenon/drivers/xenos/xenos.c) é inicialização alternativa e não captura da rotina proprietária `INIT_VIDEO_DRIVER`.

**Local do bloqueio no Rust:** `KernelRuntime::with_clock_config` monta o banco GPU inicialmente vazio e shims de exports; `load_xex_process` cria diretamente o processo do título. O run Linux [49637209642](https://github.com/GaliardArt/xenia-rust/actions/runs/49637209642) validou o `triangle.xex` autêntico por SHA-256 e confirmou: pré-título com viewport, superfície, pitch e LUT zerados; seis eventos `VdInitializeEngines → read 0x1961=0 → VdShutdownEngines → VdInitializeEngines → read 0x1961=0 → VdShutdownEngines`; nenhum RT guest válido.

**Critério concreto para abrir implementação de bootstrap:** encontrar uma rotina executável identificada como `INIT_VIDEO_DRIVER` do Xbox 360 ou um trace **anterior ao título** com gravações e leituras ordenadas em `0x6110/0x2840` (surface), `0x6120/0x2844` (pitch), `0x6584` (viewport), seleção de modo (AV pack/EDID ou configuração efetiva), scaler, LUT e a origem do framebuffer guest. Precisa ser possível diferenciar o estado original de um snapshot e associar efeitos de hardware aos eventos. Só depois reexecutar o XEX e exigir RT/pixels causais; não saltar para Vulkan/EDRAM nem liberar RPTR/fence.

**Encerramento de investigação:** não foi localizada nestas fontes uma implementação do `INIT_VIDEO_DRIVER` original, nem trace ordenado de todas as suas transições. O trabalho desta entrega é **documentar o proprietário real do bloqueio e rejeitar falsos substitutos**. Nenhuma mudança de GPU/runtime, inicialização artificial ou telemetria adicional. As regressões positivas/negativas de MMIO e o gate XEX SHA-verificado permanecem obrigatórios. **M3 BLOQUEADO**.

## M3 — auditoria de código do kernel INIT_VIDEO_DRIVER, POST 0x70 (2026-12-15)

**Conclusão: BLOQUEADO (fonte causal não encontrada nas referências auditadas).** Nesta entrega não há transição de hardware original comprovada que autorize alterar o core GPU.

### Evidência que identifica o estágio, não seus efeitos

- [Free60, POST](https://github.com/Free60Project/wiki/blob/master/docs/POST.md): `0x6F INIT_POWER_MODE`, `0x70 INIT_VIDEO_DRIVER`, `0x71 INIT_AUDIO_DRIVER`, `0x72 INIT_BOOT_ANIMATION`, `0x79 LOAD_XAM`. A [página Boot_Process](https://github.com/Free60Project/wiki/blob/master/docs/System-Software/Boot_Process.md) descreve o fluxo em sistemas de desenvolvimento, ressalvando diferenças entre devkit e retail. **POST é um marcador de estágio**: nenhum destes textos fornece o endereço da rotina `INIT_VIDEO_DRIVER`, seu disassembly, parâmetros de AV pack/EDID, ordem de escritas MMIO, origem do framebuffer ou sequência de conclusão da LUT.
- [x360-research, kernel/memory_map.md](https://github.com/InvoxiPlayGames/x360-research/blob/master/official-software/kernel/memory_map.md) confirma que o kernel mapeia Xenos em `0x7FC80000` (MMIO em `0xEC800000`), mas não fornece um traço da inicialização do controlador.
- [XSDK, HARDWARE.md](https://github.com/xenosworks/xsdk/blob/9e6de98f6b5d737bce0fecd2864edae94bdd2637/docs/HARDWARE.md): o título encontra scanout já inicializado (640x480 no front buffer, saída 1280x720). `VdInitializeEngines` toma o command processor de XAM, mas não foi observado configurando a unidade de display. A observação das mudanças causadas pelo Guide e do autofill LUT não é equivalente a um trace da inicialização original do kernel.
- [Xenia Canary, xboxkrnl_video.cc](https://github.com/GaliardArt/xenia-rust/blob/canary_experimental/src/xenia/kernel/xboxkrnl/xboxkrnl_video.cc): export `VdInitializeEngines` não executa o boot original; `graphics_system.cc` retorna a constante de viewport 1280x720. [Xenon LLE, XenosState.h](https://github.com/xenon-emu/xenon/blob/main/Xenon/Core/XGPU/XenosState.h) também inicializa viewport/LUT por constantes e simula conclusão de autofill/vblank em `XenosState.cpp`. **Nenhuma destas respostas é um trace do driver retail Microsoft.**
- Pesquisa de código GitHub por `INIT_VIDEO_DRIVER`, `HalVideoInitialize`, `D1MODE_VIEWPORT_SIZE` e `VdInitializeEngines`: disponíveis códigos para drivers Radeon PC, libxenon, stubs de recompiladores e nomes POST, mas não se identificou nessas consultas a rotina original completa de programação do scanout do kernel Xbox 360. Isso **não** demonstra inexistência global; limita a alegação às fontes auditadas.
- [Free60/xenosfb](https://github.com/Free60Project/xenosfb) declara que usa framebuffer já existente, com resolução herdada da configuração do Dashboard; é consumidor do modo atual, **não** bootstrap kernel/XAM.

### Falha causal e critério para desbloquear

`KernelRuntime` no Rust cria diretamente o processo XEX e o banco GPU zerado, **sem executar** os estágios do kernel até POST `0x70`. Isso explica por que o `triangle.xex` recebe `0x1961=0` apesar de no console físico o estado já existir. O teste autenticado de referência é [run 49637991278](https://github.com/GaliardArt/xenia-rust/actions/runs/49637991278), SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`, com seis eventos e zero RT.

Uma implementação aceita exige: **(1)** rotina de boot genuína identificável por código/reversão, ou trace de hardware capturado **antes do título**; **(2)** provas da seleção do modo de vídeo e origem do framebuffer físico; **(3)** ordem de escrita e leitura de D1GRPH (`0x1844/0x1848/0x184D/0x184E`), par `0x0A10/0x0A11`, viewport `0x1961`, scaler, flip e LUT; **(4)** conclusão causal verificável sem bits ou vblank inventados; **(5)** testes positivos e negativos de variação de modo e sequência; **(6)** execução do XEX original chegando a PM4 com RT válido, seguida de prova Vulkan/EDRAM/readback/writeback **antes** de confirmar draw e liberar RPTR/fence.

**Não implementar pseudo-boot no kernel em substituição ao código ausente.** Não foi adicionada telemetria. As regressões positivas/negativas atuais, CI Linux e probe de XEX permanecem o gate. M3 **BLOQUEADO** enquanto não surgir a fonte que preenche os requisitos 1 a 4.


## M3 — original kernel symbol map: actionable analysis target, not boot implementation

**BLOQUEADO.** New source: [xkrnl-decomp, pinned 21256.18_D symbols](https://github.com/AleBello7276/xkrnl-decomp/blob/cfe7a00b6f785eb212f20591070eda9e7987fb28/config/21256.18_D/symbols.txt), kernel 17489.0 development build. The repository README requires an existing kernel image; it does not distribute the executable. Its source tree at this revision has no video driver implementation. Symbol names/addresses are evidence of function identity in that build, not call order or register effects.

| Symbol | Address | Size |
|---|---|---|
| Phase1Initialization | 0x800815C8 | 0x55C |
| VdDriverEntry | 0x801B1D68 | 0x2A4 |
| VdpOneTimeDeviceInitialize | 0x801B1C20 | 0x144 |
| VdpInitialStateRegisterConfig | 0x801B1840 | 0x108 |
| VdpGetCurrentAVPack | 0x800EF2A0 | 0x2C |
| VdpEDIDDiscovery | 0x800F5468 | 0x2E8 |
| VdpInitializeCRTController | 0x800F5B58 | 0x190 |
| VdpInitializePrimarySurface | 0x800F5CE8 | 0x1C0 |
| VdpInitializeBlankGamma | 0x800F7430 | 0x160 |
| VdSetDisplayMode | 0x800F7630 | 0x4C4 |
| VdInitializeScaler | 0x80101F88 | 0x344 |

Next evidence required: legally obtained matching kernel image or authorized disassembly/trace of these functions; verify build identity (README SHA-1 xboxkrnld.exe a303e3404e8dd0b9e9defd38aa6c37e04eb19101), establish actual call graph from Phase1Initialization and POST 0x70, derive mode inputs, framebuffer allocation and ordered MMIO operations, then compare to retail hardware observations. Do not assume this devkit build is retail-equivalent, or that table order is execution order. No kernel binary, proprietary assembly or snapshot added to repository. No further generic triangle instrumentation or GPU state changes. Existing positive/negative regressions and authenticated XEX probe remain mandatory; no RT/pixels or completion fabricated. Previous verified baseline: run 49638802889, SHA-256 5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90. Until actual function bodies or a pre-title trace are available, do not repeat the same source audit as a new implementation milestone.


## M3 — mudança de estratégia: Vd* HLE (2026-12-15)

**SUBSTITUÍDO:** o requisito de reproduzir o INIT_VIDEO_DRIVER original (POST 0x70) ou obter binários proprietários deixa de ser gate do M3. As investigações anteriores são histórico, não critérios vigentes. O M3 permanece aberto, sem rasterização guest comprovada nesta revisão.

Objetivo observável: primeiro draw de XEX autêntico SHA-256 verificado, com RT válido, shader e geometria derivados do guest, rasterização Vulkan em GPU Linux, EDRAM persistente, resolve/readback e writeback físico atômico comprovados. Clear isolado não satisfaz o objetivo. RPTR/fence/IRQ somente conforme efeito causal verificado; manter fail-closed.

Escopo: auditar exports VdInitializeEngines, VdInitializeRingBuffer, VdEnableRingBufferRPtrWriteBack, VdSetGraphicsInterruptCallback e VdSwap existentes; implementar somente comportamentos necessários ao guest, com validação de argumentos e memória. Estado de display/scaler/LUT pode ser modelado por HLE explícito e documentado, sem alegar reprodução do boot Microsoft nem inventar RT ou conclusão. Usar Canary (xboxkrnl_video.cc e command processor) como referência diferencial e libxenon como implementação alternativa, não como trace original. Reaproveitar P24–P30; priorizar guest com RT explícito e RECT_LIST, traduzindo shaders reais. Comparar PM4 e registradores para o mesmo guest, classificando divergências. Testes positivos/negativos, fmt, Clippy, CI Linux e prova de pixels obrigatórios conforme CONTRATO_EXECUCAO.md.

Esta revisão é exclusivamente documental: nenhum código, teste, execução XEX ou resultado de CI novo é alegado. Baseline anterior preservada: run 49638802889, XEX SHA-256 5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90. Próxima ação: localizar implementação Vd* e selecionar guest comparável, sem repetir auditoria do kernel proprietário.


## M3 Task 1 — VdInitializeEngines: ownership HLE — CONCLUÍDO

- **ABI auditada:** Canary declara cinco argumentos (flags, callback de shutdown, argumento do callback, microcode PFP e microcode ME), ignora-os e retorna `1`; `VdShutdownEngines` retorna void. O XSDK real chama com flags `0x4F810000`, callback válido e ponteiros PFP/ME nulos, antes de inicializar o ring. O comentário do XSDK confirma que, sem microcode fornecido, o command processor mantém o microcode próprio do kernel.
- **HLE implementado:** `GpuCommandProcessorOwner` distingue `Unassigned`, `GuestTitle` e `System`. `VdInitializeEngines` registra a requisição e transfere o ownership lógico para `GuestTitle`; `VdShutdownEngines` registra o retorno para `System`. O estado é explícito e consultável em `GuestGpuSnapshot`.
- **Regressões:** teste de dispatch usa a forma de cinco argumentos observada no XSDK, incluindo PFP/ME nulos; cobre inicialização repetida, transição de ownership e chamadas de shutdown. Testes negativos confirmam que o handoff não preenche viewport, LUT ou flip, não configura writeback e não conclui trabalho GPU/fence.
- **Limites preservados:** isso modela ownership lógico do command processor, não prova execução física nem inicializa scanout. O callback de shutdown ainda não é invocado: depende do trampoline de callback guest, fora desta tarefa. Nenhuma conclusão de LUT/vblank, RT, pixel, RPTR ou fence é fabricada.
- **Código:** SHA `03f57f123dc66015f19fcd132ae29017f3e96f03`. **CI Linux:** [run 49654849915](https://github.com/GaliardArt/xenia-rust/actions/runs/49654849915), aprovado — branch purity, rustfmt, Clippy, workspace tests e SPIR-V. **Probe de display:** [run 49654715505](https://github.com/GaliardArt/xenia-rust/actions/runs/49654715505), sucesso diagnóstico com o controle negativo de scanout preservado.
- **Estado:** CONCLUÍDO para o ownership HLE de `VdInitializeEngines`/`VdShutdownEngines`. O M3 global permanece aberto. O workflow one-shot de rebuild do toolchain/XEX (`49654715489`) é uma validação adicional do guest e segue separado do aceite desta tarefa.
- **Próxima tarefa:** auditar e fechar `VdInitializeRingBuffer`, incluindo endereço físico, tamanho em unidades de 8 bytes, alinhamento, faixa mapeada e efeitos do reset do ring.


## M3 Task 2 — VdInitializeRingBuffer: physical range, alignment e reset — IMPLEMENTADO

- **ABI e tamanho:** `VdInitializeRingBuffer(physical_base, size_log2)` recebe endereço físico e expoente RB_BUFSZ. O tamanho em bytes é `1 << (size_log2 + 3)`; `size_log2=12` representa 32 KiB. A faixa física deve permanecer integralmente dentro da GPU physical aperture de 512 MiB.
- **Alinhamento:** corrigida a validação excessiva anterior, que exigia alinhamento à capacidade total do ring. `CP_RB_BASE` define o endereço nos bits [31:2], portanto o requisito é alinhamento de 4 bytes. Endereços desalinhados e intervalos que ultrapassam a aperture são rejeitados sem substituir a configuração válida anterior.
- **Memória guest:** o export converte o endereço físico para o alias CPU `0xA0000000 + physical`, exige que todo o intervalo esteja em uma única região explicitamente mapeada e que ela permita leitura e escrita. Não cria mapeamentos implicitamente. Após validar a faixa inteira, zera o ring em blocos de 64 KiB, reproduzindo o `memset` do Canary, antes de confirmar a nova configuração.
- **Reset:** `GuestGpuState::initialize_ring` reseta o estado de execução/progresso do command engine e o RPTR modelado; mantém o histórico causal limitado já preservado pelo projeto e não apaga a configuração independente de RPTR writeback. Não altera registradores de display, não executa PM4 e não fabrica fences/IRQs.
- **Testes:** cobre alinhamento real de 4 bytes (incluindo base que não está alinhada ao tamanho total), rejeição de endereço desalinhado, limite superior da aperture e preservação da configuração anterior em falha. Teste do export pré-carrega o ring com `0xA5` e confirma que os 32 KiB são zerados. Regressões existentes verificam reset do read index e retenção do histórico de commits indiretos.- **CI Linux:** [run 49656512712](https://github.com/GaliardArt/xenia-rust/actions/runs/49656512712), **success** — branch purity, rustfmt, Clippy, workspace tests (524 testes em `xenia-core` e demais suites) e SPIR-V validation.
- **Probe de display:** [run 49656512475](https://github.com/GaliardArt/xenia-rust/actions/runs/49656512475), **success** — controle negativo de scanout preservado; nenhuma inicialização de display foi inferida a partir do ring.
- **Referências diferenciais:** Canary `CommandProcessor::InitializeRingBuffer` reinicia os índices, calcula `1 << (size_log2 + 3)` e zera o ring; Xenia documenta `CP_RB_BASE` como endereço com bits [31:2]. XSDK chama a export com o endereço retornado por `MmGetPhysicalAddress` e `size_log2=12`.
- **Estado:** implementação e validações Rust/Linux concluídas no commit `fb8fe32ac41165e43555524fc9c9df88d68c8853`. O workflow adicional de rebuild/execução do XEX autêntico (`49656512695`) é acompanhado separadamente como prova integrada do M3; não é confundido com o aceite unitário desta export.
- **Próxima tarefa:** auditar `VdEnableRingBufferRPtrWriteBack` — endereço físico de writeback, alinhamento, semântica de `block_size_log2` e atualização causal do RPTR.



## M3 Task 3 — VdEnableRingBufferRPtrWriteBack — CONCLUÍDO

- **ABI e validação:** a export recebe endereço físico do destino RPTR e `block_size_log2`. O destino precisa estar alinhado a 4 bytes, permanecer integralmente dentro da GPU physical aperture e corresponder a uma palavra de 32 bits integralmente mapeada e gravável no processo guest. Endereço inválido, região somente leitura, região ausente ou expoente fora do intervalo aceito retornam `STATUS_INVALID_PARAMETER`, sem substituir a configuração válida anterior.
- **Conversão:** a frequência derivada é `(1 << block_size_log2) >> 2`; para o valor usual 6, são 16 dwords. Esse valor fica registrado na configuração, em correspondência com a conversão de `CommandProcessor::EnableReadPointerWriteBack` do Canary. Não se afirma throttling por frequência: o executor Rust mantém sua publicação causal após aposentadoria de pacotes.
- **Causalidade:** habilitar o writeback apenas registra o destino; não grava RPTR inicial nem simula progresso. O valor guest só muda após trabalho PM4 ser efetivamente aposentado. Falhas preservam a configuração anterior.
- **Testes:** alinhamento, limite da aperture, palavra mapeada e gravável, região somente leitura, endereço não mapeado, expoente inválido, preservação da configuração anterior e sentinela que prova ausência de escrita na habilitação.
- **Código:** SHA `2aacea5d9932ba8136bce8691a655b5ed865594d`. **CI Linux:** [run 49658355548](https://github.com/GaliardArt/xenia-rust/actions/runs/49658355548), success — branch purity, rustfmt, Clippy, workspace tests e SPIR-V validation.
- **Prova complementar:** [probe de display run 49658086236](https://github.com/GaliardArt/xenia-rust/actions/runs/49658086236), success, no commit funcional `cd84b720`. O workflow one-shot do `triangle.xex`, [run 49658086378](https://github.com/GaliardArt/xenia-rust/actions/runs/49658086378), terminou em failure porque o XEX não apresentou um draw GPU pendente capturável; isso não invalida os testes da export, mas mantém o objetivo global de pixels guest M3 em aberto.
- **Estado:** CONCLUÍDO para o comportamento HLE de `VdEnableRingBufferRPtrWriteBack`. Nenhuma escrita RPTR fictícia ou conclusão de GPU foi introduzida.
- **Próxima tarefa:** auditar `VdSetGraphicsInterruptCallback`, incluindo ABI, registro/substituição do callback guest, argumento associado, condições de disparo, invocação por trampoline e limpeza/rundown seguro. Não disparar callback sem evento GPU causalmente concluído.


## M3 Task 4 — VdSetGraphicsInterruptCallback — CONCLUÍDO

- **ABI e registro:** a export recebe callback guest e argumento associado. Aceita unregister com callback nulo; callbacks não nulos precisam ser ponteiros PPC canônicos, alinhados, mapeados e executáveis. Registro é por processo.
- **Substituição e rundown:** substituir ou remover o callback elimina eventos gráficos pendentes daquele processo, impedindo que eventos capturados sob a inscrição anterior invoquem um callback obsoleto.
- **Entrega causal:** eventos gráficos são despachados pelo caminho DPC já existente, em IRQL DPC, preservando/restaurando contexto guest, LR, IRQL e estado KPCR. Registrar callback não fabrica evento, execução GPU, RPTR, fence ou IRQ.
- **Testes:** registro, unregister, substituição, ponteiros inválidos/não executáveis, limpeza da fila e execução DPC com restauração de contexto.
- **Código:** commits de implementação/auditoria `f7204d3`, `15771a0` e `8bd0317`. **CI Linux:** [run 49664875221](https://github.com/GaliardArt/xenia-rust/actions/runs/49664875221), success. **Probe de display:** [run 49664874552](https://github.com/GaliardArt/xenia-rust/actions/runs/49664874552), success.
- **Limite:** o callback só é executado quando existe evento gráfico causalmente concluído. O callback guest não prova, por si só, apresentação de pixels.
- **Estado:** CONCLUÍDO para registro, substituição, unregister e despacho DPC do callback. O M3 global permanece aberto.
- **Próxima tarefa:** auditar e fechar `VdSwap`.

## M3 Task 5 — VdSwap — CONCLUÍDO (HLE/export)

- **ABI:** os dez argumentos de 32 bits são tratados; oito em r3-r10 e dois slots de stack PPC em r1+0x54 e r1+0x5C.
- **Validação:** ponteiros alinhados/legíveis, fetch do tipo texture, formatos Xenos 6/54, color space 0, dimensões coerentes, front buffer associado a alocação física guest dentro da GPU aperture.
- **Atomicidade:** o buffer de 64 DWORDs só é escrito após validar todos os metadados, endereço físico, faixa no primary ring e backing guest gravável; erros não deixam escrita parcial.
- **Conteúdo:** Type-0 com os seis DWORDs do fetch no registro 0x4800, base convertida para endereço físico, Type-3 PM4_XE_SWAP opcode 0x64 com assinatura SWAP/endereço/dimensões e preenchimento Type-2 NOP.
- **Regressões:** buffer completo, conversão virtual/física, argumentos PPC na stack, metadados inválidos, destino fora do ring e ausência de escrita parcial.
- **CI Linux-only no SHA final de código 487f5d90:** [run 49677981962](https://github.com/GaliardArt/xenia-rust/actions/runs/49677981962), único job Linux concluído com sucesso: branch purity (101 arquivos), rustfmt, Clippy, testes workspace (532 xenia-core + suites 6, 0, 1 e 184) e SPIR-V validation. Nenhum job Windows foi executado.
- **Probe/artefato de display no SHA final de código:** [run 49677982002](https://github.com/GaliardArt/xenia-rust/actions/runs/49677982002), sucesso diagnóstico. Artefato `m3-authentic-display-mmio-probe-linux` (ID 16943904361, SHA-256 `88bec68013b80305250152a523a38fab5f902d3b89b8f12a909ad620a83aacca`) foi baixado e inspecionado: scanout pré-título zerado, 48 draws sem superfície, sem frame guest.
- **Limite funcional:** VdSwap prepara o command buffer; o executor PM4 ainda não processa PM4_XE_SWAP (0x64) nem apresenta frame. Não há pixels guest, swapchain, RPTR/fence de apresentação aceitos por esta tarefa.
- **Probe XEX autêntico:** [run 49672590726](https://github.com/GaliardArt/xenia-rust/actions/runs/49672590726) compilou o toolchain e o XEX original (SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`), mas falhou no critério de captura do draw: 48 draws sem superfície foram observados, o ring estava não mapeado e nenhum estado de primeiro draw pendente foi capturado. O artefato `m3-authentic-xsdk-triangle-provenance-linux` (ID 16942259222, SHA-256 `cbbe355e64b1755714844a7dca360593dc57918287f119a7bea384c2513ef34a`) foi baixado e inspecionado; inclui o XEX, logs e logs do toolchain. Essa falha mantém M3 global bloqueado, mas não invalida os testes unitários/CI do export VdSwap.
- **Plataforma:** Linux exclusivamente. Nenhum job Windows, build Windows ou critério Windows permanece no fluxo ativo.
- **Estado:** CONCLUÍDO para a export HLE VdSwap e suas validações Linux. M3 permanece aberto até processar o pacote de swap no backend e comprovar pixels guest com causalidade real.



## M3 Task 6 — perfil HLE explícito de display XSDK — CONCLUÍDO (escopo de compatibilidade)

- **Implementação:** perfil HLE explícito com viewport 640x480, `VdQueryVideoMode` 1920x1080 progressivo/widescreen/HD a 59.94 Hz, LUT autofill e CRTC apply auto-clear. Efeitos limitados ao perfil; `GuestGpuState::default()` mantém semântica neutra.
- **CI Linux:** [run 49680294246](https://github.com/GaliardArt/xenia-rust/actions/runs/49680294246), SHA `25ba5f27`, sucesso: rustfmt, Clippy, 535 testes `xenia-core`, suites do workspace e SPIR-V validation.
- **Probe de display:** [run 49680294231](https://github.com/GaliardArt/xenia-rust/actions/runs/49680294231), sucesso. Artefato ID 16944854132, SHA-256 `3401ca92223dc391511751742130d12ec10d89c6625fd9f7af26adfceef51470`, baixado e inspecionado: viewport `0x028001E0`, LUT write 1/read 2, modo XSDK 1280x720 escalado para 1920x1080, `firmware_boot_verified=false`.
- **XEX original:** SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`; toolchain e compilação do XEX passaram no run 49680294324. A execução desse run usou limite inválido de 500M (a CLI aceita no máximo 10M), então não é evidência de execução guest. O workflow de triângulo foi movido para acionamento manual, com limite corrigido e artefato upstream imutável.
- **Limite:** o probe do splash não comprova `xsdk_present_open`, primeiro draw, vblank, flip, scanout físico, pixels, RPTR/fence de apresentação ou frame. Nenhum desses efeitos é simulado. A sequência temporal de splash/sleep permanece fora deste objetivo GPU.
- **Estado:** CONCLUÍDO somente para o perfil HLE de display e sua validação Linux. M3 global permanece aberto.

## M3 Task 7 — guest XSDK mínimo sem splash, RT explícito e RECTANGLE_LIST — CONCLUÍDO (trace causal)

- Fixture diagnóstica customizada criada a partir do XSDK fixado, sem splash/sleep, preservando o XEX upstream original como evidência de proveniência separada.
- O trace Linux captura RT explícito, `DRAW_INDX_2` com primitiva `RECTANGLE_LIST=0x08`, VS/PS guest, chamada `VdSwap` e marcador `XE_SWAP` no ring. O marcador foi emitido e observado no buffer; isso não prova consumo nem apresentação.
- Probe aprovado: [run 49921158822](https://github.com/GaliardArt/xenia-rust/actions/runs/49921158822), SHA `1ef43a6169fd5fc4bfed31dc5dbe0fb6b5329b68`. O gate exige pending draw e shader guest, RT explícito, tipo 8 e marcador VdSwap.
- Limites: draw ainda não é submetido/renderizado; não há pixels guest, EDRAM persistente, RPTR/fence de conclusão ou frame apresentado. O XEX customizado não é rotulado como XEX upstream autêntico.

## M3 Task 8 — referência CPU para expansão Xenos RECTANGLE_LIST — IMPLEMENTADA (não integrada ao backend)

- Implementada em `rust/xenia-vulkan/src/rectangle_list.rs` a expansão de um grupo de três exports guest para quatro vértices em triangle strip.
- A ordem inicial seleciona o vértice oposto à maior aresta, com desempate determinístico compatível com a implementação de referência. O quarto valor de posição/interpolador é calculado por `v1 - v0 + v2`.
- A transformação recebe posições XY já convertidas para o espaço de clip do host; não inventa NDC/viewport. A primeira versão aceita apenas posição com `z=0`, `w=1`, interpoladores completos e sem exports especiais não suportados.
- Testes cobrem geometria, ordenação, interpoladores, overflow aritmético, valores não finitos e rejeições fail-closed.
- Referência diferencial: [Xenia primitive processor](https://github.com/xenia-project/xenia/blob/master/src/xenia/gpu/primitive_processor.cc) e [fallback SPIR-V RECTANGLE_LIST](https://github.com/Fabxx/xenia-edge/blob/edge/src/xenia/gpu/spirv_shader_translator.cc).
- **Não integrado:** ainda falta executar o VS guest três vezes por retângulo, conectar os quatro outputs ao pipeline Vulkan, suportar os interpoladores no PS e provar pixels/EDRAM antes de liberar RPTR.
- Plataforma: Linux exclusivamente. O workflow Windows foi removido; CI e probes ativos permanecem Linux-only.


## M3 Task 9 — staging guest RECTANGLE_LIST por VS reference — IMPLEMENTADA (CPU, não Vulkan)

- Novo módulo `rust/xenia-vulkan/src/rectangle_list_preflight.rs` conecta o plano de recursos PM4, o executor CPU de vertex shader guest e o expansor de retângulos.
- Para cada índice do draw, executa uma instância independente do VS guest; agrupa os exports em trios; expande cada primitiva para quatro vértices em triangle strip; preserva todos os exports/interpoladores aceitos pelo helper; produz um fluxo de posições float32 e mantém os exports expandidos disponíveis para a próxima etapa.
- A conversão host clip XY é entrada obrigatória do chamador. O módulo não presume viewport, inversão de Y ou conversão NDC. A primeira versão continua limitada a posição z=0/w=1, exports 0–15 completos e pixel shader aceito pelo tradutor restrito atual.
- Teste positivo valida 12 leituras de guest (três vértices × quatro componentes), quatro posições de saída, posição do quarto vértice e estrutura SPIR-V do PS. Testes negativos cobrem primitiva errada, grupo incompleto e quantidade de posições host incompatível.
- **Limite:** esta é integração de preparação CPU. Não foi conectada à submissão Vulkan, não cria pipeline TRIANGLE_STRIP, não rasteriza interpoladores no PS, não escreve EDRAM e não autoriza RPTR/fence/retirement. O caminho do backend permanece fail-closed.
- Plataforma: Linux exclusivamente.

- **Validação final Linux:** [run 49924777552](https://github.com/GaliardArt/xenia-rust/actions/runs/49924777552), success — branch purity, rustfmt, Clippy, workspace tests (548 xenia-core; 191 xenia-vulkan; suites adicionais 6, 0 e 1) e SPIR-V validation. Os dois testes específicos de RECTANGLE_LIST preflight passaram. Correções de formatação, MSRV 1.85 e fixture PS foram incorporadas antes deste run.

- **Validação Linux:** [Rust Linux CI run 49925971176](https://github.com/GaliardArt/xenia-rust/actions/runs/49925971176) success — rustfmt, Clippy, workspace tests (548 xenia-core; 195 xenia-vulkan; suites adicionais 7) e SPIR-V validation. Os quatro testes do novo stream passaram.
- **Probe M3 independente:** [RECTANGLE_LIST guest fixture run 49925715528](https://github.com/GaliardArt/xenia-rust/actions/runs/49925715528) success; valida o fixture e o trace guest já existentes, não a submissão/rasterização Vulkan do novo stream.

## M3 Task 11 — SPIR-V interface para interpoladores RECTANGLE_LIST — IMPLEMENTADA (diagnóstico)

- Novo módulo `rust/xenia-vulkan/src/rectangle_list_spirv.rs`.
- Vertex stage declara posição na location 0 e os 16 atributos de entrada nas locations 1–16; encaminha os 16 interpoladores para varyings smooth nas locations 0–15 e escreve a posição em `BuiltIn Position`.
- Fragment stage declara a interface completa de 16 varyings e escreve interpolador 0 em RT0. Isto é um shader de diagnóstico de interpolação, não uma tradução do pixel shader Xenos guest.
- Testes verificam bound SPIR-V, locations de todos os extremos e estrutura dos dois módulos. CI com `spirv-val` deve confirmar validade Vulkan 1.0.
- **Limite:** os módulos ainda não estão ligados ao pipeline Vulkan/vertex stream. Não prova draw guest, pixel interpolado, EDRAM persistente, nem conclusão PM4. A etapa seguinte é o binding real dos 17 atributos e a submissão de cada range TRIANGLE_STRIP.
- Plataforma: Linux exclusivamente.

- **Validação Linux final:** [Rust Linux CI run 49927160317](https://github.com/GaliardArt/xenia-rust/actions/runs/49927160317), success. Rustfmt, Clippy, workspace tests (548 xenia-core; 196 xenia-vulkan; suites adicionais 7) e SPIR-V validation com `spirv-val` aprovados. O teste `rectangle_list_spirv::tests::emits_complete_sixteen_slot_vertex_fragment_interface` passou; ambos os módulos gerados também passaram pela validação Vulkan 1.0 executada no job.
- O módulo cria uma interface VS/FS de diagnóstico para 16 varyings, mas **ainda não está ligado ao pipeline Vulkan**. Não é evidência de execução de draw RECTANGLE_LIST ou de interpolação real na GPU.

## M3 Task 12 — binding RECTANGLE_LIST stream ao pipeline Vulkan — IMPLEMENTADA E VALIDADA EM GPU FÍSICA

- `diagnostic_pipeline.rs` consome o staging `StagedGuestRectangleList` e cria o vertex input Vulkan com stride de 272 bytes e 17 atributos `R32G32B32A32_SFLOAT`: posição em location 0 e interpoladores guest 0..15 em locations 1..16.
- `vertex_buffer.rs` aceita upload do stream intercalado completo, validando o stride; o caminho de posição anterior continua usando 16 bytes por vértice.
- Cada `strip_range` é submetido individualmente com `TRIANGLE_STRIP`. O backend confere a consistência entre strips, exports achatados e bytes de posição antes do upload.
- O teste opt-in `XENIA_REQUIRE_PHYSICAL_RECTANGLE_LIST=1` foi executado localmente em Linux e passou: `running 1 test`, `1 passed; 0 failed`. O log confirma 17 atributos, dois strips independentes, interpolação vermelha e gap/fundo intactos. O teste exige dispositivo Vulkan físico discreto/integrado; o nome/modelo do dispositivo não é impresso pelo teste atual.
- **CI Linux:** [run 49928553358](https://github.com/GaliardArt/xenia-rust/actions/runs/49928553358), success — branch purity, rustfmt, Clippy, testes do workspace e validação SPIR-V.
- **Limite:** esta é prova física do pipeline diagnóstico de RECTANGLE_LIST, não do draw guest real. Ainda não conecta o fluxo de execução PM4 à preparação/submissão de RECTANGLE_LIST, EDRAM guest persistente, retirement PM4, RPTR, fence ou IRQ.


## M3 Task 13 — integração guest RECTANGLE_LIST até readback e resolve — CONCLUÍDA (subset validado)

- O preflight deriva a seleção do strip do export 62 do VS guest e do viewport decodificado; rejeita posições ausentes/não finitas, z/w fora do subset e viewport inválido.
- O dispatcher PM4 reconhece `RECTANGLE_LIST=8`, valida o modo e o estado raster suportado e chama o caminho de transação guest. A bridge executa staging VS/PS, expansão em strips, submissão Vulkan com 17 atributos (posição + 16 interpoladores), readback e prova independente por pixel.
- O primeiro draw só autentica o render target após prova de full overwrite contra sentinel; draws seguintes restauram EDRAM persistente com LOAD e comparam todos os pixels cobertos/não cobertos contra a referência CPU e o snapshot anterior.
- O caminho de resolve COPY grava os pixels tiled no backing físico guest por batch atômico. A aposentadoria RPTR do draw só ocorre depois da conclusão síncrona Vulkan, readback/prova e commit de EDRAM; o marcador XE_SWAP é processado depois no ring. Isto não libera fences/IRQs.
- **Probe guest M3:** [run 49967037693](https://github.com/GaliardArt/xenia-rust/actions/runs/49967037693), sucesso no commit `87bcb12bea429dce6001208dc16be5c8975bcef0`. O fixture XSDK customizado comprovou `PASS: M3_RECT_PROBE: the frame shows red, green and blue corners on black`, `checks: 1 passed, 0 failed`, exatamente um XE_SWAP consumido em RPTR 897 e ring drenado até WPTR/RPTR 982, `stalled=None`. O workflow valida o snapshot de progresso do parser; não lê o ring após teardown do processo guest.
- **CI multiplataforma:** [run 49967899127](https://github.com/GaliardArt/xenia-rust/actions/runs/49967899127), sucesso no commit `ad2c43cffb06a5b7ffc891a80e8eda6e79563c7f`. Windows e Linux passaram branch purity, rustfmt, Clippy e testes do workspace: 553 testes core, 214 Vulkan, além das suites adicionais 6, 0 e 1. Linux também passou as duas validações SPIR-V com `spirv-val`; Windows compila/testa sem depender da ferramenta Linux.
- **Limites:** o guest é uma fixture diagnóstica customizada, não o XEX upstream original. A execução CI não é prova de GPU física dedicada; a prova física local anterior da Task 12 continua sendo separada. Ainda não há janela/swapchain host, apresentação WSI, scanout físico, vblank real/HLE temporal, fence de apresentação ou IRQ de frame. O subset de shader/raster continua restrito; não representa RECTANGLE_LIST geral para todos os títulos.
- **Estado:** CONCLUÍDA para a integração do RECTANGLE_LIST guest no subset validado, incluindo readback, persistência EDRAM, resolve e RPTR causal. M3 global permanece aberto.

## M3 Task 14 — apresentação de frame via VdSwap — EM ANDAMENTO

**Plataforma: Linux somente.** A janela usa Xlib (incluindo XWayland em desktops Wayland). Windows está fora do escopo.

- O WSI Vulkan está implementado em `rust/xenia-vulkan/src/present_xlib.rs`: cria Xlib surface e swapchain FIFO, adquire imagens, faz submit/copy/present com semáforos e transições explícitas de layout.
- `XlibVulkanPresenterService` mantém Xlib/Vulkan em uma thread dedicada; somente buffers próprios cruzam a thread. O presenter aceita RGBA8, converte RGBA/BGRA conforme o formato da swapchain e usa staging host-visible/coherent.
- A janela inicial é 640×480. Frames guest em outra resolução são escalados por nearest-neighbor, preservando proporção e adicionando letterbox preto. O smoke usa uma fixture sintética 1280×720 para exercitar esse redimensionamento.
- `GpuSwapRequest` preserva os seis dwords do descritor `SHADER_CONSTANT_FETCH_00_0` antes do `XE_SWAP`, nos caminhos direto e `INDIRECT_BUFFER`. O decoder valida tipo, formato, base física, dimensões, pitch, dimensão 2D, sinais unsigned, num-format fracionário, swizzle RGBA identity e exponent-adjust zero.
- `rust/xenia-core/src/gpu_framebuffer.rs` decodifica `k_8_8_8_8` linear e 2D-tiled, respeita pitch, os quatro modos de endianness e o limite do aperture físico. Linhas lineares exigem alinhamento de 256 bytes. O endereço tiled 2D segue `texture_address::Tiled2D` do Canary, incluindo interleave pipe/bank e macrotiles.
- `GpuDrawBackend::present_swap_request` recebe o `XE_SWAP` direto depois do commit do RPTR. `GpuCommandProgress` registra solicitações observadas, apresentações aceitas e falhas. Falha de apresentação não inventa vblank, fence ou IRQ, nem desfaz a aposentadoria do pacote PM4.
- O backend Vulkan só apresenta quando existe um resolve guest conhecido: endereço, dimensões, pitch e layout devem coincidir com `GuestColorSurface`; o layout precisa ser `LinearRgba8` ou `TiledRgba8`; os pixels lidos da memória guest precisam ser idênticos a `last_resolved_physical`. Sem resolve recente, com endereço divergente ou pixels obsoletos, o frame é rejeitado.
- Para testar um título com janela, `probe-title` aceita `--diagnostic-gpu-vulkan --diagnostic-gpu-present`. A apresentação é opt-in; sem essas flags, o backend continua headless.
- **CI Linux:** [run 49976584307](https://github.com/GaliardArt/xenia-rust/actions/runs/49976584307), success — rustfmt, Clippy, workspace tests, SPIR-V e Xlib/Vulkan WSI sob Xvfb + lavapipe. Foram aprovados 559 testes de `xenia-core` e 219 de `xenia-vulkan`. Log: `HOST_WSI_PRESENT_ACCEPTED: device="llvmpipe (LLVM 22.1.2, 256 bits)" extent=640x480 suboptimal=false host_pattern=true guest_memory_fixture=true guest_extent=1280x720 guest_frame=false`.
- **Limites atuais:** o smoke ainda usa memória guest sintética, não um frame de jogo. O dispatch de apresentação está ligado ao caminho direto do ring; swaps encontrados dentro de `INDIRECT_BUFFER` são capturados, mas ainda não despachados para o presenter. O formato 64-bit `k_2_10_10_10_AS_16_16_16_16`, resize/recriação da surface, device/surface loss e semântica temporal de vblank continuam pendentes.
- Próximo objetivo: executar o fixture M3 e depois um XEX de título com o presenter habilitado; observar `presented_swap_requests_total` e `last_swap_presentation_error`. Só considerar primeiro frame guest comprovado quando a validação de resolve/proveniência passar e a imagem efetivamente chegar à janela.
- `vkQueuePresentKHR` aceito e queue idle não provam scanout físico nem vblank do Xbox. Não liberar RPTR/fence/IRQ de apresentação com base no marcador PM4 ou no smoke sintético.

## 2026-12-17 — M4: primeiro frame guest XE_SWAP apresentado na RX 580 (subset fixture)

- **Execução local Linux / GPU física:** o usuário executou `tools/m3/run_rect_probe_rx580.sh` no Fedora com AMD Radeon RX 580 2048SP (RADV POLARIS10), Vulkan vendor `0x1002`.
- **Readback do frame guest:** `Vulkan XE_SWAP guest frame stats base=0x00440000 extent=1280x720 non_black_pixels=338400/921600`. O hash do frame foi `0x62D052F056551378`; os quatro pixels de canto permaneceram pretos, como esperado para a composição do fixture.
- **Aceite observado:** `PASS: guest RECTANGLE_LIST readback verified RGB corners and preserved black`; `PASS: one XE_SWAP accepted and guest frame presented at 1280x720`; `PASS: PM4 parser drained ring RPTR=WPTR=982 without stalling`; marcador final `M3_RECTANGLE_LIST_RX580_OK`. O fixture guest também registrou `PASS: M3_RECT_PROBE: the frame shows red, green and blue corners on black`.
- **Interpretação:** o padrão inicial colorido era o teste WSI do host; depois dele, o frame guest foi apresentado. O usuário observou a transição para preto e, em seguida, a forma colorida sobre fundo preto. Esta é a primeira evidência confirmada neste fluxo de readback não vazio e apresentação XE_SWAP do fixture na GPU física RX 580.
- **Limite ainda aberto:** CRTC scanout não está configurado: registradores `0x1844`, `0x1848`, `0x184D` e `0x184E` permaneceram zero; a tentativa separada de scanout reportou `UnsupportedStateAt("scanout-config-unavailable")` e o buffer CRTC `0x007E0000` teve `non_black_pixels=0/921600`. Isso não invalida o caminho XE_SWAP, mas CRTC/vblank/flip não estão demonstrados.
- **Escopo:** resultado limitado ao fixture XSDK customizado e ao subset Vulkan/RECTANGLE_LIST coberto por ele. Não prova suporte geral a comandos guest, estados de raster/RT arbitrários, todos os formatos/shaders, nem boot de um título comercial.
- **Estado M4:** **CONCLUÍDO** para o critério de primeiro frame guest apresentado/capturado em GPU física Linux via XE_SWAP do fixture na RX 580. Isso não aceita automaticamente todos os subitens P30–P32 (fences, eventos, IRQ, device loss e demais casos continuam conforme seus próprios critérios). **M3 global: EM ANDAMENTO**, dividido nos escopos fixos M3.5 e M3.6. O objetivo M3 continua sendo raster/RT/readback Vulkan de comandos guest com estado fiel; os demais estados/comandos e a fidelidade geral precisam de evidência própria.


### M3.5.2 — instrumentação da execução autêntica (2026-12-17; aceite pendente)

- A validação anterior do commit `49304d9ef88d6ce93c924b69afd2c8f7def5d2a8` terminou com sucesso: [Rust Linux CI run 50126476238](https://github.com/GaliardArt/xenia-rust/actions/runs/50126476238). Branch purity, formatação, Clippy, testes do workspace, validação SPIR-V e smoke Xlib/Vulkan (Xvfb/lavapipe) passaram.
- O workflow `.github/workflows/m3-xsdk-display-probe.yml` foi reforçado para exigir que a execução do XEX original alcance ao menos um draw PM4 surface-less concluído, além das observações de display já exigidas. A ausência desse percurso falha o gate.
- O workflow agora sela manifesto com SHA do código, branch, SHA esperado/real do XEX, ambiente Linux, Rust, ICD Vulkan e comandos exatos; gera SHA-256 dos logs brutos, PPM e XEX disponíveis; e publica manifesto/checksum junto ao artefato.
- **Limite explícito:** surface-less PM4 e CRTC scanout provam execução no percurso GPU/command processor, mas não draw elegível, RT válido ou rasterização. Portanto `3.5.2` continua desmarcado até a nova execução terminar com sucesso e o artefato/log ser inspecionado.



### Eficiência do workflow M3 autêntico — ajuste pendente de validação (2026-12-17)

- Cache confirmado positivo: `Swatinem/rust-cache@v2` teve `full match: true`, ~19 MiB restaurados; build Release ~10 s. Os cancelamentos `50145512262` e `50145584432` ocorreram no passo de execução guest ao atingir o timeout de 30 min.
- Artefato parcial `50146500850`: progresso até ~226,6 M instruções; a partir de ~141,9 M o PC permaneceu em `0x82048640` e SP em `0x10FD20`; nenhum novo draw PM4 capturado. Scanout CRTC mostrou frames não pretos e hashes variáveis, sem comprovar rasterização.
- Ajuste commitado: 100 k instruções single-step iniciais, depois quanta de 8.192 com despacho de traps por instrução; limite Vulkan 143 M; timeout 12 min. A validação HLE preliminar de 5 M permanece intacta.
- **Status:** aguardar CI e artefato da nova política. Não marcar M3.5 concluída nem M3.6 liberada com base em scanout ou no simples término do probe.


### M3 — TRIANGLE_LIST alcançado; loop guest e backend ainda bloqueados (2026-12-17)

- **Evidência nova:** XEX original, SHA verificado. Draw `primitive_type=4`, `index_count=3`, `AutoIndex`, VS 24 dwords, PS 9 dwords. Estado observado: surface `0x14000500`, color `0x2D0`, mode 4, mask `0xF`, copy pitch `0x00100300`.
- **Bloqueio GPU:** `INDIRECT_BUFFER` pai em RPTR 873, header `0xC0013F00`, base `0x20000`, tamanho `0xEA` dwords; `DrawBackendRejected(UnsupportedState)`. O erro ainda não está detalhado o suficiente para apontar o preflight exato.
- **Loop guest:** após ~142 M instruções, PC `0x82048640`, SP `0x10FD20` repetem nos checkpoints. Scanout CRTC desse run foi totalmente preto; PM4 presentation aceita zero.
- **Instrumentação:** `--diagnostic-trace-hot-loop` agora força single-step adaptativo no PC observado e coleta 128 instruções; o workflow autêntico ativa essa flag. Aguardando artefato dos runs `50165595357`/`50165596878` e CI `50165596885`.
- **Critério:** não alterar RPTR/fence artificialmente, não tratar scanout como draw e não aceitar M3.5 até identificar a condição do loop e demonstrar RT/rasterização válidos.


### Instrumentação diagnóstica do loop — correção de custo

- Corrigido o trace adaptativo para capturar uma única janela de 128 instruções em `0x82048640`, mantendo single-step somente durante essa janela e retornando a quanta de 8.192 depois. Antes, o loop rearmava o trace em cada volta, o que invalidava o objetivo de reduzir runtime.
- O primeiro RT bootstrap agora retorna rótulos `UnsupportedStateAt` distintos por gate, sem alterar as condições de aceitação. O próximo artefato precisa mostrar o gate exato que rejeita o TRIANGLE_LIST.
- Commit de instrumentação `fbab05485893d58698d920875ec8ce72dee1f79d`; CI e probe M3 pendentes.


### Correção de estado do RT — largura/altura do primeiro TRIANGLE_LIST

- Encontrada causa objetiva no bootstrap: dimensões eram extraídas de `RB_COPY_DEST_PITCH=0x00100300` (destino de cópia 768x16), embora o RT do guest seja definido por `RB_SURFACE_INFO=0x14000500` (1280 px) e viewport (720 px). O código ainda aplicava limite arbitrário 1024.
- `execute_guest_first_full_overwrite` agora usa `decode_guest_render_target_extent` e mantém os limites gerais/validações do helper; removido limite local 1024. Nenhum guard de cobertura ou commit foi relaxado.
- Commits `efbd8382` e `ca42ccd0`; aguardar CI + artefato M3 para confirmar se o primeiro gate foi ultrapassado.


### M3 — correção da hipótese do loop e diagnóstico de preflight

- A primeira captura de `0x82048640` (30,7 M) era o retorno do caminho `xsdk_thread_sleep` no splash, não o loop principal do triângulo. A captura pós-startup agora só dispara após 100 M instruções e uma única janela de 128 passos.
- `map_preflight_error` não deve colapsar erros distintos em `UnsupportedState`; o mapeamento agora conserva rótulos específicos por classe de falha.
- O probe `c927779b` alcança `TRIANGLE_LIST` com 3 índices, mas o CP permanece em RPTR 873 no parent `INDIRECT_BUFFER`. Frames CRTC variáveis não provam draw; PM4 presentation continua 0 e o PPM final é preto.
- Última correção de sintaxe do mapeamento: `76cfb63f`; CI e probe M3 desse commit pendentes.


### M3.5.3 — ponto de espera do guest e gate que rejeita o primeiro TRIANGLE_LIST identificados (2026-12-17)

**Execução local Linux, GPU física:** AMD Radeon RX 580 2048SP (RADV POLARIS10, vendor `0x1002`, device `0x6FDF`); XEX upstream SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90` (extraído do artifact do run [50179547010](https://github.com/GaliardArt/xenia-rust/actions/runs/50179547010), commit `5dc0e78f`); código = `5dc0e78f` + alterações desta entrega; comando `probe-title XEX --diagnostic-instruction-limit 143000000 --diagnostic-gpu-vulkan --diagnostic-trace-hot-loop` (sem janela de present); 2 min 05 s; log SHA-256 `20410a5d65e552a4355201069f78580cb104b4e5b465180486a992d76cb53490`.

1. **Gate do preflight:** o TRIANGLE_LIST está dentro do `INDIRECT_BUFFER` (parent RPTR 873), logo o CP chama `execute_draw_with_physical_memory_only` → `execute_draw_with_physical_memory`, e **não** `execute_draw_with_physical_memory_and_rptr`/`execute_guest_first_full_overwrite` (onde os rótulos anteriores foram colocados). Com os rótulos aplicados ao caminho in-IB, o log mostra `stalled=Some(DrawBackendRejected { read_index: 873, header: 0xC0013F00, error: UnsupportedStateAt("ib-draw-no-host-target") })`: o primeiro gate exige `renderer.offscreen_target_extent()`, um alvo **host-only** que só é criado pelos caminhos RECTANGLE_LIST/first-overwrite, nunca executados antes desse draw. Mesmo que todos os gates passassem, o caminho termina incondicionalmente em `ib-draw-no-completion-route`: **não existe rota de conclusão para TRIANGLE_LIST dentro de INDIRECT_BUFFER**. Shaders, fetch e RT do draw nem chegam a ser avaliados.
2. **`0x82048640` não é um ponto de espera específico pós-inicialização:** é o retorno do `bl` ao thunk `0x82030020` = `xboxkrnl` ordinal `0x5A` `KeDelayExecutionThread` dentro de `xsdk_thread_sleep` (`0x82048618`, 19 chamadores). Por isso aparece tanto no splash quanto no loop. O novo backtrace de stall (back-chain PPC32) em 142,1 M dá `returns=[0x820432A0, 0x82030CCC, 0x820311FC]`; `0x820432A0` é o retorno do `sleep(1)` em `xsdk_present_begin` (`0x820431DC`, identificado por desmontagem: `assert(present.open)`, `release_splash`, `clock_gettime(CLOCK_MONOTONIC)`, `timeout_ms*1000`). A janela single-step mostra `lwz r9,0x180(r30)` com `r30=0x8207F578` → **`present.flipped=0`**, condição `flipped-needed=-1` → continua esperando. Relógio guest via `mftb` ≈ 2 s, então o timeout de 5000 ms ainda não disparou.
3. **Cadeia causal (fonte `samples/triangle/main.c` + `src/present.c` do XSDK fixado):** frame 0 enfileira o triângulo no IB → CP rejeita em RPTR 873 → fence 0 nunca conclui → `on_interrupt` nunca incrementa `present.flipped` → `xsdk_present_begin` do frame 1 (BUFFERS=2, `needed=1`) faz polling com `sleep(1)`. O stall do guest é **consequência** da rejeição do draw, não uma causa independente.

**Instrumentação alterada:** rótulos `ib-draw-*` em todos os retornos do caminho in-IB (`gpu_draw_bridge.rs`); gatilho fixo "PC `0x82048640` após 100 M" (que capturava o splash) substituído por detecção de stall genérica: dois checkpoints de 100 k com mesmo PC/SP → backtrace uma vez por cadeia distinta (máx. 8) + janela de 128 passos (máx. 4). Testes: novo `indirect_triangle_without_host_target_reports_first_gate_and_writes_nothing` e corrigido `physical_pm4_rejects_unhandled_raster_state_without_guest_writeback` (estava falhando em GPU física no HEAD). Ambos aprovados na RX 580.

**Limite:** isto **não** é rasterização nem RT validado; nenhum RPTR/fence foi alterado. M3.5.3 continua aberto: o draw está identificado, mas falta o snapshot completo do estado consumido (vertex fetch + memória, constantes, viewport/scissor, RB). M3.6 continua bloqueada pela ordem fixa; a ausência de rota in-IB para TRIANGLE_LIST é um insumo de 3.6.1.



### M3.5.3 — captura do estado do primeiro TRIANGLE_LIST completa no log local (2026-12-17; checkbox aguarda artefato do CI)

Execução local, RX 580 (RADV POLARIS10), XEX SHA-256 `5c0f9c26…1e90`, código `c2c9ae77` + dump de vertex fetch; log SHA-256 `2850405cc967aae7ab154dd429ca16ebd146cde1a7597b9909336ab8d6efbd61`. Estado imediatamente anterior ao draw rejeitado (RPTR 873, IB base `0x20000`, 234 dwords):

- **Ring/ponteiros:** ring físico `0x0`, 32768 bytes, WPTR 954, RPTR 873, fence 1; writeback `0x10000`.
- **Draw:** `TRIANGLE_LIST`, 3 índices, `AutoIndex` (sem buffer de índices), initiator `0x00030084`.
- **Vertex fetch:** slot 95 (`reg[0x48BE]=0x00430003`, `reg[0x48BF]=0x1000003E`) → endereço físico `0x00430000`, 15 dwords, endian 2. Bytes lidos da memória guest: v0 `(0,0.75)` cor `(1,0,0)`; v1 `(-0.75,-0.75)` `(0,1,0)`; v2 `(0.75,-0.75)` `(0,0,1)`. Coincide com `samples/triangle/main.c` (frame 0).
- **Shaders:** VS 24 e PS 9 dwords, dump integral; constantes ALU não-zero: `reg[0x47FC]=reg[0x47FD]=0x3F000000`.
- **RT:** `RB_SURFACE_INFO=0x14000500`, `RB_COLOR_INFO=0x2D0`, `RB_MODECONTROL=4`, `RB_COLOR_MASK=0xF`, `RB_COPY_DEST_PITCH=0x00100300`.
- **Viewport/scissor:** `VPORT` X `640/640`, Y `-360/360`, Z `1.0`, VTE `0x43F`; `reg[0x2080..]`/`0x2307-8` registrados no dump.

**Achado novo (bloqueia M3.6.2, não M3.5.3):** o VS (upload seq 5) e o PS (seq 4) do triângulo são shaders distintos dos do M2 e **ambos `translated_spirv_dwords=None` / `UnsupportedMicrocode`** (`M2 shader-inventory uploads=6 unique=4 unsupported=2`). Mesmo com a rota in-IB, o triângulo não rasteriza sem ampliar o tradutor; ver `ib-draw-no-host-target` como o primeiro, não o único, bloqueio.

**Limites:** captura ≠ RT validado. 3.5.4 (base/formato/pitch/faixa do RT a partir de registradores + memória) segue aberto; `RB_COLOR_INFO=0x2D0` e `RB_SURFACE_INFO` ainda não foram confrontados com o Canary. **Confirmação (CI):** artefato do run [50204835585](https://github.com/GaliardArt/xenia-rust/actions/runs/50204835585) (`code_sha=7f7f57cc38497274599b41e7eb9015d3b82dd63b`, XEX SHA-256 idêntico, checksums OK) reproduz o mesmo estado, inclusive slot 95/`0x430000` e RPTR 873/WPTR 954. Checkbox 3.5.3 marcado. Rust CI [50204835593](https://github.com/GaliardArt/xenia-rust/actions/runs/50204835593) e fixture probe [50204835607](https://github.com/GaliardArt/xenia-rust/actions/runs/50204835607) também success.


### M3.5.4 — RT do primeiro TRIANGLE_LIST derivado de registradores e memória guest (2026-12-17; CONCLUÍDO)

**Método.** Novo módulo `rust/xenia-vulkan/src/guest_rt_evidence.rs` (`derive_guest_rt_evidence`): replaya as escritas de registrador (PM4 tipo 0) do `INDIRECT_BUFFER` de 234 dwords em `0x20000`, localiza o draw (dword 83) e o resolve (`RB_MODECONTROL=6` + draw RECTANGLE_LIST, dword 185), confere que o IB reproduz exatamente os registradores capturados quando o draw foi estacionado, e valida o RT. Não usa Vulkan, EDRAM, scanout nem estado default, e não altera memória, RPTR ou fence. Pacotes que alteram registradores por caminho não modelado (tipo 1, `REG_RMW 0x21`, `SET_CONSTANT 0x2D/0x55`, `LOAD_ALU_CONSTANT 0x2F`, `SET_SHADER_CONSTANTS 0x56`) antes do resolve falham fechado. Semântica dos campos conferida **estaticamente** contra o Canary (`registers.h`, `xenos.h`, `register_table.inc`, `canary_experimental`); não houve execução diferencial.

**Resultado na RX 580** (RADV POLARIS10; XEX SHA-256 `5c0f9c26…1e90`; código `c2c9ae77`+esta entrega; log SHA-256 `10a8edd357a7196deaf39a2df12684e9460b30ac927def9839d8e7d148ead83a`): `M3.5.4 rt-evidence VALID`.

| Aspecto | Valor derivado do guest | Origem |
| --- | --- | --- |
| Extensão | 1280×720 | `RB_SURFACE_INFO=0x14000500` (pitch 1280, MSAA 1x) + VTE `0x43F`, Y scale −360 / offset 360; scissor BR `0x02D00500` |
| EDRAM | base tile 720, pitch 16 tiles, 16×45 tiles, faixa `[720,1440)` de 2048, sem wrap | `RB_COLOR_INFO=0x2D0` (`k_8_8_8_8`, exp_bias 0) |
| Depth | desligado (`RB_DEPTHCONTROL=0`); se ligado, `RB_DEPTH_INFO` base 0 → `[0,720)` seria disjunto do color | `0x2200`, `0x2002` |
| Resolve | `RB_COPY_CONTROL=0x00100300` → RT0, **`copy_command=1 (kConvert)`**, color_clear=1, depth_clear=1; `COPY_DEST_INFO=0x01000300` → `k_8_8_8_8`, unorm, swap=1 (**BGRA**); `COPY_DEST_PITCH=0x02D00500` → 1280×720; `COPY_DEST_BASE=0x00440000` | IB dword 117 |
| Faixa de memória | tiled `[0x00440000, 0x007D8000)` = 1280 × align32(720)=736 × 4 B, dentro de **uma** região viva gravável `[0x440000, 0x7E0000)` | `query_region` do address space guest |
| MakeCoherent do guest | `COHER_BASE_HOST=0x440000`, `COHER_SIZE_HOST=0x398000` — igual ao footprint calculado | IB dword 193 |
| Vertex buffer | slot 95, `[0x430000, +60 B)`, região separada `[0x430000, 0x440000)` | fetch constant `0x48BE/0x48BF` |
| Alias | destino disjunto de ring `[0,0x8000)`, writeback `0x10000`, IB `[0x20000,+0x3A8)` e vertex buffer | ranges do snapshot GPU, do IB e dos fetch constants |

**Testes (11, `xenia-vulkan`, aprovados):** um positivo com IB e registradores **reais** capturados do XEX (valores acima afirmados individualmente) e negativos: sem draw / sem resolve / pacote truncado; estado do IB ≠ estado capturado; escrita de registrador não modelada; MSAA 2x, formato 16_16_16_16, EDRAM com wrap; depth ligado sobre o color (e a variante disjunta do XSDK aceita); RT alterado entre draw e resolve; `copy_command` 2, fonte de depth, formato, endian, pitch não múltiplo de 32, destino menor que o RT, base desalinhada; destino em região pequena/somente-leitura, vertex buffer ou IB não mapeados; destino sobre ring, writeback ou vertex buffer; MakeCoherent divergente. Suíte local: `xenia-core` 564, CLI 1, `xenia-vulkan` 248 ok + as mesmas 2 falhas pré-existentes do Backlog.

**Correção de documentação anterior.** O valor `0x00100300` que este Tracker/Context chamam de `RB_COPY_DEST_PITCH` é, na verdade, `RB_COPY_CONTROL` (`0x2318`). O pitch de destino é `RB_COPY_DEST_PITCH=0x231A=0x02D00500` (1280×720). A conclusão da correção de extent (RT = surface+viewport, não o destino da cópia) continua válida; apenas o nome do registrador estava errado.

**Divergência a classificar em 3.5.5 (não corrigida aqui).** `decode_copy_destination` (`edram_persistence.rs`) exige `RB_COPY_CONTROL == 0` e só aceita formato/swap em `COPY_DEST_INFO`. O resolve **real** do XSDK é `kConvert` com color+depth clear; esse validador o rejeitaria (`UnsupportedCopyCommand`). Para 8888→8888 o Canary usa o mesmo caminho de conversão, então é limitação do nosso subconjunto, não do guest.

**Questão aberta (não é evidência de RT).** O scanout CRTC observado antes em `0x00420000`, 1280×720 (3,5 MiB), atravessaria as alocações vizinhas `[0x430000)` e `[0x440000)`; o layout vivo é IB `[0x20000,0x420000)`, `[0x430000,0x440000)` vertex, `[0x440000,0x7E0000)` destino. Não foi investigado: scanout continua evidência distinta do RT, e o destino do resolve não depende dele.

**Limites.** Isto demonstra o RT do draw em estado **pré-execução**; não houve raster, EDRAM nem escrita no destino. Limitações do subconjunto: 1x MSAA, `k_8_8_8_8`, sem wrap de EDRAM, RT0 apenas, destino tiled de base 4 KiB. M3.5.5 (comparação com Canary e snapshot tipado consumido pela bridge) e M3.5.6 (gate automatizado) permanecem abertos.

**Confirmação (CI):** artefato do run [50206971416](https://github.com/GaliardArt/xenia-rust/actions/runs/50206971416) (`code_sha=81e8fbf6a580d2e4d75925313002f726701bc35e`, XEX SHA-256 idêntico, checksums OK) contém `M3.5.4 rt-evidence VALID` com os mesmos valores e as mesmas regiões da RX 580. Rust CI [50206971420](https://github.com/GaliardArt/xenia-rust/actions/runs/50206971420) (fmt, Clippy, testes) e fixture probe [50206971441](https://github.com/GaliardArt/xenia-rust/actions/runs/50206971441) success. Checkbox 3.5.4 marcado.

### M3.5.5 — Semântica Canary e snapshot tipado do primeiro TRIANGLE_LIST (2026-12-17; CONCLUÍDO)

**Comparação com o Canary (leitura estática de `draw_util.cc` `GetResolveInfo`/`GetScissor`, `registers.h`, `xenos.h`).** Achado principal: a região resolvida **não** vem de `RB_COPY_DEST_PITCH`, e sim dos 3 vértices do RECTANGLE_LIST do resolve, lidos do *vertex fetch constant 0* (6 dwords): meio-pixel conforme `PA_SU_VTX_CNTL.pix_center`, ponto fixo 16.8 (`FloatToD3D11Fixed16p8`), min/max, `(x+127)>>8`, `PA_SC_WINDOW_OFFSET` se `vtx_window_offset_enable`, recorte pelo scissor, alinhamento de 8 px e limite pelo pitch. `canary_resolve_rect` (`guest_rt_evidence.rs`) reproduz esses passos lendo os vértices da memória guest (`0x10400`: `(-0.5,-0.5) (1279.5,0) (1279.5,719.5)`), resultando em `0,0 → 1280×720` e `covers_render_target=true`, o que confirma o extent usado em 3.5.4. A leitura é estática: **não houve execução diferencial com o Canary.**

**Classificação de divergências** (`CANARY_DIVERGENCES`, `guest_draw_snapshot.rs`): *Equivalente* — extent do resolve; *Mais estrito que o Canary (intencional)* — wrap de EDRAM rejeitado, base de destino alinhada a 4 KiB, base de `RB_COLOR_INFO` em 11 bits, só 1x MSAA/`k_8_8_8_8`; *Ausente no Rust* — `RB_COPY_CONTROL` kConvert+clears (`decode_copy_destination` exige `control==0`; fecha em 3.6.5), tradução dos shaders do triângulo (3.6.2), rota de conclusão de draw dentro de IB (3.6.3).

**Snapshot tipado** (`GuestDrawSnapshot`): draw, 63 registradores não nulos, microcódigo VS/PS, IB, 21 palavras de memória guest (vertex buffer + vértices do resolve) e a evidência de RT. Cada campo expõe `FieldSource` (`IbRegisterWrite{ib_dword}`, `IbDrawPacket`, `CapturedRegister`, `GuestMemory{physical}`, `ShaderUpload`, `Derived`). `fingerprint()` FNV-1a 64 sobre a codificação canônica. A bridge o consome por `preflight_guest_draw_snapshot`, que roda o preflight real **apenas com as palavras do snapshot** (sem acesso à memória viva, sem raster, sem escrita, sem RPTR/fence).

**Resultado local (RX 580, 2 execuções independentes):** fingerprint idêntico `0x697910F35A0C0E7D` (36 campos, 63 registradores, 21 palavras, VS 24 dwords, PS 9 dwords) e saída `M3.5.5` idêntica. **Próximo gate real:** `preflight-vertex-fetch-translation` (`VertexFetchTranslation(UnsupportedControlFlow)`): o tradutor não cobre o fluxo de controle do VS. Isso, e não o gate de host-target, bloqueia a rasterização depois de 3.5; entra em 3.6.2.

**Rust:** `guest_rt_evidence` agora também exige leitor de memória e valida os vértices do resolve (`ResolveVerticesUnreadable/NotMapped`, `EmptyResolveRegion`), com proveniência por registrador. Testes novos: 5 em `guest_rt_evidence` + 5 em `guest_draw_snapshot`; `cargo fmt --check` OK; workspace local = 564 core, 257+2 falhas pré-existentes (Backlog) em xenia-vulkan. **Confirmação (CI):** artefato do run [50210783353](https://github.com/GaliardArt/xenia-rust/actions/runs/50210783353) (`code_sha=e594d5892fdb9a95e729c48bce4f9e89d741b70a`) reproduz as linhas `M3.5.5` **idênticas** às da RX 580 (fingerprint `0x697910F35A0C0E7D`, `bridge-preflight … UnsupportedControlFlow`). Rust CI [50210783364](https://github.com/GaliardArt/xenia-rust/actions/runs/50210783364) (fmt, Clippy, testes) e fixture probe [50210783320](https://github.com/GaliardArt/xenia-rust/actions/runs/50210783320) success. O primeiro push (`b0f7db10`) falhou no Clippy (`neg_cmp_op_on_partial_ord`), corrigido em `e594d589`. Checkbox 3.5.5 marcado.

### M3.5.6 — Gate automatizado do trace autêntico (2026-12-17; CONCLUÍDO)

`guest_trace_gate::verify_authentic_triangle_trace(xex_sha256, snapshot)` (módulo novo, SHA-256 próprio testado com vetores FIPS) **aceita** o trace autêntico e **rejeita**: hash do XEX incorreto, ausência de draw, primitiva que não é TRIANGLE_LIST de 3 índices, RT inválido (extent vazio, faixa EDRAM fora de 2048 tiles, contagem de tiles incoerente, depth sobreposto ao color, resolve que não cobre o alvo, região de destino não gravável), shader VS/PS ausente, geometria ausente (sem vertex fetch ou palavras do vertex buffer não capturadas) e valores não derivados do guest (registrador obrigatório sem escrita no IB, valor editado diferente da palavra do IB, escritor fora do IB, memória fora das regiões provadas). O probe imprime `M3.5.6 gate PASS|FAIL` e o workflow `m3-xsdk-display-probe.yml` passa a **exigir** `gate PASS` com hash, fingerprint `0x697910F35A0C0E7D` e RT 1280x720. Local (RX 580): `PASS … ib_derived_registers=104`. Testes novos: 6. **Confirmação (CI):** artefato do run [50213130766](https://github.com/GaliardArt/xenia-rust/actions/runs/50213130766) (`code_sha=0c4aa1d0f3d55d6d67d1256a534c283cdf65b111`, checksums OK) contém `M3.5.6 gate PASS` com hash autêntico, fingerprint `0x697910F35A0C0E7D`, RT 1280x720, e o workflow exige essa linha. Rust CI [50213130757](https://github.com/GaliardArt/xenia-rust/actions/runs/50213130757) e fixture probe [50213130746](https://github.com/GaliardArt/xenia-rust/actions/runs/50213130746) success. Checkbox 3.5.6 marcado; **M3.5 completo**. O gate valida; não é rasterização, conclusão de draw nem boot.

### M3.6.1 — Dispatcher PM4 conectado ao snapshot M3.5 (2026-12-18; CONCLUÍDO)

O dispatcher de INDIRECT_BUFFER (`xenia-core/gpu.rs`) agora chama `GpuDrawBackend::execute_indirect_draw`, que recebe o IB (`GpuIndirectBufferSource{base,dwords}`). A bridge (`SynchronizedVulkanDrawBackend`) lê o IB e a memória física viva (`GuestPhysicalMemory::region`, novo), constrói o `GuestDrawSnapshot` e roda o preflight real **apenas sobre ele** (`preflight_guest_draw_snapshot`) antes de qualquer trabalho de GPU; só TRIANGLE_LIST em IB; demais primitivas e a fixture RECTANGLE_LIST seguem inalteradas (regressão). Falha fechada: IB ilegível (`ib-snapshot-indirect-unreadable`), estado não derivável do guest (`ib-snapshot-derivation`: vertex buffer não mapeado, registrador divergente do IB etc.) ou preflight falho rejeitam sem escrita, EDRAM, RPTR ou fence.

**Resultado local (RX 580):** o `probe-title` autêntico imprime `M3.6.1 dispatcher snapshot fingerprint=0x697910F35A0C0E7D matches_probe_snapshot=true` e o bloqueio real do dispatcher passou de `ib-draw-no-host-target` para `UnsupportedStateAt("preflight-vertex-fetch-translation")` (RPTR 873 e fence inalterados). Testes novos: 2 na bridge (positivo: mesmo fingerprint do M3.5 e rejeição no gate real; negativos: vertex buffer não mapeado, IB maior que a região, registrador adulterado) — exigem Vulkan e são pulados em CI sem ICD; o workflow do probe (lavapipe) passa a exigir as linhas do dispatcher.

**Limites:** o snapshot é consumido pelo preflight; os estágios seguintes (tradução de shader 3.6.2, EDRAM 3.6.3, raster físico 3.6.4) ainda não existem, então nada é rasterizado e nenhum draw é aposentado. Se o preflight passar, o fluxo ainda cai no caminho diagnóstico anterior (gate de host-target), que será substituído por 3.6.3/3.6.4. **Confirmação (CI):** artefato do run [50214595056](https://github.com/GaliardArt/xenia-rust/actions/runs/50214595056) (`code_sha=8391a61bde4249c9012e6f0692d05628c21826e9`, checksums OK) contém `M3.6.1 dispatcher snapshot fingerprint=0x697910F35A0C0E7D matches_probe_snapshot=true` e o bloqueio `preflight-vertex-fetch-translation`, ambos exigidos pelo workflow. Rust CI [50214594986](https://github.com/GaliardArt/xenia-rust/actions/runs/50214594986) e fixture probe [50214595001](https://github.com/GaliardArt/xenia-rust/actions/runs/50214595001) success. Checkbox 3.6.1 marcado.

### M3.6.2 — Tradução e execução dos shaders do triângulo (2026-12-18; CONCLUÍDO)

**Decodificação do microcódigo autêntico** (layouts de `ucode.h` do Canary): o VS tem 24 dwords = CF `exec{2 vfetch}`, `exec{2 ALU}`, `exec_end{1 ALU}`. Fetch 0: `vfetch` de `k_32_32_32_FLOAT` (cor, offset 2, stride 5) em r1 com `w=1`; fetch 1: `k_32_32_FLOAT` (posição, offset 0) em r0 com `z=0 w=1`; ambos do slot 95 e do índice em `r0.x`. ALU: `export 62 = (r0.x, r0.y, 0, 1)` (máscaras de export Xenos: ambas=1.0, só vetor=resultado, nenhuma+`scalar_dest_rel`=0.0) e `export interpolador 0 = max(r1, r1)`. O PS (9 dwords) lê r0 (= interpolador 0) e exporta `color0 = (r0.xyz, 1)`.

**Tradutor** (`xenos_translator.rs`): traduz por decodificação, não por casamento de padrão. Cobertura: CF `exec/exec_end/alloc/nop`; `vfetch` float 32 (1–4 componentes) com swizzle de destino; ALU vetorial `add/mul/max/min` com fonte temporária (swizzle, negate), clamp e regras de export; exports de posição, interpoladores 0–15 e `color0`. **Rejeitados por nome**: loops/calls/jumps/predicação, constantes, endereçamento relativo, `abs`, escalares ≠ `retain_prev`, texturas, formatos inteiros, mini fetch, demais exports, leitura de registrador não definido, export parcial. SPIR-V validado por `spirv-val --target-env vulkan1.0` e pela validação estrutural interna.

**Geometria** (`guest_translated_draw.rs`): `build_vertex_stream` decodifica o vertex fetch constant (tipo, endian `8in32`, tamanho, offset/stride) das palavras **capturadas no snapshot**; falha fechada para constante não-vertex, endian não suportado, fora dos limites, memória ausente e fonte de índices ≠ AutoIndex. Contrato: fetch *n* = location *n* (vec4), interpolador *k* = location *k*, color0 = location 0.

**Execução em GPU física** (`verify_translated_draw_on_device`): desenha o triângulo traduzido num alvo host 64×64 e compara com referência CPU independente (geometria e interpolação linear a partir das palavras brutas do guest, sem usar o tradutor). RX 580/RADV: 760 amostras internas e 2472 externas conferidas, erro máximo de 1 nível; teste negativo com cores trocadas é detectado. Integração: `GuestDrawSnapshot::preflight` agora usa a tradução; o dispatcher passou de `preflight-vertex-fetch-translation` para o gate seguinte `ib-draw-no-host-target` (3.6.3/3.6.4).

**Limites:** tradução e execução são de **host diagnóstico**: não aplicam viewport/VTE do guest (scale/offset 0x43F), nem EDRAM, resolve, escrita no guest, RPTR ou fence; a ordem dos interpoladores no PS é "registrador *k* = interpolador *k*" (sem `SQ_PROGRAM_CNTL`). Nada é aposentado. **Confirmação (CI):** artefato do run [50217486642](https://github.com/GaliardArt/xenia-rust/actions/runs/50217486642) (`code_sha=53d4a688d772865975c38d61c1fcdee203ea3d1c`, checksums OK) contém `M3.6.2 translated …` e `shader-execution PASS` em **llvmpipe** (dispositivo de software do runner; 760/2472 amostras, erro 0); o workflow exige essas linhas. A evidência em **GPU física** é a local (RX 580/RADV, erro máx 1). Rust CI [50217486772](https://github.com/GaliardArt/xenia-rust/actions/runs/50217486772) e fixture probe [50217486673](https://github.com/GaliardArt/xenia-rust/actions/runs/50217486673) success. Dois pushes anteriores (`964086a8`, `c6125b78`) falharam no Clippy (`needless_range_loop`, `assign_op_pattern`) e foram corrigidos. Checkbox 3.6.2 marcado. A exigência de GPU física para o aceite fica em 3.6.4/3.6.9.

### M3.6.3 — RT e EDRAM persistentes (2026-12-18; CONCLUÍDO)

`guest_rt_draw.rs` deriva extent, tiles EDRAM (base 720, 16 colunas), viewport (VTE `0x43F`, Y negativo) e máscara de cor dos registradores do snapshot. Cada draw faz LOAD da EDRAM para o anexo host, desenha com o viewport guest, verifica o readback contra uma referência CPU independente e só então faz STORE nos endereços de tile guest (`store_verified`); falha em qualquer passo deixa a EDRAM intacta. O dispatcher conclui o TRIANGLE_LIST in-IB com efeito só na EDRAM (memória guest, RPTR e fence intocados). Próximo bloqueio real: `ib-rect-list-copy-clear-decode` (resolve kConvert + clears, 3.6.5).

**Prova de preservação:** o segundo draw (triângulo espelhado) mantém bit a bit os pixels que não cobre; endereçamento conferido por cálculo independente (tile = base + (y/16)·16 + x/80, 5120 B/tile) e intervalo armazenado exatamente `[720,1440)`. Testes negativos: render errado não é armazenado; intervalo parcialmente escrito é rejeitado; estado raster/máscara fora do subset é rejeitado antes de qualquer GPU.

**Local (RX 580/RADV, 1280×720):** 228.828 pixels cobertos e 630.132 não cobertos conferidos, erro máx 1. **CI** (`code_sha=4308bf2fc39e08da46ba745d12f6adf7886a58a7`): artefato do run [50220270423](https://github.com/GaliardArt/xenia-rust/actions/runs/50220270423) mostra `M3.6.3 edram-draw` em **llvmpipe** (mesmos 228.828/630.132, erro 0); Rust CI [50220270327](https://github.com/GaliardArt/xenia-rust/actions/runs/50220270327) e fixture probe [50220270246](https://github.com/GaliardArt/xenia-rust/actions/runs/50220270246) success. O push anterior (`0d0de7be`) falhou no Clippy (`identity_op` em teste) e foi corrigido.

**Limites:** EDRAM nunca escrita lê como zero (decisão não verificada, divergência `Unverified`, fecha em 3.6.8); só RT0 `k_8_8_8_8` 1x, sem depth/blend; sem resolve/escrita na memória guest (3.6.5/3.6.6) nem causalidade PM4 (3.6.7). Aceite em GPU física completo fica em 3.6.4/3.6.9.

### M3.6.4 — Rasterização Vulkan física (2026-12-18; CONCLUÍDO)

O draw derivado do PM4 roda no Vulkan com viewport, scissor, culling e máscara de cor do guest; `GuestPipelineState` mapeia depth (`RB_DEPTHCONTROL`=0, sem depth) e blend (`RB_BLENDCONTROL0` ONE/ZERO/ADD) e rejeita o resto (`ib-draw-pipeline-state`). **GPU física (local, RX 580/RADV, `physical_device=true`):** trace autêntico 228.828/630.132; scissor (320,100,640,400) 133.360/761.450; viewport 640×360 57.462/849.018; erro máx 1; o probe real imprime `M3.6.4 raster physical_device=true`. **CI** (`code_sha=b369d7480ebc25c365da135c485e86478dcaa30d`): Rust CI [50221888134](https://github.com/GaliardArt/xenia-rust/actions/runs/50221888134), probe autêntico [50221888185](https://github.com/GaliardArt/xenia-rust/actions/runs/50221888185), fixture [50221888159](https://github.com/GaliardArt/xenia-rust/actions/runs/50221888159) success (runner em llvmpipe, sem GPU física). **Limites:** só depth desligado e blend pass-through (o que o trace exige); depth/blend reais não são implementados e falham fechado. A prova final em GPU física do pipeline completo fica em 3.6.9.

### M3.6.5–3.6.9 — Resolve, writeback, causalidade, diferencial e prova final (2026-12-18; CONCLUÍDO)

- **3.6.5 Resolve e readback** (`guest_resolve.rs`, `execute_indirect_resolve`): o resolve kConvert + clears do guest publica o RT persistente em `0x00440000` (BGRA tiled, big-endian, footprint até `0x7D8000`) e instala o clear `0xFF202020` na EDRAM. O teste do dispatcher lê de volta **todos** os 921.600 pixels e compara com a EDRAM lida pelo resolve usando um tiling independente (`reference_tiled_offset`, escrito à parte do código de produção): conteúdo coberto (> 200.000 px) e não coberto (> 600.000 px, `[0,0,0,0]`), pitch, formato (swap B/R), tiling e endianness.
- **3.6.6 Writeback atômico**: preflight do lote inteiro (`validate_u32_be_batch_writable`) → um `write_u32_be_batch_atomic` → só depois a EDRAM staged. Testes: destino parcialmente mapeado, somente leitura, e rejeição *após* o staging (memória e EDRAM intactas; a mesma operação conclui ao restaurar a permissão).
- **3.6.7 Causalidade PM4**: `parent_rptr_and_fence_advance_only_after_the_resolve_is_committed` roda o `GuestGpuState` real: destino somente leitura → RPTR e writeback ficam no INDIRECT_BUFFER e a fence do guest não é escrita; destino gravável → RPTR=WPTR, writeback e fence=2. No XEX real o ring vai até 954 com `XE_SWAP` consumido (rptr 883, frontbuffer `0x440000`).
- **3.6.8 Diferencial e regressões**: referência CPU para pixels (draw e resolve); comparação estática com o Canary (`CANARY_DIVERGENCES`: nenhuma lacuna `MissingInRust`/`Unverified`; EDRAM zerada = D3D12 do Canary; clear por tiles inteiros; clear de depth e draw depth-only `NotModelledNoEffect`); casos negativos para estado inválido, persistência (segundo draw e próximo frame carregando o clear), resolve, alias (destino × ring/writeback/estruturas), rollback e sincronização. Os dois testes físicos antigos (Backlog) foram corrigidos: eram fixtures desatualizados (layout linear × tiled, rótulos de gate, `w` dos vértices); comportamento de produção inalterado. Suíte: 564 core + 297 vulkan, 0 falhas.
- **3.6.9 Prova final**: código `5d327cc118d6a7630578670c60a9a40b7b89e4cd`; XEX `5c0f9c26…9e90`; RX 580/RADV POLARIS10; duas execuções com saída idêntica (framebuffer lido da memória guest sha256 `d3bcf5ae68413b9ea006daa61b8d2d8abf0b441d512d547d21aade6cc09a4f30`, 3.768.320 bytes; imagem 1280×720 inspecionada: triângulo vermelho/verde/azul sobre fundo preto, sha256 do PPM `a93259aee…dc3c`); independe da fixture (workflow do XEX autêntico). CI do mesmo SHA: Rust CI [50228065961](https://github.com/GaliardArt/xenia-rust/actions/runs/50228065961), probe autêntico [50228065962](https://github.com/GaliardArt/xenia-rust/actions/runs/50228065962), fixture [50228065973](https://github.com/GaliardArt/xenia-rust/actions/runs/50228065973), todos success (runner em llvmpipe; os hashes de pixel diferem por rasterizador, o formato é exigido).
- **Limites (explícitos):** o fundo do primeiro frame é EDRAM nunca escrita = zero (hardware indefinido); só RT0 `k_8_8_8_8` 1x, depth desligado, blend pass-through; o aceite **não** declara suporte Xenos geral nem compatibilidade com jogos arbitrários. `presentation accepted=0` no probe (observed=1): a apresentação do swap é escopo do M4/M8.

### M4 — Frame do XEX autêntico apresentado (2026-12-18; CONCLUÍDO)

O resolve do M3.6 agora vincula o frontbuffer resolvido (superfície + pixels exatos) após o commit atômico; o `XE_SWAP` do guest (rptr 883, frontbuffer `0x00440000`, 1280×720) é verificado pelo apresentador: o frame lido da memória guest tem de igualar a imagem resolvida da EDRAM. Resultado na RX 580/RADV via WSI Xlib (Xvfb): `presentation accepted=1 failures=0 observed=1`, `Vulkan XE_SWAP guest frame stats … non_black_pixels=259200/921600 hash=0xE480DCAADD8064C9`; duas execuções idênticas, framebuffer sha256 `d3bcf5ae…4f30` e PPM `a93259ae…dc3c` iguais aos do M3.6.9 (a imagem apresentada é a que está na memória guest). **CI** (`b3ab3784690208f18af51ffb94e60d3ed6aaf1d9`, Xvfb/lavapipe): Rust CI [50229617798](https://github.com/GaliardArt/xenia-rust/actions/runs/50229617798), probe autêntico [50229617819](https://github.com/GaliardArt/xenia-rust/actions/runs/50229617819) (exige `accepted=1` e a linha de stats; artefato inclui `m3-guest-frame.ppm`), fixture [50229617696](https://github.com/GaliardArt/xenia-rust/actions/runs/50229617696) success. Antes desta correção o CI mostrava `accepted=0 failures=1 last_error=swap-no-guest-render-target`. **Limite:** o aceite cobre este XEX (frame único); loop contínuo de frames e frames posteriores dependem de M5/M8.

### M5 — progresso: sleep avança o time base; o XEX autêntico chega ao próprio `exit` (2026-12-18; M5 EM ANDAMENTO)

**Causa raiz:** `mftb` avançava 1 tick por instrução, mas `KeDelayExecutionThread` dormia tempo real. O XSDK (`xsdk_present_begin`) faz `sleep(1 ms)` em laço até o time base alcançar um prazo; cada volta custava 74 instruções e 1 ms real, então o prazo (instruction-counted) nunca chegava (probe parado em `pc=0x82048640`, 171M instruções em 550 s). **Correção** (`3af1064d`/`1b744b0e`): o sleep credita `duração × 50 MHz` ao time base do interpretador na conclusão do trap (`PpcInterpreter::advance_time_base`; teste de kernel: 100 ms = 5.000.000 ticks; teste de CPU). **Resultado (RX 580, local):** o guest termina sozinho em 142,3M instruções: `triangle: done`, `checks: 0 passed, 0 failed`, `exit: status 0`, `reason=guest_process_terminated`. CI Rust 50236152957 (`1b744b0e`) e probe autêntico 50235490539 (`3af1064d`, inclui o novo passo `M5 - authentic XSDK triangle runs to its own exit`) success. O limite do probe M3/M4 passou a 142,2M (antes da terminação, que desmonta a memória guest); linhas M3.6.9/M4 idênticas (hash do framebuffer `d3bcf5ae…`).

**Lacuna aberta (próximo objetivo M5/M8):** o guest registra `triangle: xsdk_present_begin failed: 0xC00000B5` (STATUS_IO_TIMEOUT): o flip do XSDK é feito no callback de interrupção gráfica de vblank (`present.c: on_interrupt`, exige o bit de vblank em `0x1951` e a fence concluída). O runtime nunca enfileira interrupções de vblank (`queue_graphics_interrupt` só é chamado em testes; o registrador `0x1951` tem reads=0). Sem isso não há frames contínuos nem loop de apresentação.

**M5 NÃO está concluído:** P02–P09 seguem abertos; esta entrega fecha só o defeito de temporização e prova a execução até o exit do homebrew.

### M5 — interrupções de display e o segundo frame (2026-12-18; M5 EM ANDAMENTO)

**Implementado** (`82849304`, CI: Rust 50242062876, probe autêntico 50242062958, fixture 50242062892, todos success): `--diagnostic-display-interrupts` liga um interrupt gráfico temporizado (2 por quadro de 60 Hz, clock do kernel; só o primeiro com o bit de vblank em `0x1951`), entregue ao callback registrado pelo guest (`VdSetGraphicsInterruptCallback`) no hardware thread em execução (≤1 pendente). Desligado por padrão: o gate M3/M4 do primeiro frame depende de `write_index=read_index=954`. Registradores só de resolve que persistem para o desenho seguinte (`0x231C` RB_COPY_DEST_PIXEL_OFFSET, `0x231D` RB_DEPTH_CLEAR) deixam de bloquear o raster do frame 2. Diagnósticos de rejeição agora dizem o motivo.

**Achado com a flag ligada (RX 580):** o callback roda (`0x1951` lido ~960 vezes) e o guest chega ao segundo frame: o IB em RPTR 965 resolve para `0x007E0000..0x00B78000` (segundo buffer; evidência M3.5.4 válida, `TiledBgra8`). O draw é rejeitado fail-closed em `ib-draw-verification`: **os vértices e cores lidos da memória guest para esse draw são todos zero** (`screen=[(640,360)×3]`, área 0, `colors=0`), então a referência CPU não tem amostras. Ainda não está claro se os dados do vértice do frame 2 vivem noutro bloco de stream/escrito depois do kick ou se é um draw degenerado legítimo; não mascarei isso como no-op. Sem o frame 2 o `xsdk_gpu_wait` estoura (`0xC00000B5`) e o guest registra `FAIL: the first frame shows red, green and blue corners` (o auto-teste do XSDK roda de verdade só agora). Ao terminar o processo, o kick final encontra a memória física desmontada (`region=None`, `DestinationNotInOneWritableRegion`).

**Próximo objetivo verificável:** descobrir de onde o draw do frame 2 lê seus vértices (fetch constant e endereço) e por que a memória está zerada no momento do kick; só então modelar. M5 permanece EM ANDAMENTO.

**Correção do achado do frame 2 (investigação posterior):** o draw rejeitado não é o triângulo outra vez. Seu vertex fetch usa o slot 1 (3092 bytes em `0x0059E4FC`, dentro da alocação do primeiro buffer de apresentação, região `0x440000`+`0x3A0000`) além do slot 95 (60 bytes em `0x430000`); a referência CPU do M3.6.3 usa `vertex_buffers.first()` (slot 1), que está zerado, por isso a área 0. Ou seja, o frame 2 contém um draw de outro tipo (stream de ~773 dwords, provavelmente texto/overlay do XSDK) que o caminho atual (triângulo de 3 vértices × 5 dwords, slot único) não modela. Próximo objetivo: identificar esse draw (primitiva, shaders, fetch constants) e decidir se é suportável; não relaxar a verificação.

### M5 — o auto-teste do próprio XSDK passa no primeiro frame emulado (2026-12-18; M5 EM ANDAMENTO)

**Causa do "frame 2 zerado":** a referência CPU do M3.6.3 usava o primeiro fetch constant com vertex buffer; o frame 2 deixa um fetch constant velho no slot 1 (3092 bytes em `0x59E4FC`) enquanto o VS busca no slot 95 (60 bytes). A referência passou a usar o slot dos vertex fetches do próprio VS (código `5ccb9871`; o tradutor já usava o slot certo). **Resultado** (RX 580, `--diagnostic-display-interrupts`): o guest registra `PASS: triangle: the first frame shows red, green and blue corners`, `checks: 1 passed, 0 failed`, `exit: status 0`; o ring avança além do frame 1 (write 1152, read 1057, fence 4). **CI** (`5ccb9871`; Rust 50244022359, probe autêntico 50244022350, fixture 50244022307, success, llvmpipe) com o novo passo `M5 - the guest's own self-check passes on the emulated first frame`, que exige essas três linhas.

**Ainda aberto (M5/M8):** `xsdk_present_begin failed: 0xC00000B5` (o flip do callback de vblank não ocorre: nenhum `xsdk_display_flip`/fence concluída observada no momento) e, no fim, o último kick encontra a memória desmontada (`DestinationNotInOneWritableRegion` em RPTR 1057). Sem isso não há loop contínuo de frames. M5 segue EM ANDAMENTO; P02–P09 não aceitos.

### M5 — loop contínuo de frames do XEX autêntico (2026-12-18; M5 EM ANDAMENTO)

Duas causas fechadas (`5a8f61dc`): (1) a evidência de resolve tratava todo fetch constant não vazio como vertex buffer, então um fetch constant velho (slot 1) fazia o segundo frame "colidir" com o destino do resolve; agora só os slots que o vertex shader busca contam (`fetched_slots`); (2) um NOP tipo 3 dentro de INDIRECT_BUFFER (53 dwords em `0x2FE00`) bloqueava o ring; agora é no-op como no ring. **Resultado** (RX 580, local, `--diagnostic-display-interrupts`, `docs/evidence/m5-frame-loop-rx580.txt`): guest em loop de animação com **546 `XE_SWAP`**, ring `write=read=2222`, fence 558, `stalled=None`, front buffers alternando (`0x440000`/`0x7E0000`), e os **dois auto-testes do próprio XSDK passam** (`PASS: the first frame shows red, green and blue corners`, `PASS: the first frame after the colours moved shows them moved`; nenhum `FAIL`). Sem a flag o gate M3/M4 do primeiro frame continua idêntico. **CI** (`5a8f61dc`; Rust 50248519655, probe autêntico 50248519757, fixture 50248519647, success, llvmpipe): o passo `M5 - the guest's own self-checks pass and frames keep flowing` exige os dois `PASS`, nenhum `FAIL`, `XE_SWAP requests_observed>=2` e `stalled=None`.

**Limites:** não é "boot de jogo"; o homebrew roda até "press Back" (sem controle injetado, não termina sozinho); só triângulos 8888 1x/depth off/blend pass-through; o tempo do vblank é wall-clock (não determinístico); P02–P09 (CPU/kernel completos) seguem sem aceite. M5 EM ANDAMENTO.

### M5 — ciclo de vida completo: boot, animação, input e saída limpa (2026-12-18; M5 EM ANDAMENTO)

`XamInputGetState` passou a refletir um controle injetado (X_INPUT_STATE com packet number; ausente por padrão = `0x48F`); o probe aperta BACK numa contagem de instruções (`--diagnostic-press-back-at`). **Resultado** (RX 580, `docs/evidence/m5-lifecycle-rx580.txt`, código `78466d9a`): o `triangle.xex` autêntico anima, recebe BACK, imprime `triangle: done`, `checks: 2 passed, 0 failed`, `exit: status 0`, processo terminado (`reason=guest_process_terminated`), ring drenado (`stalled=None`), 255 swaps até ali. **CI** (`78466d9a`; Rust 50251304162, probe autêntico 50251304213, fixture 50251304220, success): o passo M5 exige tudo isso em llvmpipe. É a primeira execução end-to-end sem falha de um XEX real do XSDK neste projeto: XEX → kernel/XAM → CPU → PM4 → Vulkan → resolve → apresentação → input → saída.

**Limites explícitos:** um único homebrew (o do XSDK, triângulo 8888); o controle é injetado, não há HID real; relógio de vblank é wall-clock; flag `--diagnostic-display-interrupts` ainda opt-in; P02–P09 completos, M6 (loader com AES/LZX, VFS, APU, XAM), M7 (diferencial Canary) e M8 (boot Linux geral) **não** estão aceitos. M5 segue EM ANDAMENTO.

### M6 — primeira fatia: XEX com AES-128-CBC (2026-12-18; M6 EM ANDAMENTO)

`rust/xenia-core/src/xex_crypto.rs` (AES-128 em Rust seguro; S-box derivada de GF(2^8) em tempo de compilação; vetores FIPS 197 C.1/B e um vetor CBC gerado pelo `openssl`) e `load_xex2_image_with_keys`: a file key da security info é aberta (ECB) com cada chave fornecida e o payload é decifrado (CBC, IV zero) **antes** da descompressão; a chave só é aceita se a imagem começar com `MZ`. Sem chaves: `UnsupportedEncryption(1)`; chave errada: `NoMatchingEncryptionKey`. `probe-title --xex-key <32 hex>`. **Prova** (código `b70eb041`; CI Rust 50257508311 e probe autêntico 50257508318, success): o passo `M6` cifra uma cópia do `triangle.xex` autêntico com o `openssl` (AES independente deste código), confirma as duas rejeições e que a cópia cifrada reproduz exatamente o `M3.6.9 framebuffer sha256` e o `M3.6.5 resolve` da execução em claro no mesmo runner; localmente na RX 580 o mesmo (`destination_hash=0x9AB4451C149A45D1`, framebuffer `d3bcf5ae…`).

**Limites honestos:** (1) nenhuma chave-mestra (retail/devkit) foi embutida: não consegui verificá-la contra um XEX cifrado real neste ambiente, então a API recebe as chaves do chamador; (2) a cópia cifrada foi gerada aqui, não é um título retail; (3) **LZX (compressão normal) continua não suportada** (`UnsupportedCompression`), assim como XEX1, patches delta, VFS/NT I/O, HID real, APU e XAM completos. P10–P16 não estão aceitos; M6 EM ANDAMENTO.

### M6 — segunda fatia: LZX (compressão "normal") (2026-12-18; M6 EM ANDAMENTO)

`rust/xenia-core/src/lzx.rs` (decodificador LZX em Rust seguro: blocos verbatim/aligned/raw, offsets repetidos, tradução E8, janela persistente 2^15–2^21) e `decode_normal_compression` no loader (blocos encadeados com cabeçalho de 24 bytes, chunks `{u16 tamanho, quadro LZX}`). **Prova do codec (local, não no CI):** saída idêntica byte a byte à do `cabextract` em 87 CABs LZX de arquivo único (janela 2^21) do redistribuível DirectX local, via `XENIA_LZX_CAB`/`XENIA_LZX_EXPECTED` (teste ignorado quando as variáveis faltam; os CABs não estão no repositório). **No CI (`4d94344a`, run 50261151872):** teste sintético do loader com um quadro LZX de bloco raw, mais rejeição de chunk corrompido.

**Limites:** nenhum XEX retail com LZX estava disponível, então o enquadramento XEX (cabeçalho de 24 bytes por bloco, tamanho de janela) segue a descrição do formato e só foi exercitado com fixture sintética; blocos verbatim/aligned só foram validados via CAB, não dentro de um XEX. XEX1, deltas, VFS/NT I/O, HID, APU e XAM seguem abertos; M6 EM ANDAMENTO.

### M6 — terceira fatia: NT file I/O com offsets e informação de arquivo (2026-12-18; M6 EM ANDAMENTO)

Código `79f51a9d` (CI: Rust 50262597234, probe autêntico 50262597219, RECTANGLE_LIST 50262597216, todos success). `NtReadFile`/`NtWriteFile` agora aceitam `ByteOffset` (ponteiro nulo ou -1 = posição do handle; a posição segue a transferência); `NtQueryInformationFile` responde as classes Standard(5), Position(14) e NetworkOpen(34); `NtSetInformationFile` define Position(14) e EndOfFile(20); classe desconhecida → `STATUS_NOT_SUPPORTED`, buffer curto → `STATUS_INFO_LENGTH_MISMATCH`. `KernelRuntime::mount_guest_virtual_file` instala bytes fornecidos pelo chamador em um caminho virtual (o VFS continua sem tocar o host). Prova: teste de syscalls ponta a ponta (`nt_file_io_honors_explicit_offsets_and_reports_information`) + teste unitário do VFS.

**Limites:** sem diretórios/enumeração (`NtQueryDirectoryFile`), sem overlapped/async real, sem dispositivos/volumes além dos 4 prefixos, sem montagem de diretório do host na CLI. P12/P13 não aceitos; M6 EM ANDAMENTO.

### M6 — quarta fatia: diretórios no VFS e `--game-dir` (2026-12-18; M6 EM ANDAMENTO)

Diretórios são implícitos nos caminhos dos arquivos montados (raízes `game:`/`cache:`/`hdd:`/`mass:` sempre existem); `NtCreateFile` abre diretório com barra final ou nome existente (`FILE_OPEN`), e `NtQueryDirectoryFile` (classe `FileDirectoryInformation`=1) devolve uma entrada por chamada, ordenada, com filtro `*`/`?` e `RestartScan`; fim → `STATUS_NO_MORE_FILES`; read/write em diretório → `STATUS_FILE_IS_A_DIRECTORY`; enumerar arquivo → `STATUS_NOT_A_DIRECTORY`. `probe-title --game-dir <dir>` copia (somente leitura, sem symlinks) os arquivos do diretório para `game:\`. Prova: testes de VFS e de syscalls (`nt_query_directory_file_enumerates_one_entry_per_call`) e execução local da CLI ("mounted 1 file(s)"). **Limites:** nomes enumerados saem em minúsculas (o VFS dobra caixa ao guardar); sem timestamps reais; sem outras classes de diretório (Names/Both); sem overlapped. P12/P13 não aceitos; M6 EM ANDAMENTO.

### M6 — quinta fatia: entrada (HID) de controle (2026-12-18; M6 EM ANDAMENTO)

`rust/xenia-core/src/input.rs`: pad virtual do usuário 0 com botões, gatilhos, sticks, número de pacote que só avança quando algo muda e fila de keystrokes por bordas de botão (VK_PAD_*, key-down/key-up). `XamInputGetState` (estado completo X_INPUT_STATE), `XamInputGetCapabilities`, `XamInputSetState` (vibração gravada, consultável por `gamepad_vibration`) e `XamInputGetKeystroke` (`ERROR_EMPTY` sem eventos); sem controle, todos devolvem `ERROR_DEVICE_NOT_CONNECTED`. A API do host é `set_gamepad_input`/`set_gamepad_buttons`. Prova: testes unitários do pad e `xam_input_reports_state_capabilities_keystrokes_and_vibration` por syscalls; o ciclo de vida do XSDK (BACK injetado) continua coberto pelo probe do M5. **Limites:** um único usuário (0), sem teclado/mouse, sem fonte de entrada real do host (só injeção programática/`--diagnostic-press-back-at`), sem repetição de tecla. P14 não aceito; M6 EM ANDAMENTO.

### M6 — sexta fatia: protocolo do render driver de XAudio (2026-12-18; M6 EM ANDAMENTO)

`rust/xenia-core/src/apu.rs`: tabela de até 8 clientes (`callback`, `argumento`), handle `0x4155_000N`, quadros de 256 amostras × 6 canais f32 big-endian, fila limitada (256) com contagem de quadros descartados. Exports `XAudioRegisterRenderDriverClient`, `XAudioUnregisterRenderDriverClient` e `XAudioSubmitRenderDriverFrame` (handle inválido/tamanho errado → `0x80070057`; tabela cheia → `0x80004005`); o host drena com `take_audio_frames`/`audio_frame_counts`. Prova: testes unitários e `xaudio_render_driver_clients_submit_frames_the_host_can_drain` por syscalls. **Limites (importantes):** o convênio de argumentos/retornos veio da minha lembrança do comportamento do Canary, **não** foi verificado contra o fonte nem contra um título; o emulador **não chama o callback do guest em temporização** (o título só submete quadros se ele mesmo os produzir) e **não reproduz som**; XMA, mixagem, ducker, volume por categoria e configuração de alto-falante seguem sem implementação. P15 não aceito; M6 EM ANDAMENTO.

### M6 — sétima fatia: usuário/perfil local no XAM (2026-12-18; M6 EM ANDAMENTO)

`KernelRuntime::set_user_profile(Some(UserProfile{gamertag,xuid}))` assina o usuário 0; `XamUserGetSigninState` (1/0), `XamUserGetXUID`, `XamUserGetName` (ASCII, truncado com NUL) e `XamUserCheckPrivilege` (perfil local tem todos os privilégios) respondem a partir dele; sem perfil (padrão) o usuário aparece como não assinado e os demais exports devolvem `0x80070525` (sem usuário), em vez de inventar uma identidade. Prova: `xam_user_exports_report_a_signed_out_user_until_a_profile_is_set` (syscalls). **Limites:** convênio de argumentos/códigos recordado do Canary, sem verificação contra o fonte; só o usuário 0; sem `XamContentCreate*`/conteúdo/saves, sem `XamGetExecutionId`, sem UI (`XamShowMessageBoxUI`), sem CLI para configurar o perfil. P16 não aceito; M6 EM ANDAMENTO.

### M6 — oitava fatia: execution info e `XamGetExecutionId` (2026-12-18; M6 EM ANDAMENTO)

O loader lê o cabeçalho opcional `0x00040006` (`XexExecutionInfo`: media id, versões, **title id**, plataforma, tipo, discos, savegame id); `KernelRuntime::set_execution_info` publica os 24 bytes big-endian em memória de kernel compartilhada e `XamGetExecutionId(out)` entrega o ponteiro (`X_E_FAIL` sem título, `0x80070057` para saída nula). O `probe-title` passa a publicá-lo e imprime a linha `execution info`. **Evidência real:** o `triangle.xex` autêntico do XSDK reporta `title_id=0x5853444B` ("XSDK"), `media_id=0`, `version=0`. Provas: `execution_info_is_read_from_its_header_offset_and_round_trips` e `xam_get_execution_id_points_at_the_title_execution_info`. **Limites:** convênio do export recordado do Canary (não verificado no fonte); `XamContentCreate*`/conteúdo/saves e UI continuam sem implementação; P16 não aceito; M6 EM ANDAMENTO.

### M6 — verificação contra logs de console do XSDK (2026-12-18)

Encontrei em `/tmp/xenia-xsdk/results/` logs reais de **hardware** (milestones 51 e 58 do XSDK, copiados para `docs/evidence/xsdk-console-*.log`) que servem de verdade-terreno para os exports XAM/XAudio. Conferência e correções: `XamUserGetXUID` só responde quando a máscara inclui o bit 0 (1 e 7; 2 e 4 → `0x80070525`); `XamUserGetName` sem usuário devolve `0x525` (não o HRESULT); `XamUserGetSigninInfo` (0x28 bytes: xuid, estado=1 em +0x0C, `0xFE` em +0x14, gamertag em +0x18; flag 1 zera o xuid; sem perfil falha com `0x80070525` mas ainda grava o `0xFE`) foi implementado conforme o log; `XAudioGetSpeakerConfig` escreve `0x00010001` e retorna 0; `XAudioRegisterRenderDriverClient`/`Unregister` retornam 0, como no console (que entrega um ponteiro de kernel como handle; o nosso `0x4155_000N` é um valor opaco). **O que o console mostra e ainda não temos:** o callback de cada cliente é invocado ~187,5 Hz (a cada ~5,3 ms) como DPC em threads de hardware, e dois clientes são chamados em paralelo — a temporização de callbacks de áudio segue não implementada. Continua não verificado: `XamUserCheckPrivilege`, `XAudioSubmitRenderDriverFrame` além do retorno 0.

### M6 — nona fatia: pacotes de conteúdo e overlapped do XAM (2026-12-18; M6 EM ANDAMENTO)

Seguindo os logs de console do XSDK (`docs/evidence/xsdk-console-probe_xam*.log`, milestone 51): `XamContentCreateEx` (9º argumento = `XAM_OVERLAPPED*` lido da pilha), `XamContentFlush`, `XamContentClose` e `XamGetOverlappedResult`. Um pacote vira `hdd:\content\<escopo16>\<titleid8>\<tipo8>\<arquivo>` (escopo = XUID do perfil para o usuário 0; zeros para 0xFE/0xFF; title id vem da execution info), montado sob a raiz pedida (`save:`) no VFS. Flags 1–5 (CREATE_NEW … TRUNCATE_EXISTING); disposition escrita = 1 (criado) / 2 (aberto), license mask 0, `length` do overlapped = disposition. Usuário 0 sem perfil → `0x65B` com erro estendido `0x80070525` (como no console); fechar/flush de raiz não montada → `0x65B`/`0x80070002`; `XamGetOverlappedResult` devolve `0x3E4` enquanto `0x3E5` e senão o resultado + comprimento. Sem overlapped as chamadas retornam o resultado direto. Prova: `xam_content_packages_follow_the_console_overlapped_protocol` (fluxo completo: criar, escrever, flush, close, reabrir com disposition 2 e ler os bytes de volta) + teste de montagem no VFS. **Desvios/limites:** o console devolve `0x3E5` e conclui o overlapped ms depois — aqui ele conclui **antes** de retornar `0x3E5` (a espera por evento já está satisfeita); os erros de CREATE_NEW existente / OPEN_EXISTING ausente / raiz já montada são **inferidos** (só o caso 0x65B de raiz inexistente e de usuário sem perfil vêm de log); o conteúdo vive só em memória (**não persiste entre execuções**, ao contrário do "reboot" do XSDK); sem enumeração de dispositivos/conteúdo, `XamContentDelete`, `XamContentGetDevice*`, `XamContentCreate` não-Ex. P16 não aceito; M6 EM ANDAMENTO.

### M6 — décima fatia: enumeração de dispositivos de conteúdo (2026-12-18; M6 EM ANDAMENTO)

Conforme `probe_xam.log` (milestone 51) e o uso em `xsdk/src/save.c`: `XamContentCreateDeviceEnumerator(tipo, flags, itens, &bytes, &handle)` (escreve `itens*80` — `0x280` para 8 — e um handle fechável por `NtClose`), `XamEnumerate` (primeira passada entrega o disco, as seguintes devolvem `0x103`), `XamContentGetDeviceData`/`GetDeviceName` (UTF-16 BE terminado em NUL) e `XamContentGetDeviceState` (síncrono → 0; com overlapped → `0x3E5` e conclui; dispositivo inexistente → `0x65B`). Existe **um** dispositivo virtual: id 1, tipo 1 (HDD), "Hard Drive", 16 GiB (valor inventado; o livre = total, sem contabilidade). Prova: `xam_device_enumeration_finds_the_hard_disk_the_way_the_xsdk_does`. **Limites:** sem USB/dispositivo 3 do console; `0x48F` para dispositivo desconhecido nos getters é inferido; `XamEnumerate` com overlapped e `XamContentCreateEnumerator` (itens de conteúdo) não implementados; persistência dos pacotes ainda não existe. P16 não aceito; M6 EM ANDAMENTO.

### M6 — décima primeira fatia: persistência do conteúdo (`--content-dir`) (2026-12-18; M6 EM ANDAMENTO)

`probe-title --content-dir <dir>` restaura no VFS os pacotes salvos por execuções anteriores (`<dir>/<escopo>/<titleid>/<tipo>/<pacote>/...`, sem seguir symlinks, nomes em minúsculas) e grava o conteúdo de volta ao terminar (arquivo temporário + rename; caminhos com `..`/vazios são recusados). Só o que está abaixo de `hdd:\content\` persiste; `game:`/`cache:` continuam voláteis e o VFS nunca resolve caminhos do guest contra o host. Prova: `ContentSnapshot` com ida e volta no VFS (`content_snapshots_round_trip_and_stay_inside_the_content_root`) e `content_directories_round_trip_through_the_host` (escrita, leitura, recusa de escape). **Limites:** ainda sem teste de "reboot" com título real escrevendo um save (o XSDK `save_check` exige XEX que não temos aqui), gravação só no encerramento normal do probe, sem bloqueio entre execuções concorrentes. P16 não aceito; M6 EM ANDAMENTO.

### M6 — décima segunda fatia: callbacks de áudio por cliente (2026-12-18; M6 EM ANDAMENTO)

O log de console do XSDK (milestone 58, `docs/evidence/xsdk-console-step2_probe_audio.log`) mostra cada cliente do render driver sendo chamado ~187,5 vezes por segundo (256 amostras a 48 kHz = 5,33 ms), dois clientes em paralelo e o callback recebendo **um ponteiro para a palavra de contexto** (`callback(const uint32_t *context)`). Implementado atrás de `probe-title --diagnostic-audio-callbacks` (padrão desligado, como os interrupts de vídeo): `AudioDriver::due_clients` devolve os clientes vencidos pela cadência de 256/48000 s no relógio do kernel (cliente atrasado recebe 1 pedido, sem rajada), `raise_audio_callbacks` enfileira a chamada como DPC no thread de hardware em execução (no máximo um pedido pendente, compartilhando a fila dos interrupts gráficos) e o contexto é copiado para uma palavra em memória de kernel compartilhada, liberada no `Unregister`. Prova: `frame_requests_come_every_256_samples_per_client_without_bursts` (cadência) e `audio_client_callbacks_arrive_as_dpc_calls_with_a_context_pointer` (entrega como DPC, pc = callback, r3 → contexto, IRQL 2). **Limites:** a entrega usa o relógio de parede (não determinística, como o vídeo); roda no thread de hardware atual, não no thread dedicado do console (o log mostra a máscara `10`); só um cliente por rodada (os demais esperam a próxima); não há teste com título real submetendo quadros nem reprodução de som. P15 não aceito; M6 EM ANDAMENTO.

### M5 — tempo determinístico: tentativa PARCIAL (2026-12-18; M5 EM ANDAMENTO)

`probe-title --diagnostic-deterministic-interrupts` faz os interrupts de vídeo/áudio seguirem o **tempo do guest** (instruções retiradas por todos os threads + ticks creditados aos sleeps, na base de 50 MHz) e remove o corte de quantum por relógio de parede. Prova unitária: `deterministic_interrupts_follow_guest_ticks_not_the_host_clock` (20 ms de parede não adiantam nada; `period−1` ticks de guest não disparam, `period` dispara). **Medição honesta (RX 580, `triangle.xex`, 60 M instruções, duas execuções por modo, amostras de `pc` a cada ~98 k instruções):** repetindo o modo determinístico, 130 de 599 amostras ainda divergem entre as duas execuções; no modo de parede, 225 de 599. Ou seja, **reduz mas não elimina** a divergência — a execução **não é reproduzível bit a bit**. O que sobra vem de fora desta mudança: o escalonamento de threads do guest, os sleeps/waits em tempo real, os workers de relógio e GPU em threads do host. Nenhum critério de determinismo do M5 foi atendido; P02–P09 também seguem sem aceite.

### M5/M6 — origem da divergência restante e NT I/O com evento (2026-12-18)

**Divergência:** nas duas execuções determinísticas, as primeiras 307 amostras de `pc` (≈30,8 M instruções) são idênticas e a divergência começa depois; o suspeito é o `KeDelayExecutionThread`/waits bloqueando o thread do host em tempo real (os wakes dependem do relógio de parede e do worker de 1 ms). Eliminá-la exige um escalonador dirigido só pelo tempo do guest — **não feito**; M5 continua EM ANDAMENTO.

**NT I/O (P13, parcial):** `NtReadFile`/`NtWriteFile` agora sinalizam o evento fornecido ao concluir a transferência (concluída antes do retorno) e **recusam** com `STATUS_NOT_SUPPORTED` um `ApcRoutine` não nulo, em vez de completar a E/S e nunca executar a rotina. Prova: ampliação de `nt_file_io_honors_explicit_offsets_and_reports_information`. Overlapped/async real (conclusão posterior, APC, `NtWaitForSingleObject` sobre o arquivo) segue ausente.

### CI lento: causa e correção (2026-12-18)

Medição dos workflows (60 execuções cada): `M3 XSDK RECTANGLE_LIST` ≈ 1,5 min (máx. 2,2); `Rust Linux CI` ≈ 1,3 min (máx. 1,9); `M3 authentic triangle ... (display probe)` ≈ 12–14,6 min. Nenhum chegou a 25–30 min nas últimas 60 execuções. No probe autêntico a compilação **não** é o gargalo (cache do `rust-cache` já em uso; "Build" ≈ 10 s): o tempo é a **execução do guest** (≈ 150 s + 140 s + 250 s + 135 s nos quatro passos), porque o laço de execução custava ~740 ns/instrução (~1,35 M instr/s). Amostragem com `gdb` mostrou o custo em: clone de `GuestThread` (≈ 2,7 KB de contexto) por instrução em `scheduler.thread()` (3 pontos), `poll_timers` varrendo todos os objetos e lendo o relógio por instrução, e `dispatch_next_dpc` completo por instrução. Correções (sem mudança de semântica): `GuestScheduler::state_and_cpu` sem clonar o contexto, `ObjectTable::poll_timers` pula quando não existe timer, e `dispatch_next_dpc` só é chamado se houver interrupt gráfico ou DPC pendente. **Resultado local (RX 580):** 30 M instruções 22,3 s → 7,6 s (≈ 2,9×); execução completa até a saída do guest (142,4 M, sem Vulkan) 44 s; o frame autêntico (142,2 M com Vulkan) em 41 s e **idêntico** (`destination_hash=0x9AB4451C149A45D1`, `M3.6.9 sha256=d3bcf5ae…a4f30`); suíte inteira verde. Ainda há ganho possível (cópia de `PpcState` em `save_interpreter_state` por instrução, `thread_owner`/hash por instrução).

### M5 — modo determinístico dirigido só pelo tempo do guest (2026-12-18)

Causa da divergência restante confirmada e removida **no modo opt-in** `--diagnostic-deterministic-interrupts`: (1) `KeDelayExecutionThread` bloqueava o host em tempo real; agora, nesse modo, credita os ticks (50 MHz) e retorna na hora; (2) o relógio do kernel (`KeInterruptTime`/`SystemTime`/uptime, `KeQuerySystemTime`) lia o relógio de parede; agora lê o tempo virtual (`guest_ticks`); (3) o worker de 1 ms (decaimento de prioridade e refresh do bundle de tempo) fica parado nesse modo. **Prova local (RX 580, 60 M instruções, display interrupts, 2 execuções):** 0 de 599 amostras de `pc` divergem (antes: 130/599) e os logs são idênticos fora de linhas de tempo decorrido. Execução até a saída do guest: `exit: status 0` nos dois modos. Suíte inteira verde (593/6/2/297).

Limites: só vale no modo opt-in; sem o modo, o relógio continua sendo o de parede. Threads de host concorrentes (o GPU worker real) ainda não são escalonadas pelo tempo do guest; com um único thread de guest ativo a prova acima vale, e múltiplos threads de guest simultâneos não foram medidos. M5 continua EM ANDAMENTO (P02–P09).

## M9 — Primeiro jogo real (proposta registrada em 2026-12-18)

| Item | Tarefa | Prova de aceite |
|---|---|---|
| P37 | Leitura de ISO (XISO/GDF): parsing do volume, diretórios e arquivos, montada como `game:\` somente leitura | Listar e ler os arquivos de uma ISO real. Comparar o hash de cada arquivo com a extração por ferramenta independente |
| P38 | XEX retail: chave verificada contra um título real e LZX validado dentro de um XEX real | Carregar o XEX do jogo escolhido. Verificar o hash da imagem descomprimida contra a referência |
| P39 | CPU: cobertura das instruções, exceções e threads que o jogo usa | Rodar o jogo até o menu sem opcode não implementado |
| P40 | GPU: shaders, formatos de textura, EDRAM e resolves do jogo | Quadros do jogo, comparados com o Canary |
| P41 | Áudio com som: callbacks no thread dedicado, mixagem, XMA e saída de áudio no Linux | Som audível e sincronizado com o vídeo, com `XAudioSubmitRenderDriverFrame` verificado |
| P42 | XAM completo para o jogo: teclado e mensagens na tela, perfis, conteúdo e saves persistentes, `XamContentCreateEnumerator` | Salvar, reiniciar o emulador e carregar o save |
| P43 | Escolha do primeiro título: um jogo simples e conhecido, com critério de aceite objetivo | Registro do título, do hash da ISO e dos critérios |
| P44 | Estabilidade: execução reproduzível, sem travar por uma sessão longa | Sessão sem erro e determinismo medido |
| P45 | Entrada e interface: abrir o jogo sem linha de comando e entrada de controle real do host (evdev) | Abrir a ISO por uma interface e jogar com um controle físico |

**Ordem:** P43 primeiro (a escolha define os requisitos), depois P37 e P38 (carregar), P39–P42, e P44–P45 fecham o marco. **Estado:** NÃO INICIADO, depois do M8.

**Observações:** o M9 só vale com M7 e M8 fechados (base de comparação com o Canary e boot de homebrew); mesmo aceito, prova só o título escolhido, não compatibilidade geral; P39 e P40 são os de maior risco e prazo incerto.

### Medição de determinismo (2026-12-18, antes do M9)
Três execuções de 100 M instruções (modo determinístico, display interrupts, Vulkan, RX 580), rodadas em sequência e sem outro processo: logs **byte a byte idênticos** (1984 linhas, `diff` vazio). Uma medição anterior mostrou 10 linhas diferentes por erro de método (um job em background escrevia nos mesmos arquivos de log); foi descartada. Vale para 1 thread de guest ativo e para este XEX; com display interrupts o guest não sai (renderiza frames sem parar), por isso o limite de instruções.

### M6 — `XamContentCreateEnumerator`, `XamContentDelete` e `XamEnumerate` de conteúdo (2026-12-18)

Protocolo copiado dos logs reais do console (`probe_xam*.log`, marco 51): o enumerador devolve `0` e `items*×0x134` bytes, o handle é um objeto fechável com `NtClose`; cada `XamEnumerate` entrega quantos `XCONTENT_DATA` (308 B: device, tipo, nome UTF-16 de 256 B, nome de arquivo de 42 B, 2 de padding) cabem no buffer, e a passada seguinte sem itens devolve `0x12` (`ERROR_NO_MORE_FILES`; o enumerador de dispositivos usa `0x103`); usuário 0 sem perfil devolve `0x525`. `XamContentDelete` retorna `0x3E5` com overlapped (já concluído ao retornar) ou o resultado direto sem ele. O nome de exibição e o nome de arquivo com a caixa original ficam num arquivo oculto `$xcontent` dentro do pacote (some da listagem de diretório e persiste com `--content-dir`). Prova: `xam_content_enumeration_and_delete_follow_the_console_protocol` (cria dois saves, lista, lista com buffer de 1 item, `0x12`, usuário 0 `0x525`, recusa de apagar pacote montado, apagar, apagar de novo, apagar por overlapped, lista vazia). **Não verificado contra o console:** o resultado de apagar um pacote inexistente (`0x65B`/`0x80070002`) e de apagar um pacote montado (`0x80070020`) — o log real só mostra apagar pacotes que existem. M6 segue EM ANDAMENTO.

### M8 — primeiro homebrew real além do XSDK: `anarch360.xex` (2026-12-18)

Arquivo fornecido pelo usuário: `anarch360.xex`, 3 252 224 bytes, sha256 `0652e4aa…c23e`, XEX2 de título, AES-128-CBC "normal" + compressão básica, imagem de 0x320000 bytes. **Chave:** a chave de criptografia tudo-zero (devkit) decifra o arquivo (a imagem começa com `MZ`); foi passada por `--xex-key`, nada foi embutido. **Avanço desta rodada (CONCLUÍDO no que toca ao carregamento):**
- Seções do PE que começam depois do fim da imagem do XEX (`.idata`, `.XBLD`, `.reloc`: ferramentas de homebrew as removem) deixam de ser fatais; uma seção que começa dentro da imagem e passa do fim continua sendo recusada. Teste: `sections_stripped_from_the_loaded_image_are_left_out_not_fatal`.
- 9 variáveis de kernel importadas passaram a ter memória de apoio (`KeDebugMonitorData`, `KeTimeStampBundle` apontando para a página do relógio, `XboxHardwareInfo`, `XexExecutableModuleHandle`, `VdGlobalDevice`, `VdGlobalXamDevice`, `VdGpuClockInMHz`, `VdHSIOCalibrationLock`, `KeCertMonitorData`). **Não verificados contra o console:** os valores de `XboxHardwareInfo` (6 CPUs) e `VdGpuClockInMHz` (500).
- Instruções `dcbst`, `dcbf`, `dcbtst`, `dcbt`, `icbi` e `eieio` (dicas de cache e barreira; memória do guest é coerente): no-ops que nunca falham. `dcbz` **não** foi implementado (tamanho do bloco do Xenon não verificado). Teste: `cache_hints_and_eieio_advance_without_touching_state_or_memory`.
- `NtAllocateVirtualMemory` aceita o bit `MEM_HEAP` (0x40000000) que o runtime C marca na reserva do heap.
- O `probe-title` agora lista os imports de função sem handler (`imported functions without a handler`).

**Estado medido:** o título carrega, resolve os 139 imports e executa 1245 instruções; para no primeiro import sem handler (`XexCheckExecutablePrivilege`). **68 imports de função ainda não têm handler** (lista na saída do probe); nenhum frame, nenhum som, nenhuma entrada foi demonstrado. M8 segue **EM ANDAMENTO** (era BLOQUEADO por falta de homebrew). Regressão: frame autêntico do `triangle.xex` idêntico (`d3bcf5ae…a4f30`), suíte 596/6/2/297 verde.

**Canary (M7):** o usuário só tem um Canary de Windows; o projeto é somente Linux. Rodar o binário Windows sob Wine em Linux seria possível como referência local, mas não é critério do projeto nem foi tentado.

### M8 — `anarch360.xex` avança de 127 para 2,67 M instruções (2026-12-18)

Cada passo abaixo foi provocado pelo próprio guest e verificado rodando o XEX; testes de unidade novos cobrem o que é lógica do interpretador/kernel.

**Bugs reais do interpretador, achados por este título (e que o `triangle.xex` nunca exercitou):**
- `trap_condition` (twi/tw) tinha os bits do campo TO **invertidos**: `twi 6,r3,0` (a checagem de divisão por zero do compilador) disparava com `r3 = 1`. Corrigido pela ordem da ISA (`0x10` < com sinal, `0x08` > com sinal, `0x04` =, `0x02` < sem sinal, `0x01` > sem sinal); dois testes antigos só passavam com o mapa errado e foram corrigidos. `tw` passou a comparar 32 bits (comparava 64) e `td` (XO 68) e `tdi` (opcode 2) foram adicionados. Testes: `trap_to_bits_follow_the_isa_order`, `tw_compares_32_bits_and_td_compares_64`, `tdi_compares_all_64_bits`.
- Faltavam `ldx`, `ldux`, `lwax`, `lwaux`, `stdx`, `stdux` (`indexed_doubleword_and_sign_extending_word_forms_work`) e `dcbz`/`dcbz128` (`dcbz_zeroes_an_aligned_block_of_32_or_128_bytes`). **Não verificado contra hardware:** RT=1 → bloco de 128 bytes, RT=0 → 32 bytes.

**Kernel (handlers novos, 25 → 35 imports de função ainda sem handler):** `XexCheckExecutablePrivilege` (0, sem system flags), `RtlInitAnsiString`/`RtlInitUnicodeString`, `NtCreateEvent`/`NtSetEvent`/`NtClearEvent`, `NtCreateSemaphore`/`NtReleaseSemaphore` (objetos sempre sem nome), `KfAcquireSpinLock`/`KfReleaseSpinLock` e as variantes `...AtRaisedIrql`/`...FromRaisedIrql`, `ObReferenceObjectByHandle`/`ObDereferenceObject` (sem contagem de referências), `RtlFillMemoryUlong`/`RtlCompareMemoryUlong`, `RtlNtStatusToDosError` (tabela comum; resto = 317), `NtOpenFile`, `NtQueryFullAttributesFile`, `ExGetXConfigSetting` (categoria 3: idioma 1 e país 103 **vêm do log do console**; flags de vídeo `0x00040000` **não verificado**), `VdQueryVideoFlags`, `VdGetCurrentDisplayGamma`, `VdIsHSIOTrainingSucceeded`, `VdRetrainEDRAM*`, `XAudioGetVoiceCategoryVolume` (valores no estilo Canary, **não verificados**), e no-ops documentados (`ExRegisterTitleTerminateNotification` — a rotina nunca é chamada —, `KeEnableFpuExceptions`, `KeLockL2`/`KeUnlockL2`, `RtlFreeAnsiString`, `KiApcNormalRoutineNop`). O bloco `0x7FEA0000..0x7FEB0000` (registradores do XMA) é um **stub de memória**: as escritas ficam e as leituras devolvem o escrito; nada é decodificado.

**Probe:** `--diagnostic-all-cpus` roda os 6 hardware threads e fixa cada thread no seu core (`set_sticky_cpu_assignment`), sem preempção. Sem ele, o comportamento anterior (só o hardware thread 0) fica intacto; o frame autêntico do triangle é idêntico (`d3bcf5ae…a4f30`) e o determinismo de 60 M instruções continua byte a byte. O probe também lista os threads de guest ao final.

**O que o título faz agora:** cria 3 threads de guest (prioridades 8, 17, 17), configura vídeo (`VdInitializeRingBuffer`, `VdEnableRingBufferRPtrWriteBack`) e áudio e para em `NtWaitForSingleObjectEx` (sem handler). **Limite estrutural descoberto (M5):** as esperas do kernel bloqueiam a *thread do host* (`wait_*_interruptible`); um guest que espera por um evento que outro thread de guest sinaliza trava o runtime. Esperas cooperativas (o thread de guest vai para `Waiting`, o escalonador roda os outros, o prazo conta em tempo de guest) são o próximo trabalho do M5 e **não** foram feitas. Nenhum frame, som ou entrada foi demonstrado. M8 segue EM ANDAMENTO.

### M5/M8 — esperas cooperativas e `anarch360.xex` chegando à GPU (2026-12-18)

**M5 — esperas que não bloqueiam o host (opt-in, `--diagnostic-all-cpus`):** `KeWaitForSingleObject`, `KeWaitForMultipleObjects`, `KeDelayExecutionThread` e o novo `NtWaitForSingleObjectEx` fazem um *poll* de timeout zero; se bloqueariam, o `sc` é refeito mais tarde (PC e registradores restaurados, o thread cede o core e os outros threads de guest rodam). O prazo conta **ticks de guest** (50 MHz: instruções + tempo creditado), não tempo de parede. Com a flag desligada, o comportamento anterior (espera bloqueando o host) fica intacto. Prova: `cooperative_waits_retry_instead_of_blocking_the_host` (espera infinita pede retry; sinalizada, o retry consome o evento; timeout de 100 ms só vira real depois de 5 000 000 ticks). **Limites:** APCs entregues durante uma espera cooperativa não interrompem a espera; se todos os threads estão esperando, o tempo só avança pelos próprios retries (sem salto de relógio ocioso).
**M5 — retorno de thread:** a função de entrada de um thread criado por `ExCreateThread` agora retorna para um trampolim (`0xFFFFFFE0`, distinto dos três de APC/DPC) e o kernel termina o thread com o valor de retorno, como `ExTerminateThread`; antes o `blr` caía no PC 0. `ExCreateThread` passa a respeitar o argumento `xapi_thread_startup` (o thread começa nele, com a entrada real em r3/r4). Prova: na execução do `anarch360`, os threads 4099 e 4100 terminam (`state=Terminated`), onde antes causavam ISI. Não há teste de unidade dedicado ao trampolim (um teste só de constantes foi descartado por não provar nada).

**M8 — `anarch360.xex` em 100 M instruções sem parar em import:** +`VdSetDisplayMode`, `VdSetDisplayModeOverride`, `VdPersistDisplay`, `VdInitializeScalerCommandBuffer` (aceitos, sucesso; **não verificado**) e `VdGetCurrentDisplayInformation` (0x58 bytes zerados; **não verificado**); 29 imports de função ainda sem handler. Pela primeira vez o guest **monta um ring de GPU**: `write_index=67`, `read_index=22`, 5 pacotes executados (`ME_INIT` com 18 palavras) e o motor para (fail-closed, como manda o contrato) em um `INDIRECT_BUFFER` (opcode `0x3F`, base `0x00010000`, 75 dwords) cujo conteúdo contém algum pacote não suportado. Nenhum frame, `XE_SWAP`, som ou entrada foi demonstrado. **Próximo objetivo isolado (GPU):** identificar o pacote do IB em RPTR 22 que ainda não temos; não foi investigado.

Regressão: frame autêntico do triangle idêntico (`d3bcf5ae…a4f30`); suíte 602/6/2/297 verde. Um colisão de endereço de trampolim (`0xFFFFFFE8` já era o retorno de APC de kernel) foi pega por um teste existente e corrigida antes do commit.

### M8 — GPU: `REG_RMW` dentro de `INDIRECT_BUFFER` (2026-12-18)

O `anarch360` parava no IB de RPTR 22 (base `0x00010000`, 75 dwords) em `REG_RMW` (opcode `0x21`): o anel principal o tratava, o decodificador de listas indiretas não. Agora `prepare_indirect_list` o aplica à visão local de registradores (mesma semântica do anel; bits 31/30 escolhem operando-registrador), de modo que pacotes seguintes no buffer enxerguem o resultado. Prova: `indirect_reg_rmw_applies_to_the_local_register_view`. A posição de parada no IB foi do dword 17 para o 50; o frame do triangle segue idêntico.

**Novo bloqueio (fail-closed, não contornado):** no dword 50 há um `INDIRECT_BUFFER` **aninhado** (`0xC0013F00`, base `0x00212000`, `0x4A` dwords). O decodificador não segue IBs aninhados, e como a lista é retomável a cada draw (`indirect_resume`), seguir um aninhado exige uma pilha de retomada, não uma recursão simples. É o próximo objetivo isolado da GPU. Nenhum frame/`XE_SWAP` do `anarch360` ainda.

### M8 — GPU: `INDIRECT_BUFFER` aninhado (2026-12-18)

`IndirectResume` ganhou `root_base/root_dwords` (o buffer nomeado pelo anel, usado na identidade da retomada e no commit) e uma pilha `stack` de segmentos pai (base, dwords, cursor depois do pacote aninhado, no máximo 8 níveis). `prepare_indirect_list` encerra o segmento ao encontrar um `0x3F` aninhado e o devolve em `nested`; o motor empilha o pai, executa o filho a partir do dword 0 e, ao terminar, volta ao pai. Os efeitos anteriores ao pacote já estão confirmados quando se desce, e a retirada do RPTR do pai segue retida até o fim da lista inteira (contrato mantido). Prova: `indirect_list_stops_at_a_nested_indirect_buffer_and_reports_it`; frame do triangle idêntico. **Não** há teste de ponta a ponta do retorno ao pai com draw dentro do filho; foi exercitado só no `anarch360` real.

Efeito no `anarch360`: o IB do RPTR 22 agora executa 43 pacotes, carrega VS (24 dwords) e PS (9 dwords) e chega ao primeiro draw. **Novo bloqueio (fail-closed): `DrawBackendRejected { UnsupportedPrimitive }`**: `VGT_DRAW_INITIATOR=0x00010081` → primitiva 1 = **lista de pontos** (mode=4, surface=0, program=0x1000000E). O backend Vulkan só desenha `RECTANGLE_LIST`/triângulos. Como o AGENTS.md lembra, o primeiro draw de ponto não é um triângulo fullscreen: não será tratado como tal. Suportar pontos exige tamanho de ponto (`PA_SU_POINT_SIZE`), tradução do shader e EDRAM reais; é o próximo objetivo isolado e **não foi iniciado**.

### M8 — GPU: ponto inerte, bins e pacotes predicados (2026-12-18)

Três bloqueios consecutivos do `anarch360`, todos fail-closed, resolvidos com prova ou mantidos recusados:

1. **Ponto inerte.** O primeiro draw é uma lista de **1 ponto** (`VGT_DRAW_INITIATOR=0x00010081`). Só é retirado sem trabalho de GPU quando todas as condições abaixo valem (`execute_indirect_inert_point_noop`, contador `inert_point_draws`): `RB_MODECONTROL=4`, `RB_COLOR_MASK=0` (nenhum canal de cor), `RB_DEPTHCONTROL=0` (sem teste/escrita de Z nem estêncil), índice único `[0]`, e VS+PS aceitos pelo tradutor Xenos (que só admite exports de posição, interpoladores e cor 0, logo sem memexport). Qualquer outro estado continua `UnsupportedPrimitive`. **Isto não é rasterização de ponto** e não sobrescreve EDRAM; não verifiquei contra o Canary (sem referência Linux). Não cobre consulta de oclusão. Prova: `inert_point_draw_is_retired_only_when_it_can_write_nothing` (positivo + cor/profundidade/copy/2 índices/shader rejeitado).
2. **`SET_BIN_MASK_LO/HI`, `SET_BIN_SELECT_LO/HI` (opcodes `0x60`–`0x63`)** dentro de IB: o motor guarda as 4 palavras (padrão: todos os bins selecionados).
3. **Pacotes predicados** (bit 0 do cabeçalho, p.ex. `0xC0003601`): executam como não predicados se `(mask & select) != 0` em 64 bits; se vazio, o decodificador recusa (pular o pacote não é modelado). **Esta semântica vem da minha memória do Canary, não de um fonte aqui nem de log de console: tratar como não verificada.** Provas: `indirect_bin_words_are_reported_in_packet_order`, `indirect_predicated_packet_runs_only_when_its_bin_is_selected`.

Resultado: o IB de RPTR 28 executa 114 pacotes e chega a um **`RECTANGLE_LIST` real**: `RB_SURFACE_INFO=0x1E000780` (pitch 1920), `RB_COLOR_MASK=0xFFFF`, viewport 1920×1080. **Novo bloqueio (fail-closed): `DrawBackendRejected { UnsupportedStateAt("rect-list-extent") }`**, porque `PA_CL_VTE_CNTL=0x300` (viewport desligado, vértices já em coordenadas de tela), e o caminho atual só entende `0`, `0xF` e `0x43F`. Próximo objetivo isolado: modo VTE=0x300 no caminho de RECTANGLE_LIST. Nenhum frame/`XE_SWAP` ainda. Triangle: frame idêntico.

### M8 — medição do primeiro RECTANGLE_LIST do `anarch360` (2026-12-18)

Fatos lidos da memória do guest (nenhum código novo): constante de fetch 0 = `0x4800=0x0002009F`, `0x4801=0x10000056` → buffer físico `0x0002009C`, 0x15 dwords = **3 vértices de 7 dwords**, em **coordenadas de tela** (`PA_CL_VTE_CNTL=0x300`, viewport desligado): `x` de −0,5 a 1919,5, `y` até 1087,5, z≈0,99999 — um clear de 1920×1080 com meio pixel de deslocamento. O PS só repassa o interpolador 0 para a cor 0. `RB_SURFACE_INFO=0x1E000780` (pitch 1920), `RB_COLOR_MASK=0xFFFF`, scissors em `0x20002000` (sem limite).

**Por que não foi implementado agora:** sem viewport, a **altura** do alvo não vem de nenhum registrador (só o pitch); teria de ser inferida dos vértices, o que é uma decisão de modelo e não um decodificador de estado. Além disso o layout de EDRAM de 1920×1080 (tiles 80×16) e a resolução posterior não têm evidência aqui; o caminho atual só tem prova para 1280×720. Implementar exige: (1) definir a regra de extensão do alvo sem viewport, (2) validar o layout de EDRAM de 1920×1080, (3) o caminho de resolve para esse tamanho. Nenhum desses passos foi iniciado.

### M8 — experimento descartável: quantas barreiras há depois de `rect-list-extent` (2026-12-18)

Para decidir se um ajuste isolado bastava, foi feito (e **revertido, nada commitado**) um experimento que foi removendo as recusas do primeiro `RECTANGLE_LIST` do `anarch360` em sequência: (1) `rect-list-extent` (altura sem viewport, fixada em 1080 só no experimento); (2) scissor `0x2000` (8192, o valor "sem limite") maior que a largura; (3) `UnsupportedColorTargets(0xFFFF)`: o guest habilita escrita nos 4 alvos, mas o PS só exporta a cor 0; (4) `UnsupportedRegister { index: 0x2100 (VGT_MAX_VTX_INDX), value: 0xFFFF }`.

Conclusão: `validate_no_unhandled_raster_state` é um **perfil exato do XSDK** (compara registradores com os valores que o XSDK usa; só `VTE` 0/0xF/0x43F/0x300 com `clip`/`mode` fixos). O `anarch360` difere em vários registradores (máximo de índice, blend, controle de cor, programa de shader, interpoladores, …), e cada um exige decodificação semântica, não relaxamento. Isso é o modelo de estado Xenos geral — objetivo próprio e grande, não um passo. Por isso o primeiro frame do `anarch360` **não** foi forçado. Regra de método mantida: nenhuma recusa foi relaxada sem prova.

### M8 — comparação de registradores: `anarch360` × perfil exato do XSDK (2026-12-18)

Estado do primeiro `RECTANGLE_LIST` do `anarch360` contra `XSDK_COLOR_DRAW_STATE` (`pm4_raster_state.rs`). **Iguais:** `SCREEN_SCISSOR_BR=0x20002000`, `MIN_VTX_INDX`, `INDX_OFFSET`, `STENCILREFMASK_BF`, `ZSCALE`, `ZOFFSET`, `DEPTHCONTROL=0`, `BLENDCONTROL0=0x00010001`, `HIZCONTROL`, `POINT_SIZE`, `VTX_CNTL=4`, `AA_MASK`. **Diferentes:** `VGT_MAX_VTX_INDX` 0x0000FFFF (XSDK 0x00FFFFFF), `RB_STENCILREFMASK` 0x00FF0000 (0x00FFFF00), `RB_COLORCONTROL` 0 (0x87000007), `PA_SU_POINT_MINMAX` 0x04000010 (0xFFFF0000), `SQ_INTERPOLATOR` 0 (0xFFFFFFFF); mais a máscara de cor 0xFFFF e o scissor de janela 0x20002000 (8192, sem limite).

Para este draw, quase todas as diferenças parecem irrelevantes por a função estar desligada (estêncil e profundidade desligados, sem ponto, alpha test desligado), mas **relaxá-las depende do layout de campos desses registradores, que aqui só se conhece de memória** (nenhum fonte do Canary no repositório). Não foi relaxado nada. Mesmo relaxando tudo isso mais a regra de altura sem viewport, o resultado seria **um clear** do alvo; um frame do jogo exige ainda texturas, constantes de shader e o subconjunto de microcódigo do tradutor (hoje: add/mul/max/min, sem constantes/texturas), ou seja, o renderizador geral. Estimativa honesta: várias etapas do porte de M3, cada uma com prova própria.

### Referência Canary agora disponível (fonte lido; sem build) — 2026-12-18

O usuário forneceu o fonte do Canary (`xenia-rust-canary_experimental.zip`), extraído **fora do repositório**, em `~/Documentos/xenia-canary-src/` (somente leitura; é uma árvore de trabalho do usuário, nunca entra em `git add`). Isto **muda o estatuto** de itens antes marcados "não verificado (memória)": agora podem ser conferidos linha a linha. **Ainda não há binário do Canary**: M7 (comparar saídas) continua dependendo de um build; o fonte permite verificar semântica, não substituir a comparação de frames.

**Verificado no fonte (`src/xenia/gpu/pm4_command_processor_implement.h`, `command_processor.h`):** pacote type-3 com bit 0 (predicado) só executa se `(bin_select_ & bin_mask_) != 0` em 64 bits; `XE_SWAP` predicado é sempre pulado; `bin_select_` e `bin_mask_` começam em `0x00000000FFFFFFFF`; opcodes `0x60..0x63` são LO/HI de mask/select e `0x50`/`0x51` são `SET_BIN_MASK`/`SET_BIN_SELECT` de 64 bits (dword alto primeiro). **Correções feitas por isso:** pacote predicado com seleção vazia agora é **pulado** (antes era recusado); palavras altas começam em 0 (antes 0xFFFFFFFF); `0x50`/`0x51` tratados. Provas: `indirect_predicated_packet_runs_only_when_its_bin_is_selected` (atualizado), `indirect_64_bit_bin_packets_put_the_high_dword_first`.

### M8 — primeiro RECTANGLE_LIST do `anarch360`, com o fonte do Canary (2026-12-18)

**Correção de uma medição anterior (acima, "medição do primeiro RECTANGLE_LIST"):** eu li os vértices direto da memória, ignorando que o VS faz um `vfetch_full` **e um `vfetch_mini`**; por isso concluí, errado, "clear 1920×1080 com `y` até 1087,5". Avaliado pelo VS de verdade, o retângulo é uma **faixa**: `x` de −0,5 a 1919,5, `y` de **1071,5 a 1079,5** (8 linhas) com `z≈0,99998`, `w=1`. Altura de alvo estimada: **1080** (regra do Canary, abaixo).

**Implementado e verificado contra o fonte do Canary** (cada item com o arquivo de origem no comentário do código):
- **Altura sem viewport/scissor** (`draw_extent_estimator.cc`): com `PA_CL_VTE_CNTL=0x300` e scissor ≥ 8192, a altura é o maior `Y` exportado pelo VS (sem dividir por W quando `vtx_xy_fmt`), +0,5 px (centro D3D-zero), +offset de janela, arredondado (`+127`/`+255` com MSAA, `>>8`) em 24.8 com arredondamento ao par mais próximo (`FloatToD3D11Fixed16p8`). Prova: `target_rows_follow_canarys_estimate_vertex_max_y`.
- **Máscara de cor normalizada pelo PS** (`draw_util.cc`, `GetNormalizedColorMask`): alvos que o pixel shader não escreve ficam fora (aqui `0xFFFF` → `0xF`). Só com o formato de RT0 de 4 componentes e PS aceito pelo tradutor (que só exporta cor 0).
- **`vfetch_mini`** (`ucode.h`): reaproveita constante, registrador-fonte, stride e arredondamento do `vfetch_full` anterior; mantém offset, formato, swizzle e destino próprios. Provas: `a_mini_fetch_reuses_the_address_of_the_preceding_full_fetch`, `a_mini_fetch_without_a_full_fetch_before_it_is_refused`.
- **Perfil de registradores** (`register_file.cc`, `registers.h`): o validador comparava com os valores **exatos do XSDK**; o `anarch360` deixa vários no **padrão de reset do hardware**. Aceitos só com razão verificável: `VGT_MAX_VTX_INDX`≥0xFFFF, `RB_STENCILREFMASK` sem estêncil, `PA_SU_POINT_MINMAX`=padrão, `RB_COLORCONTROL` com alpha test/alpha-to-mask desligados, `SQ_INTERPOLATOR_CNTL` (o Canary nunca lê), `VGT_MULTI_PRIM_IB_RESET_INDX` sem `multi_prim_ib_ena`, constantes de blend sem fator constante, `RB_BLENDCONTROL1..3` com máscara do alvo vazia, linha/tesselação/guard-band só no padrão e com a função desligada, `VGT_VERTEX_REUSE_BLOCK_CNTL`/`VGT_OUT_DEALLOC_CNTL` (só inicializados no Canary), `RB_SAMPLE_COUNT_CTL` ("unused by real hardware"). Provas: `a_state_of_hardware_defaults_and_unused_features_is_accepted`, `unused_feature_state_is_refused_when_the_feature_could_be_on`, `a_bounded_scissor_still_decides_the_height`.
- **Pixel shader de repasse** (`oC0 = r0`, microcódigo exato de 9 palavras): SPIR-V do tradutor geral; a referência de pixel da prova de leitura é a fórmula independente `saída = entrada` (4 lanes). Prova do reconhecedor: `the_homebrew_passthrough_shader_is_recognized_exactly_and_translates`.

**Regressão:** frame do triangle idêntico (`d3bcf5ae…a4f30`, `destination_hash=0x9AB4451C149A45D1`); suíte 607/6/2/305.

**Bloqueio atual (fail-closed, não contornado):** `rect-list-preflight → InvalidHostPosition`. (1) A conversão de posição (`guest_clip_position_to_host_xy`) só entende espaço de clip com `z=0,w=1` mapeado por viewport; este draw tem XY **já em pixels** (viewport desligado) e `z≈0,99998`. (2) Mesmo resolvido isso, o caminho é "primeira **sobrescrita total** do alvo", com prova de leitura de volta de que **todo** pixel é coberto; a faixa cobre 8 de 1080 linhas, então seria recusada (corretamente): o conteúdo inicial do EDRAM antes desse draw não está modelado. Próximo objetivo isolado: decidir, com o Canary (render target cache / EDRAM), o que um draw parcial sobre EDRAM virgem produz, antes de qualquer pixel.

### M7 — Canary compilado e executado no Linux (2026-12-18)

**Antes:** "BLOQUEADO — sem Canary utilizável no Linux". **Agora:** o Canary (`canary_experimental` @ `c9e339cc6`) foi clonado com todos os submódulos, compilado com Clang 23.1.6 em Release (4 min, 0 falhas) e executa na RX 580 (RADV) via Vulkan. Fora do repositório: `~/Documentos/xenia-canary-build/` (não versionado). Receita no arquivo de memória do agente; flags de build: `XENIA_BUILD_MISC=ON` (alvo `xenia-gpu-vulkan-trace-dump`) e `XENIA_ENABLE_GPU_TRACE=ON` (sem isso a captura de trace é compilada fora em Release).

**Medido (execução real, não derivação do fonte):**
- `triangle.xex` do XSDK **não produz frame no Canary**: o título escreve direto nos registradores de display da GPU (1921–1930), o Canary responde `Unknown GPU register`, lê o 1928 em laço (202 leituras) e chama `XamLoaderTerminateTitle`. Nenhum comando PM4 chega a ser submetido. Portanto o triangle **não serve** de referência de imagem do Canary; sua verdade continua sendo o hash do frame autêntico do próprio XSDK.
- `anarch360.xex` **roda** no Canary (5 threads, áudio, controle, scaler 1:1 16:9) e desenha: capturados os frames 30, 120, 300 e 600 (`--trace_gpu_frames`) e reproduzidos com `xenia-gpu-vulkan-trace-dump`: **1920×1080, 32 cores**, o menu do jogo (logo "Anarch", PLAY / SOUND / LOOK / EXIT). Os quatro frames diferem só em ~300 pixels de ~827.800 não pretos (animação). O frame 0 do stream (primeira apresentação) é todo preto.

**Efeito nos marcos:** a M7 deixa de ser bloqueada por falta de binário. O que falta: um frame do `anarch360` produzido pelo **nosso** emulador (M8) para comparar com esses PNGs. Os traces `.xtr` (~470 KB por frame) também permitem ver os packets reais que o Canary submete (shaders, texturas, draws) e confrontá-los com o que o Rust rejeita em `rect-list-preflight`. Estado: M7 **EM ANDAMENTO** (referência obtida; comparação pendente da M8).

**Estrutura dos frames do Canary para o `anarch360`** (`scripts/canary_xtr_draws.py` lê o `.xtr`; palavras de packet em big-endian): os frames 30, 120, 300 e 600 têm exatamente os mesmos packets: **3 `DRAW_INDX_2` RECTANGLE_LIST** (`initiator 0x30088`, 3 índices — o mesmo que o Rust mede no primeiro draw), **1 `DRAW_INDX`** (`0x40086`: 4 índices, triangle strip) e **1 `XE_SWAP`**, mais REG_RMW, SET_BIN_MASK/SELECT (`0x60–0x63`) e `INDIRECT_BUFFER`. Logo o frame de referência é produzido por 4 draws; o objetivo verificável da M8 passa a ser reproduzir esses 4, na ordem, com o mesmo estado (shaders, texturas, constantes), em vez de adivinhar por que o primeiro é recusado.

**O que cada draw do frame do Canary faz** (`scripts/canary_xtr_state.py`, estado reconstruído dos packets; `RB_MODECONTROL`: 4 = cor+depth, 5 = só depth, 6 = cópia/resolve):
1. `RECTANGLE_LIST`, modo 4, `RB_SURFACE_INFO=0x1E000780` (pitch 1920), máscara `0xFFFF`, `PA_CL_VTE_CNTL=0x300`: o draw em que o Rust para. VS de 27 dwords e PS de 9 dwords iguais aos do Rust.
2. `RECTANGLE_LIST`, modo 5 (depth), `RB_SURFACE_INFO=0x0F0203C0`, `RB_DEPTHCONTROL=0x8777`: clear do depth.
3. `DRAW_INDX` triangle strip de 4 índices, `VTE=0x43F` (viewport ligado), scissor 1920×1080, `RB_DEPTHCONTROL=0x700734`, **textura** no fetch 0 (fetch constant `0x83C00002 0x1F211086 0x21A1DF…`, base `0x1F211000`, 552.960 bytes = 480×270×4): o framebuffer de software do jogo, ampliado 4× para 1080p.
4. `RECTANGLE_LIST`, modo 6: o resolve para a memória do frame.

**Validação cruzada (importante):** os 3 vértices do draw 1 no trace do Canary (`x −0,5…1919,5`, `y 1071,5…1079,5`, `z=0,99998`, atributo `0,0,1,1`) são **idênticos** aos que o Rust avaliou executando o VS com o `vfetch_mini`. Logo a leitura de vértices do Rust está correta e a "faixa de 8 linhas" é dado real do jogo (provavelmente a borda de um tile, já que 1080p não cabe no EDRAM de uma vez: há packets `SET_BIN_MASK/SELECT`).

**Consequência para o escopo da M8:** produzir o primeiro frame do `anarch360` exige, no mínimo: (a) draws parciais sobre EDRAM com ladrilhamento por bins, (b) `z≠0` e posição já em pixels, (c) clear de depth, (d) amostragem de textura 480×270 com o shader do draw 3 (ainda não examinado), (e) resolve. Nada disso existe como caminho geral no Rust hoje (só o caminho "primeira sobrescrita total"). É trabalho de várias etapas, não um ajuste.

**Shaders do draw 3 (quad texturizado), medidos com o tradutor geral do Rust** (`IM_LOAD`: os 2 bits baixos do endereço dão o tipo, 0 = vertex, 1 = pixel):
- VS (24 dwords, `0x1FC96000`): `translate_vertex_shader` → `UnsupportedFetch("fetch-modifier")` — o mesmo `vfetch_full` + `vfetch_mini` já suportado só no caminho da CPU (`vertex_shader_reference`), não no tradutor SPIR-V.
- PS (15 dwords, `0x1FC95000`): `translate_pixel_shader` → `UnsupportedClause("texture-fetch")` — não há amostragem de textura no tradutor.
Portanto, antes de qualquer pixel do draw 3, faltam no tradutor: `vfetch_mini`/modificadores e `tfetch2D` (com formato/swizzle/endianness da textura 480×270, base `0x1F211000`). Ordem proposta, um objetivo verificável por vez, cada um com prova independente: (1) `vfetch_mini` no tradutor de VS; (2) `tfetch2D` + upload da textura (comparar texels com a memória do trace); (3) draw 3 sobre alvo vazio vs. PNG do Canary; só depois (4) EDRAM/bins/resolve dos draws 1, 2 e 4.

**Etapa 1 do plano acima — CONCLUÍDA (`vfetch_mini` no tradutor SPIR-V de VS):** o mini herda constante e stride do `vfetch_full` anterior (`ucode.h`) e mantém offset, formato, swizzle e destino; recusa fail-closed sem full anterior (`mini-without-full`) ou se o registrador de índice foi sobrescrito (`mini-index-overwritten`). Interpoladores exportados parcialmente têm as componentes não escritas em 0,0, como o Canary (`spirv_shader_translator.cc`, "Zero the interpolators"); a posição continua exigindo as 4. Prova: o VS real do draw 3 (24 dwords, do trace do Canary) traduz, `spirv-val --target-env vulkan1.0` o valida, e `a_mini_fetch_inherits_the_slot_and_stride_of_the_full_fetch_before_it` confere slot, stride 6, offsets 0 e 4, componentes 4 e 2. Frame do triangle idêntico; suíte 607/6/2/306, 0 warnings. **Próximo: etapa 2 (`tfetch2D` + textura).**

**Etapa 2a — textura (decodificação e endereçamento), CONCLUÍDA com prova independente.** Novo `xenos_texture.rs`: decodificação do fetch constant 2D (tipo, pitch×32, formato, endian, base, largura/altura), `tiled_offset_2d` (porta de `texture_address.h::Tiled2D`/`TiledCombine` do Canary) e `untile_8888` (`k_8_8_8_8`, 8-in-32). Qualquer outro formato, endian ou layout não ladrilhado é recusado. Provas: (1) vetores de endereço incluindo o último texel (479,269)→550.524, e a permutação completa de um tile 32×32; (2) **dado real**: os 552.960 bytes da textura 480×270 em `0x1F211000` do trace do Canary, destilados com o código Rust, e comparados com o PNG que o próprio Canary renderizou (amostrando o centro de cada bloco 4×4): para os 129.600 texels, cada canal de saída é função determinística do canal de entrada (com o swizzle do fetch x=2,y=1,z=0 do `0x01001414`), **0 ambiguidades nos 3 canais**. A função em si (ex.: 49→33, 8→3) é a rampa de gamma de exibição do Canary (evento `kGammaRamp` do trace), não parte da textura — **a comparação final de pixels com o Canary terá de aplicar ou desligar essa rampa** (item aberto da M7). Ainda faltam (2b): `tfetch2D` no tradutor de pixel shader, amostrador e upload da textura no Vulkan.

**Etapa 2b-A — `tfetch2D` no tradutor de pixel shader, CONCLUÍDA.** O tradutor aceita só o caso simples (`ucode.h::TextureFetchInstruction`): 2D, coordenadas normalizadas de dois lanes de um registrador, filtros mag/min/mip = "usar o fetch constant", sem LOD por registrador, bias, offsets, gradientes ou predicado; qualquer outro é recusado com um motivo próprio (`texture-opcode`, `unnormalized-coordinates`, `texture-filter-or-lod`, `texture-dimension`, `texture-bias-or-offset`, `relative-register`). Gera `OpImageSampleExplicitLod` com `Lod 0` (as texturas aceitas têm um nível de mip) num `OpTypeSampledImage` em `DescriptorSet 0`/`Binding n`; o resultado expõe `textures: Vec<TextureFetchBinding>` (binding + slot do fetch constant). O swizzle de destino do fetch é aplicado; o swizzle da **textura** (dword 3 do fetch constant: aqui x=2,y=1,z=0,w=1) fica para o upload. Prova: o PS real do draw 3 (15 dwords, do trace do Canary) traduz e `spirv-val --target-env vulkan1.0` o valida; 2 testes (binding único e interpolador 0; 8 recusas). Suíte 607/6/2/312, 0 warnings. **Próximo: 2b-B** — amostrador, upload da textura e descriptor set no Vulkan, e o draw 3 sobre alvo vazio comparado com o PNG do Canary.

**Etapa 2b-B — draw 3 do `anarch360` renderizado e COMPARADO COM O CANARY pixel a pixel (2026-12-18).** Novos: `sampled_texture.rs` (imagem RGBA8 linear em memória visível ao host, amostrador `NEAREST`/`CLAMP_TO_EDGE`, descriptor set 0/binding 0, formato verificado com `vkGetPhysicalDeviceImageFormatProperties`; recusa tamanhos incoerentes) e `draw_translated_guest_textured_diagnostic` (a função de desenho ganhou um parâmetro opcional de textura; os chamadores antigos passam `None`, comportamento idêntico). Fixtures dos shaders reais em `anarch_fixtures.rs` (só testes). Provas:
1. Teste commitado em dispositivo (`a_translated_textured_quad_shows_each_texel_nearest_filtered`): VS/PS reais do draw 3 traduzidos, textura 4×2, alvo 64×32; os 2048 pixels batem com a referência de CPU independente (vizinho mais próximo); verificado que o teste falha se a referência é invertida.
2. **Dado real, comparação com o Canary** (local; o trace e o PNG não vão ao repositório): textura 480×270 do trace destilada pelo `xenos_texture`, swizzle do fetch (x=2,y=1,z=0,w=1), VS com `flip_y` (a viewport do jogo tem `yscale=−540`), 4 vértices do draw, alvo 1920×1080. Resultado: **0 de 2.073.600 pixels diferem** do upscale 4× de CPU, e **0 de 2.073.600 diferem do PNG do Canary** depois de aplicar a rampa de gamma de exibição **lida do próprio trace** (`kGammaRamp`, tabela de 256 entradas de 10 bits por canal, convertida com arredondamento ao mais próximo: o arredondamento para baixo erra 1 nível em 463.024 pixels).
3. Observação sobre o gamma: o jogo consulta `VdGetCurrentDisplayGamma` e instala uma rampa que compensa o tipo de gamma do kernel (`kernel_display_gamma_type`, padrão 2 = BT.709 no Canary). Mudar o flag para 0 não alterou a rampa instalada. Para comparar frames futuros, aplicar a rampa do evento `kGammaRamp` à saída do Rust, como acima. **O que o nosso `VdGetCurrentDisplayGamma` devolve ainda não foi medido.**
Isto fecha a etapa 2 do plano (textura + amostragem) para o draw 3. Falta para o frame completo: draws 1, 2 e 4 (clear de cor parcial por bin, clear de depth, resolve) e a ligação deste caminho ao PM4/EDRAM real, em vez de dados do trace.

### M8 — `anarch360` chega ao 2º frame do guest; bloqueio atual (2026-12-18)

**Causas-raiz corrigidas nesta etapa (todas com prova no repositório):**
1. **Carry de 64 bits na CPU.** O Canary calcula `XER[CA]` pelos 32 bits baixos (`SubDidCarry`/`AddWithCarryDidCarry`, "Titles run in 32-bit mode"). O interpretador Rust usava o carry de 64 bits; o idioma `sub; subfic r,r,0; subfe r,r,r` do D3D devolvia a base de amostradores errada (16, a do vértice) e o `const_idx` do `tfetch` do pixel shader saía 16. Corrigido (`carry_out_of_low_word`; teste `carry_comes_from_the_low_word_like_canary`). Com isso o PS do draw 3 é idêntico ao do Canary.
2. `RtlImageXexHeaderField` não tinha handler (importações sem handler 29 → 28).
3. Interpoladores zerados antes do vertex shader (`spirv_shader_translator.cc`, "Zero the interpolators"): referência de VS passa a semear os 16 slots com 0.
4. **Registradores SCRATCH do CP** (`SCRATCH_REG0..7` = 0x578..0x57F, `SCRATCH_UMSK`, `SCRATCH_ADDR`): escrita com o bit do UMSK grava o valor em `SCRATCH_ADDR + 4n` (também quando vem de MMIO da CPU). O D3D sincroniza por `WAIT_REG_MEM` nessas palavras.
5. `PM4_INTERRUPT` (0x54): enfileira o callback gráfico (fonte 1) por CPU da máscara.
6. `COND_WRITE` (0x45) e `EVENT_WRITE_SHD` com contador (bit 31 = contador de vblank, `set_vblank_counter`).
7. **`WAIT_REG_MEM` que não vale ainda deixa de descartar o prefixo da lista**: o prefixo (scratch, interrupções, eventos) é confirmado e a lista fica estacionada no wait (`PreparedIndirectSegment::wait`). O CP estacionado é reavaliado pelo escalonador a cada 32 quanta (`poll_parked_command_processor`), pois a CPU libera o wait com stores simples que não geram kick MMIO.
8. Resolve COPY **sem clear** (`RB_COPY_CONTROL=0x00100000`) de um alvo já ligado (`execute_indirect_plain_resolve`, retângulo vem do VS do próprio guest) e máscara de cor normalizada pelas saídas do PS no `rect-list-update`.

**Resultado medido** (100M instruções): o frame 1 do guest roda completo (retângulos, strip texturizado, resolve) e o frame 2 começa; sem frame apresentado ainda (`XE_SWAP requests_observed=0`).

**Bloqueio atual (M8/M7 EM ANDAMENTO):** no frame 2 a lista indireta (`0x20320`) estaciona em `WAIT_REG_MEM word1==0` (offset 2704) e nunca libera. Quem zera `word1` no frame 1 é o código em `0x820A91CC` (`stw 0,4(ps)`, ramo "sem WPTR" da rotina de flush do D3D), executado pela thread principal; no frame 2 a thread principal está presa em `0x820A6F60`, o loop de espera de progresso da GPU (compara `[[dev+11024]]` e tem timeout de 5000 ticks). É um deadlock de protocolo CPU↔CP: o CP espera a CPU e a CPU espera o CP. No Canary isso não trava, logo há uma divergência ainda não localizada (candidatas: a palavra de progresso que a CPU espera nunca é escrita pelo CP antes do wait; ordem/latência entre CP e threads). Próximo passo: identificar a palavra `[[dev+11024]]` e quem a escreve no Canary.

Estado: M3 e M4 CONCLUÍDO; M5, M6, M7, M8 EM ANDAMENTO; M9 BLOQUEADO. Sem frame do anarch360 produzido pelo Rust.

**Atualização (mesmo dia) — causa do deadlock do frame 2 localizada em parte.** O CP escreve `SCRATCH_REG4/5 = (0x820A9040, 0x100)` e dispara `PM4_INTERRUPT`; o ISR gráfico (`0x820AC548`) chama o ponteiro em `[ps+16]` com `[ps+20]` — ou seja, a **função de flush do D3D (`0x820A9040`)** — que ou libera o CP (`word1=0`) ou enfileira a liberação e só o ISR de **vblank (fonte 0)** a executa depois. O Rust não gerava vblank fora do perfil XSDK. Correções: (1) vblank genérico a 60 Hz (`callback(0, cpu 2)`, contador de vblank, leitura de `D1MODE_VBLANK_VLINE_STATUS` 0x1951 = 1, como o Canary) com `--diagnostic-display-interrupts`; (2) **`sradi` não existia** (o código de tempo do D3D no ISR de vblank o usa: `UnsupportedInstruction`); (3) interrupções gráficas só entram com `MSR[EE]=1` (threads do título agora iniciam com EE, como o Canary `msr=0x9030`), senão o ISR entrava numa thread dentro de seção crítica `mtmsrd` e girava no spin lock que ela segurava.

**Ainda aberto:** mesmo assim o frame 2 não libera: a thread de trabalho do D3D (`0x820BD62C`) gira num spin lock (`[0x644C8]`) cujo dono não identifiquei; o CP continua parado em `WAIT_REG_MEM word1==0`. Sem `XE_SWAP` ainda.

**Atualização 3 (diagnóstico, sem mudança de código).** O lock `[0x644C8]` é só o lock do laço ocioso das threads de trabalho do D3D (aquisição/liberação balanceadas em 4097/4098): não é o dono procurado. O bloqueio real é outro: o vblank do perfil de display é enfileirado para `hardware_thread` da quantum que o gerou; quando esse hardware thread não executa nenhuma thread (ex.: CPU 3), a interrupção nunca é entregue e a guarda de backlog (`backlog > 0`) bloqueia **todos** os vblanks seguintes (centenas de milhares de quanta sem entrega nas medições). Sem vblank o handler de flush do D3D não roda e `word1` não é liberada. Duas tentativas de corrigir (alvo fixo na CPU 2, como o Canary; reapontar o alvo para a CPU em execução) terminaram em `ISI` em `0xFFFFFFF0` (retorno do trampolim de callback sem frame) logo no início do boot; a causa desse caminho ainda não foi isolada, e as duas tentativas foram descartadas. Próximo passo: entender por que o retorno do ISR de vblank cai fora do frame registrado quando a entrega ocorre na fase de partida de passo único.

**Atualização 4 — primeiros `XE_SWAP` do anarch360 no Rust (`requests_observed=12` em 200M instruções).** Três causas independentes, todas corrigidas:
1. O vblank do perfil de display era enfileirado antes de `schedule_next`, para um hardware thread que podia estar ocioso; a guarda de backlog então suprimia todos os vblanks seguintes. Agora `raise_display_interrupt` roda depois de `schedule_next`, na CPU que de fato executa uma thread, e um vblank pendente é reapontado para ela.
2. A injeção de interrupção gráfica salvava/rodava o callback usando o espaço abaixo de `r1` (zona vermelha que o epílogo PPC ainda lê em `-8(r1)`), corrompendo o LR da thread interrompida (ISI em `0xFFFFFFF0`). O callback agora começa 1 KiB abaixo de `r1`.
3. `VdSwap` exigia que o buffer de 64 dwords estivesse dentro do ring primário; o D3D do anarch360 o reserva dentro de um indirect buffer (`0xA0012D90`…), como o Canary aceita. Agora exige apenas região GPU-visível (`0xA0000000..0xB0000000`), alinhada e gravável.

Ainda aberto: `presentation accepted=0` — os 12 swaps são observados mas nenhum chega à apresentação, e não há comparação de frame com o Canary. M7/M8 seguem EM ANDAMENTO.

**Atualização 5 — primeiro frame real do Rust (anarch360), comparado ao Canary.** Com `XE_SWAP requests_observed=12` e a apresentação aceita (`presentation accepted=12 failures=0`) após aceitar qualquer seletor de swizzle da fetch constant do frontbuffer (`0x1414` = B,G,R,1; antes só `0x0688`/`0x060A` eram aceitos), o Rust produz o menu do anarch360 (1920×1080). Evidência reproduzível:

- `XENIA_PROBE_SWAP_PPM=out.ppm target/release/xenia-rust probe-title anarch360.xex --xex-key 0…0 --diagnostic-all-cpus --diagnostic-gpu-vulkan --diagnostic-display-interrupts --diagnostic-instruction-limit 200000000` grava o último frame pedido pelo guest.
- `python3 -I scripts/compare_anarch_frame.py out.ppm canary.png canary.xtr` aplica a rampa de gama de 256 entradas do trace do Canary (`(v*255+511)//1023`) e compara por faixa.
- Resultado contra o frame 120 do Canary: **linhas 540–1080 (o menu inteiro) 100,000% idênticas** (0 pixels diferentes, também contra os frames 30/300/600); linhas 0–96 idênticas após um deslocamento horizontal de 76 px. O restante do topo é um fundo com paralaxe em fase de animação diferente (o Rust parou no 12º swap; o Canary no 120º), então ele não é comparável pixel a pixel sem o mesmo instante.

**Mesmo instante (correção e resultado).** O ritmo de swaps é estável, não cai: 6 / 12 / 24 swaps em 100M / 200M / 400M instruções (um swap a cada ~16,7M instruções, vsync de 60 Hz sobre a base de tempo por instrução). Parando o Rust em cada contagem de swaps e comparando com o frame 30 do Canary (`scripts/compare_anarch_frame.py`, 1920×1080):

| swaps observados no Rust | pixels idênticos ao frame 30 do Canary |
|---|---|
| 29 | 85,551% |
| 30 | 90,446% |
| 31 | 95,220% |
| **32** | **100,000%** (0 de 2.073.600 pixels diferentes) |
| 33 | 95,144% |

O desvio de numeração (swap 32 do Rust ↔ frame 30 do trace do Canary) não foi explicado; é uma constatação empírica, e o pico único de 100% entre vizinhos de 95% e 90% indica que não é coincidência. Medido com `--diagnostic-instruction-limit` ≈ 525M, ~3,5 min de execução.

Escopo: um frame de um homebrew de 1 título, 1 instante de animação. Não afirmado: frames posteriores, entrada de controle, áudio, nem tempo real. M7 passa a ter prova de igualdade de frame completo para esse instante; continua EM ANDAMENTO até haver critério de aceite para mais frames/títulos.

**Atualização 6 — segundo ponto de comparação.** Com `--diagnostic-instruction-limit 2037400000` (o teto diagnóstico subiu de 600M para 4G; não muda semântica de emulação), o Rust parou com `XE_SWAP requests_observed=123` e o frame ficou **100,000% idêntico** (0 de 2.073.600 pixels diferentes) ao frame 120 do Canary, mesmo script e mesma rampa de gama. O desvio de numeração passou de 2 (frame 30 ↔ swap 32) para 3 (frame 120 ↔ swap 123): o Rust acumula cerca de um swap a mais a cada ~90 frames, coerente com a base de tempo por instrução; não foi investigado. Dois pontos (30 e 120) idênticos; os frames 300 e 600 não foram comparados. M7 continua EM ANDAMENTO.

**M6 — `XamContentCreate` (não-Ex).** Registrado como adaptador de `XamContentCreateEx` (cache e tamanho 0; o ponteiro do overlapped é o sétimo argumento, r9, e não o nono), como no Canary (`xam_content.cc`). Teste: o export não-Ex com perfil ausente retorna `0x3E5` e grava `0x65B` no overlapped, igual ao `Ex`. Não verificado com um título real que o chame. M6 segue EM ANDAMENTO (faltam XEX1, patches delta, E/S NT assíncrona, áudio real).

**M6 — rotina de conclusão de `NtReadFile`/`NtWriteFile` (APC).** Antes, um `ApcRoutine` não nulo era recusado com `STATUS_NOT_SUPPORTED`. Agora segue o Canary (`xboxkrnl_io.cc`): a E/S é concluída antes do retorno e, se houver rotina (bit 0 mascarado) **e** `ApcContext != 0`, é enfileirado na thread chamadora um APC de usuário `routine(context, io_status_block, 0)`; sem contexto nada é enfileirado. Como o despachante de APC lê o KAPC da memória do guest, cada conclusão usa um slot de 64 bytes de um pool por processo (páginas de 4 KiB, limite de 4096 slots), reciclado quando o APC é despachado. Prova: o teste `nt_read_and_write_file_queue_the_completion_routine_as_an_apc_on_the_calling_thread` verifica a fila, a imagem do KAPC, o despacho (`pc`, `r3..r5`) e a reciclagem do slot. **Não implementado:** conclusão realmente posterior (o Canary também completa de forma síncrona), `NtWaitForSingleObject` sobre o arquivo, alertable waits para limitar a entrega do APC. Nenhum título real exercitou esse caminho. M6 segue EM ANDAMENTO (faltam XEX1, patches delta, áudio real).

**M7 — diferencial de imports (anarch360).** O XEX importa 139 funções; 28 não tinham handler no Rust (lista: `no handler …` no log de `probe-title`). Nenhuma é alcançada até o menu (o título roda 2G instruções sem parar nelas), mas o jogo propriamente dito as alcançará. Implementadas nesta fatia, com valores lidos do fonte do Canary: `XGetAVPack` = 8 (cvar `avpack`) e `XGetGameRegion` = `0x00FF` (`table[103]`, país padrão do xconfig). O frame do swap 32 continua 100,000% idêntico ao do Canary. **Restam 26** (entre elas `sprintf`/`_snprintf`/`_vsnprintf`, `RtlMultiByteToUnicodeN`, `RtlUnicodeToMultiByteN`, `RtlUnicodeStringToAnsiString`, `RtlUnwind`/`RtlRaiseException`/`__C_specific_handler`, `XMACreateContext`/`XMAReleaseContext`, `NtFlushBuffersFile`, `NtQueryVolumeInformationFile`, `XexGetProcedureAddress`/`XexLoadImage`) — sem alcance verificado em runtime; o próximo passo é saber quais o Canary realmente chama depois do menu.

**M7/M8 — entrada no anarch360 (resultado negativo).** Nova opção diagnóstica `--diagnostic-press-mask HEX` (máscara XINPUT injetada em `--diagnostic-press-back-at`; o padrão continua BACK e a mensagem `injected gamepad BACK` é preservada porque um workflow a verifica). Medição: o título chama `XamInputGetState` uma vez por frame e recebe os botões injetados (`A`=0x1000, START=0x0010; pacote 2), mas o menu **não reage**: o frame segue sendo o menu "PLAY / SOUND / LOOK / EXIT" 300M–600M instruções depois do aperto, sem erro, sem parada e sem import faltante. Causa não encontrada; hipóteses não testadas: o título espera uma borda de subida seguida de soltura, usa o teclado (o Canary registra os atalhos de teclado do host), ou lê outro campo do estado. Consequência: não foi possível levar o Rust além do menu para descobrir quais dos 26 imports sem handler o jogo usa. M7/M8 seguem EM ANDAMENTO.

**Pista para o menu do anarch360 (engenharia reversa parcial).** O título lê o controle por um wrapper em `0x820C30C0` (equivale a `XInputGetState(user, state)` → `XamInputGetState(user, flags=1, state)`), chamado de `0x8209A990`, numa rotina que zera um bloco de 16 bytes em `0x82315378`, consulta o estado e converte campos em deslocamentos de 16 bits. Um segundo wrapper em `0x820C30D0` (rumble) consulta `XamInputGetCapabilities` e espera `SubType` do dispositivo igual a 2 em alguns ramos. Não foi determinado o que a rotina faz com `wButtons`; a análise continua em aberto. Método: dump de memória do guest + `llvm-mc --disassemble -triple=powerpc64` (o desassemblador alinha mal em trechos com dados).

**M7 — mais dois imports do anarch360.** `RtlMultiByteToUnicodeN` (alargamento Latin-1; `written` em bytes) e `RtlUnicodeToMultiByteN` (estreitamento, `?` acima de 0xFF; `written` em caracteres), ambos com os mesmos limites de cópia de `xboxkrnl_rtl.cc` do Canary (menor entre destino/2 e origem, e vice-versa). Teste com os dois sentidos e com `written` nulo. Restam 24 imports sem handler. Não verificado com chamada real do título.

**anarch360 — a entrada chega; o gargalo é a lógica do menu (engenharia reversa).** Mapa decodificado do guest (endereços da imagem): `0x82099C70` é `pressed(code)` e lê `wButtons` (offset +4 do `XINPUT_STATE` em `0x82315378`); códigos 0–3 são DPAD (UP/RIGHT/DOWN/LEFT), 4=Y, 5=B, 6=X, **7=A**, 10=BACK, 12=RIGHT_SHOULDER, **14=START**, 15=LEFT_SHOULDER. `0x82097D20` percorre os 16 códigos e mantém um contador de quadros "pressionada" por botão (saturando em 255) a partir de `0x823153AC`; o byte de estado do jogo está em `0x82315398` (um `switch` em `estado-1` com 8 ramos). Medição com A injetado aos 100M de instruções: o estado fica em **8** (menu), e o contador do código 7 (`0x823153C3`) **sobe de 1 a 9** nos frames seguintes — ou seja, o jogo registra o botão A mantido, e mesmo assim o menu não avança. Logo o gargalo não é a entrega da entrada nem o encoding do estado; o suspeito passa a ser a lógica do ramo do estado 8 (gatilho por borda/valor do contador, ou temporização: o laço de ticks usa `lwz 40(r28)` e um resto módulo 17 sobre um relógio). Próximo passo: desmontar o ramo 8 da jump table do `switch` em `0x82097DF4` e ver qual condição ele exige. M8 segue EM ANDAMENTO.

**anarch360 — resultado dos experimentos de entrada.** Nova opção diagnóstica `--diagnostic-release-at N` (solta os botões injetados na contagem N de instruções). Medições (frame do último swap, 1920×1080):
- **D-pad para baixo (`0x0002`) aos 100M:** o cursor do menu **vai de PLAY para SOUND** e o "1" aparece ao lado de PLAY. A lógica de entrada do menu funciona e é disparada por borda (um único passo, sem repetição).
- **`A` (`0x1000`) mantido, ou apertado aos 100M e solto aos 130M:** o menu permanece idêntico, com PLAY selecionado; sem erro e sem parada.
Conclusão: a entrega e a interpretação da entrada estão corretas; o que não acontece é a **ação de confirmar em PLAY**. Hipóteses não testadas: PLAY dispara uma transição lenta (renderizador por software do jogo) que ainda não apareceu nos frames medidos; ou depende de um serviço ainda ausente (um dos 24 imports sem handler, p. ex. `sprintf`/`RtlUnwind`, chamado ao iniciar a partida). Como imports sem handler falham de forma explícita, a segunda hipótese seria visível como parada: não foi observada parada. Não resolvido; M8 segue EM ANDAMENTO.

**anarch360 — o jogo inicia no Rust (Y confirma o menu).** Varredura de botões (aperto aos 100M e soltura aos 130M, frame após 330M; comparação da metade inferior com a linha de base do menu): UP, LEFT, RIGHT, START, `0x0040`, `0x0080`, LB, RB, B e X **não** alteram o menu; **só Y (`0x8000`) o altera** — o port mapeia a confirmação para Y, não para A (os códigos 4/5 são consultados diretamente em `0x820999A0/B4`). Com Y, o jogo sai do menu e entra na **cena de introdução**: texto de história datilografado ("NEAR FUTURE, CAPITALI…", mais letras a cada frame) e o sprite do inimigo; 68 swaps em 700M e 108 em 1,1G instruções, `stalled=None`, sem parada nem import faltante. A hipótese anterior (transição lenta de PLAY com A) estava errada: era o botão. **Não verificado:** (1) a visão 3D da partida (ainda preta na introdução; não foi alcançado o jogo em si); (2) comparação pixel a pixel com o Canary, que não tem como receber entrada neste ambiente; (3) quais dos 24 imports sem handler a partida usa. M8 segue EM ANDAMENTO; é a primeira vez que o Rust executa lógica interativa do título além do menu.

**anarch360 — o Rust renderiza a partida (3D).** Nova opção diagnóstica `--diagnostic-pulse-every N` (alterna aperto/soltura a cada N instruções depois do primeiro aperto). Com `--diagnostic-press-mask 0x8000 --diagnostic-press-back-at 100000000 --diagnostic-pulse-every 40000000 --diagnostic-instruction-limit 1500000000` o jogo atravessa a introdução e entra na **fase**: o frame do 34º swap mostra o cenário 3D (prédios texturizados, céu, itens, o sprite da arma e o HUD "100" / "0"), `stalled=None`, sem parada nem import faltante (captura em `docs/evidence/anarch360-rust-gameplay.png`, gerada por `XENIA_PROBE_SWAP_PPM`, reduzida para 960×540). O custo por frame sobe (34 swaps em 1,5G instruções contra ~16,7M por swap no menu): o renderizador do jogo é por software e a cena 3D é mais pesada. **Não verificado:** comparação com o Canary (sem entrada para chegar ao mesmo ponto; o dithering visível é o do jogo, não foi comparado), nem corretude dos pixels do 3D, nem outros comportamentos (movimento, inimigos, som). M8 segue EM ANDAMENTO.

**M7/M8 — um frame de partida (3D por software) idêntico ao Canary, com a mesma entrada.** Para comparar sem depender de tempo de parede, a entrada passou a ser indexada pelo número de consultas a `XamInputGetState` (uma por frame), igual nos dois emuladores: a consulta `n` (1-based) segura a máscara quando `n >= START` e `(n-START) % PERIODO < ON`.
- Rust: `--diagnostic-input-script START,ON,PERIODO,HEXMASK` (novo `PollScript` em `input.rs`, com teste).
- Canary (clone externo, só instrumentação): `docs/evidence/canary-xr-script-input.patch` lê `XR_SCRIPT=START,ON,PERIODO,HEXMASK` e sobrescreve o estado devolvido por `XamInputGetState`. O patch **não** entra no repositório do Canary nem foi enviado a ninguém; é só a receita.
- Script usado nos dois: `20,5,25,8000` (Y por 5 consultas a cada 25, a partir da 20ª), que confirma o menu e atravessa a introdução.
- Captura: Canary com `--trace_gpu_frames=60,90,100`; Rust com `XENIA_PROBE_SWAP_DIR=dir XENIA_PROBE_SWAP_RANGE=40,95` (grava `dir/swap_N.ppm` por swap) e `--diagnostic-instruction-limit 3600000000`.
- Resultado (`scripts/compare_anarch_frame.py`, 1920×1080, rampa de gama do trace aplicada): os swaps **56 a 61 do Rust são 100,000% idênticos** (0 de 2.073.600 pixels diferentes) aos frames **90 e 100 do Canary** (que são idênticos entre si, cena estática). Os swaps vizinhos dão 78,21% (62–67), 56,4% (45–49 e 68+) e 34,6% (50–55): a janela de 100% é um pico, não uma média. O frame contém o cenário 3D renderizado pelo código do jogo na CPU (cálculos de ponto flutuante/vetoriais do guest), o HUD e o dither.
- Captura de referência: `docs/evidence/anarch360-rust-gameplay-swap56.png` (960×540, reduzida).

Escopo e limites: **um** instante estático (cena parada na largada da fase) de **um** título; não cobre movimento, combate, inimigos nem som; o número do frame do Canary (90/100) e o do swap do Rust (56–61) diferem porque cada emulador executa a fase em ritmos diferentes (o 3D por software é mais caro por frame no Rust). Prova a corretude, para esse instante, de CPU (inclusive o caminho de ponto flutuante usado pelo renderizador), kernel, entrada, GPU e apresentação. M7 e M8 seguem EM ANDAMENTO (restam o critério de aceite, mais instantes/títulos e os 24 imports sem handler).

**M7/M8 — comparação com movimento (entrada `20,5,25,8001`: Y + D-pad para cima).** Mesma metodologia da seção anterior, agora com o personagem andando para a frente. Canary com `--trace_gpu_frames=100,110,...,180`; Rust com `XENIA_PROBE_SWAP_DIR`/`XENIA_PROBE_SWAP_RANGE=45,140` (6,5G instruções; o teto de `--diagnostic-instruction-limit` subiu para 12G). Para cada frame do Canary busquei, entre os 96 swaps gravados do Rust, o de maior igualdade e conferi com todos os pixels (gama do trace aplicada):
- Canary 100 e 110 ↔ Rust swap 61; 120 ↔ swap 67; 130 e 140 ↔ swap 69: **100,0000% idênticos (0 pixel diferente)** nos cinco. Os frames 120–140 já têm a câmera deslocada em relação à largada, então cobrem movimento e perspectiva diferentes do instante estático.
- Canary 150, 160, 170 e 180: melhor casamento 72,7%, 68,9%, 68,4% e 63,7%. **Não casam** com nenhum dos swaps gravados. Hipótese não verificada: o movimento do jogo depende do tempo (relógio do host no Canary, tempo por instrução no Rust), então a posição por consulta diverge depois de certo ponto e o Rust passa pela posição do Canary sem um swap exatamente nela (ou além da janela gravada, que parou no swap 140). Não está provado que seja só isso; pode haver divergência real.

Conclusão: a igualdade com o Canary vale para frames estáticos e para posições com movimento até o frame 140; os frames 150–180 permanecem sem prova. M7 e M8 seguem EM ANDAMENTO.

**M8 — por que os frames 150–180 não casam (investigado).** Gravei o Rust até o swap 157 (12G de instruções, `XENIA_PROBE_SWAP_RANGE=100,400`) e comparei de novo: nenhum swap de 45 a 157 passa de 72,7% contra os frames 150–180 do Canary. Olhando as imagens, o Canary avança devagar pela rua nesses frames, enquanto o Rust já está colado na parede de tijolos no swap 110 e a câmera só se aproxima dela depois. O deslocamento por frame renderizado é muito maior no Rust, o que é coerente com passo de movimento proporcional ao tempo decorrido por frame (o 3D por software custa mais instruções por frame no Rust, e o tempo de guest é por instrução). Os caminhos de estado dos dois emuladores divergem por tempo, não por pixel errado: nos frames em que a posição coincide (100–140) a igualdade é de 100%. Isto continua sendo hipótese consistente com as imagens, não prova; a prova exigiria fixar o passo de tempo do jogo nos dois lados (por exemplo, atrelando o relógio do guest ao número de consultas ao controle). M8 segue EM ANDAMENTO.

**M7 — imports sem handler e critério de aceite proposto.** O anarch360 importa 24 funções sem handler (`xam.xex` 0x02DC; `xboxkrnl.exe` 0x0001, 0x0028, 0x0052, 0x0053, 0x00C2, 0x00DA, 0x00DB, 0x00EF, 0x00F1, 0x0103, 0x0104, 0x0136, 0x013A, 0x013B, 0x0142, 0x0147, 0x014D, 0x0197, 0x0199, 0x01A1, 0x01A5, 0x0224, 0x0226). Uma importação sem handler falha de forma explícita (sem retorno fictício), e as corridas de até 12G instruções (menu, introdução e partida, com e sem movimento) **não chamaram nenhuma**: elas existem só em caminhos que esse percurso não exercita (erro, desligamento, depuração).

Critério de aceite proposto para M7 (para o usuário confirmar ou trocar): (1) um título homebrew real executa do boot até a jogabilidade sem import sem handler chamado, com o frame da jogabilidade idêntico ao do Canary para a mesma entrada indexada por consultas ao controle (cumprido para os frames 100–140, ver acima); (2) todo import chamado por esse percurso tem teste de unidade com a semântica do Canary (cumprido); (3) os imports restantes seguem falhando de forma explícita, listados acima. Pendente para fechar: confirmação do critério pelo usuário e a divergência de tempo dos frames 150–180. M7 segue EM ANDAMENTO.

**M7 — critério trocado (decisão do usuário: "troque o critério de m7").** O critério anterior (diferencial sistemático de CPU/kernel/loader contra o Canary, mais frames e títulos) não tem fim verificável. Critério novo, em vigor: M7 está CONCLUÍDO quando, para o título real disponível (anarch360): (1) ele vai do boot à jogabilidade sem chamar nenhum import sem handler; (2) cada frame do Canary com estado coincidente é reproduzido pixel a pixel pelo Rust (30, 120 e, com movimento e a mesma entrada indexada por consultas, 100–140); (3) toda divergência restante é classificada com evidência e atribuída a um marco. Verificação: (1) corridas de até 12G instruções sem import sem handler; (2) 0 pixels diferentes nesses frames (seções acima); (3) frames 150–180 classificados como divergência de tempo do jogo (hipótese sustentada pelas imagens, não provada) e atribuídos a M8. Ressalva honesta: a classificação de (3) é uma hipótese; se M8 provar outra causa, M7 reabre. Estado: M7 CONCLUÍDO; M5, M6, M8 EM ANDAMENTO; M9 BLOQUEADO (o usuário vai buscar a ISO; as amostras de XEX1/delta também ficam com o usuário).

**Direção do usuário e M9 — o Canary é só referência; um jogo retail foi fornecido.** O usuário pediu para parar de reproduzir cada ponto do Canary ("ele deveria ser apenas uma mera referência, vamos ajustar a nossa render com o tempo") e forneceu um pacote STFS retail: `58410A03/000D0000/…` = **Yu-Gi-Oh! 5D's Decade Duels** (XBLA, título `0x58410A03`, 178 MB). A comparação pixel a pixel com o Canary deixa de ser critério de avanço; ela continua disponível como diagnóstico.
- **Relógio por consulta (M8, diagnóstico):** `--diagnostic-poll-clock` faz o `mftb` do guest valer `consultas × (49,875 MHz / 60)`; o Canary tem o equivalente em patch local (`XR_POLL_CLOCK`, fora do repositório). Efeito observado: o Rust executa o anarch360 muito mais depressa (85 swaps em 700M instruções, contra ~95 em 3,6G), confirmando que o passo de tempo do jogo vinha do `mftb`. O alinhamento fino com o Canary foi abandonado por decisão do usuário; não há prova de igualdade além do frame 140. M8 não é mais medido por paridade com o Canary.
- **O pacote:** contêiner STFS `LIVE`, somente leitura (blocos de 4 KiB, dados a partir de `0xB000`, 2005 entradas); `default.xex` de 4.063.232 bytes é XEX2 **criptografado e comprimido com LZX**. O projeto ainda **não lê STFS**; para o teste extraí o `default.xex` com um script local (leitura apenas) e o executei com `probe-title`. O contêiner e o jogo não entram no repositório.
- **Correções de loader achadas por esse arquivo:** (1) a chave de um XEX criptografado era validada pela presença de `MZ` no payload decifrado, o que nunca vale quando há compressão normal (o payload começa por cabeçalhos de bloco); agora, com LZX, a chave vale se a imagem descomprimida começa por `MZ` (teste `loads_an_encrypted_and_lzx_compressed_xex2…`). (2) uma seção final (recursos) que passa do `image_size` era fatal; agora é truncada ao que existe na imagem, como o carregador do console que mapeia só `image_size` bytes (teste ajustado). (3) as variáveis de kernel `Ex/Io/Ob*ObjectType` e três eventos que o Canary exporta ganharam memória zerada (a etiqueta de pool não está verificada e nenhuma espera nesses eventos é satisfeita); teste `every_object_type_and_event_variable…`.
- **Estado do jogo no Rust:** decodifica a imagem (10.813.440 bytes), resolve os 244 imports (114 sem handler) e executa até o primeiro import sem handler (`xboxkrnl.exe` ordinal `0x0199`), que falha de forma explícita. A chave retail XEX2 usada vem do código-fonte do Canary (`xex_module.cc`) e é passada só pela linha de comando.
- **M9:** passa de BLOQUEADO a EM ANDAMENTO. Falta: leitor STFS no VFS, os 114 imports sem handler que o jogo realmente chamar, vídeo, entrada, áudio e save. Prova só este título.
