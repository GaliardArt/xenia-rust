# Xenia Rust — pacote único de bloqueios até boot real

Atualizado em 2026-12-14. Branch obrigatória: `rust-rewrite`.
**Esta lista é um contrato de aceitação, não uma declaração de boot concluído.**

## Princípios obrigatórios

1. Windows e Linux são obrigatórios em todas as entregas (build, testes e probe real).
2. Proibido tratar `cargo test` verde ou `probe-title reason=instruction_limit` como boot.
3. Manter código C++ fora da branch Rust. Preservar a branch C++ original no fork.
4. Cada bug deve ter correção arquitetural, teste de regressão e trace reproduzível.
5. Não habilitar patches específicos ao XSDK nem contornar exceções do guest no loader padrão.
6. Rastrear evidência de `main()`, inicialização completa e primeiro evento/frame real antes de marcar boot.
7. **Decisão de escopo da Etapa 5 (14/12/2026): a GPU Xenos COMPLETA está incorporada à Etapa 5.** Não limitar B10 a shims ou boot mínimo. Exigir processador PM4, sincronização, traduções de shader, memória gráfica, pipeline de desenho, apresentação e backend gráfico funcional nos dois hosts. A Etapa 6 não é a fase de implementação principal da GPU; nela cabem melhorias posteriores de desempenho e compatibilidade, sem reduzir a aceitação da Etapa 5.

## Critérios de conclusão item a item

- [x] **B01 — Bootstrap MSR/FPU/VMX:** a thread inicial habilita `MSR[FP]`/`MSR[VP]`; o XEX real ultrapassou o antigo vetor `0x800`. O teste de exceção negativa mantém MSR[FP] explicitamente desabilitado.
- [ ] **B02 — Instruções/fluxo do PowerPC:** foram corrigidas as operações X-form RS/RA; implementadas MD/MDS 64-bit rotates, `lwarx/ldarx/stwcx./stdcx.`, `mfcr/mfocrf/mtcrf`, `sld/srd/srad`. Também foram acrescentados `mfspr/mftb` para TB/TBU e `mulld/mulldo`. O XEX real agora ultrapassa milhões de instruções em um probe limitado, sem a antiga falha de ponteiro no trecho observado. **Pendente:** cobertura sistemática da ISA, sincronização do clock TB com o kernel, reservas atômicas entre núcleos e diferenciais de execução com Canary. A ausência de falha observada não prova fidelidade completa.
- [ ] **B03 — Kernel/XAM:** exports registrados com catálogo completo, mas a maioria não tem shim. Foram acrescentados `NtCreateFile`, `NtReadFile`, `NtWriteFile`, `NtClose`, `XeCryptRandom` experimental, exportações físicas e shims XAM de bootstrap e encerramento não retornável do título. **Pendente:** demais chamadas efetivamente encontradas, validade de ABI, efeitos e ciclo de vida.
- [ ] **B04 — Gerência de memória:** reserve/commit/release e algumas proteções funcionam; `MEM_DECOMMIT` parcial e alocação física CPU-visível foram adicionados, com regressões. Existe MMIO GPU big-endian de 64 KiB por janela compartilhada. **Pendente:** proteção granular arbitrária, coerência de aliases, side effects de registradores GPU, MMIO generalizado e fidelidade NT completa.
- [ ] **B05 — CPU Xenon completa:** exceções, instruções inteiras, FP/FPSCR, VMX/VMX128, CR/XER e ISA completa exigem auditoria sistemática e diferenciais com Canary. Cobertura de dispatch VMX não equivale a semântica correta.
- [ ] **B06 — Loader XEX completo:** unencrypted + BASIC são suportados; **pendente:** criptografia, normal/LZX, patches, outros módulos/variants e validação de imagem comercial.
- [ ] **B07 — VFS/NT I/O completo:** existe VFS em memória com volumes virtuais limitados, rejeição de traversal, e operações create/open/read/write/close conectadas. **Pendente:** montagens seguras, paths, diretórios, dispositivos, `NtQueryInformationFile`, seek/overlapped, bytes de offset na ABI, sincronização e limpeza de handles por processo.
- [ ] **B08 — Runtime contínuo:** o `probe-title` ainda é deliberadamente limitado; **pendente:** ciclo de execução do título com scheduler, traps, callbacks, eventos, parada e integração a frontend.
- [ ] **B09 — Interrupções/exceções:** matriz arquitetural/sintética implementada em parte; **pendente:** handlers e retorno preciso no fluxo de homebrew real, preempção, DPC/IPI/IRQL e semântica de alinhamento verificada com hardware/Canary.
- [ ] **B10 — GPU Xenos COMPLETA (agora obrigatória na Etapa 5):** existem banco MMIO de 64 KiB, ring buffer de 32 KiB, callback/writeback, decoder PM4 e consumo parcial pelo `CP_RB_WPTR`; são executados `ME_INIT`, escritas de registradores, `REG_RMW`, `INVALIDATE_STATE` e carregamento validado de microcódigo por `IM_LOAD_IMMEDIATE`. A execução real chegou a **179 pacotes, RPTR=769**, com shaders vertex (24 dwords) e pixel (9 dwords) carregados nos dois hosts. O primeiro comando bloqueado é **`PM4_DRAW_INDX_2` (`0x36`)**; fence permanece 0. **Pendente para aceitar B10:** completar PM4 e seus efeitos sem ignorar comandos, draws/índices/primtivas, tradução e execução de shaders, memória e coerência de GPU, texturas/samplers, buffers, render targets/EDRAM/depth, estados gráficos, DMA, interrupções, fences e writeback genuínos, swap/present e produção de frames; disponibilizar backend Vulkan funcional em **Windows e Linux**; validar contra Canary com testes de regressão e imagens/frames observáveis. Backends nativos adicionais, como D3D12, podem ser evoluções futuras, não substituem Vulkan multiplataforma.
- [ ] **B11 — APU/HID/XAM:** timezone em formato Xbox (172 bytes), consulta de launch data e TLS/dispatcher básicos avançaram; **pendente:** áudio, controle, input, perfis, serviços de conteúdo/XAM e compatibilidade.
- [ ] **B12 — Boot demonstrado:** executar homebrew aberto e legal com inicialização completa, menu/loop de eventos **e primeiro frame realmente renderizado e apresentado pela GPU Rust**, com prova reproduzível em Windows e Linux, sem bypass. Um primeiro frame sintético ou fence fictício não satisfaz o critério. Em seguida, acrescentar matriz de compatibilidade de títulos de origem legal.

