# GPU Xenos — estado, problemas e critérios

> **Política vigente (M0, 2026-12-15):** somente Linux. Os critérios de aceite atuais estão em [TRACKER.md](TRACKER.md) e [CONTRATO_EXECUCAO.md](CONTRATO_EXECUCAO.md). Referências anteriores a Windows e gates incrementais abaixo documentam o histórico técnico, **não** definem tarefas do ciclo atual. O primeiro objetivo gráfico posterior ao M0 é reproduzir fielmente a semântica do comando real em RPTR=769, sem expansão de escopo.


> Xenia Rust | `rust-rewrite` | Revisão documental: 2026-12-14
> Fonte operacional: [TRACKER.md](TRACKER.md). Cobre B10 e a dependência gráfica de B12.

## Objetivo

Implementar a **GPU Xenos completa dentro da Etapa 5**: processador de comandos PM4, registradores e memória compartilhada, vertex/pixel shaders, tradução Xenos -> SPIR-V, recursos, texturas, EDRAM, rasterização, fences e apresentação por **Vulkan em Linux**. Um backend inicializado ou clear offscreen não equivale a renderizar o guest.

## Atualização M3 — primeiro scanout guest apresentado (2026-12-17)

O caminho de apresentação agora alcança frames produzidos pelo XEX original, sem depender de um marcador PM4 `XE_SWAP`:

- O perfil XSDK usa o relógio monotônico do kernel para modelar o contador VBlank em 60 Hz. O guest observa linhas acima de 720 e emite escritas de flip no CRTC.
- `ProcessTable::write_guest_bytes` detecta `CRTC_FLIP_CONTROL.bit0` e encaminha a superfície configurada pelo guest ao backend Vulkan.
- O caminho CRTC lê a memória física guest, decodifica a superfície Xenos 2D-tiled BGRA8 (formato 6, swizzle `0x60A`), converte para RGBA8 e apresenta via Xlib/Vulkan.
- XEX XSDK original: 5 frames aceitos, 0 falhas, 4 frames não pretos e hashes distintos entre frames; superfícies observadas em `0x00420000` e `0x007C0000`, pitch 1280 e extensão 1280×720. O log guest identifica o exemplo como um triângulo com cores animadas.
- Fixture `RECTANGLE_LIST`: caminho separado `XE_SWAP` aceitou o frame; readback confirmou os canais RGB esperados e o ring PM4 foi drenado.
- CI Linux: `cargo fmt`, Clippy, testes do workspace, validação SPIR-V e smoke test Vulkan/Xlib passaram. A janela do CI usa Xvfb; o teste local no Fedora/XWayland ainda precisa ser executado.

**Limites que permanecem:** isso comprova scanout e apresentação de frames no probe diagnóstico, não boot completo de firmware/XAM nem rasterização PM4 geral. O diagnóstico ainda registra draws *surface-less*; vínculo geral de render target/EDRAM, shaders Xenos completos, fences e loop persistente continuam em aberto.

Para abrir o probe no desktop Linux com um XEX local:

```bash
cargo run --release -p xenia-rust -- probe-title /caminho/triangle.xex \
  --diagnostic-instruction-limit 50000000 \
  --diagnostic-gpu-vulkan \
  --diagnostic-gpu-present
```

O presenter abre uma janela Xlib de 640×480, recebe o scanout guest de 1280×720 durante a execução e mantém a última imagem por 5 segundos após o limite diagnóstico.

## M3 — escopo fixo de encerramento

O M3 está dividido em dois objetivos sequenciais e congelados. A checklist normativa e os critérios completos estão em [TRACKER.md — Decomposição fixa do M3](TRACKER.md).

- **M3.5 — trace autêntico:** XEX upstream com SHA verificado, draw PM4 elegível capturado com RT válido, estado guest completo (draw, recursos, VS/PS, constantes e raster) e snapshot reproduzível. Scanout/flip/frames do XEX original são evidência de caminho de display, mas não substituem um draw PM4 rasterizado com RT válido.
- **M3.6 — execução fiel:** consumir esse snapshot na rota PM4 → Vulkan físico, executar shaders/geometry guest, preservar EDRAM, resolver e ler pixels, fazer writeback físico atômico, manter causalidade de RPTR e comparar com CPU/Canary.
- A fixture RECTANGLE_LIST continua útil como regressão e já prova um subset, mas não pode substituir a proveniência do XEX autêntico nem satisfazer os aceites finais.
- Não ampliar o objetivo para texturas genéricas, todos os formatos/MSAA, boot de firmware/XAM, jogos comerciais ou refatorações não bloqueadoras. Cobertura adicional só entra se o trace autenticado provar que é dependência direta dos dois objetivos.

## M3.5.1 — proveniência imutável do XEX upstream (2026-12-17)

