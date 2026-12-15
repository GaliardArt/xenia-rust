# GPU Xenos — estado, problemas e critérios

> Xenia Rust | `rust-rewrite` | Revisão documental: 2026-12-14
> Fonte operacional: [TRACKER.md](TRACKER.md). Cobre B10 e a dependência gráfica de B12.

## Objetivo

Implementar a **GPU Xenos completa dentro da Etapa 5**: processador de comandos PM4, registradores e memória compartilhada, vertex/pixel shaders, tradução Xenos -> SPIR-V, recursos, texturas, EDRAM, rasterização, fences e apresentação por **Vulkan em Windows e Linux**. Um backend inicializado ou clear offscreen não equivale a renderizar o guest.

## Estado confirmado

- **B10 — parcial.** MMIO GPU de 64 KiB, ring de 32 KiB, tratamento parcial PM4, leitura/escrita de registradores, ring circular e carregamento de microcódigo já existem.
- No homebrew real documentado, **179 pacotes, RPTR=769**, microcódigo vertex com 24 dwords e pixel com 9 dwords; primeiro pacote não executado: **PM4_DRAW_INDX_2 (0x36)**. **Fence=0, nenhum frame real.**
- DRAW_INDX/DRAW_INDX_2 têm decodificação tipada, resolução inicial de índices/AutoIndex e interface `GpuDrawBackend`. Trabalho não completado não pode adiantar RPTR ou fence.
- Existem tratamento parcial de EVENT_WRITE_SHD, WAIT_REG_MEM e operações de ordenação; ainda não constituem semântica PM4 integral.
- Shader frontend possui interpretador CPU restrito, ALU/export parciais e avanço recente no controle de fluxo booleano/incondicional, calls/returns e fixtures. As correções no commit `6f4f778a` passaram pelos workflows, **sem prova de rasterização ou frame**.
- Robustez do scheduler de shaders (P19): `RETURN` sem `CALL` correspondente agora retorna erro explícito `UnmatchedReturn` em vez de cair em `EXEC_END`. Regressão adicionada; **P19 permanece parcial**.
- Validação adicional de P19: chamadas aninhadas preservam a ordem LIFO dos retornos; `EXEC_END` com chamadas pendentes retorna `UnmatchedCall` em vez de aceitar terminação incompleta. Duas regressões adicionadas.
- Integração P20/P21: nova regressão de ALU vetorial e escalar no mesmo slot do vertex shader, com máscaras independentes e dois vértices; mede isolamento do estado por vértice e origem dos operandos antes das escritas. Não substitui execução de draw.
- Coerência de fetch guest (P18/P26): `PhysicalGuestReader::read_bytes` captura cada dword alinhado uma única vez, inclusive em offsets desalinhados; valida o intervalo físico antes de ler e mantém o buffer inalterado se houver falha. Testes verificam quantidade de callbacks, ausência de escrita parcial e limites da aperture.
- Fetch endian Xenos (P18/P21): os quatro modos de permutação de bytes dos fetch constants (none, 8-in-16, 8-in-32, 16-in-32) agora são executados no caminho de referência float32; testes unitários verificam os bits exatos nos buffers locais e na memória guest. **Não** implica cobertura de formatos não-float nem draw real.
- Ponte de posições VS→buffer (P21/P26): `vertex_position_stream.rs` codifica os exports de posição do slot Xenos 62 em uma sequência de `float32` little-endian (`R32G32B32A32_SFLOAT`, stride 16 bytes), preserva ordem e duplicatas de índices e falha explicitamente para posição ausente ou não finita. Há teste end-to-end do resultado calculado pelo interpretador de VS até o buffer, ainda **sem upload Vulkan, tradução SPIR-V ou draw**.
- `rust/xenia-vulkan` usa `ash` e já possui bootstrap de dispositivo/fila, command pool, clear e readback offscreen. Runners padrão de CI não comprovam execução em dispositivo Vulkan real.
- A GPU pode ser implementada isoladamente com fixtures, desde que contratos com memória/kernel/CPU e a validação end-to-end sejam preservados.

- P26 (incremental): `VulkanBackend::upload_vertex_positions` agora converte os exports validados do VS em um buffer Vulkan `VERTEX_BUFFER` real com memória `HOST_VISIBLE | HOST_COHERENT`, cópia mapeada, preservação do buffer anterior em falhas de validação e destruição ordenada. A alocação é host-visible direta, não staging/device-local. Testes positivos/negativos e teste nativo condicional; ainda faltam vínculo ao draw, transferência para memória device-local quando exigida, pipeline SPIR-V e rasterização. Nenhum fence/RPTR é alterado.

