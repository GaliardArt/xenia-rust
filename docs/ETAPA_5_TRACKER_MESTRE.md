# Etapa 5 - acompanhamento mestre de escopo fixo

Atualizado: 2026-12-14. Branch: `rust-rewrite`.

Este documento e o quadro unico de acompanhamento da Etapa 5. **Nao
acrescentar tarefas ao denominador a cada nova entrega.** Subtarefas tecnicas
entram como notas/commits em uma linha preexistente. So alterar o escopo com
justificativa explicita, impacto no denominador e revisao deste contrato.

Fontes normativas:
- `docs/ETAPA_5_EXIT_CRITERIA.md`: oito objetivos obrigatorios.
- `docs/BOOT_GERAL_BLOQUEIOS.md`: doze frentes B01-B12, todas obrigatorias.
- `docs/CANARY_DIFFERENTIAL.md`: divergencias e evidencias comparativas.

## Regras de status

- **CONCLUIDO:** criterio de aceitacao cumprido com teste e evidencias
  reproduziveis em Windows e Linux (e hardware Vulkan quando exigido).
- **PARCIAL:** codigo e testes existem, mas ainda falta contrato funcional ou
  evidencia de aceitacao. Nunca contar parcial como concluido.
- **PENDENTE:** funcao principal ausente ou sem evidencia suficiente.
- CI verde comprova compilacao/testes, nao boot nem frame real.
- Boot so e concluido com homebrew legal inicializado, loop/menu e primeiro
  frame real renderizado e apresentado, sem bypass, nos dois sistemas.
- O RPTR, fences ou eventos nao avancam por sucesso ficticio de backend.

## Placar formal fixo: 12 frentes, 8 objetivos

| Frente | Status | Resultado exigido para fechar |
| --- | --- | --- |
| B01 MSR/FPU/VMX bootstrap | CONCLUIDO | MSR[FP]/MSR[VP] e excecao negativa demonstrados |
| B02 Instrucao/fluxo PPC | PARCIAL | ISA e atomicidade multicore com diferencial Canary |
| B03 Kernel/XAM | PARCIAL | Exports acionados com ABI e efeitos autenticos |
| B04 Memoria | PARCIAL | Protecoes, aliases, MMIO e coerencia integral |
| B05 CPU Xenon | PARCIAL | Semantica inteira/FP/VMX/CR/XER e excecoes completas |
| B06 Loader XEX | PARCIAL | Formatos, imports, relocacoes, modulos e casos reais |
| B07 VFS/NT I/O | PARCIAL | Filesystem, dispositivos, handles, async e ABI |
| B08 Runtime continuo | PARCIAL | Main loop, scheduler, callbacks e shutdown de titulo |
| B09 Excecoes/interrupcoes | PARCIAL | Vetores, return, DPC/IPI/IRQL e diferencial |
| B10 GPU Xenos completa | PARCIAL | PM4, shaders, memoria, Vulkan, draw e present reais |
| B11 APU/HID/XAM | PARCIAL | Audio, entrada, perfis e servicos exigidos |
| B12 Boot demonstrado | PENDENTE | Homebrew real com frame e loop em Windows/Linux |

**Placar de frentes aceitas: 1/12.** Os oito objetivos formais em
`ETAPA_5_EXIT_CRITERIA.md` permanecem abertos ate a demonstracao de
integracao e provas finais; nao calcular porcentagem de boot a partir deles.

## Plano de execucao fixo - 36 pacotes (P01-P36)

Os IDs abaixo ficam fixos. `[x]` indica pacote tecnicamente concluido
dentro de sua abrangencia; nao significa fechar uma frente inteira. O
criterio de aceite de cada linha esta no proprio texto.

### CPU, kernel e runtime

- [x] **P01** Bootstrap MSR/FPU/VMX e prova negativa (B01).
- [ ] **P02** Completar decodificacao e semantica PPC, incluindo ISA 64-bit,
  FP, FPSCR, VMX/VMX128, CR, XER e atomicas multicore (B02/B05).
- [ ] **P03** Validar instrucoes PPC com traces diferenciais e regressao por
  causa/forma/opcode, inclusive TB/TBU (B02/B05).
- [ ] **P04** Completar traps e excecoes arquiteturais, SRR0/SRR1/MSR,
  DAR/DSISR, alignment, decrementer, interrupcoes e retorno (B09).
- [ ] **P05** Completar kernel exports observados e ABI real, dispatcher
  objects, Object Manager, lifecycle e callbacks (B03).
- [ ] **P06** Completar APC rundown, DPC, IPI, IRQL e rotas anormais de
  terminacao; validar FIFO e cleanup guest/host (B03/B09).
- [ ] **P07** Fechar tempo monotônico, timers, priorizacao, boost/decay,
  quantum, preempcao e efeito cross-thread sob carga (B03/B08).
- [ ] **P08** Entregar runtime persistente e seis threads Xenon: loop
  principal, syscalls, exceptions, yield, parada e shutdown (B08).
- [ ] **P09** Integrar runtime ao frontend/aplicacao com controle de ciclo de
  vida de processo e dispositivo, sem depender de probe limitado (B08).

### Loader, memoria e servicos

- [ ] **P10** Loader XEX completo: compressao/encriptacao/patches aplicaveis,
  modulos, relocacoes, protecoes, imports e rollback transacional (B06).
- [ ] **P11** Fidelidade de memoria guest: reserva/commit/decommit/protect,
  aliases, fisica, MMIO e limites/arbitragem (B04).
- [ ] **P12** VFS com montagem segura, normalizacao de caminhos, diretórios,
  dispositivos, handles e per-process cleanup (B07).
- [ ] **P13** NT I/O completo para chamadas encontradas: offsets, seek,
  query information, sobreposicao/async e status/ABI (B07).