## Evidência de execução e marcos

- Antes da correção de `RS` em instruções X-form: recursão TLS e stack overflow.
- Após correção X-form e MSR: exceção FPU desapareceu; XEX percorreu 1.065 instruções.
- Após MD/MDS rotate, atômicas e CR: `NtCreateFile` tornou-se o primeiro bloqueio em 5.962 instruções.
- Após VFS inicial: chegou a 11.629 instruções, com NTSTATUS correto `STATUS_OBJECT_NAME_NOT_FOUND=0xC0000034`.
- Após deslocamentos `sld/srd/srad`: atingiu `xam.xex!GetTimeZoneInformation` em 16.212 instruções.
- Após XAM timezone: atingiu 19.285 instruções e uma exceção de alinhamento num `std` comum.
- Após ajuste de alinhamento DS-form para corresponder à tradução Canary: atingiu 26.235 instruções e `XamLoaderGetLaunchDataSize` como próxima lacuna.
- Implementados `XamLoaderGetLaunchDataSize`/`XamLoaderGetLaunchData` para título lançado diretamente; o probe passou do bloqueio inicial.
- Após `MmAllocatePhysicalMemoryEx` e `MmGetPhysicalAddress`, o XEX alcançou 30.595 instruções e passou a exigir `VdInitializeEngines`.
- Com identificação e stubs de vídeo, atingiu 30.632 instruções; a leitura MMIO de `CP_PERFMON_CNTL` (`0x7FC807D4`) provocou um Data Storage por ausência do banco de registradores.
- Com MMIO GPU de 64 KiB, o XEX atingiu 46.956 instruções antes de encontrar `mfspr r9,TBU` (`0x7D2D42A6`, SPR 269). A emulação de TB/TBU foi adicionada.
- Com TB/TBU e `mulld`, o XEX chegou historicamente a 85.552 instruções e um Data Storage em `SRR0=0x82310D90`, `DAR=0x0021A7C9`. Essa foi uma falha intermediária, **não** o bloqueio atual. Não mapear o DAR artificialmente nem ignorar exceções.
- Após correções adicionais de PPC e shims `XeCryptRandom` e `XamLoaderTerminateTitle`, o XEX alcança o startup do homebrew e emite mensagens autênticas em `game:\\upstream-homebrew.log`. A terminação do guest pode ocorrer com diferentes contagens de instruções por causa do tempo do host.
- No modo sem bypass, o XSDK registra `gpu: the set-up didn't finish: 0xC00000B5`, `xsdk_splash_show failed: 0xC00000B5`, segunda tentativa de `xsdk_gpu_open` com assertion `!ring` e exit status 134. O aplicativo **não inicializou interface nem apresentou um frame**.
- Antes da execução do processador parcial, o ring corrigido para **32 KiB** tinha `WPTR=876`, `RPTR=0` e fence 0; o guest havia escrito o fluxo de PM4, mas nenhuma instrução GPU havia sido consumida.
- O decoder PM4 e o executor parcial foram validados com o homebrew real. O ring progrediu de RPTR=0 a 33 (`ME_INIT` e registradores), depois 53 (`REG_RMW`), 61 (`INVALIDATE_STATE`) e finalmente **769 (179 pacotes)** após `IM_LOAD_IMMEDIATE`, armazenando 24 dwords do shader de vértice e 9 do shader de pixel. A execução interrompe-se em `0xC0003600` (`PM4_DRAW_INDX_2`) **sem executar o draw nem escrever o fence**. Esse estado foi observado em Windows e Linux.
- Evidência: [homebrew autêntico Windows/Linux #49357481870](https://github.com/GaliardArt/xenia-rust/actions/runs/49357481870), [decodificação PM4 #49358169401](https://github.com/GaliardArt/xenia-rust/actions/runs/49358169401). Validação mais recente da GPU com mesmo bloqueio em Windows e Linux: [homebrew XEX #49360536554](https://github.com/GaliardArt/xenia-rust/actions/runs/49360536554), commit `7f933802`, [Rust CI #49360536426](https://github.com/GaliardArt/xenia-rust/actions/runs/49360536426). Os resultados de novas revisões devem sempre ser verificados pelo SHA, inclusive quando o workflow está verde.

## B10 — GPU completa incluída integralmente na Etapa 5

**Bloqueio real atual:** `PM4_DRAW_INDX_2` (`0x36`), na posição RPTR=769. A fila real contém shader microcode e comandos de desenho; **não há backend rasterizador nem processamento de draw**, e portanto nenhuma conclusão legítima de fence ou frame. Timeout `0xC00000B5` do XSDK continua diagnóstico de GPU incompleta; incrementar o orçamento de CPU ou simular sucesso não satisfaz boot.

### Checklist de aceitação obrigatório de B10 (nenhum item dispensável)

- [ ] Processador PM4 completo para os comandos observáveis nos títulos-alvo; indiretos, espera, desenho, escrita em memória e interrupções com ordenação correta, sem saltar comandos não suportados.
- [ ] Modelo correto de registradores, estado gráfico, coerência de aliases e memória física/virtual acessível pela GPU; DMA, resource cache, texturas, samplers, buffers, tiling/swap/endian, EDRAM, depth/stencil e render targets.
- [ ] Tradução, compilação e execução de shaders Xenos de vértice e pixel (incluindo formatos/constantes/semântica e invalidação/caching); apenas armazenar microcódigo não basta.
- [ ] Pipeline efetivo de rasterização: montagem de primitivas, index/vertex buffers, draw calls, testes de profundidade/stencil, blend, viewport/scissor e saída para surfaces.
- [ ] Fences, writeback de RPTR, eventos, interrupções e apresentação/swap **somente após trabalho correspondente**; regressões negativas para bloqueios sem efeitos fictícios.
- [ ] Backend **Vulkan multiplataforma** integrado ao core em **Windows e Linux**, com upload de recursos, render targets, sincronização e apresentação de frames; backend nativo adicional opcional.
- [ ] Validação de GPU contra Canary, testes unitários e integração end-to-end, primeiro frame real e fluxo contínuo em homebrew aberto nos dois hosts, com artefatos de CI reproduzíveis.

**Ordem recomendada:** executar `DRAW_INDX_2` com recursos/shaders efetivos; implementar `INDIRECT_BUFFER`, `WAIT_REG_MEM`, `EVENT_WRITE_SHD` e operações intermediárias com causalidade rigorosa; construir backend Vulkan e apresentar frames; validar boot e fidelidade antes de fechar B10 e B12.

### Progresso da infraestrutura de renderização em 14/12/2026

- Draws `PM4_DRAW_INDX` e `PM4_DRAW_INDX_2` passaram a ter decodificação tipada (primitiva, `index_count`, `AutoIndex`/DMA, formato 16/32 bits e visibilidade). O primeiro draw real do homebrew é **PointList, um índice, AutoIndex** em RPTR=769.
- A interface `GpuDrawBackend` recebe agora **índices materializados**, além dos shaders e registradores. Leituras DMA aplicam o modo de endianness Xenos e rejeitam buffers insuficientes, acessos físicos inválidos ou fontes não suportadas. Apenas desenhar e completar o trabalho permite avançar o RPTR.
- `EVENT_WRITE_SHD` e `WAIT_REG_MEM` têm execução parcial com verificação de endianness e sem falsear condições ou permitir fences antes de desenhos concluídos. O ring circular agora permite **payloads de pacotes atravessarem a borda**, mas rejeita pacotes parcialmente escritos.
- Foi criada a crate `rust/xenia-vulkan` usando `ash`, com carregamento dinâmico do loader Vulkan, seleção de device/fila gráfica, criação e destruição de command pool e diagnóstico `xenia-rust probe-vulkan`. O `unsafe` de Vulkan FFI fica isolado nesse crate; o restante do core conserva a regra de Rust seguro. **Importante: ainda não existe shader translator, pipeline rasterizador ou frames da GPU guest. O backend retorna `UnsupportedState` em draws e não avança o RPTR.**
- `Rust rewrite checks` e `Rust CI` aprovados em Windows e Linux, com compilação release, testes, Clippy e artefatos: [Rust CI #49370761080](https://github.com/GaliardArt/xenia-rust/actions/runs/49370761080), commit `4795462e`. O diagnóstico host indica que **os dois runners GitHub não possuem loader/dispositivo Vulkan utilizável**; logo o teste em hardware real ainda é pendente e **não** pode ser dado como aprovado.
- A prova do boot permanece bloqueada no draw: **179 pacotes, RPTR=769, fence 0, nenhum frame**. A crate Vulkan é infraestrutura, não o cumprimento do critério B10/B12.

**Próximas entregas obrigatórias:** recursos GPU/EDRAM, tradutor Xenos para SPIR-V, compilação/pipeline Vulkan, shaders de vértice/pixel e rasterização de draws, framebuffer e apresentação, além de teste de execução em máquina com Vulkan real nos dois SOs.

**Ajuste de cronograma:** o trabalho acima pertence à **Etapa 5**, inclusive tradução de shaders e renderização. Etapa 6 deixa de carregar essas entregas como dependências obrigatórias. Não declarar B10 concluído por CI verde, por RPTR avançado ou por microcódigo carregado.

## Critério para fechar o pacote

**Não remover nenhum [ ] por sucesso isolado de CI.** Marcar B02/B05/B09 somente com rastreio de instruções e semântica, B03/B07/B11 conforme cobertura real comprovada, e B08/B10/B12 somente após execução funcional **com GPU renderizando frames reais em ambos os hosts**. `0x300`, `0x600`, `0x700`, `0x800` e erros `UnsupportedInstruction` devem continuar diagnosticáveis, nunca ignorados.

A meta é um boot funcional com API de core integrável, sem confundir a fase de compatibilidade com a fase posterior de renderização/execução completa de jogos comerciais.