- **P24/P28/P29 diagnóstico incremental:** pipeline Vulkan 1.0 offscreen host-only com shader SPIR-V restrito (vertex passthrough e pixel branco), render pass, framebuffer, input `R32G32B32A32_SFLOAT`, bind do vertex buffer e `vkCmdDraw(3)`; teste de readback compara pixel central branco e canto preto quando o runner possui Vulkan. **Não** é tradução de microcódigo Xenos, nem implementação guest de `DRAW_INDX_2`; a API PM4 continua falhando explicitamente sem avançar RPTR/fence. Teste estrutural do SPIR-V não substitui `spirv-val` nem validação em GPU física Windows/Linux.

- P24 (subconjunto em progresso): `pixel_spirv.rs` agora traduz **instrução real Xenos ALU ADDv** com export RGBA total do slot 0, duas constantes float absolutas, fluxo `EXEC_END` incondicional e sem predicação, scalar co-issue, relativo, máscara parcial ou modificadores. Emite `OpFAdd` vetorial SPIR-V 1.0 (sem CPU precomputar a soma). `draw_uploaded_triangle_xenos_pixel` pode usar o código gerado no pipeline Vulkan P26/P28 host-only. Casos negativos falham explicitamente. Não traduz vertex shader Xenos, texturas, fluxo geral, estados de pixel guest nem substitui o caminho P29 do PM4. Validação com `spirv-val` e readback nativo em Windows/Linux ainda exigida.

- **P24 vertex real (incremental):** `vertex_spirv.rs` traduz um `ADDv` Xenos com dois operandos de constante absoluta e export completo ao slot 62 (`gl_Position`) para SPIR-V `OpFAdd`. Rejeita predicação, scalar co-issue, swizzles/modificadores não cobertos, fetch/CF fora do recorte, constantes NaN/inf e posição final não finita. `draw_uploaded_triangle_xenos_shaders` aceita os dois módulos Xenos restritos no pipeline offscreen, mas ainda **não** é a rota de PM4 real. `spirv_validation.rs` faz verificação binária e o workflow `rust-rewrite` exige `spirv-val --target-env vulkan1.0` no CI Linux. Sem GPU física runner, não há prova de raster ou frame guest. P24/P26/P28/P29 permanecem parciais.

- **P29 pré-flight guest (sem completar draw):** `guest_draw_preflight.rs` passa `DRAW_INDX_2` tipo triângulo de 3 vértices por `prepare_draw_resources`, `evaluate_vertex_shader_reference`, `encode_vertex_positions`, ambos tradutores restritos Xenos VS/PS e validação estrutural dos módulos. O `GpuDrawBackend::execute_draw_with_guest_memory` usa esse pré-flight, mas **retorna sempre erro** até existir uma transação de renderização Vulkan com submissão, sincronização e efeito no render target; não avança RPTR nem fence. Isso não equivale a integração P29 final. Testes positivos/negativos cobrem comprimento, primitive e shaders incompatíveis.

- **P24/P26/P28/P29 staged guest Vulkan (incremental):** novo `prepare_guest_triangle_staged` aceita caminho CPU-reference Xenos com vertex fetch, ALU em temporarios e export posicao slot 62; traduz PS restrito para SPIR-V, valida-o antes de ler memoria guest, e produz posicoes empacotadas. `draw_staged_guest_triangle_diagnostic` consome exatamente esses dados, faz upload real P26, bind e submissao `vkCmdDraw(3)` offscreen pelo pipeline existente e espera `queue_wait_idle`. Continua **host-only**, sem invocacao a partir do PM4, sem RPTR/fence e sem traducao VS fetch -> SPIR-V. Testes rejeitam prep adulterada antes de upload e exercitam readback condicional Vulkan. Sem dispositivo Vulkan no CI, a execucao nativa nao fica comprovada.

- **P24 GPU ALU fetch/temporarios (incremental):** `vertex_fetch_spirv.rs` traduz apenas o padrao Xenos validado `fetch RGBA32_FLOAT c4 -> r2; ADDv r3=r2+r2; ADDv export62=r3+r3` para duas instrucoes `OpFAdd` no vertex shader Vulkan. Endereco de recurso, endian e bounds ainda sao resolvidos na CPU; a entrada de vertex buffer agora transporta r2 bruto, nao a posicao final. `prepare_guest_gpu_fetch_triangle` combina validacao e referencia diferencial; `draw_guest_fetch_triangle_diagnostic` faz upload, bind, draw e `queue_wait_idle` apenas em render target host. `spirv-val` obrigatorio no CI Linux. `GpuDrawBackend` ainda retorna erro por nao existir render target guest/EDRAM/sincronizacao de PM4. Nao interpretar este passo como draw/frame guest.