A identidade do executável usado como alvo autêntico está agora fixada:
- Repositório: [xenosworks/xsdk](https://github.com/xenosworks/xsdk), commit `9e6de98f6b5d737bce0fecd2864edae94bdd2637`.
- Fonte do sample: `samples/triangle`; saída: `build/samples/triangle/triangle.xex`.
- XEX2, 413696 bytes; SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`.
- Receita Linux comprovada no workflow histórico: construir toolchain PPC via `bash tools/toolchain/build.sh` (JOBS=4), então `make -j4 TOOLCHAIN="$XSDK_TOOLCHAIN/bin/powerpc-xsdk-elf-"` e `make samples TOOLCHAIN="$XSDK_TOOLCHAIN/bin/powerpc-xsdk-elf-"`; validar cabeçalho XEX2, tamanho e SHA-256.
- Runner de proveniência: GitHub Actions `ubuntu-latest`, dependências APT, toolchain Rust 1.100.1. O artifact de proveniência é ID `16947547214`, run `49680294324`; o job compilou toolchain e XEX com sucesso, embora a etapa de probe tenha falhado no gate de draw. Isso é proveniência/build bem-sucedido, não execução gráfica aprovada.
- Comandos de execução registrados: `xenia-rust inspect-xex "$XEX"` e `xenia-rust probe-title "$XEX" --diagnostic-instruction-limit 10000000`. O workflow CRTC também executou com limite 50000000 e flags Vulkan/present sob Xvfb/lavapipe.
- O XEX original foi reusado por workflows posteriores após validação SHA-256. A fixture RECTANGLE_LIST tem hash distinto e permanece excluída deste aceite.

**Conclusão restrita:** proveniência e receita reproduzível de Linux estão estabelecidas (M3.5.1). O scanout CRTC já observado no mesmo XEX é somente caminho de display; não prova draw PM4 com RT válido. M3.5.2–M3.5.6 permanecem abertos.

## Estado confirmado
- **B10 — parcial.** MMIO GPU de 64 KiB, ring de 32 KiB, tratamento parcial PM4, leitura/escrita de registradores, ring circular e carregamento de microcódigo já existem.
- Baseline histórico anterior ao scanout CRTC (2026-12-16): no homebrew real documentado havia **179 pacotes, RPTR=769**, microcódigo vertex com 24 dwords e pixel com 9 dwords; primeiro pacote não executado: **PM4_DRAW_INDX_2 (0x36)**. Naquele ponto, **Fence=0 e nenhum frame real**.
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

- **P27/P29/P30 — guarda de geometria do ring (incremental):** o preflight de destino RB_COPY rejeita anel PM4 desalinhado ou com tamanho que nao seja potencia de dois, antes de qualquer acesso Vulkan/guest. Testes negativos exercitam ambos os formatos malformados. Isto endurece apenas o fail-closed; nao conecta o PM4 ao draw, nao comprova framebuffer/EDRAM fisicos e nao altera RPTR/fence.\n\n- **P27/P29/P30 — preflight de backing fisico antes de Vulkan (incremental):** `GuestAddressSpace` agora possui validação read-only de todos os dwords futuros de um batch atômico (permissão, backing, duplicatas, alinhamento). `GuestPhysicalMemory` aplica o alias físico e a bridge de EDRAM/RB_COPY valida cada pixel visível da superfície antes de upload e submissão Vulkan. O commit final permanece revalidado atomica e exclusivamente; o caminho PM4 permanece fail-closed. Testes positivos/negativos cobrem duas linhas mapeadas, regiões ausentes e duplicatas. Não constitui render target guest completo nem prova de rasterização em hardware.\n\n- **P29/P30 — gate causal de RPTR fisico (incremental):** `execute_known_pm4_prefix_with_physical_memory` agora exige que o dword de writeback RPTR esteja fisicamente mapeado e gravavel antes de interpretar qualquer pacote; sem isso, falha com `InvalidPhysicalAddress`, sem chamar o backend de draw, sem side effects e sem adiantar a contagem de pacotes. Um teste negativo cobre destino ausente e readonly e o positivo prova liberacao apenas apos tornar o backing gravavel. A validação preflight não substitui conclusao transacional de render target guest, e PM4 DRAW_INDX_2 continua sem prova de GPU/EDRAM real.\n\n- **P27/P29/P30 — contrato PM4 de memoria fisica exclusiva (incremental):** o executor de ring fisico agora passa `&mut GuestPhysicalMemory` e `GuestGpuSnapshot` diretamente ao `GpuDrawBackend::execute_draw_with_physical_memory`, sem adaptar o backend pelo callback por palavra. Implementacoes sem suporte falham fechadas por padrao. A bridge Vulkan verifica `RB_COLOR`, `RB_COPY`, protecao ring/RPTR/fence e backing de todos os pixels do destino, depois avalia os recursos de shader em memoria fisica mapeada. Continua retornando `UnsupportedState` **sem submissao ou writeback no PM4**, pois a imagem offscreen host ainda nao representa render target guest com estados garantidos. Regressao do core comprova despacho exclusivo, snapshot, bytes reais e ausencia de avancos em erro.\n\n- **P27/P28/P29 — preflight de tiles EDRAM antes de submissao (incremental):** `validate_edram_target_extent` recusa largura acima do pitch, extent vazio, estados MSAA nao suportados e colisao entre tiles visiveis no enderecamento circular de 2048 tiles. Verificacao conservadora percorre no maximo 2048 tiles, antes de alocar buffers de pixels ou acionar Vulkan. O novo contrato `execute_draw_with_physical_memory` e os caminhos diagnosticos de render/readback adotam esse preflight. Testes positivos cobrem wrap circular sem alias e negativos cobrem overflow de capacidade e colisao por pitch nao coprimo. **Nao** comprova desenho em EDRAM fisica, nao faz writeback PM4 e nao autoriza RPTR/fence.\n\n- **Validação de CI multiplataforma:** o gate de geometria EDRAM do commit `d7d8af6e` passou em testes Linux, mas Rust CI no Windows detectou falha intermitente de agendamento do teste de clock do kernel (sem relação com rasterização). O teste foi ajustado para aguardar crescimento real dentro de prazo limitado, sem simular ticks. Exige nova matriz 7/7 no SHA de correção; isso não demonstra pixels guest.\n\n- **P27 — snapshot de EDRAM persistente (incremental):** `PersistentEdramRgba8::read_visible_rgba8` reconstrói bytes RGBA8 do render target tiled previamente verificado, recusando pixels ausentes e aliases e preservando a generation. Preparacao para restaurar o attachment Vulkan entre draws; por si so nao executa nem conclui PM4.\n\n- **P27/P28 — upload de imagem restaurada à GPU (incremental):** `VulkanBackend::upload_offscreen_rgba8` recebe bytes do snapshot EDRAM persistente, cria staging buffer host-coherent, copia com `vkCmdCopyBufferToImage`, transita layout para color attachment e espera queue completion antes do readback. Teste positivo de roundtrip com pixels distintos e segundo upload; negativo para tamanho incorreto. Ainda nao conecta o pipeline PM4 ao attachment nem comprova fidelidade Xenos.\n\n- **P27/P28 — continuidade real do attachment Vulkan (incremental):** `draw_guest_edram_continuation_to_physical_memory_diagnostic` restaura pixels do EDRAM persistente para o attachment GPU com `upload_offscreen_rgba8`, executa segundo draw com `vk::AttachmentLoadOp::LOAD`, readback sincronizado e escreve resolve em guest physical memory por batch atomico. Falha fechada quando faltam samples no EDRAM; usa prova de pixels independente fornecida pelo teste/diagnostico. **Ainda nao** valida estado grafico generalizado de Xenos e nao vincula a conclusao PM4; nao autoriza RPTR/fence.\n\n- **P27/P28 — provas positivas/negativas adicionais:** teste Vulkan restaura os quatro pixels distintos de EDRAM persistente para attachment real e compara readback, recusando samples ausentes sem modificar imagem; outro teste rasteriza triangulo branco com load op `LOAD` e comprova que pixel de fundo previamente uploaded permanece intacto. Não equivale a GPU de titulo/PM4 concluída.\n\n- **P27/P28 — regressao integrada 2 draws:** teste novo (quando Vulkan disponivel) executa primeiro draw via shader fetch guest, grava RGBA8 em `GuestPhysicalMemory` e EDRAM persistente, depois executa draw totalmente clipped com `LOAD`, comprova que o centro branco do primeiro draw sobrevive e que generation avanca apenas em commits validados. Teste negativo exige recusa de continuacao sem samples existentes. A memoria de fetch e lida de snapshot fisico separado por exclusividade de mutacao do resolve. Este e um diagnostico deliberado, nao um DRAW_INDX_2 retirado do ring.\n\n- **P27/P29/P30 — preflight de coerência física inter-draw (incremental):** na continuação com `LOAD`, cada pixel visível da superfície física precisa coincidir com o snapshot da EDRAM persistente antes de qualquer upload ou draw Vulkan. A bridge serializa validação, submissão, readback e commit EDRAM/físico sob um mutex de transação. Um teste altera deliberadamente um word guest após o primeiro resolve: a continuação é rejeitada com `StalePhysicalResolve`, mantendo o word e a geração EDRAM; após restaurar o valor, o segundo draw pode avançar. O bloqueio PM4 continua intacto, sem concessão de RPTR/fence.\n\n- **P28/P29 — guarda explicita de estado raster no PM4 (incremental):** `validate_no_unhandled_raster_state` exige o banco de registradores 0x2000..0x23ff completo e rejeita qualquer valor nao-zero que o pipeline fixo Vulkan nao traduza; somente os seis registradores `RB_SURFACE_INFO`, `RB_COLOR_INFO` e `RB_COPY_*` ja decodificados recebem excecao. A bridge chama o guard antes do preflight fisico de EDRAM e vertex fetch. Testes positivos/negativos cobrem valores RB permitidos, estados desconhecidos e banco truncado. **Valores zerados nao constituem prova de equivalencia Xenos/Vulkan**; o metodo PM4 continua fail-closed e RPTR/fence imoveis.\n\n- **P28/P29 — RB_COLOR_MASK para write mask Vulkan (incremental):** novo decode de `RB_COLOR_MASK` (0x2104) aceita os 4 bits do RT0 (R/G/B/A), rejeita canais dos targets RT1–RT3 nao implementados e integra a validacao no preflight PM4. `draw_uploaded_triangle_color_mask_diagnostic` aplica a mascara via `vk::PipelineColorBlendAttachmentState::color_write_mask`, renderiza em `LOAD` e compara canais preservados no readback Vulkan; teste negativo rejeita bits externos antes de desenhar. O caminho PM4 ainda **nao** invoca esse draw como conclusao causal, e RPTR/fence seguem bloqueados.\n\n- **P28/P29 — aplicar RB_COLOR_MASK ao draw guest-fetched de continuacao (incremental):** o caminho diagnostico fisico com EDRAM persistente passa a validar a bank raster e traduzir a mascara RT0 (4 canais) para `vk::PipelineColorBlendAttachmentState::color_write_mask` **antes de restaurar** a imagem para Vulkan. Com LOAD, a mascara controla os writes do shader guest; mascara zero nao altera pixels. O caminho sem preservacao conserva seu contrato diagnostico previo. Nao e prova geral de viewport, culling, depth, blend, nem permite sucesso PM4.\n\n- **P27/P28/P29 — coerência RT0 no PRIMEIRO draw físico (incremental):** a máscara `RB_COLOR_MASK` já aplicada na continuação agora também é validada e traduzida no primeiro draw diagnóstico com `CLEAR`. O preflight da operação física valida o banco raster antes de submeter Vulkan. Um teste negativo com máscara zero e pixel central branco esperado não pode criar EDRAM persistente nem writeback; o mesmo teste libera RGBA, prova o primeiro commit e depois verifica continuação `LOAD` com todos os canais desabilitados. Continua sendo via diagnóstico com prova externa de pixels, sem aceite de `DRAW_INDX_2` ou progresso RPTR/fence.\n\n- **P28 — decodificacao conservadora scissor/culling Xenos (incremental):** usando `register_table.inc` e `registers.h` de `canary_experimental`, novo `decode_supported_raster_subset` identifica `PA_SC_WINDOW_SCISSOR_TL/BR` (14-bit) e os bits 0..2 de `PA_SU_SC_MODE_CNTL` (front/back/face), rejeitando dimensoes fora da superficie, bits reservados, VTE nao suportado e qualquer depth/blend nao traduzido. O preflight PM4 e fisico usa o decoder. **Enquanto o pipeline Vulkan nao consumir scissor/culling configurados, a transacao fisica rejeita qualquer modo diferente do host atual**; portanto nenhum estado guest e executado incorretamente. Testes positivos/negativos cobrem as codificacoes. Sem aceite de DRAW_INDX_2 nem RPTR/fence.\n\n- **P28 — scissor e face culling GPU integrados (incremental):** o decoder conservador de `PA_SC_WINDOW_SCISSOR_TL/BR` e `PA_SU_SC_MODE_CNTL` agora alimenta o pipeline de rasterizacao Vulkan no caminho guest-fetched fisico (com writes `RB_COLOR_MASK`), usando `vk::Rect2D`, `CullModeFlags` e `FrontFace` em vez de ignorar estados guest. Regressao Vulkan positiva/negativa verifica pixel central excluido por scissor, invariancia sob `FRONT_AND_BACK` e draw efetivo quando cull NONE. Depth, blend e viewport VTE avancado permanecem rejeitados; o contrato PM4 ainda recusa `DRAW_INDX_2` e nao move RPTR/fence.\n\n- **P28/P29 — viewport XY limitado (incremental):** o decoder `PA_CL_VTE_CNTL` aceita apenas o estado sem transformacao ou habilitacao explicita dos quatro campos XY (0x0f) com escalas/offsets float finitos e viewport inteiro estritamente dentro do attachment. Rejeita Z transform, formatos, NaN/Inf, escalas negativas, bounds e campos flutuantes fracionarios ainda nao comprovados. O pipeline Vulkan consome `SupportedRasterSubset.viewport_*` em `vk::Viewport` em conjunto com scissor/cull ja traduzidos; teste positivo de viewport deslocado exige preservacao do centro fora da nova regiao. **PM4 continua sem concluir DRAW_INDX_2** ate a transacao causal de proof/readback/writeback, sem RPTR/fence.\n\n

- **P27/P29/P30 — 2026-12-15 (incremental):** preflight PM4 agora serializa com commit diagnóstico e confere todos os pixels físicos com a geração existente de EDRAM antes do vertex fetch. Leituras faltantes, bytes truncados ou divergentes são recusados; o mesmo verificador protege a continuação diagnóstica. Há teste positivo/negativo, com fixture de truncamento corrigida para manter o primeiro pixel válido e isolar a falha no segundo. Não há prova independente de pixels PM4, portanto DRAW_INDX_2 continua em UnsupportedState, sem RPTR/fence.



- **P27/P29/P30 — 2026-12-15 (pré-flight ring/writeback):** a validação `validate_guest_pm4_copy_target` exige geometria de ring consistente com `size_log2`, alinhamento ao comprimento e faixa física válida; recusa configurações do writeback fora de 1..=19 e interseção entre ring e armazenamento de RPTR/fence, além da proteção existente contra colisão com o resolve de cor. Correção de rustfmt adicionada após falha no primeiro CI; testes positivos/negativos cobrem size_log2 inconsistente, base desalinhada, sobreposição direta e via fence e log2 de writeback inválido. Não valida draw real nem autoriza RPTR/fence; o PM4 permanece fail-closed.



- **P27/P29/P30 — 2026-12-15 (guest fetch vs. resolve físico):** o pré-flight de `execute_draw_with_physical_memory` agora recusa qualquer leitura de dword de vertex fetch que atinja um dword visível do destino `RB_COPY`, distinguindo padding entre linhas de pixels efetivos. Detecta o alias pela própria leitura no caminho guest e falha com `ResourceUnavailable` antes de submissão Vulkan, alteração de EDRAM ou writeback físico. Teste positivo/negativo da geometria com pitch. O gate evita uma dependência circular que impediria replay determinístico do comando bloqueado, mas **não constitui prova causal de `DRAW_INDX_2`; o comando continua fail-closed e RPTR/fence não avançam**.



- **P29/P30 — 2026-12-15 (contrato de retire atômico PM4):** introduzido `GpuDrawBackend::execute_draw_with_physical_memory_and_rptr` fail-closed. Para PM4 físico com RPTR registrado, o executor chama exclusivamente esse contrato e fornece o próximo RPTR; `Ok(())` só é admissível se Vulkan, readback, EDRAM e os pixels físicos **e o RPTR** tiverem sido concluídos e gravados na mesma transação atômica guest. O executor não reescreve o RPTR depois de um `Ok` desse caminho. Backend legado que retorna `Ok` do método físico anterior é recusado; testes garantem RPTR imóvel. O mock de rejeição física foi adaptado ao novo contrato e a formatação foi corrigida. O mock de teste de sucesso publica RPTR por batch atômico. **A bridge Vulkan ainda não implementa esse contrato nem pode aceitar DRAW_INDX_2.**



- **P27/P29/P30 — 2026-12-15 (commit conjunto de pixels e RPTR):** `PersistentEdramRgba8::persist_resolve_and_commit_with_rptr` prepara um candidato de EDRAM e grava **todas as palavras de cor e o próximo RPTR no mesmo batch atômico**; instala a nova geração somente após confirmação do backend de memória. A validação rejeita RPTR desalinhado, fora do aperture e sobreposto a pixels. Ajustes rustfmt incluídos após a primeira rodada de CI. Testes positivos/negativos cobrem falha de batch, validação de prova, alias e rollback de EDRAM/RPTR. O `SynchronizedVulkanDrawBackend` agora implementa explicitamente `execute_draw_with_physical_memory_and_rptr` com pré-flight de RPTR e guards guest, mas **ainda retorna `UnsupportedState` por faltar prova interna da rasterização Vulkan e do RT guest**. Os samples externos permanecem confinados ao método diagnóstico e jamais legitimam RPTR/fence. 



- **P24/P27/P29 — 2026-12-15 (oráculo de pixels guest independente do readback):** `reference_pixel_add_export_rgba8` calcula na CPU a cor de saída de um pixel shader Xenos de ADDv restrito usando somente microcódigo e constantes guest; aceita apenas canais exatamente 0/1 (UNORM8 = 0/255), retornando `None` para valores fracionários, NaN, modos ou código não suportados. A preparação do triângulo carrega essa referência separadamente do SPIR-V. Uma verificação independente dos bytes de foreground/background após readback recebeu testes, passou pela revisão Clippy de índices de teste e permaneceu explicitamente reservada à seleção interna de amostras até haver vínculo guest positivos/negativos de corrupção, tamanho e duplicação; **não foi conectada à aposentadoria PM4** porque ainda faltam coordenadas de amostra derivadas e RT Vulkan guest associado causalmente. Não foram construídas amostras a partir do próprio readback nem liberados DRAW_INDX_2, RPTR ou fences.



- **P24/P27/P29 — 2026-12-15 (prova interna de raster por cobertura):** adicionado `pm4_raster_proof::verify_guest_first_triangle_readback`, que calcula a cobertura do triângulo com as posições de VS calculadas na CPU a partir do guest e a cor derivada de constantes do PS guest. Exige triângulo 3v canônico sem clipping/perspectiva, framebuffer e viewport completos, sem culling, RT0 máscara RGBA total e cor 0/255 exatamente representável. Compara **todos os pixels longe das arestas**, identifica foreground e background independentemente e recusa readback divergente, truncado ou estados não representáveis. Rustfmt dos testes de cobertura corrigido após falha inicial de CI. A transação diagnóstica de primeiro draw usa a verificação antes da persistência de EDRAM/writeback, sem depender dos samples externos para calcular os valores esperados. **A imagem ainda não tem vínculo autoritativo ao RT guest PM4 e o método transacional permanece bloqueado; sem aceite de DRAW_INDX_2, RPTR/fence ou primeiro frame.**



- **P27/P29/P30 — vínculo obrigatório do render target guest (2026-12-15):** o novo caminho `execute_draw_with_physical_memory_and_rptr` passou a exigir uma identidade de RT guest composta por EDRAM/RT0 e destino físico, com origem de estado inicial autenticada por operação PM4 guest. Se não existir inicialização comprovada, **falha antes de criar a imagem ou submeter Vulkan**; o render target diagnóstico não pode preencher esse requisito. Com vínculo válido, o código prepara vertex fetch físico, inicializa attachment a partir dos pixels persistentes (não de um CLEAR inventado), submete o subconjunto VS/PS Vulkan, sincroniza, valida readback com a prova raster interna e chama `persist_resolve_and_commit_with_rptr` num único batch. Estados fora do subconjunto e targets sem proveniência permanecem bloqueados. Ainda **não existe comando de inicialização EDRAM por PM4 implementado** para gerar esse vínculo em produção, então nenhum DRAW_INDX_2 guest real deve ser aceito. 



- **P27/P29/P30 — prova E2E com inicialização guest sintética apenas em teste (2026-12-15):** a regressão Vulkan, formatada após feedback inicial do CI, para `execute_draw_with_physical_memory_and_rptr` fornece, somente sob `#[cfg(test)]`, um clear de EDRAM que representa uma operação PM4 autenticada. Testa o caminho físico positivo real: vertex fetch guest, shaders guest traduzidos, attachment RT validado, readback verificado pela referência raster interna, persistência de EDRAM, writeback de pixels e RPTR **no mesmo batch atômico**. Confirma foreground/background, incremento de geração e recusa de RPTR fora do ring sem progressão posterior. A simulação de clear só existe nos testes; ainda é necessário implementar uma operação de inicialização EDRAM em PM4 produção antes de qualquer draw real. 



- **P27/P29/P30 — identificação de clear autêntico Xenos no PM4 (2026-12-15):** investigação de `RB_MODECONTROL` (0x2208), `RB_COPY_CONTROL` (0x2318) e `RB_COLOR_CLEAR` (0x231e) mostrou que a limpeza de cor é um **efeito de resolve/draw em modo COPY=6**, não uma escrita de registrador nem um CLEAR automático do attachment Vulkan. Novo `pm4_color_clear.rs` distingue intenção de clear RT0 (bit 8) com controles estritos de amostra, fonte, comando e bits reservados; negativos rejeitam modo normal, depth, MSAA, outros RTs, dados truncados. O rustfmt do teste foi corrigido após o primeiro check. `execute_draw_with_physical_memory_and_rptr` recusa candidaturas COPY-mode antes de tentar o draw de triângulo comum. **A regressão Vulkan positiva (com formatação corrigida após CI) agora demonstra que, mesmo após binding autenticado exclusivamente de teste e um draw válido, mudar para COPY-mode clear não altera a EDRAM nem o RPTR. Uma intenção não autentica `GuestRenderTargetBinding`**: ainda faltam decodificar geometria de resolve via fetch guest, executar cópia e clear na EDRAM na ordem correta, validar o conteúdo anterior e realizar commit atômico. Portanto nenhuma primeira imagem guest nem RPTR/fence foi liberado.



- **P27/P29 — leitura real da geometria de resolve (2026-12-15):** `pm4_color_clear::inspect_guest_color_clear_rectangle` lê o fetch constant 0 programado por PM4, exige stream de seis dwords float2 big-endian, busca os três vértices via memória física guest e comprova apenas o bounding box `(0,0)..(width,height)` sem confiar no pitch ou em prova externa. Rejeita recurso sem backing, endian/size incompatível, NaN e cobertura parcial. O resultado é **observação geométrica, não prova da operação de resolve**: clip/scissor, arredondamento de cobertura, leitura de EDRAM anterior e execução de copy+clear ainda devem ser verificados antes de autenticar o RT. Testes positivos/negativos adicionados, com correções de rustfmt e Clippy (identity_op) após os checks iniciais, sem liberação de RPTR/fence.



- **P27/P29/P30 — 2026-12-15 (prova de cobertura de COPY-clear sem falso positivo por bounding box):** `inspect_guest_color_clear_rectangle` apenas observa extremos; isso pode descrever um triângulo que cobre somente **metade** do RT. A nova `prove_guest_copy_clear_full_coverage` (com ajustes de rustfmt e sem decodificação duplicada do fetch no inspector) lê novamente os três vértices diretamente da memória física guest e comprova, de forma conservadora, que os quatro centros extremos do RT ficam pelo menos um pixel dentro de todas as arestas. Testes distinguem bbox completo falso (rejeitado), triângulo oversized que contém a superfície, triângulo degenerado, backing ausente e extent incompatível. **Ainda não executa copy+clear nem autentica binding.** O modelo anterior de coerência igualava destino físico e EDRAM presente; após um resolve-clear legítimo o destino físico contém o estado *anterior* e a EDRAM o *novo*, exigindo transição explícita de geração/proveniência antes de liberar draw, RPTR ou fence.



- **P27/P29/P30 — 2026-12-15 (execução conservadora COPY/clear de EDRAM anterior autenticada):** `execute_guest_copy_clear` agora possui uma via de execução CPU para *COPY-mode raw RT0 + color_clear_enable* com clear preto opaco (`RB_COLOR_CLEAR=0x000000ff`), triângulo lista 3 índices, fetch de geometria física cobrindo todos os pixels e scissor/viewport completos, sem culling, destinos alinhados e protegidos contra ring/RPTR/fence. Exige `GuestRenderTargetBinding` previamente autenticado e todas as amostras da EDRAM anterior disponíveis; sem isso retorna `UnsupportedState`. Staging da **nova EDRAM limpa** é feito antes do commit; em seguida a EDRAM **antiga** é copiada para o destino guest junto com RPTR num batch físico atômico. Só depois confirma a geração limpa e preserva o snapshot do resolve físico anterior para não comparar erroneamente memória guest com EDRAM pós-clear. A correção do teste de identidade evita mover um binding não-Copy, como apontado pelo CI. A bridge Vulkan consome esse estado no próximo draw e limpa o snapshot após writeback. A operação COPY emula efeitos de EDRAM em CPU, não requer fake Vulkan clear. **Não inicializa o primeiro RT a partir de estado indefinido nem prova o boot**, pois nenhuma fonte autêntica anterior de EDRAM pode ser inventada.



- **P27/P29/P30 — 2026-12-15 (teste integrado COPY-clear entre dois draws guest):** o teste Vulkan com RT autenticado exclusivamente em fixture passa a exercer um resolve-clear CPU real com triângulo de cobertura total; confirma que o pixel branco **da EDRAM anterior** continua branco na memória física após COPY, que o pixel da **EDRAM nova** torna-se preto opaco, que o RPTR muda apenas no batch atômico e que a geração avança. Em seguida, o shader guest e fetch físico são restaurados e um draw Vulkan com LOAD/readback/oráculo de raster comprova uso da nova EDRAM junto com a versão física anterior, novo commit de pixels e RPTR. A ausência de fetch válido mantém teste negativo, sem escrita de memória. Fixture ainda não comprova boot real de XEX.



- **P27/P29/P30 — 2026-12-15 (restrição do primeiro RT sem origem):** cotejo com `xenia-project/xenia/src/xenia/gpu/draw_util.cc` confirma que o decoder de referência trata apenas os comandos de resolve `kRaw` e `kConvert` como implementados; `kConstantOne` e `kNull` não podem ser presumidos como clear sem leitura da EDRAM anterior. O bootstrap por COPY de fonte desconhecida continua **fail-closed**. Corrigida uma fixture essencial: o triângulo de `(-64,-64), (128,-64), (-64,128)` não comprova um pixel inteiro de margem no canto superior-direito de 32×32; foi substituído por um triângulo maior `(-128,-128), (256,-128), (-128,256)` e adicionadas provas negativa (32×32 insuficiente) e positiva (32×32 integral). Isso evita falso aceite de cobertura quando existir GPU Vulkan no runner. Nenhum DRAW_INDX_2 ou RPTR/fence do título real foi liberado.



- **P27/P29/P30 — 2026-12-15 (bootstrap do primeiro RT via overwrite integral guest):** uma alternativa legítima ao COPY sem EDRAM de origem é um draw que sobrescreve integralmente o RT. Nova `verify_guest_full_overwrite_readback` demonstra cobertura de cada pixel a partir das saídas VS calculadas do guest, com margem nas quatro extremidades, sem cull, mask RGBA total, w=1/z=0 e shader de cor uniforme derivada das constantes guest. Compara **todos** os pixels lidos do Vulkan com a cor esperada, rejeitando diferenças. `execute_guest_first_full_overwrite` só para EDRAM geração zero prepara RT a partir de registradores, executa Vulkan guest e aguarda readback, stage da EDRAM, commit físico pixels+RPTR atômico e só então publica o `GuestRenderTargetBinding`. O clear do attachment host é uma sentinela invertida canal a canal em relação à cor guest esperada, impedindo falso positivo por attachment inalterado; **não** é prova de clear guest: a aprovação exige overwrite completo. COPY `kNull` permanece sem aceite. Testes unitários cobrem cobertura positiva, alteração de pixel, máscara parcial, geometria incompleta e readback truncado. O primeiro DRAW_INDX_2 real do título segue condicionado aos registradores e provas produzidas, não foi demonstrado pelo probe documentado.



- **P27/P29/P30 — 2026-12-15 (formatação do bootstrap guest Vulkan):** aplicadas as 17 diferenças de rustfmt identificadas em `gpu_draw_bridge.rs` e `pm4_raster_proof.rs` na primeira rodada de CI do primeiro RT por overwrite integral. Sem modificação no contrato fail-closed, na sentinela host inversa ao shader, no batch atômico ou no binding. Revalidar os sete workflows após o SHA corrigido.



- **P28/P29 — 2026-12-15 (gating explícito do modo color/depth Xenos):** a via PM4 de `DRAW_INDX_2` passou a exigir `RB_MODECONTROL=4`, modo **color/depth**. Modo 0 é no-op e não pode ser aposentado como draw; modo COPY=6 sem clear tampouco pode entrar no pipeline comum. `pm4_raster_state` traduz somente estados 0 e 4 na validação de raster (0 apenas para inspeções diagnósticas e preflight de COPY) e rejeita 6. O teste Vulkan de sequência autenticada agora configura modo 4 nos draws reais. Não há mudança de aceite sem prova de pixels/readback e batch RPTR atômico.



- **P27/P29/P30 — 2026-12-15 (regressão integrada do primeiro RT sem seed):** a fixture Vulkan agora cria um backend totalmente novo, com EDRAM geração zero e `guest_render_target=None`, e alimenta um triângulo fullscreen com vértices guest físicos. Verifica primeiro a rejeição de `RB_MODECONTROL=0` sem alteração de RPTR/geração/binding e depois o aceite de modo color/depth=4, condicionado a execução Vulkan/readback uniforme totalmente verificado e commit físico atômico com RPTR=5 e binding inicial. Não usa `seed_authenticated_black_clear_for_test` nesse novo backend. Se o runner não fornecer dispositivo Vulkan, a execução deste trecho é ignorada; CI verde isoladamente não prova rasterização física. Sem mudanças no estado formal P29/P30 até prova de título real.



- **P27/P29/P30 — 2026-12-15 (rustfmt do teste Vulkan de primeiro RT):** aplicadas 3 diferenças de rustfmt da regressão que executa `execute_draw_with_physical_memory_and_rptr` com `guest_render_target=None`. O teste preserva a exigência de modo color/depth 4, cobertura integral independente e commit atômico. Nenhuma mudança semântica de gate de RPTR/fence.

## Problemas e entregas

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
| P32 | Runtime Vulkan com GPU física Linux | Execução e captura de frame, erros/device loss testados |

## Caminho crítico recomendado

1. **P19/P20/P21/P22**: concluir semântica de shaders usada pelo primeiro draw; evoluir **P24** em paralelo.
2. **P17/P18/P26**: materializar estados, índices, memória e buffers necessários ao draw.
3. **P27/P28/P29**: renderizar a primitiva real em Vulkan com efeito observável.
4. **P30/P31**: concluir fence causal, sincronização e apresentação.
5. **P23/P32/P34/P35/P36**: cobertura de texturas, teste de hardware Linux, diferencial e boot.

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

## 2026-12-15 — Prova do primeiro DRAW do homebrew em 0189ca5a

- Logs dos jobs Linux e Windows do workflow de homebrew no SHA 0189ca5a: ring 32 KiB, 179 pacotes, RPTR=769, WPTR=876 (probe normal), fence=0, VS=24 DWORDs, PS=9 DWORDs. Primeiro DRAW_INDX_2: primitiva 1, count 1, AutoIndex; bloqueio imediato DrawBackendUnavailable. A fixture Vulkan de primeiro overwrite aceita somente triangle-list (primitiva 4) com tres indices. Portanto o primeiro draw real nao chega aos gates de RT, VS/PS, cobertura ou readback; o probe atual nao possui backend para essa execucao.
- O probe agora relata o gate geometrico de forma separada, com regressao positiva/negativa. O workflow autentico exige o resultado observado em ambos os SOs. Nao se deve contornar o pacote de ponto como triangle-list, clear, draw completado ou RPTR/fence artificial.
- Proximo bloqueio: conectar o executor PM4 de producao a GuestPhysicalMemory e a um backend Vulkan real, implementar semantica de ponto com RT/estado Xenos comprovados; autenticar bootstrap de EDRAM apenas quando houver overwrite completo ou origem guest valida. Sem frame/boot comprovado; P29/P30 continuam abertos.

- Correcao posterior: rustfmt exigiu quebra de linha no assert negativo de contagem de vertices; somente formatacao, sem alteracao dos gates.

## 2026-12-15 — MMIO PM4 transactional physical aperture (follow-up 09677725)

- The production CPU MMIO kick at CP_RB_WPTR now enters `execute_known_pm4_prefix_with_physical_memory` under an exclusive process address-space view. This replaces non-atomic read/write callbacks, exposing a checked guest physical-memory transaction to Vulkan and preserving fail-closed behavior when aliases are missing.
- Explicit `probe-title --diagnostic-gpu-vulkan` attaches the real Vulkan renderer without faking RT state. It fails when host Vulkan is unavailable; ordinary XEX probes remain hardware-independent. Point-list primitive 1 still returns UnsupportedPrimitive before bootstrap, not a triangle replay or a fabricated clear.
- End-to-end kernel regression invokes an actual CP_RB_WPTR write with a one-index point and an exclusive rejecting renderer. It requires the mapped physical read and next RPTR=2 argument, but verifies pending draw, RPTR=0, fence=0 on rejection. No real Vulkan point raster, guest RT/PS validation, physical Linux GPU proof or boot has been achieved.
- P17/P27/P28/P29/P30 partial; formal total remains P01/P25 only (2/36). The next implementation must provide authentic point raster/RT behavior and guest shader evidence, not turn diagnostic pixels into completion.

- O CI exigiu somente rustfmt no teste de MMIO fisico; nenhuma condicao de render, RPTR ou fence foi alterada.

- Corrigida importacao do backend na CLI: a struct e exposta pelo modulo publico gpu_draw_bridge, nao pelo root do crate xenia-vulkan.

## 2026-12-15 — M1 concluído: point-list sem superfície no XSDK real

O primeiro `DRAW_INDX_2` em RPTR 769 tem primitiva point-list AutoIndex count 1, VS 24/PS 9 dwords, `RB_MODECONTROL=4`, `RB_SURFACE_INFO=0`, máscara de cor 0. O Canary trata `surface_pitch=0` em Color/Depth como early return sem raster em `IssueDraw` (Vulkan e D3D12). Somente este caso comprovado passa sem backend; COPY e pitch não-zero continuam pendentes. No homebrew Linux autenticado, RPTR avançou para 826, com 24 conclusões sem superfície e fence 0, sem Vulkan sintético, EDRAM fictícia ou bypass. Prova: [run 49588535092](https://github.com/GaliardArt/xenia-rust/actions/runs/49588535092); CI: [49588535005](https://github.com/GaliardArt/xenia-rust/actions/runs/49588535005). Confronto semântico de **código Canary**, não trace executável do mesmo título. O próximo pacote não suportado é `0xC0043C00` em RPTR 826, fora do escopo do M1.

## 2026-12-15 — RPTR 826: WAIT_REG_MEM autêntico, concluído

- Homebrew XSDK real, SHA de execução `2aaf7ac8`: em RPTR 826, pacote `0xC0043C00`, cinco argumentos `[0x00000003, 0x00000A31, 0x00000000, 0x80000000, 0x00000008]`, modo de comparação igualdade e máscara do bit 31 de `COHER_STATUS_HOST`. Valor lido do registrador no XEX: `0x01000000` (bit 31 desligado).
- Canary `pm4_command_processor_implement.h` executa `MakeCoherent` ao consultar 0x0A31; em `command_processor.cc`, `MakeCoherent` retorna **sem efeitos** quando o status bit 31 está limpo. O Rust passa a avaliar o wait nesse estado, preservando os outros bits, sem simular flush. Status bit31 ligado permanece fail-closed: nenhuma cache inexistente é marcada coerente. Predicado falso permanece pendente.
- Teste isolado positivo: wait conclui com **única escrita do RPTR**; nenhum write de fence ou alteração de COHER_STATUS_HOST. Negativos: bit31 ativo e predicado falso não avançam.
- Evidência XEX Linux: [Actions 49590485345](https://github.com/GaliardArt/xenia-rust/actions/runs/49590485345), **RPTR interno 873, guest RPTR 873, 217 pacotes executados, 24 draws sem superfície; fence final 1** após outros pacotes guest. Não atribuir o valor final do fence ao wait. CI [49590485216](https://github.com/GaliardArt/xenia-rust/actions/runs/49590485216) aprovado.
- Próximo bloqueio observado, **fora do objetivo atual**: RPTR 873, `0xC0013F00` / `INDIRECT_BUFFER` (Canary), argumentos `0x00440000` (endereço) e `0x00000070` (112 DWORDs). Nenhuma execução indireta foi inventada ou aceita. O contrato exige executar os comandos embutidos e manter RPTR/fence causalmente consistentes.

## 2026-12-15 — Objetivo PM4 RPTR 873 encerrado — INDIRECT_BUFFER real

- **Resultado: CONCLUÍDO para o buffer de 112 DWORDs capturado**, sem declarar suporte geral a PM4 indireto. Canary `ExecutePacketType3_INDIRECT_BUFFER` lê endereço físico + quantidade e entra na lista de comandos antes de retornar ao ring de origem.
- Dump do XEX no [workflow 49592033387](https://github.com/GaliardArt/xenia-rust/actions/runs/49592033387): `0x00440000`, 112 DWORDs, 54 pacotes Type-0 e `EVENT_WRITE_SHD` final, sem comandos aninhados. Todos os 112 DWORDs foram preservados na fixture `rust/xenia-core/src/fixtures/xsdk_indirect_112.rs`. O teste da fixture valida a leitura do endereço físico original, as alterações de registradores, o evento em `0x00430020` com valor `2` e a promoção do RPTR principal **873 → 876**, mantendo o fence adjacente inalterado.
- No XEX **executado com a nova implementação**, o guest reinicializou o ring, e a lista ativa terminou em `0x00020000` com evento físico em `0x00010020`. [Workflow de execução XEX 49594484296](https://github.com/GaliardArt/xenia-rust/actions/runs/49594484296) confirmou `RPTR=876`, 273 pacotes, `stalled=None` e o evento escrito `0x00000002`. Não afirmar que a localização original `0x00440000` foi observada como commit no fluxo posterior; ela foi exercitada integralmente pela fixture capturada.
- Executor: valida a **lista completa** antes de alterar estado; restringe-se a Type-0 e EVENT_WRITE_SHD com argumentos válidos. Faz `EVENT_WRITE_SHD + RPTR` em **um único commit físico atômico**, aplicando os registradores depois da conclusão. Desenhos, indiretos aninhados, evento de contador, destino não mapeado ou payload truncado falham fechados, sem progresso falso.
- CI Linux do código e teste positivo/negativo [49594484160](https://github.com/GaliardArt/xenia-rust/actions/runs/49594484160) aprovado; documentação final no SHA de encerramento. Nenhum frame, draw Vulkan ou boot foi demonstrado. A checklist formal permanece **2/36**.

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


## M3 — XSDK triangle genuíno, run 49605426749 (2026-12-15)

O XSDK upstream `xenosworks/xsdk@9e6de98f6b5d737bce0fecd2864edae94bdd2637` compilou com sucesso no Linux. `triangle.xex` XEX2 autêntico: 413696 bytes, SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`; entry `0x82030F90`. A inspeção passou, mas o probe parou antes de qualquer PM4: `xboxkrnl.exe` ordinal `0x0158` (`XboxKrnlVersion`) não tinha backing guest (`ExportNotFound`). A referência Canary `xboxkrnl_module.cc` e `kernel_state.h` define uma estrutura de 8 bytes com quatro u16 big-endian, versão padrão `2.0.1888.0`; backing dedicado e teste de leitura guest adicionados. Sem trace RT guest, **não** habilitar Vulkan/EDRAM/readback nem avançar RPTR/fence. Próxima prova depende de novo `probe-title` autêntico em CI Linux.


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


## M3 Task 6 — perfil HLE explícito de display XSDK — CONCLUÍDO (escopo de compatibilidade)

- O runtime instala um perfil de display HLE explicitamente identificado; não afirma executar INIT_VIDEO_DRIVER/boot Microsoft.
- Viewport de kernel 640x480 observado no XSDK; `VdQueryVideoMode` retorna modo 1920x1080 progressivo, widescreen, HD, 59.94 Hz no layout guest big-endian de 48 bytes.
- `DC_LUT_AUTOFILL` modela a conclusão HLE solicitada pelo guest; `D1CRTC_DOUBLE_BUFFER_CONTROL` é autolimpante após aceitar apply. Os efeitos só são habilitados no perfil explícito, não em `GuestGpuState::default()`.
- **CI Linux:** [run 49680294246](https://github.com/GaliardArt/xenia-rust/actions/runs/49680294246), SHA `25ba5f27`, sucesso: rustfmt, Clippy, 535 testes `xenia-core`, suites do workspace e SPIR-V validation.
- **Probe de display:** [run 49680294231](https://github.com/GaliardArt/xenia-rust/actions/runs/49680294231), sucesso. Artefato `m3-authentic-display-mmio-probe-linux` (ID 16944854132, SHA-256 `3401ca92223dc391511751742130d12ec10d89c6625fd9f7af26adfceef51470`) baixado e inspecionado: viewport `0x028001E0`, LUT write `1`/read `2`, display XSDK 1280x720 escalado para 1920x1080 e `firmware_boot_verified=false`.
- O XEX upstream original mantém SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`. O toolchain e o XEX foram compilados com sucesso no [run 49680294324](https://github.com/GaliardArt/xenia-rust/actions/runs/49680294324), artefato ID 16947547214. A execução diagnóstica dessa rodada não produziu evidência de draw: o limite solicitado de 500 milhões excedeu o máximo de 10 milhões aceito pela CLI. A workflow de triângulo foi corrigida para ser manual e usar o limite válido; não é gate automático.
- **Limites preservados:** o probe do splash não demonstra que `xsdk_present_open` foi alcançado. Não há vblank, flip, scanout físico, rasterização, pixels, RPTR/fence de apresentação ou frame guest comprovados. O perfil não substitui a sequência temporal do kernel nem altera M5.
- **Estado:** CONCLUÍDO somente para o perfil HLE de display e sua validação Linux. M3 global continua aberto.

## M3 — guest RECTANGLE_LIST com readback, resolve e WSI — CI concluída; RX 580 local pendente (2026-12-17)

A bridge PM4 executa o subset guest de `RECTANGLE_LIST=8`: VS CPU-reference por índice, expansão para strips, upload Vulkan de posição + 16 interpoladores, raster subset validado, EDRAM persistente, resolve/readback e writeback da superfície tiled em memória física guest.

**Validação automatizada fechada:** [workflow M3 XSDK RECTANGLE_LIST guest fixture probe #50109345259](https://github.com/GaliardArt/xenia-rust/actions/runs/50109345259), commit `6b1e659bbc56f7f964ae05bbc516ee6c8d494f41`, conclusão `success`. O workflow compilou a fixture customizada e validou:

- Guest readback: `PASS: M3_RECT_PROBE: the frame shows red, green and blue corners on black`; `checks: 1 passed, 0 failed`.
- Um `XE_SWAP` consumido em RPTR 897; WPTR e RPTR finais em 982, `stalled=None`.
- Frontbuffer `0x00440000`, extensão guest 1280×720.
- Presenter Vulkan: `accepted=1 failures=0 observed=1 last_error=None`.

O XEX do artefato `m3-xsdk-rectangle-list-guest-probe-linux` (artifact ID `17141773230`) tem 413696 bytes e SHA-256 `f0acbdf54f511c3d30af1947eaf02bfed2bc2820e763b2ca0b06a085bd86bd4a`. O XEX é uma fixture diagnóstica própria, derivada do sample XSDK; não é o XEX upstream original.

**Limite da CI:** o backend selecionou `llvmpipe (LLVM 22.1.2, 256 bits)`, vendor `0x10005`. Portanto, a execução prova o caminho Vulkan/WSI e os pixels no ambiente automatizado, mas não prova execução na GPU AMD dedicada.

**Próxima validação obrigatória — Fedora + RX 580:** o script `tools/m3/run_rect_probe_rx580.sh` valida branch `rust-rewrite`, hash do XEX, presença da RX 580 no Vulkan loader e identidade do dispositivo realmente selecionado pelo Xenia. Ele falha se selecionar llvmpipe ou outro dispositivo. Execute na sessão KDE/XWayland:

```bash
sudo dnf install vulkan-tools mesa-vulkan-drivers
bash tools/m3/run_rect_probe_rx580.sh
```

O caminho padrão do XEX é `/home/galiard/m3-fixture/upstream-xsdk/build/samples/m3_rect_probe/m3_rect_probe.xex`. Para usar o artefato exato da CI:

```bash
gh run download 50109345259 --repo GaliardArt/xenia-rust \
  --name m3-xsdk-rectangle-list-guest-probe-linux --dir /tmp/m3-rect-artifact
bash tools/m3/run_rect_probe_rx580.sh \
  /tmp/m3-rect-artifact/upstream-xsdk/build/samples/m3_rect_probe/m3_rect_probe.xex
```

O script compila `xenia-rust` em release, abre a janela Xlib/Vulkan no desktop, executa `probe-title` e grava `target/m3-rect-rx580.log`. O resultado local só será considerado fechado quando o log identificar `AMD Radeon RX 580` (vendor `0x1002`) e repetir as verificações guest, XE_SWAP, apresentação e ring drenado.

**Escopo preservado:** esta prova cobre somente a fixture e o subset de `RECTANGLE_LIST` validado. Não significa rasterizador Xenos geral, boot completo de firmware/XAM, nem compatibilidade geral com jogos comerciais. M3 global permanece aberto.


## M3.5.2 — captura reprodutível do percurso GPU autêntico (instrumentação)

A execução de referência é o XEX upstream `triangle.xex` (SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`). O workflow `.github/workflows/m3-xsdk-display-probe.yml` agora exige pelo menos um draw PM4 surface-less concluído na execução autêntica e produz `m3-evidence-manifest.txt` + `m3-evidence.sha256`, contendo identidade do código/XEX, ambiente, comandos e hashes dos logs brutos e do scanout.

Isso serve como evidência reproduzível de que o XEX alcança o command processor/PM4 e o caminho CRTC no probe Linux. **Não é** draw elegível com RT, nem rasterização PM4: esses permanecem os próximos critérios 3.5.3/3.5.4 e não podem ser inferidos do scanout. O aceite 3.5.2 depende da nova execução do workflow e inspeção do artefato gerado.


## 2026-12-17 — M3.5.2: execução autêntica e percurso PM4 reproduzíveis

- Actions run `50129937966` (SHA `f23b53869231c872c2445d7eb2c0f559c5a08698`) terminou success; artifact `17149929344`, ZIP SHA-256 `b111088fc2f84ad3db52a76ca458fa5e9d868340c18cdcca6e6d94afa4db7bd9`.
- XEX upstream XSDK triangle manteve SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`; manifesto e checksums acompanham logs, PPM e XEX.
- Log registra 214 pacotes PM4 executados, 862 DWORDs submetidos, VS/PS observados e 24 draws surface-less capturados (`count=24 captured=24`, sem truncamento/stall). Scanout Vulkan aceitou 5 solicitações sem falha.
- **Aceite restrito de 3.5.2:** o XEX autêntico alcançou o percurso PM4/command processor; não foi apenas scanout. Os 24 draws têm `surface=0`, `color=0`, `pitch=0` e modo `0x4`, portanto nenhum é draw elegível com RT. Não comprova rasterização, EDRAM ou writeback.
- Próximo: M3.5.3, identificar/capturar primeiro draw elegível com estado consumido completo. Não marcar 3.5.3 nem M3.5.4 até haver RT guest válido.


## M3.5.3 — proveniência do scanout e primeiro draw real (2026-12-17)

### Scanout não é rasterização

O PPM do probe de 50M mostra o recurso `Vulkan4xenon` do splash do XSDK. Em `src/splash.c`, `fill_black` e `draw_logo` escrevem diretamente por CPU nos buffers físicos; `xsdk_display_show` submete o buffer ao caminho CRTC/scanout. Esse caminho produz pixels visíveis sem um draw PM4 com RT válido. Logo, um PPM não preto ou um flip aceito não prova rasterização.

O trace de guest CPU writes registra a instrução PC, endereço físico relativo ao alias `0xA0000000`, tamanho e hash FNV-1a64. É opt-in, registra apenas gravações CPU bem-sucedidas e mantém uma janela limitada de amostras. O total agrega todas as gravações no aperture e não deve ser convertido diretamente em quantidade de pixels ou frames.

### Continuação autêntica do XEX

O sample imprime o banner do triângulo antes de chamar `xsdk_splash_show(2000)`. Depois do splash, o loop chama `XamInputGetState` antes de `xsdk_present_begin` e do primeiro `xsdk_gpu_draw(XSDK_PRIMITIVE_TRIANGLE_LIST, 3)`. Portanto, o banner não é evidência de draw.

O probe estendido chegou ao ordinal XAM `0x0191` (`XamInputGetState`) antes do primeiro draw. Como não há provider de controle conectado, o HLE retorna `ERROR_DEVICE_NOT_CONNECTED` (`0x48F`) sem fabricar estado de controle. O teste cobre resolução por ordinal e ausência de escrita no buffer.

**Critério ainda pendente:** capturar o draw triangular real após o input poll e comprovar que os registradores de superfície/cor/pitch e demais estados PM4 formam um RT guest válido. Draws point-list de um índice, scanout do splash e framebuffer preto permanecem evidências separadas e não podem ser promovidos a rasterização.


### Eficiência e limite do probe M3 autêntico (2026-12-17)

O cancelamento repetido do workflow M3 foi causado pelo limite de 30 minutos durante a execução guest, não por compilação ou cache: `Swatinem/rust-cache@v2` registrou cache hit completo (~19 MiB) e o build Release levou ~10 s. O artefato parcial mostrou checkpoints presos em `PC=0x82048640`, `SP=0x10FD20`, desde aproximadamente 141,9 M instruções até pelo menos 226,6 M, sem novos draws PM4 capturados. Houve frames CRTC não pretos e com hashes variáveis; isso prova atividade de scanout, não rasterização PM4.

O probe foi reduzido para 143 M instruções e timeout de 12 min; o CLI usa single-step inicial de 100 k instruções e quanta subsequentes de até 8.192, preservando o despacho de traps por instrução. A validação preliminar de 5 M continua inalterada. A nova política ainda depende de CI/artefato para confirmar duração e resultados. O loop estável não pode ser confundido com draw triangular.


### Primeiro TRIANGLE_LIST autêntico e loop guest (2026-12-17)

O XEX original alcança um `TRIANGLE_LIST` decodificado (`primitive_type=4`, três índices `AutoIndex`) com VS/PS carregados. Estado observado: `RB_SURFACE_INFO=0x14000500`, `RB_COLOR_INFO=0x2D0`, `RB_MODECONTROL=4`, máscara RT0 `0xF`, `RB_COPY_DEST_PITCH=0x00100300`. O draw permanece pendente dentro de `INDIRECT_BUFFER` no parent RPTR 873 (`0xC0013F00`, base `0x20000`, `0xEA` dwords) porque o backend retorna `UnsupportedState`. Não interpretar esses valores isolados como RT validado.

Após o stall, o guest repete PC `0x82048640` com SP `0x10FD20` em checkpoints sucessivos, até o limite de 143 M instruções. A apresentação CRTC registrada nesse artefato é totalmente preta; PM4 presentation aceita permanece zero. O workflow agora ativa trace adaptativo que, ao atingir esse PC, muda para single-step e registra 128 instruções com registradores. Isso deverá distinguir polling de fence/evento, spin loop ou outro caminho; ainda não há diagnóstico conclusivo da condição do loop.


### Instrumentação do stall — precisão do diagnóstico

O backend Vulkan agora identifica separadamente cada preflight de `execute_guest_first_full_overwrite` usando `UnsupportedStateAt(...)` (writeback, binding, pitch/extent, target/surface, raster/mask, referência de cor, raster/readback e staging). Nenhum guard foi relaxado e nenhum RPTR/fence é forçado. O trace do guest `0x82048640` captura uma única janela de 128 instruções em single-step e então retorna a batching; uma flag impede rearmar a janela a cada volta do loop.


### Correção de extent no bootstrap do primeiro TRIANGLE_LIST (2026-12-17)

O caminho `execute_guest_first_full_overwrite` usava indevidamente `RB_COPY_DEST_PITCH` como largura/altura do RT. No XEX original, `RB_SURFACE_INFO=0x14000500` fornece largura 1280; VTE `0x43F`, Y scale -360 e Y offset 360 fornecem altura 720. `RB_COPY_DEST_PITCH=0x00100300` descreve um destino de cópia/resolução distinto (768x16), não o RT do draw. O bootstrap triangular agora usa `decode_guest_render_target_extent` (surface + viewport/scissor), igual ao caminho `RECTANGLE_LIST`, sem limite local arbitrário de 1024. Nenhuma validação de raster/cobertura/readback foi removida e RPTR/fence não são forçados. Resultado ainda pendente de CI/artefato.


### Retificação do trace guest e diagnóstico de preflight (2026-12-17)

A primeira ocorrência de PC `0x82048640` aos 30,7 M passos era o caminho de espera do splash, não o loop de desenho. A sequência PPC é um epílogo/retorno e o caller em `0x82043A08` pertence ao caminho `xsdk_splash_show`/`xsdk_thread_sleep` antes do GPU open. O trace foi alterado para capturar esse PC somente depois de 100 M instruções, com uma única janela de 128 passos, para observar a ocorrência pós-startup. Não rearmar o trace em cada volta.

O artefato `c927779b` confirma um `TRIANGLE_LIST` de três índices e shaders VS/PS carregados, mas o command processor continua parado em parent `INDIRECT_BUFFER` RPTR 873. CRTC scanout com pixels não pretos e hashes variáveis não é evidência de rasterização: o PPM final é preto e `gpu presentation accepted=0`. O trace de preflight agora preserva as categorias exatas em vez de colapsá-las em `UnsupportedState`, permitindo identificar shader decode, translation, SPIR-V validation, fetch ou outra etapa.


### Caminho real do primeiro TRIANGLE_LIST e gate de rejeição (2026-12-17)

- Draws dentro de `INDIRECT_BUFFER` usam `GpuDrawBackend::execute_draw_with_physical_memory_only` → `SynchronizedVulkanDrawBackend::execute_draw_with_physical_memory` (sem RPTR). Para `primitive_type=4`, esse caminho é diagnóstico: exige `offscreen_target_extent()` (alvo host-only), valida raster/máscara/EDRAM/superfície/fetch e **sempre** termina rejeitando. Só o RECTANGLE_LIST tem variante in-IB com conclusão (`execute_guest_rectangle_list_without_rptr`); `execute_guest_first_full_overwrite` só existe para draws diretos no ring.
- Todos os retornos desse caminho agora têm rótulo `ib-draw-*` (`no-host-target`, `raster`, `color-mask`, `edram-target`, `surface`, `surface-address`, `no-completion-route`).
- XEX autêntico na RX 580: rejeição em `UnsupportedStateAt("ib-draw-no-host-target")`, RPTR 873. Nenhum alvo host existe, porque nenhum RECTANGLE_LIST/first-overwrite foi executado antes. O stall do guest em `xsdk_present_begin` (`present.flipped=0`) é consequência dessa rejeição (fence 0 nunca conclui). Detalhes e provas em [TRACKER.md](TRACKER.md) e [Context.md](Context.md).
- Implicação para M3.6.1: a integração real precisa de uma rota in-IB para TRIANGLE_LIST que derive a extensão do RT dos registradores guest (`decode_guest_render_target_extent`), não de um alvo host. Não iniciar isso antes do aceite de M3.5.



### Vertex fetch do primeiro TRIANGLE_LIST e shaders não traduzidos (2026-12-17)

O dump `first-draw` agora inclui `vertex-fetch slot=N address size_dwords endian` e os dwords do vertex buffer lidos da memória física guest (slot 95, `0x430000`, 60 bytes: três vértices pos2+cor3). Os shaders VS/PS do triângulo (uploads seq 5/4) retornam `UnsupportedMicrocode` no tradutor atual (`translated_spirv_dwords=None`), diferentemente dos do M2; é requisito de M3.6.2. Ver [TRACKER.md](TRACKER.md).


### M3.5.4 — RT do TRIANGLE_LIST derivado do guest (2026-12-17)

`guest_rt_evidence::derive_guest_rt_evidence` replaya o IB e deriva: EDRAM `base_tile=720`, 16×45 tiles (`[720,1440)`), `k_8_8_8_8`, 1x; resolve tiled BGRA `0x440000`, pitch 1280, 1280×720, footprint `0x398000` (igual ao MakeCoherent do guest), dentro de uma alocação viva gravável e sem alias com ring, writeback, IB ou vertex buffer. O resolve real é `kConvert` + color/depth clear (`RB_COPY_CONTROL=0x00100300`; o valor antes chamado de `RB_COPY_DEST_PITCH` era este registrador), que o `decode_copy_destination` atual rejeitaria. Ver [TRACKER.md](TRACKER.md).

## M3.5.5 — Semântica do resolve segundo o Canary e snapshot tipado (2026-12-17)

- Extent do resolve = vértices do RECTANGLE_LIST (fetch constant 0, 6 dwords), não `RB_COPY_DEST_PITCH`; `canary_resolve_rect` replica meio-pixel, ponto fixo 16.8, window offset, scissor, alinhamento de 8 px e limite de pitch.
- `GuestDrawSnapshot` + `CANARY_DIVERGENCES` (equivalente / mais estrito / ausente no Rust). Validação apenas; nenhum raster, RPTR ou fence.
- Próximo gate após o RT: `UnsupportedControlFlow` na tradução do VS do triângulo.
