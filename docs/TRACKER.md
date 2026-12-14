# TRACKER — Xenia Rust / Etapa 5

> **Fonte única para planejamento, prioridades e aceite** | `rust-rewrite` | Revisado em 2026-12-14.
>
> Detalhamento por subsistema: [CPU.md](CPU.md) · [GPU.md](GPU.md) · [KERNEL.md](KERNEL.md).

## Objetivo fixo

Entregar um core Rust capaz de carregar e executar um homebrew legal real, **sem bypass**, mantendo loop/menu e apresentando o **primeiro frame guest real** com GPU Xenos e Vulkan em **Windows e Linux**. A GPU completa pertence **à Etapa 5**, não à Etapa 6.

**Escopo congelado:** **12 frentes (B01–B12), 8 objetivos, 36 pacotes (P01–P36)**. Novos bugs são subtarefas dos pacotes existentes; não aumentar os denominadores sem revisão de escopo explícita.

## Placar formal de aceitação

| Indicador | Aceitos | Em aberto | Interpretação |
| --- | ---: | ---: | --- |
| Frentes | **1/12** | 11 | B01 aceita; B02–B11 parciais; B12 pendente |
| Pacotes | **2/36** | 34 | Apenas **P01** e **P25** aceitos formalmente |
| Objetivos da Etapa 5 | **0/8** | 8 | Oito objetivos permanecem abertos até prova integrada |
| CI último commit observado `6f4f778a` | **7/7** | 0 | Todos workflows observados verdes; **não** prova boot |

**Estado gráfico observável registrado:** 179 pacotes PM4, RPTR 769, `DRAW_INDX_2` ainda bloqueia; fence 0; **0 frames reais demonstrados**. Commits mais recentes acrescentaram testes de fluxo de controle de shader; não substituir este diagnóstico por inferência sem novo probe real.

## As 12 frentes — não acrescentar mais linhas

| ID | Área | Estado | Critério para aceitar |
| --- | --- | --- | --- |
| B01 | Bootstrap MSR/FPU/VMX | **CONCLUÍDO** | MSR[FP]/MSR[VP] e exceção negativa |
| B02 | Instruções/fluxo PPC | PARCIAL | ISA e atômicas multicore + diferencial |
| B03 | Kernel/XAM | PARCIAL | Exports com ABI/efeitos reais |
| B04 | Memória | PARCIAL | Proteções, aliases, MMIO e coerência |
| B05 | CPU Xenon | PARCIAL | Inteiros, FP/VMX, CR/XER e exceções |
| B06 | Loader XEX | PARCIAL | Variantes, módulos/imports e segurança |
| B07 | VFS/NT I/O | PARCIAL | Arquivos, dispositivos, offsets, async e ABI |
| B08 | Runtime contínuo | PARCIAL | Loop, scheduler, callbacks, shutdown |
| B09 | Exceções/interrupções | PARCIAL | Vetores/retorno, DPC/IPI/IRQL |
| B10 | GPU Xenos | PARCIAL | PM4, VS/PS, recursos, Vulkan, draw/present |
| B11 | APU/HID/XAM | PARCIAL | Áudio, controles, perfis e serviços |
| B12 | Boot real | PENDENTE | Homebrew + loop + frame nos dois SOs |

## Os 8 objetivos obrigatórios

1. Loop principal, quanta, traps, scheduler com seis threads.
2. Exceções arquiteturais e hardware com contexto preciso.
3. Loader de processo/módulos XEX, imports e rollback.
4. APC rundown e limpeza de callbacks e terminações.
5. Fidelidade temporal do kernel, timers, prioridade e IRQL.
6. Diferencial real CPU/kernel/loader contra Canary.
7. Integração end-to-end e boot real de título legal.
8. GPU Xenos completa integrada, Vulkan, draws e frames reais.

## Checklist operacional fixo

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
- [x] **P25** — Bootstrap Vulkan, clear/readback offscreen inicial e build nos dois SOs (**infraestrutura somente**).
- [ ] **P26** — Vulkan: recursos, uploads, buffers/imagens, barriers e sync (B10).
- [ ] **P27** — EDRAM, render targets, resolve, depth/stencil e memória guest (B10).
- [ ] **P28** — Pipeline de rasterização: assembly, viewport, scissor, depth/blend/cull (B10).
- [ ] **P29** — DRAW_INDX / DRAW_INDX_2 com efeitos renderizados (B10).
- [ ] **P30** — RPTR/fences/writeback/eventos/IRQ somente após trabalho real (B10).
- [ ] **P31** — Swapchain, framebuffer, present e primeiro frame guest (B10).
- [ ] **P32** — Vulkan físico em Windows/Linux, device loss, frame e sync (B10).