- **P29 estado mutavel sincronizado (incremental):** `SynchronizedVulkanDrawBackend` compartilha `VulkanBackend` sob `Mutex`, e expos `draw_guest_triangle_diagnostic` para o caminho guest fetch -> staging -> upload P26 -> shaders SPIR-V P24 -> `vkCmdDraw` host -> `queue_wait_idle` P28 em uma secao critica unica. O `GpuDrawBackend` de PM4 faz preflight, mas continua retornando `UnsupportedState` (nao desenha no render target host e nao avanca RPTR/fence) ate existir EDRAM/render target guest e completion real. Testes verificam erros de preflight e rejeicao de comandos guest. Sem GPU no CI, nao ha prova de pixels.

- **P27/P28/P29 plano de resolve e prova de pixels (incremental):** `guest_color_target.rs` implementa a validacao do descritor de superficie RGBA8 **linear** (pitch, extent, alinhamento, aperture fisica de 512 MiB), verificacao independente de dois pixels de readback e montagem de writes guest big-endian sem executar qualquer mutacao. `EdRamTiled` e rejeitado expressamente: ainda nao ha mapeamento real da EDRAM/tile/resolve Xenos. `SynchronizedVulkanDrawBackend::draw_guest_triangle_with_readback_diagnostic` mantem o mutex durante draw Vulkan, `queue_wait_idle`, readback e staging de writes, e nunca retorna sucesso PM4; testes positivos e negativos cobrem pitch, overflow, layout, prova falsa e readback condicional em GPU. Nao ha pixels guest/frame provados nos runners sem Vulkan.

- **P27 registro RB_SURFACE_INFO/RB_COLOR_INFO + tiling real (recorte limitado):** `edram_tiled.rs` decodifica campos Xenos 0x2000/0x2001, pitch em pixels, base circular de 2048 tiles e formato RGBA8 32bpp; converte samples para offsets de EDRAM de tiles 80x16 (5120 bytes) em 1x MSAA e reconstrói o resolve linear para endereço guest com pitch e big-endian. Falha explicitamente para MSAA 2x/4x, formatos 64bpp/gamma, exponent bias, faixas inválidas e alias de tiles. `SynchronizedVulkanDrawBackend::draw_guest_triangle_edram_diagnostic` usa os registradores, um readback Vulkan validado e roundtrip de tiles antes de expor um plano de writes, **sem aplicar writes guest nem marcar sucesso PM4**. Isto não emula persistência EDRAM ou draw no render-target guest, nem prova efeito guest em Windows/Linux.

- **P27/P29/P30 — EDRAM persistente e writeback atomico limitado (parcial):** `edram_persistence.rs` mantém samples RGBA8 1x de EDRAM entre submits no modelo CPU, com `store_verified` em duas fases e rollback total da persistência em erro de pixels/alias. Decodifica os registradores reais `RB_COPY_CONTROL` (0x2318), `RB_COPY_DEST_BASE` (0x2319), `RB_COPY_DEST_PITCH` (0x231A), `RB_COPY_DEST_INFO` (0x231B) para somente cópia RGBA8 UNORM sem swizzle/MSAA/endian; rejeita estados desconhecidos. `resolve_persistent` cria um plano de writes por pitch e `writeback_guest_resolve` exige um implementador de `AtomicGuestColorMemory` (commit batch all-or-nothing), com testes de rejeição/rollback e valores big-endian. A memória física do core ainda expõe callbacks por palavra sem commit atomico; **não houve ligação da escrita guest ao PM4 nem liberação de RPTR/fence**, e os testes de writeback usam uma memória simulada transacional. Não há execução Vulkan física comprovada.

- **P27/P28/P29 ponte de persistencia diagnostica (parcial):** `SynchronizedVulkanDrawBackend` agora mantem `PersistentEdramRgba8` em Mutex próprio e associa o resolve de readback Vulkan ao estado persistente com verificacao de `RB_COPY_DEST_*` e da superfície solicitada. O caminho de validacao verifica o plano tiled contra o linear antes de atualizar amostras; nao grava guest memory nem confirma PM4. `persist_resolve_and_commit` oferece caminho completo **somente para implementadores de AtomicGuestColorMemory**: copia candidata, validacao de pixels e registradores, resolve, commit batch, e swap de estado após sucesso. Falha de commit deixa memoria e EDRAM originais, demonstrado com fixture atomica. Ainda nao integra a interface per-word real de memoria Xenia nem comprova rasterizacao fisica.