- [ ] **P14** HID/controle, entradas e eventos exigidos por homebrew (B11).
- [ ] **P15** APU/audio funcional e sincronizacao com o runtime (B11).
- [ ] **P16** XAM/perfis/conteudo/servicos usados pelo titulo, sem stubs
  falsamente bem-sucedidos (B03/B11).

### GPU Xenos - firmware, memoria e shaders

- [ ] **P17** PM4 completo para titulos-alvo: indiretos, registro, estado,
  espera, eventos, DMA, read/writeback, interrupcoes e ordenacao causal (B10).
- [ ] **P18** Indices, vertex buffers, fetch constants, todas as conversoes
  de formatos/endian/tiling e coerencia de memoria guest/host (B10).
  Evidencia atual: caminho diagnostico float32/guest PM4 parcialmente feito.
- [ ] **P19** Decodificacao e semantica de controle de fluxo Xenos:
  branch, loop, predicacao e terminations (B10).
- [ ] **P20** ALU vetorial/escalar, operandos, constantes, enderecamento
  relativo, clamp, mascaras e exports completos (B10).
  Evidencia atual: nove opcodes vetoriais e export vetorial restrito.
- [ ] **P21** Vertex shader funcional: fetch/ALU/export e saidas corretas
  para a montagem de primitivas (B10).
  Evidencia atual: interpretador CPU de referencia restrito.
- [ ] **P22** Pixel shader funcional com interpolacao, kill, outputs e
  depth/color semantics (B10).
- [ ] **P23** Texture fetch, samplers, recursos, mipmaps e formatos/tiling
  usados pelos titulos-alvo (B10).
- [ ] **P24** Tradutor Xenos -> SPIR-V de VS/PS, validacao SPIR-V, cache
  e invalidacao por shader/estado (B10).

### GPU Xenos - pipeline real e apresentacao

- [x] **P25** Bootstrap de Vulkan, command pool, offscreen clear e readback
  inicial; CI de compilacao para Windows/Linux (infraestrutura, nao draw).
- [ ] **P26** Gerenciamento real de recursos Vulkan: staging/uploads,
  memoria, buffers, imagens, barriers e sincronizacao (B10).
- [ ] **P27** EDRAM, render targets, resolve, depth/stencil, formato e
  coerencia com surfaces guest (B10).
- [ ] **P28** Pipeline de rasterizacao: assembly de primitivas, viewport,
  scissor, depth, blend, cull, render pass/dynamic rendering (B10).
- [ ] **P29** Executar comandos DRAW_INDX/DRAW_INDX_2 com shaders,
  buffers e efeitos renderizados; rejeitar comandos nao suportados (B10).
- [ ] **P30** Fences, RPTR, writeback, eventos e interrupcoes sinalizados
  somente depois do trabalho real, com provas negativas (B10).
- [ ] **P31** Swapchain/framebuffer/present e loop de apresentacao com frame
  extraido e evidencia de imagem, nao apenas clear offscreen (B10).
- [ ] **P32** Testes Vulkan de runtime em dispositivo real **Windows e Linux**,
  inclusive recuperacao de erro/device loss, frame e sincronizacao (B10).

### Provas finais

- [ ] **P33** Diferencial dinamico CPU/kernel/loader contra Canary: fixtures
  reais, traces, divergencias classificadas e regressao (objetivo 6).
- [ ] **P34** Diferencial GPU contra Canary: comandos/estado, pixels,
  sincronizacao, erros e artefatos reproduziveis (B10).
- [ ] **P35** Integracao end-to-end de titulo/servicos: XEX, syscalls,
  callbacks, dispositivos, GPU, game loop e shutdown com testes em
  ambos os sistemas (objetivo 7).
- [ ] **P36** Boot legal real sem bypass: inicializacao completa,
  menu/event loop, primeiro frame real apresentado, manifest SHA/config,
  traces e video/imagem em Windows e Linux (B12).

**Pacotes fechados: 2/36 (P01 e P25).** Este e um indicador conservador:
as inumeras implementacoes parciais foram agrupadas nos itens ainda abertos
por nao satisfazerem seus criterios finais. Nao interpretar 2/36 como
porcentagem de codigo pronto nem estimativa de tempo restante.

## Evidencia verificada e limite do progresso da GPU

Ate os commits de 14/12/2026, o backend Vulkan tem bootstrap nativo,
clear/readback offscreen, frontend inicial de shader, resolucao de indices,
fetch via memoria guest, executor CPU de referencia de VS, ALU vetorial e
exportacoes limitadas. Os testes/CI de Windows e Linux aprovam os commits
correspondentes; os runners GitHub nao oferecem GPU Vulkan utilizavel.
Nenhum draw Xenos rasterizado, frame real apresentado ou fence causal foi
demonstrado. O ultimo bloqueio de execucao do homebrew real documentado e
`PM4_DRAW_INDX_2` em RPTR=769, fence=0.

## Formato obrigatorio para cada proxima entrega

1. Commit final e workflow/SHAs **concluidos** para Linux e Windows; se
   faltarem, declarar explicitamente pendente, sem afirmar sucesso.
2. IDs Pxx efetivamente alterados, com descricao da capacidade e teste.
3. Pacotes formalmente fechados / 36, frentes B aceitas / 12 e
   objetivos formais aceitos / 8; denominadores fixos.
4. Bloqueio efetivo observado no ultimo probe real e se houve mudanca
   comprovada; nunca inferir boot de uma suite sintética.
5. Proximos IDs no caminho critico (sem criar novos itens no checklist).
6. Se surgir requisito genuinamente novo, encaixar em um Pxx; ampliar a
   lista apenas por mudanca formal de escopo explicita e justificada.