### D. Integração / evidências
- [ ] **P33** — Diferencial dinâmico CPU/kernel/loader contra Canary (objetivo 6).
- [ ] **P34** — Diferencial GPU contra Canary: estado, pixels, erros e sincronização (B10).
- [ ] **P35** — Título end-to-end: XEX, syscalls, callbacks, dispositivos, GPU, loop e shutdown (objetivo 7).
- [ ] **P36** — Homebrew legal real, sem bypass, menu/loop, frame, SHA, traces e vídeo/imagem em Windows/Linux (B12).

**Total estático: 2/36 pacotes aceitos.** Subtarefas técnicas não alteram o número de pacotes.

## Ordem de execução por dependência (em paralelo onde seguro)

| Ordem | Caminho de trabalho | Pacotes | Marco verificável |
| --- | --- | --- | --- |
| 1 | Desbloquear **primeiro draw GPU**: shaders/fluxo + inputs gráficos | P19, P20, P21, P22, P18, P24, P17 | Draw executável sem fake fence |
| 2 | Tornar draw visível: Vulkan, EDRAM, raster, draw | P26, P27, P28, P29 | Pixels reais em render target |
| 3 | Fechar recursos e apresentação GPU | P23, P30, P31, P32 | Frame e sincronização em hardware nos dois SOs |
| 4 (paralelo) | CPU, exceções, kernel, tempos, runtime | P02–P09 | Loop contínuo com contexto e APIs corretas |
| 5 (paralelo) | Loader, memória, arquivos e serviços | P10–P16 | Título sem bypass e serviços reais |
| 6 | Diferencial e integração do sistema | P03, P33, P34, P35 | Divergências classificadas e regressões |
| 7 | **Gate final** | P36 | Homebrew com menu/loop/primeiro frame em Windows/Linux |

As fases 4 e 5 **não** devem esperar a GPU terminar. P03 aparece como atividade contínua e como gate diferencial, sem duplicar o pacote.

## Critérios para fechar qualquer item

1. Código implementado com teste positivo **e negativo**, erro explícito em caminhos não suportados.
2. `cargo fmt`, testes, Clippy e workflows **concluídos** em Windows e Linux no SHA entregue.
3. Para GPU física, teste Vulkan real em máquina compatível nos **dois SOs**; CI sem GPU não substitui.
4. Quando aplicável, trace diferencial Canary, divergência corrigida/intencional/bloqueadora.
5. Nenhum bypass oculto, fence fictício, RPTR adiantado sem trabalho, nem `instruction_limit` como boot.
6. B12: fixture legal com título/config/hash, main/menu/loop, **primeiro frame real**, evidência reproduzível.

## Formato de atualização obrigatório

Em toda entrega relatar: **SHA**, workflows Windows/Linux e resultados; **IDs Pxx afetados**; pacotes aceitos `N/36`; frentes aceitas `N/12`; objetivos `N/8`; último bloqueio real reproduzido; evidência de alteração ou ausência de alteração; próximos Pxx. Não incrementar o total ao descobrir bugs.

## Documentos de suporte (histórico/técnico)

- [Critérios originais completos](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/ETAPA_5_EXIT_CRITERIA.md), [tracker anterior](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/ETAPA_5_TRACKER_MESTRE.md), [bloqueios e marcos de boot](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/BOOT_GERAL_BLOQUEIOS.md).
- [Canary diferencial](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/CANARY_DIFFERENTIAL.md), [XSDK/TLS](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/HOMEBREW_XSDK_SBRK_BOOT_BLOCKER.md), [plano de rewrite](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/RUST_REWRITE_PLAN.md).
- [Inventário de subsistemas](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/SUBSYSTEM_INVENTORY.md), [auditoria fase 1](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/TECHNICAL_AUDIT_PHASE_1.md), [contrato XEX](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/XEX_LOADER_CONTRACT.md).
- [CPU detalhada](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/CPU_INTERPRETER_COVERAGE.md), [VMX/VMX128](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/vmx-vmx128-coverage.md), [kernel cobertura](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/kernel-rust-coverage.md), [kernel exports](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/kernel-export-inventory.md).

**Precedência:** esta página determina prioridade e aceite; CPU/GPU/KERNEL detalham lacunas; documentos antigos são evidências históricas e podem conter estados intermediários já superados. Nunca usar números históricos como status atual sem probe no SHA da entrega.