- **P27/P29/P30 — commit atomico em memoria guest mapeada (incremental):** `GuestAddressSpace::write_u32_be_batch_atomic` faz preflight de todos os enderecos, permissao de escrita, backing completo de 4 bytes, alinhamento e duplicidade antes de modificar bytes; sob `&mut` exclusivo escreve bytes big-endian, inclusive em regioes diferentes. Testes positivos e negativos cobrem duas regioes, regioes readonly, decommitted, unmapped, limites, alinhamento, duplicidade e rollback integral. `AtomicGuestColorMemory` agora possui adaptador para `GuestAddressSpace` real do core; `SynchronizedVulkanDrawBackend::draw_guest_edram_to_mapped_memory_diagnostic` integra decoder RB_COPY_*, preflight de shader guest, upload/draw/queue idle/readback Vulkan, EDRAM persistente e commit atomico via copia candidata, **somente para mapeamento virtual explicitamente fornecido ao diagnostico**. Ainda nao existem alias fisico guest validado, transacao PM4 real, render target guest geral nem evidencia de GPU nativa; o trait PM4 mantem erro, RPTR/fence nao avanca.

- **P27/P29/P30 — alias fisico de GPU (incremental):** `xenia-core::physical_memory` oferece `GuestPhysicalMemory` para o aperture 0..0x1fffffff mapeado estritamente para aliases CPU 0xA0000000..0xBfffffff (convenção usada no probe de XEX). Leitura e commit de dwords BE usam o `GuestAddressSpace` real, exigem mapeamento explicito e rejeitam acesso nao alinhado, fora do aperture, readonly ou unmapped antes de alterar o batch. `AtomicGuestColorMemory` foi implementado para o adaptador fisico e `SynchronizedVulkanDrawBackend::draw_guest_edram_to_physical_memory_diagnostic` conecta leitura GPU/EDRAM a este commit atomico *apenas em diagnostico*. Testes comprovam dois mapeamentos, rollback, bytes e validação de range. O caminho de `execute_draw_with_guest_memory` ainda nao recebe contrato de writeback atomico nem garante registradores/render target completos; permanece `Err(UnsupportedState)` e nenhum RPTR/fence/frame é aceito. GPU real continua sem prova.

- **P29/P30 — PM4 em memoria fisica mapeada (incremental):** `GuestGpuState::execute_known_pm4_prefix_with_physical_memory` roteia leitura de ring, indices e writeback de RPTR pelo adaptador real de alias GPU fisico, com emprestimo exclusivo e rollback de validacao de memoria. Testes positivos comprovam NOP e RPTR em memoria real mapeada; negativos comprovam `DRAW_INDX_2` nao comprovado sem RPTR/fence/event posterior, inclusive reexecucao. O backend de draw Vulkan ainda recusa guest draw sem render target/EDRAM e readback fisico verificados, portanto **nao foi liberada conclusao PM4**.

- **P27/P29/P30 — proteger RPTR/fence antes do draw fisico (parcial):** `guest_pm4_target.rs` valida o destino `RB_COPY_*` com o snapshot PM4 atual e recusa resolve cujas linhas visiveis atinjam a faixa fisica do ring, o dword de RPTR ou o dword de fence em RPTR+0x20, incluindo overflow e configuracoes ausentes. A API `draw_guest_edram_to_physical_memory_diagnostic` exige `GuestGpuSnapshot` e valida o destino antes de tocar em shaders, Vulkan e GuestPhysicalMemory. Testes unitarios positivos/negativos abrangem regioes sobrepostas e a entrada protegida da bridge. Isto nao significa que o render target offscreen seja EDRAM guest real; `GpuDrawBackend` continua fail-closed, sem draw guest, RPTR/fence nem frame aceitos.

- **P27/P29/P30 — guarda de geometria do ring (incremental):** o preflight de destino RB_COPY rejeita anel PM4 desalinhado ou com tamanho que nao seja potencia de dois, antes de qualquer acesso Vulkan/guest. Testes negativos exercitam ambos os formatos malformados. Isto endurece apenas o fail-closed; nao conecta o PM4 ao draw, nao comprova framebuffer/EDRAM fisicos e nao altera RPTR/fence.\n\n- **P27/P29/P30 — preflight de backing fisico antes de Vulkan (incremental):** `GuestAddressSpace` agora possui validação read-only de todos os dwords futuros de um batch atômico (permissão, backing, duplicatas, alinhamento). `GuestPhysicalMemory` aplica o alias físico e a bridge de EDRAM/RB_COPY valida cada pixel visível da superfície antes de upload e submissão Vulkan. O commit final permanece revalidado atomica e exclusivamente; o caminho PM4 permanece fail-closed. Testes positivos/negativos cobrem duas linhas mapeadas, regiões ausentes e duplicatas. Não constitui render target guest completo nem prova de rasterização em hardware.\n\n## Problemas e entregas

| Pacote | Escopo faltante | Condição de aceite |
| --- | --- | --- |
| P17 | PM4: indiretos, espera, DMA, eventos, escrita em memória, interrupções e ordering | Consumir fluxo real sem descartar comando não suportado ou produzir side effect fictício |
| P18 | Índices, buffers de vértice, fetch constants, endian, tiling, conversões | Dados guest produzindo entradas corretas e coerência CPU/GPU |
| P19 | Branch, predicação, loop, call/return e terminação dos shaders | Casos positivos, negativos e de limites, com diferencial |
| P20 | ALU escalar/vetorial, operandos, máscaras, clamps, constantes e exports | Vetores de conformidade por opcode |
| P21 | Vertex shader efetivo | VS produz saídas corretas para montagem de primitivas |
| P22 | Pixel shader efetivo | PS, interpolação, kill, cores e profundidade corretas |
| P23 | Texture fetch, sampler, mipmap, formatos, tiling | Recursos e amostragem comparados com referência |
| P24 | Tradução de VS/PS Xenos para SPIR-V, validação, cache | SPIR-V válido e resultados coerentes; invalidação correta |
| P25 | Bootstrap Vulkan, offscreen clear/readback | **Concluído como infraestrutura; não é draw** |
| P26 | Buffers/imagens Vulkan, upload, barriers, staging | Recursos reais e sincronização correta |
| P27 | EDRAM, render target, resolve, depth/stencil | Dados de surface guest preservados |
| P28 | Pipeline rasterizador, viewport, scissor, blend, cull | Rasterização observável e estados aplicados |
| P29 | DRAW_INDX/DRAW_INDX_2 real | Execução de draw com shaders, buffers e pixels produzidos |
| P30 | Fences, RPTR, eventos, interrupções | Sinalizados **somente** depois de trabalho real; casos negativos |
| P31 | Swapchain/framebuffer/present | Primeiro frame guest efetivamente apresentado |
| P32 | Runtime Vulkan com GPU física em Windows e Linux | Execução e captura de frame, erros/device loss testados |

## Caminho crítico recomendado

1. **P19/P20/P21/P22**: concluir semântica de shaders usada pelo primeiro draw; evoluir **P24** em paralelo.
2. **P17/P18/P26**: materializar estados, índices, memória e buffers necessários ao draw.
3. **P27/P28/P29**: renderizar a primitiva real em Vulkan com efeito observável.
4. **P30/P31**: concluir fence causal, sincronização e apresentação.
5. **P23/P32/P34/P35/P36**: cobertura de texturas, teste de hardware em ambos os SOs, diferencial e boot.

Essa é uma ordem por dependências, não permissão para dispensar os demais pacotes.

## Contratos com outros subsistemas

- **CPU/memória:** big-endian, MMIO, DMA, endereçamento físico/virtual, invalidation, aliases e coerência.
- **Kernel/runtime:** interrupções, timers, espera do guest, callbacks, término e ordenação de conclusão.
- **Frontend:** superfície de apresentação e ciclo de vida do dispositivo; nunca considerar clear offscreen um frame guest.

## Bloqueio observado e evidência mínima

O último bloqueio real explicitamente documentado continua `PM4_DRAW_INDX_2` em RPTR 769. Para mudar seu status, exigir trace novo do homebrew **sem bypass**, com SHA, comando, estado do ring, resultado do draw, fence e imagem. Um workflow verde prova testes, não funcionamento gráfico.

## Fontes detalhadas

- [Diagnóstico dos 12 bloqueios](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/BOOT_GERAL_BLOQUEIOS.md).
- [Critérios completos da Etapa 5](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/ETAPA_5_EXIT_CRITERIA.md).
- [Diferencial Canary](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/CANARY_DIFFERENTIAL.md).
- [Auditoria técnica inicial](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/TECHNICAL_AUDIT_PHASE_1.md).
