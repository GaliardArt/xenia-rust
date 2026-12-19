# CONTEXT — Memória geral do projeto Xenia em Rust

> **Memória bruta, geral, cumulativa e permanente do projeto.** Este documento existe para que qualquer IA/agente consiga entender o Xenia Rust e continuar o trabalho sem depender deste chat, de conversas anteriores ou da memória de um agente específico. Não é Tracker, não é changelog e não é um resumo de status: preserva contexto, motivação, arquitetura, decisões, alternativas descartadas, histórico técnico, evidências, falhas, limitações, ambiente e instruções de retomada. Deve ser atualizado obrigatoriamente em toda execução que produza informação relevante, preservando o histórico e identificando explicitamente fatos, hipóteses e informações superadas. Revisado em 2026-12-17.

## 1. Identidade do projeto

- **Projeto:** reimplementação experimental em Rust do emulador Xenia para Xbox 360.
- **Repositório:** `GaliardArt/xenia-rust`.
- **Branch ativa e única:** `rust-rewrite`.
- **Branch protegida:** `master` deve permanecer intocada.
- **Referência C++:** branch `canary_experimental`, usada para estudar semântica, estruturas e comportamento do Xenia/Canary. Não é o alvo de implementação Rust nem prova automática de equivalência.
- **Linguagem/workspace:** Rust, edição 2024, MSRV documentada 1.85.
- **Plataforma ativa:** Linux exclusivamente. Não criar, executar nem exigir jobs, builds, testes ou critérios de aceite Windows. Portabilidade já existente pode ser preservada, mas Windows não é objetivo ativo.
- **Licença indicada no README:** BSD-3-Clause; manter atribuições e avisos das referências.
- **Estado geral:** projeto experimental em desenvolvimento; ainda não executa jogos comerciais de forma reproduzível.

## 2. Objetivo de longo prazo

Executar homebrew Xbox 360 legal no Linux, sem bypasses artificiais, com loader XEX, processo guest e runtime persistentes, kernel/serviços necessários, CPU Xenon/PowerPC, PM4 e GPU Xenos, shaders, memória guest, EDRAM, render targets, resolve/readback, apresentação em GPU física Linux, menu/loop, entrada, áudio e encerramento conforme a cobertura exigida.

**Não declarar compatibilidade geral com jogos comerciais.** O aceite é progressivo, guiado por homebrew autêntico e critérios observáveis. Uma janela aberta, CI verde, shader sintético, clear offscreen, frame de host ou fixture customizada não prova boot nem rasterização geral do guest.

## 3. Estrutura de código e documentação

### Código principal
- `rust/xenia-core`: CPU PowerPC, memória, loader XEX, kernel e interfaces do runtime.
- `rust/xenia-cli`: interface de linha de comando e probes.
- `rust/xenia-vulkan`: backend Vulkan, recursos, shaders, draw/readback e integração GPU.
- `tools/`: verificadores, scripts de probes e utilitários de validação.
- `.github/workflows/`: CI rápido Linux e workflows manuais/diagnósticos.

### Documentos normativos e técnicos
- [`TRACKER.md`](TRACKER.md): fonte oficial dos marcos M0–M8, status e checklist histórica P01–P36; também contém a checklist fixa M3.5/M3.6 e histórico técnico.
- [`Rules.md`](Rules.md): regras obrigatórias de execução, commits, Actions, relatórios e botão Prosseguir.
- [`CONTRATO_EXECUCAO.md`](CONTRATO_EXECUCAO.md): plataforma Linux-only, escopo fechado, invariantes e estados de encerramento.
- [`GPU.md`](GPU.md): estado técnico da GPU Xenos, PM4, Vulkan, EDRAM, trace e apresentação.
- [`CPU.md`](CPU.md): CPU Xenon/PowerPC e validações.
- [`KERNEL.md`](KERNEL.md): kernel, exports, runtime, memória, loader, VFS, APU/HID e XAM.
- [`CHANGELOG.md`](CHANGELOG.md): entregas por marco, não por microcommit.
- [`README.md`](../README.md): identidade, estrutura, build e referências.
- [`archive/HISTORY_LEGACY_2026-12-15.md`](archive/HISTORY_LEGACY_2026-12-15.md): histórico anterior preservado.

Quando houver divergência, consultar o HEAD da branch e os documentos normativos para determinar o estado operacional atual, mas preservar aqui o contexto histórico que explica como e por que se chegou a ele. **Este arquivo não pode ser deliberadamente deixado desatualizado:** toda descoberta, execução relevante, decisão, alteração técnica, teste, falha ou evidência nova deve ser incorporada nesta memória na mesma entrega funcional. O Tracker informa o que está concluído; esta memória explica o projeto de forma que uma IA sem histórico de conversa consiga compreendê-lo.

## 4. Ambiente real de desenvolvimento e validação

- O desenvolvimento/execução física é feito em Linux Fedora KDE.
- GPU física já usada para prova: **AMD Radeon RX 580 2048SP, RADV POLARIS10**, Vulkan vendor `0x1002`.
- CI com Xvfb/lavapipe é smoke/CI, não prova GPU física.
- Ambientes locais mencionados: `~/Documentos/xenia-rust-test` e `~/Documentos/xenia-rust`. Confirmar o checkout real antes de comandos; não assumir que ambos ainda existem.
- Binário release anteriormente usado: `target/release/xenia-rust`.
- Fixture local mencionada: `/home/galiard/m3-fixture/upstream-xsdk/build/samples/m3_rect_probe/m3_rect_probe.xex`. É fixture diagnóstica customizada, não XEX upstream original.
- Ativar hooks no clone Linux: `git config core.hooksPath .githooks`.
- Checagem oficial: `sh scripts/check.sh`; comandos documentados:
  ```sh
  cargo fmt --all -- --check
  cargo check --workspace --all-targets
  cargo test --workspace
  cargo clippy --workspace --all-targets -- -D warnings
  cargo build --release --workspace
  ```
  Rodar somente o que for pertinente e declarar exatamente o que foi executado. `spirv-val --target-env vulkan1.0` e smoke Vulkan são exigidos quando a alteração toca shader/backend.
- Não afirmar validação local se só houve CI. Não afirmar GPU física a partir de Xvfb/lavapipe.

## 5. Regras de execução e preferências explícitas do usuário

As regras completas estão em [`Rules.md`](Rules.md). Resumo:
1. Permanecer em `rust-rewrite`; nunca tocar em `master` e não criar branches alternativas.
2. Linux é a única plataforma de validação ativa. **Não introduzir trabalho Windows.**
3. Um objetivo fechado por vez; seguir a sequência e critérios aprovados. Não ampliar escopo com tarefas laterais.
4. No momento, executar M3.5 inteiro antes de M3.6. Não editar critérios fixos para facilitar o aceite.
5. Um commit por unidade funcional coesa; evitar microcommits, commits cosméticos separados ou commit por arquivo. Agrupar implementação, testes e docs da mesma entrega.
6. Não fazer reset, descartar trabalho, force-push ou reescrever histórico compartilhado. Preservar mudanças existentes.
7. Não usar bypass, no-op inventado, estado sintético, fake fence, RPTR adiantado, sucesso vazio ou framebuffer host-only para fingir resultado guest.
8. Testes positivos e negativos proporcionais são obrigatórios. Falhas devem ser explícitas e fail-closed.
9. Canary é referência diferencial, não autoridade infalível. Classificar diferenças e indicar se a comparação foi fonte estática ou execução dinâmica.
10. Acompanhar GitHub Actions para o SHA final até estado terminal; inspecionar jobs e logs de falha. Run de outro SHA não valida o commit atual. Se não houver run, declarar.
11. Atualizar Tracker com evidências. Marcar P01–P36 apenas quando o pacote inteiro satisfizer o aceite; parcial fica desmarcado.
12. Relatório após entrega: objetivo, implementação, arquivos, SHA completo, branch, validações locais, Actions (IDs/links/estado), Tracker, estado final e próximo passo.
13. Estados: **CONCLUÍDO**, **BLOQUEADO**, **EM ANDAMENTO**, **SUBSTITUÍDO**.
14. Ao encerrar sem pendência bloqueadora, apresentar botão **Prosseguir** que continua exatamente o próximo item. Não exibir se Actions estiver pendente/falhando, houver validação física necessária ou bloqueio que exija intervenção.
15. “Prossiga”, “adiante” ou “continue” significa executar o próximo passo definido, não apenas devolver plano.
16. Não pedir autorização para operações normais já incluídas no objetivo. Perguntar somente diante de risco de perda, decisão irreversível, conflito de escopo ou dado essencial ausente.

### 5.1. Protocolo obrigatório de manutenção desta memória

- **Papel:** memória geral de continuidade do projeto, não mecanismo de tracking de tarefas. O Tracker permanece responsável por estado, checklists e aceite; Context preserva entendimento profundo e cumulativo.
- **Regra de atualização:** atualizar em toda execução relevante, no mesmo commit funcional que contém a mudança relacionada. Isso inclui descobertas positivas e negativas, falhas, logs, hashes, comandos, decisões, mudanças de arquitetura, comportamento observado, hipóteses testadas/rejeitadas e novos bloqueios.
- **Profundidade:** registrar contexto suficiente para uma IA que nunca viu o chat: motivação, problema original, raciocínio técnico, arquivos e símbolos, fluxo de dados/controle, invariantes, ambiente, pré-condições, reprodução, resultado esperado/obtido e próximos passos.
- **Histórico:** manter a narrativa cumulativa. Não apagar informação histórica válida quando a implementação muda; marcar a informação antiga como superada e registrar a nova evidência que a substituiu.
- **Qualidade epistemológica:** rotular claramente comprovado, observado, inferido, hipótese, não testado e bloqueado. Incluir SHAs e proveniência quando disponíveis. Nunca preencher lacunas com suposições.
- **Teste de autonomia:** antes de encerrar, perguntar se outro agente sem o chat conseguiria entender o estado, as decisões e retomar o trabalho lendo Context e as fontes internas citadas. Se não, expandir a memória.
- **Sem duplicação de função:** Context pode explicar marcos e situação técnica para dar contexto, mas não substitui o Tracker nem passa a ser a fonte de status/checklists. Os dois documentos devem permanecer coerentes.

## 6. Marcos globais M0–M8

Status consolidado no Tracker em 2026-12-17:

| Marco | Objetivo | Estado |
|---|---|---|
| M0 — Processo | Contrato, histórico, checagens e CI Linux | **CONCLUÍDO** |
| M1 — RPTR 769 | Semântica fiel do primeiro draw/PM4 observado | **CONCLUÍDO** |
| M2 — Xenos/SPIR-V | Tradução VS/PS reais e diferencial CPU×GPU para o homebrew observado | **CONCLUÍDO para o XEX observado** |
| M3 — Pixels guest | Draw guest autêntico, RT, Vulkan, EDRAM, resolve/readback e writeback | **CONCLUÍDO** (ver TRACKER) |
| M4 — Frame | Primeiro frame guest apresentado/capturado em GPU física Linux | **CONCLUÍDO para XE_SWAP da fixture RECTANGLE_LIST na RX 580** |
| M5 — CPU/kernel | Runtime contínuo, traps, callbacks, exceções e temporização do XEX real | **CONCLUÍDO** sob o critério trocado (aprovado pelo usuário: "Pode marcar como concluído, vc que tá no comando", 2026-12-19): runtime multi-thread contínuo e determinístico em XEX reais, sem inanição; P02–P09 seguem como backlog |
| M6 — Serviços | Loader, memória, VFS/NT I/O e serviços mínimos reais | **CONCLUÍDO** sob o critério trocado: XEX1/patch recusados; áudio real do anarch360 verificado (12.288 samples não nulos, checksum determinístico) |
| M7 — Diferencial | Diferenças bloqueadoras CPU/kernel/loader/GPU contra Canary | **CONCLUÍDO** pelo critério trocado pelo usuário (TRACKER, "M7 — critério trocado"); a divergência de tempo dos frames 150–180 fica em M8 |
| M8 — Boot Linux | Homebrew sem bypass, menu/loop, frame e trace | **CONCLUÍDO** pelo critério revisado (TRACKER, "M8 — critério revisado") |

### Pacotes históricos P01–P36

O Tracker mantém **2/36 aceitos: P01 e P25**. O placar é deliberadamente conservador:
- P01 aceito: bootstrap MSR/FPU/VMX com prova negativa.
- P25 aceito: bootstrap Vulkan, clear/readback offscreen inicial e build Linux, infraestrutura somente.
- P02–P09 estão marcados `[x]` por decisão do usuário (2026-12-19, "marque como concluído") sob o critério trocado do M5, sem prova do critério original; P10–P24, P26–P36 permanecem desmarcados, mesmo quando existem subfunções implementadas/testadas.

Categorias:
- P01–P09: CPU, kernel e runtime.
- P10–P16: loader, memória, VFS/NT I/O, HID/APU/XAM.
- P17–P32: PM4, vertex fetch, shaders, SPIR-V, recursos Vulkan, EDRAM, raster, draw, RPTR/fence, present e GPU física.
- P33–P36: diferencial, integração end-to-end e homebrew real.

Consultar a tabela detalhada do Tracker para o aceite de cada pacote.

## 7. Histórico técnico consolidado

### 7.1 M0 — metodologia
- Escopo reorganizado em M0–M8; mapa P01–P36 preservado como rastreabilidade.
- Linux-only e um objetivo fechado por vez.
- CI rápido Linux separado de workflows de integração/diferencial mais caros.
- Hooks locais disponíveis; precisam ser habilitados por clone.
- `workflow_dispatch` pode ser usado na branch de trabalho. `schedule` só opera automaticamente quando o workflow está na branch padrão; cron apenas em `rust-rewrite` não é nightly comprovado.

### 7.2 M1 — primeiro draw em RPTR 769
- Homebrew público XSDK: Homebrew App Store Xbox 360.
- Primeiro comando observado em RPTR 769: `DRAW_INDX_2`, primitiva point-list (valor 1), um índice AutoIndex; VS 24 DWORDs, PS 9 DWORDs.
- Estado incluía `RB_MODECONTROL=0x4`, `RB_SURFACE_INFO=0`, `RB_COLOR_INFO=0`, `RB_COLOR_MASK=0`; sem render target com pitch válido.
- Canary Vulkan e D3D12 têm retorno antecipado quando `surface_pitch==0` e COPY mode não está ativo. Rust adotou gate restrito para esse caso, sem fabricar draw/clear.
- Evidência Linux registrada: 24 draws sem superfície aposentados, engine RPTR 826, guest RPTR writeback 826, fence 0, 206 pacotes. O primeiro draw foi ultrapassado por semântica equivalente, não por rasterização.
- Limite: comparação contra código-fonte Canary, não execução dinâmica do mesmo XEX no Canary.
- Actions registrados no Tracker: runs 49588535092 (XEX) e 49588535005 (CI Linux).

### 7.3 Continuidade PM4 depois de M1
- `WAIT_REG_MEM` no RPTR 826 implementado com condição observada `COHER_STATUS_HOST=0x01000000`, bit31 limpo e máscara `0x80000000`; sem cache fictício.
- Homebrew avançou a RPTR 873; ring writeback e fence mantidos causais.
- `INDIRECT_BUFFER` no RPTR 873: conteúdo original 112 DWORDs; execução de 54 Type-0 + EVENT_WRITE_SHD; transação atômica de evento/RPTR; execução real em lista relocada. Testes negativos para memória não mapeada e indireto aninhado.
- Essas fatias não promovem P17/P18/P29 automaticamente.

### 7.4 M2 — shaders Xenos reais
- Vertex shader XSDK de 24 DWORDs e pixel shader de 9 DWORDs traduzidos para SPIR-V em subconjuntos observados.
- Tracker registra VS de 110 DWORDs SPIR-V e PS de 72 DWORDs SPIR-V; validação Vulkan 1.0.
- Comparações CPU×GPU para o homebrew observado; prova local RX 580 leu pixel central RGBA zero com fundo preservado.
- Uploads de microcódigo PM4 registrados somente após RPTR concluído; prova XEX registrou quatro uploads, dois microcódigos únicos (VS/PS), zero não suportados e sem truncamento.
- Limite: M2 concluído somente para esse percurso homebrew, não todo ISA/shader Xenos, texturas, EDRAM ou frame guest.

### 7.5 M3 — HLE de vídeo/kernel e caminho de apresentação
Foram auditadas e implementadas tarefas HLE específicas:
- `VdInitializeEngines` / `VdShutdownEngines`: ownership lógico do command processor, ABI observada, sem alegar inicialização de display/RT.
- `VdInitializeRingBuffer`: valida faixa física, alias CPU, alinhamento, mapeamento e reset do ring.
- `VdEnableRingBufferRPtrWriteBack`: valida destino/frequência; registra configuração e grava RPTR após aposentadoria causal.
- `VdSetGraphicsInterruptCallback`: registro/substituição/unregister e despacho DPC causal; não fabrica IRQ/evento.
- `VdSwap`: HLE/export cria command buffer com Type-0 e `PM4_XE_SWAP` opcode `0x64`; a export em si não prova consumo/apresentação.
- Perfil HLE XSDK de display: viewport, video mode, LUT/CRTC explicitamente modelados; não significa boot de firmware Microsoft.
- O requisito anterior de reproduzir `INIT_VIDEO_DRIVER`/POST 0x70 ou obter firmware/binários proprietários foi substituído. Não é mais gate do M3. A meta é XEX autêntico com RT, shader/geometry guest, raster Vulkan, EDRAM persistente, resolve/readback e writeback físico atômico.
- Consultar as tarefas M3 no Tracker para ABIs, parâmetros, logs e commits.

### 7.6 Fixture customizada RECTANGLE_LIST
- Fixture XSDK customizada criada a partir do SDK fixado, removendo splash/sleep e usando RT explícito, VS/PS guest, geometria e `RECTANGLE_LIST=0x08`, seguida de `VdSwap`/marcador `XE_SWAP`.
- Não é XEX upstream original e nunca pode satisfazer proveniência/trace autêntico M3.5 nem prova final M3.6.
- Expansão RECTANGLE_LIST desenvolvida em estágios: referência CPU, preflight, interpoladores, binding de 17 atributos, strips, readback, EDRAM persistente subset, resolve e writeback batch atômico para fixture.
- Limites: cobertura restrita ao estado/shaders/formatos exercitados. Não implica suporte geral a RECTANGLE_LIST nem a títulos arbitrários.
- Probe CI fixture registrado no Tracker: run 49967037693 aprovou subset guest e marcador XE_SWAP; não é prova de XEX upstream.
- A execução física local posterior na RX 580 comprovou readback e apresentação XE_SWAP da fixture, detalhada em M4.

### 7.7 M4 — primeiro frame guest em GPU física Linux
- Usuário executou `tools/m3/run_rect_probe_rx580.sh` no Fedora.
- Dispositivo: AMD Radeon RX 580 2048SP (RADV POLARIS10), vendor 0x1002.
- Log: `Vulkan XE_SWAP guest frame stats base=0x00440000 extent=1280x720 non_black_pixels=338400/921600`; hash `0x62D052F056551378`.
- Readback confirmou cantos RGB e fundo preto; um XE_SWAP aceito e frame guest 1280×720 apresentado; ring PM4 drenado RPTR=WPTR=982, sem stall.
- Marcador: `M3_RECTANGLE_LIST_RX580_OK`.
- Usuário observou padrão host inicial, transição para preto e forma colorida sobre fundo preto. Isso corresponde ao WSI host inicial seguido pelo frame guest fixture.
- M4 concluído para primeiro frame guest capturado/apresentado via XE_SWAP em GPU física. Não marca P30–P32 completos: fences, eventos, IRQ, device loss e outros subitens continuam próprios.

### 7.8 Scanout CRTC do XEX upstream autêntico
O estado mais recente de `GPU.md` (2026-12-17) registra uma prova distinta:
- Caminho CRTC usa relógio monotônico do kernel para modelar VBlank XSDK em 60 Hz.
- `ProcessTable::write_guest_bytes` observa `CRTC_FLIP_CONTROL.bit0` e encaminha superfície guest ao backend Vulkan.
- Scanout lê memória física guest, decodifica Xenos 2D-tiled BGRA8 (formato 6, swizzle `0x60A`), converte RGBA8 e apresenta via Xlib/Vulkan.
- XEX XSDK original: 5 frames aceitos, 0 falhas, 4 não pretos, hashes distintos; superfícies `0x00420000` e `0x007C0000`, pitch 1280, 1280×720. Log guest identifica triângulo com cores animadas.
- Isso comprova **scanout/present de superfície guest autêntica** no probe diagnóstico. Não comprova draw PM4 rasterizado, RT associado ao draw, EDRAM persistente, resolve de draw nem writeback da rasterização. Portanto não fecha M3.5/M3.6.
- CI Linux com Xvfb/lavapipe passou smoke Xlib/Vulkan, mas não substitui GPU física. Não assumir que o usuário executou teste físico CRTC do XEX upstream sem evidência explícita.

## 8. Estado ativo e checklist fixa M3

**M3 está dividido em dois blocos congelados. Não adicionar, remover, reordenar nem relaxar critérios.** A definição normativa completa está no Tracker.

### M3.5 — trace autêntico e estado guest de draw pronto para execução (6 itens)
1. Proveniência imutável do XEX upstream, URL/origem, identidade, SHA-256, comando e ambiente.
2. Execução autêntica reproduzível no probe Linux, com log bruto e resultado hashado; alcançar percurso GPU relevante. Scanout isolado não basta.
3. Capturar draw PM4 elegível e estado consumido: ring/RPTR/WPTR, primitiva/contagem/índices, vertex fetch/memória, VS/PS/constantes, RT regs (`RB_SURFACE_INFO`, `RB_COLOR_INFO`, `RB_MODECONTROL`), viewport/scissor e estado raster relevante.
4. Provar RT válido com base/formato/pitch/dimensões/alias e faixa guest válidos. Não inferir RT de scanout, framebuffer sintético ou defaults.
5. Comparar semântica com Canary e classificar divergências; produzir snapshot tipado, reproduzível e com proveniência por campo.
6. Gate automatizado com testes positivos/negativos para hash, draw, RT, shaders, geometria e origem guest dos dados.

Aceite M3.5: todos os seis itens; trace e snapshot do XEX upstream autêntico versionados como artefato/evidência.

### M3.6 — rasterização Vulkan guest fiel, EDRAM e writeback físico (9 itens)
1. Integrar dispatcher PM4 real ao snapshot M3.5 e bridge Vulkan; todos parâmetros derivados do guest.
2. Executar shaders/geometry guest observados com tradução SPIR-V e interpolação corretas; rejeitar estados/opcodes não cobertos.
3. RT e EDRAM persistentes, LOAD/STORE e endereçamento/tiling do estado observado.
4. Rasterizar em GPU física Linux com pipeline/viewport/scissor/depth/blend etc. exigidos pelo trace.
5. Resolver EDRAM para destino guest e validar readback (pixels cobertos/não cobertos, pitch, formato, tiling, endian) contra referência CPU independente.
6. Writeback físico atômico na memória guest real, com preflight/rollback e sem mutação parcial em falha.
7. Aposentar draw/avançar RPTR somente após submissão Vulkan concluída, readback validado e commit físico atômico; fences/IRQs apenas causalmente.
8. Diferencial de estado/pixels contra CPU e Canary; regressões positivas/negativas para estado, persistência, resolve, alias, rollback e sincronização.
9. Prova final repetível do mesmo XEX autêntico em GPU física Linux, com SHA do código/XEX, dispositivo, logs/readback/hash pixels e CI Linux verde, sem depender da fixture.

Aceite M3.6: todos os nove itens e prova física reproduzível do mesmo XEX autenticado em M3.5. Não declara suporte Xenos geral.

**Ordem obrigatória:** M3.5 inteiro → M3.6 inteiro. O próximo item ativo é M3.5.3. M3.6 não pode substituir o XEX original por fixture.

## 9. XEXs, proveniência e artefatos conhecidos

- **XEX upstream autêntico XSDK triangle**
  - SHA-256: `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`.
  - Tamanho anteriormente registrado: 413,696 bytes.
  - Execuções anteriores passaram inspeção XEX2/PE, mas falharam em capturar draw/RT elegível. Um probe histórico registrou `display: no display controller`, `xsdk_splash_show failed: 0xC00000BB`, `xsdk_present_open failed: 0xC00000BB`, guest exit 1. Outro observou draws sem superfície e ring não mapeado/sem draw pendente.
  - São resultados históricos. O scanout CRTC guest do XEX original em 7.8 é posterior, mas ainda não satisfaz draw PM4 com RT válido.
- **Fixture customizada XSDK RECTANGLE_LIST**
  - SHA-256: `f0acbdf54f511c3d30af1947eaf02bfed2bc2820e763b2ca0b06a085bd86bd4a`.
  - Tamanho: 413,696 bytes.
  - Artefato CI histórico ID `17141773230`, run `50109345259`.
  - Derivada do XSDK fixado, com RT explícito, shaders/geometria guest e RECTANGLE_LIST; não é upstream original.
- Scripts:
  - `tools/verify_xsdk_triangle_trace.py`: gate antigo para classificar draw candidato; exige hash/XEX2, draw com 3 vértices/triangle-list e `RB_SURFACE_INFO.surface_pitch > 0`. Candidato não prova EDRAM/pixels/writeback.
  - `tools/m3/run_rect_probe_rx580.sh`: prova física fixture RX580; auto-download de artefato aprovado quando XEX default local não corresponde.
- Não presumir que artefatos temporários/URLs locais continuam acessíveis. Consultar Actions/Tracker e validar hash antes de reutilizar.

## 9.1. M3.5.1 — proveniência do XEX upstream fixada (2026-12-17)

Esta seção registra a cadeia de identidade do executável original para que um agente futuro não precise inferir qual binário foi usado nem confundir o sample upstream com a fixture local.

### Fonte e identidade
- Projeto: [xenosworks/xsdk](https://github.com/xenosworks/xsdk).
- Revisão upstream imutável: `9e6de98f6b5d737bce0fecd2864edae94bdd2637`.
- Sample: `samples/triangle`.
- Caminho de saída no checkout upstream: `build/samples/triangle/triangle.xex`.
- Container: XEX2.
- Tamanho: 413,696 bytes.
- SHA-256 do executável: `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`.
- URL de origem: `https://github.com/xenosworks/xsdk/tree/9e6de98f6b5d737bce0fecd2864edae94bdd2637/samples/triangle`.
- URL do commit: `https://github.com/xenosworks/xsdk/commit/9e6de98f6b5d737bce0fecd2864edae94bdd2637`.

### Receita de build autenticada no histórico
A execução de build foi registrada em `.github/workflows/m3-xsdk-triangle-xex.yml` no commit Rust `25ba5f279662606eb1e04b103e5fbe04a9748058`. O workflow fez checkout do SDK no SHA acima, em runner `ubuntu-latest`, toolchain Rust `1.100.1`, instalou dependências de compilação Linux via APT e executou:
```bash
cd upstream-xsdk
bash tools/toolchain/build.sh
"${PREFIX}/bin/powerpc-xsdk-elf-gcc" --version

sudo apt-get install -y glslang-tools
make -j4 TOOLCHAIN="${XSDK_TOOLCHAIN}/bin/powerpc-xsdk-elf-"
make samples TOOLCHAIN="${XSDK_TOOLCHAIN}/bin/powerpc-xsdk-elf-"
```
Variáveis relevantes: `PREFIX=$GITHUB_WORKSPACE/xsdk-gcc`, `WORK=$GITHUB_WORKSPACE/xsdk-toolchain-work`, `JOBS=4`, `XSDK_TOOLCHAIN=$GITHUB_WORKSPACE/xsdk-gcc`, `XSDK_GLSLANG=/usr/bin/glslangValidator`. O workflow exigiu que o arquivo existisse, tivesse cabeçalho `XEX2` e imprimiu SHA-256 e tamanho.

### Execução do XEX e proveniência dos logs
- Artifact de build `m3-authentic-xsdk-triangle-provenance-linux`, ID `16947547214`, criado pelo run [49680294324](https://github.com/GaliardArt/xenia-rust/actions/runs/49680294324), commit Rust `25ba5f279662606eb1e04b103e5fbe04a9748058`.
- O artifact ZIP tinha SHA-256 `83b359f20ddb4cf31b57536f81edba6addcb13d115a699349905870b71bdaa00`; o XEX interno manteve SHA `5c0f...` acima. O artifact tem retenção temporária e expira; não tratar o ZIP como fonte primária permanente.
- Build do toolchain PPC e XEX concluídos com sucesso no job; a etapa de inspeção/probe terminou em falha porque o gate exigia draw pendente. Essa falha não invalida a proveniência do binário; tampouco pode ser relatada como probe gráfico aprovado.
- Comandos posteriores de inspeção/probe: `target/release/xenia-rust inspect-xex "$XEX"` e `target/release/xenia-rust probe-title "$XEX" --diagnostic-instruction-limit 10000000`. Para o probe CRTC Xlib/Vulkan foi usado limite `50000000`, `--diagnostic-trace-hot-loop --diagnostic-gpu-vulkan --diagnostic-gpu-present`, em Xvfb/lavapipe.
- Run [49610900045](https://github.com/GaliardArt/xenia-rust/actions/runs/49610900045) é uma execução autêntica de probe cuja inspeção passou, mas cujo gate de draw/RT falhou. Resultados CRTC posteriores registram scanout guest do mesmo hash, mas não satisfazem draw PM4 rasterizado.

### Estado epistemológico
- **Comprovado:** fonte upstream e commit fixos; identidade do sample; build Linux reproduzido em Actions; XEX2, tamanho e SHA-256; comandos de inspeção/probe; artefato e run rastreáveis.
- **Não comprovado por esta etapa:** draw PM4 elegível com RT válido, estado consumido completo, snapshot tipado, rasterização guest, EDRAM, resolve, readback ou writeback físico.
- **Aceite:** somente M3.5.1. Próximo item ativo: **M3.5.2 — execução autêntica reproduzível com captura bruta/hash e percurso GPU relevante**.

## 10. Questões técnicas e limites remanescentes

- M3.5: scanout autêntico observado, mas falta capturar draw PM4 elegível do XEX upstream com RT válido e snapshot completo.
- M3.6: fixture tem caminho RECTANGLE_LIST com readback/EDRAM/resolve/writeback subset, mas isso não substitui integração alimentada pelo snapshot autêntico nem aceite final no mesmo XEX.
- CRTC scanout usa modelagem HLE de VBlank XSDK; não alegar firmware Microsoft ou vblank físico Xbox.
- EDRAM/tile/format/MSAA e raster têm cobertura limitada. Não generalizar além do trace aceito.
- CRTC scanout de memória guest é caminho de display; draw PM4 com RT é caminho de rasterização. Evidências distintas.
- XE_SWAP da fixture não prova CRTC nem draw autêntico; scanout autêntico não prova raster PM4.
- P30–P32 permanecem desmarcados na checklist P01–P36; M4 concluído não autoriza marcar pacotes parcialmente cobertos.
- M5/M6 não são prioridade ativa enquanto M3.5/M3.6 estiverem em execução, salvo instrução explícita e fluxo isolado autorizado.

## 11. Fluxo de retomada para qualquer novo agente

1. Ler `Rules.md`, `CONTRATO_EXECUCAO.md`, `TRACKER.md` (M3.5/M3.6 e histórico recente) e `GPU.md`.
2. Confirmar branch `rust-rewrite`, HEAD e working tree antes de alterar. Nunca usar `master`.
3. Confirmar Actions do SHA que será validado; não confiar em run antigo ou memória.
4. Objetivo ativo: **M3.5.5 — comparar com o Canary, classificar divergências e produzir o snapshot tipado** (3.5.3 e 3.5.4 concluídos em 2026-12-17; runs `50204835585` e `50206971416`).
5. M3.5.1 e M3.5.2 foram concluídos: proveniência imutável e execução autêntica com captura PM4 reproduzível estão registradas nas seções 9.1 e no histórico de 2026-12-17. Não reabrir sem evidência de divergência.
6. Continuar M3.5 pela sequência fixa a partir de 3.5.3. Não iniciar M3.6 antes do aceite integral de M3.5.
7. Executar testes Linux, revisar diff, integrar unidade funcional coesa sem microcommits, acompanhar Actions e atualizar Tracker.
8. Reportar no formato de `Rules.md`. Botão Prosseguir somente quando não houver bloqueio ou validação pendente.

## 12. Fontes internas prioritárias

- [TRACKER](TRACKER.md) — status e checklist.
- [Rules](Rules.md) — procedimento obrigatório.
- [Contrato](CONTRATO_EXECUCAO.md) — invariantes.
- [GPU](GPU.md) — estado técnico/histórico GPU.
- [CPU](CPU.md) e [KERNEL](KERNEL.md) — estado dos subsistemas.
- [CHANGELOG](CHANGELOG.md) — decisões e entregas por marco.
- [README](../README.md) — estrutura e build.
- Histórico completo e detalhes de cada tarefa/commit devem ser consultados no Git e Tracker, não inferidos deste resumo.


## 2026-12-17 — retomada M3.5.2 e selagem de evidência

- A Actions do commit `49304d9ef88d6ce93c924b69afd2c8f7def5d2a8` foi consultada novamente e terminou **success**: run `50126476238`, incluindo o job Linux, workspace tests, SPIR-V validation e Xlib Vulkan WSI smoke sob Xvfb/lavapipe. Isso valida aquele SHA, não qualquer commit posterior.
- Inspeção do workflow atual revelou que ele já executava o XEX upstream com logs brutos, mas só exigia sinais de display/scanout e permitia que o resumo de draws surface-less fosse zero. Isso não era um gate suficiente para demonstrar percurso PM4.
- A alteração coesa em `.github/workflows/m3-xsdk-display-probe.yml` adiciona um gate positivo que exige `count>0` e `captured>0` no resumo de draws PM4 surface-less concluídos, sem chamar isso de draw com RT. Também cria manifesto com SHA de código/XEX, branch, ambiente, Rust, ICD e comandos, mais `sha256sum` dos logs brutos, PPM e XEX que existirem. O manifesto e checksums são anexados ao artifact.
- O probe continua usando XEX upstream imutável: SDK `xenosworks/xsdk` commit `9e6de98f6b5d737bce0fecd2864edae94bdd2637`; XEX2 de 413696 bytes; SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`.
- **Classificação:** PM4 surface-less concluído + scanout CRTC é evidência de execução autêntica chegando ao percurso de command processor/GPU; não é draw elegível, RT válido, rasterização, EDRAM ou writeback. A checklist fixa M3.5 não foi alterada e 3.5.2 permanece aberto até a execução instrumentada passar e seus artefatos serem inspecionados.
- **Retomada:** verificar o novo commit e Actions do mesmo SHA; após sucesso, inspecionar manifesto, checksum e logs do artifact. Se o gate falhar, usar a evidência bruta para localizar por que o PM4 surface-less não foi capturado, sem relaxar o gate. Só então decidir o próximo passo dentro de 3.5.2.


## 2026-12-17 — fechamento de M3.5.2 e retomada M3.5.3

- HEAD validado no início desta entrega: `f23b53869231c872c2445d7eb2c0f559c5a08698`, branch `rust-rewrite`; Actions run `50129937966` concluiu success para esse SHA. Job `authentic-display-probe` e todos os passos, inclusive geração/selagem de evidência e upload, concluíram success.
- Artifact baixado e inspecionado: `m3-authentic-display-mmio-probe-linux.zip`, ID `17149929344`, ZIP SHA-256 informado pela API `b111088fc2f84ad3db52a76ca458fa5e9d868340c18cdcca6e6d94afa4db7bd9`. Conteúdo: `m3-inspect.log`, `m3-display-probe.log`, `m3-window-probe.log`, `m3-guest-scanout.ppm`, `m3-evidence-manifest.txt`, `m3-evidence.sha256` e XEX upstream.
- Manifesto: `code_sha=f23b53869231c872c2445d7eb2c0f559c5a08698`; branch `rust-rewrite`; XEX SHA esperado/real idênticos `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`; Linux runner; Rust `1.100.1`; comandos explícitos; SHA-256 individuais de todos os arquivos relevantes.
- Log autêntico: ring físico `0x00000000`, RPTR/WPTR observados em 862; 214 pacotes executados, 862 DWORDs submetidos; VS 24 DWORDs e PS 9 DWORDs; 24 draws surface-less capturados, `truncated=false`, `stalled=None`. Gate confirma `count=24 captured=24`. Scanout Vulkan teve 5 aceites e 0 falhas.
- **Fato comprovado:** XEX upstream alcançou o caminho de command processor/PM4, além do caminho CRTC/scanout; M3.5.2 aceito. **Não comprovado:** draw elegível com RT, rasterização guest, EDRAM, resolve ou writeback. Os 24 draws têm `mode=0x4`, `surface=0`, `color=0`, `pitch=0`; não converter esses comandos em prova de RT.
- Atualização normativa: M3.5.2 marcado concluído no Tracker; checklist fixa preservada. Próximo item ativo: M3.5.3 — encontrar/capturar primeiro draw elegível e estado guest completo. M3.5.4 depende de RT válido demonstrado; M3.6 continua bloqueado pela ordem fixa.
- Checksums internos do artifact foram conferidos pela inspeção do ZIP; manifesto declara explicitamente que o resultado não prova draw com RT nem rasterização.


## Atualização de contexto — M3.5.3, proveniência do scanout e continuação do XEX (2026-12-17)

Estado confirmado no branch `rust-rewrite`:

- M3.5.2 foi validado no commit `5ed235cfd01d22ae4c58124bf907a83eb7e5071a`; Rust Linux CI e o probe de display concluíram com sucesso. Os 24 draws capturados continuam sendo point-list de um índice, sem RT.
- O XEX autêntico continua idêntico ao upstream: SHA-256 `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`. Não substituir, recompilar, patchar ou alterar o XEX para obter o draw.
- A captura de 50M de instruções mostrou o logo `Vulkan4xenon` no PPM. O XSDK `src/splash.c` cria esse conteúdo por gravações de CPU em buffers GPU e usa `xsdk_display_show` para scanout. A amostra de escrita guest `PC=0x8204395C` aponta para endereços físicos dentro do buffer de imagem. O trace agrega também outras gravações do aperture; não inferir número exato de frames só pelo total.
- O splash é chamado antes do loop de desenho em `samples/triangle/main.c`. A mensagem de banner `triangle: a triangle whose colours move round once a second` é impressa antes de `xsdk_splash_show(2000)`; ela não prova que o triângulo foi desenhado.
- A execução estendida de 300M, commit de probe `e457933`, chegou a 141.906.130 instruções e parou no import não implementado `xam.xex` ordinal `0x0191`, `XamInputGetState`, em `PC=0x820303B0`, `LR=0x82030C9C`. O segundo caminho de display já havia sido aberto e o último scanout capturado era preto em `0x007E0000`; o primeiro draw do triângulo vem depois da consulta de input.
- Foi implementado `XamInputGetState` como retorno `ERROR_DEVICE_NOT_CONNECTED=0x48F`, pois este runtime não tem provider de controle conectado. O shim não escreve estado sintético. Teste verifica resolução do ordinal, retorno e preservação do buffer do guest.
- O trace de CPU writes é opt-in e limitado: PC da instrução, endereço físico relativo ao alias `0xA0000000`, tamanho e FNV-1a64; mantém 32 amostras iniciais e 96 amostras periódicas recentes. O probe executa 5M instruções single-step e depois quanta de até 1024 instruções, sem alterar o XEX.
- O Rust Linux CI do commit `f5032738a17f4cf230266eee9b284bc96052c435` passou formatação, Clippy, testes do workspace, validação SPIR-V e smoke Vulkan/Xvfb/lavapipe.

**Próximo objetivo obrigatório:** inspecionar o probe M3 que inclui `XamInputGetState`; capturar o primeiro `TRIANGLE_LIST` real do sample, seu estado completo de render target e os registradores PM4 que o precedem. Não aceitar scanout do splash ou framebuffer preto como draw. M3.5.3 permanece aberto; M3.6 continua bloqueada até o aceite integral de M3.5.


## Atualização de contexto — eficiência do probe autêntico M3 (2026-12-17)

A investigação do workflow `M3 authentic triangle display MMIO trace (reuse verified XEX)` confirmou que o cache Rust estava efetivamente positivo: `Swatinem/rust-cache@v2` reportou `full match: true`, restaurando aproximadamente 19 MiB; a compilação Release terminou em cerca de 10 segundos. Portanto, os cancelamentos não eram causados por cache frio nem por compilação. As execuções `50145512262` e `50145584432` foram canceladas pelo limite de 30 minutos durante o passo de execução do XEX com Vulkan.

O artefato parcial de `50146500850` mostrou que a execução alcançou aproximadamente 226,6 milhões de instruções antes do cancelamento. A partir de cerca de 141,9 milhões, os checkpoints repetem `PC=0x82048640`, com `SP=0x10FD20` estável; o guest permanece no mesmo ponto de controle por dezenas de milhões de instruções. Não foram capturados draws PM4 adicionais (`M3 surface-less draw` count zero no log parcial). O scanout CRTC, por outro lado, produziu frames não pretos com hashes variáveis; isso continua sendo evidência de scanout, não de rasterização PM4.

Para evitar repetir uma execução de 30 minutos sem progresso observável, o CLI `probe-title` e o workflow foram ajustados em `rust-rewrite`: single-step limitado aos primeiros 100.000 passos, depois quanta de até 8.192 instruções, mantendo despacho de traps por instrução; limite do probe Vulkan reduzido para 143.000.000 instruções; timeout do job reduzido para 12 minutos. O probe de 5.000.000 instruções da validação HLE preliminar permanece separado e inalterado. O manifesto do artefato registra a nova política. O cache continua habilitado via `Swatinem/rust-cache@v2`.

**Estado após ajuste:** a alteração foi commitada, mas precisa de CI e artefato novos para validar tempo real e confirmar se a política em quanta maiores preserva todas as observações esperadas. O XEX original e seu SHA-256 permanecem inalterados; `master` permanece intocada. O loop estável em `0x82048640` é um bloqueio de execução guest a investigar separadamente; não deve ser disfarçado como conclusão do draw triangular nem como rasterização.


## Atualização de contexto — primeiro TRIANGLE_LIST autêntico e diagnóstico do loop guest (2026-12-17)

O probe M3 otimizado `50152725627` concluiu com sucesso dentro do novo limite; o probe posterior `50152843201` também concluiu com sucesso. O artefato `17162567171` preserva o XEX original e confirma SHA-256 esperado/real `5c0f9c2623e8fbf37e0989661282731fea4ac028d11b6390be3dc1584e4f9e90`.

**Novo marco de evidência:** após o shim correto de `XamInputGetState`, o XEX alcança um draw decodificado como `primitive_type=4` (TRIANGLE_LIST), `index_count=3`, fonte `AutoIndex`, com VS de 24 dwords e PS de 9 dwords. O estado observado inclui `RB_SURFACE_INFO=0x14000500`, `RB_COLOR_INFO=0x000002D0`, `RB_MODECONTROL=4`, `RB_COLOR_MASK=0xF`, `RB_COPY_DEST_PITCH=0x00100300`; isso ainda não basta para declarar RT validado nem rasterização. O command processor permanece bloqueado no parent `INDIRECT_BUFFER` em RPTR 873 (`header=0xC0013F00`, base 0x00020000, length 0xEA dwords), com `DrawBackendRejected { error: UnsupportedState }`. O resumo retém 48 surface-less point draws anteriores, mas eles não são o triangle.

O guest chega a PC `0x82048640` após aproximadamente 142 M instruções e repete o mesmo PC/SP (`SP=0x10FD20`) nos checkpoints seguintes, até o limite de 143 M. O scanout CRTC aceitou uma solicitação para `0x007E0000`, pitch 1280, 1280x720, mas o frame observado nesse artefato é totalmente preto (`non_black_pixels=0`); não há apresentação PM4 aceita (`gpu presentation accepted=0`). Portanto o loop é um provável caminho de espera/consulta após a falta de progresso do command processor, ainda não classificado sem trace de instruções.

Para diagnosticar sem reexecutar 142 M passos em single-step, foi adicionado trace adaptativo: quando `--diagnostic-trace-hot-loop` está ativo e o PC do guest alcança `0x82048640` numa fronteira de quantum, o CLI passa a single-step nesse PC e captura 128 instruções com PC/opcode/LR/CTR/XER/CR/GPR e lead-in. O workflow M3 autêntico agora ativa essa flag. O código e o workflow estão em validação nos runs `50165595357` e `50165596878`; o CI Linux está no run `50165596885`.

**Próximo objetivo:** usar o trace para identificar a instrução/condição do loop e a variável ou status consultado; em paralelo detalhar qual preflight do draw resulta no `UnsupportedState` genérico. Corrigir a causa real (estado GPU/HLE/semântica do loop) com teste regressivo. Não forçar RPTR, não simular conclusão de draw e não declarar rasterização até haver RT autenticado e readback coerente. M3.6 continua bloqueada.


### Ajuste da instrumentação do loop guest — captura única (2026-12-17)

Na revisão da própria instrumentação adaptativa, foi detectado um problema: como o PC `0x82048640` é recorrente, a condição inicial rearmava a captura de 128 instruções toda vez que o loop retornava ao endereço, mantendo o emulador em single-step e tornando o probe novamente lento. Corrigido com `guest_loop_trace_captured`: o primeiro encontro captura exatamente uma janela de 128 instruções; depois o CLI retorna aos quanta de 8.192. O flag `hot_trace_remaining > 0` mantém single-step durante toda a janela, mesmo quando o PC muda entre instruções. Commit `fbab05485893d58698d920875ec8ce72dee1f79d`; aguardar CI e novo artefato para validar.

Também foram substituídos retornos genéricos `UnsupportedState` em `execute_guest_first_full_overwrite` por `UnsupportedStateAt` com rótulos distintos para writeback, binding existente, copy pitch, extent, EDRAM target, superfície, raster, máscara, cor de referência, execução/readback e staging EDRAM. Isso é instrumentação diagnóstica sem mudança de política de aceitação ou efeitos de memória; o próximo artefato deve identificar a validação exata que rejeita o primeiro TRIANGLE_LIST.


### Correção de dimensão do RT do primeiro TRIANGLE_LIST (2026-12-17)

A análise dos registradores do primeiro draw revelou uma inconsistência concreta no bootstrap triangular: `RB_SURFACE_INFO=0x14000500` codifica largura `0x500=1280`; `PA_CL_VPORT_YSCALE=0xC3B40000` (-360) e `PA_CL_VPORT_YOFFSET=0x43B40000` (360), com VTE `0x43F`, definem viewport vertical de 720 pixels. Já `RB_COPY_DEST_PITCH=0x00100300` é outro estado (copy/resolve destination), que o código antigo interpretava incorretamente como 768x16 e ainda limitava a 1024x1024. O helper `decode_guest_render_target_extent` já deriva a extensão real de `RB_SURFACE_INFO` + viewport/scissor e valida tamanho/memória. Corrigido `execute_guest_first_full_overwrite` para usar esse helper e remover o limite artificial de 1024, alinhando com o bootstrap `RECTANGLE_LIST`. Isso é uma correção de interpretação de estado, não uma autorização de rasterização: as validações de superfície, raster, referência de cor, cobertura/readback e commit atômico continuam exigidas. Commits `efbd8382839d7b29c47ce51419a731e6d8ec2726` e `ca42ccd022e44b564a045e5779bed2648e1d11f5`; aguardar CI e novo artefato M3 para comprovar o próximo gate.


### Retificação do diagnóstico de PC 0x82048640 e novo trace pós-startup (2026-12-17)

A captura inicial de `0x82048640` em 30,763,586 instruções não era o loop do título: o trace mostrou uma sequência de retorno PPC (`lwz r0,0x64(r1)`, `addi r1,r1,0x60`, `mtlr r0`, `blr`) que retorna a `0x82043B64`, seguida do caller em `0x82043A08`. Isso corresponde ao caminho de espera usado pelo splash (`xsdk_splash_show` chama `xsdk_thread_sleep`, que usa `KeDelayExecutionThread`), antes do GPU open e da execução do loop de frames. Portanto, a primeira captura não classifica o stall do loop de desenho. O mesmo PC volta a aparecer em checkpoints de 142 M instruções, mas a captura antiga não descreve essa segunda ocorrência. O CLI foi alterado para ignorar ocorrências antes de 100 M e capturar uma única janela de 128 instruções no primeiro encontro pós-100 M; depois volta ao batching de 8192. O workflow e o manifest foram ajustados para registrar explicitamente a flag e as políticas de trace.

O artefato `17169390801` (commit `c927779b`) confirma SHA original do XEX e mostra: primeiro draw real `TRIANGLE_LIST` com 3 índices; ring parent estacionado no `INDIRECT_BUFFER` RPTR 873 (`C0013F00`); shader VS 24 dwords e PS 9 dwords; estado `RB_SURFACE_INFO=0x14000500`, `RB_COLOR_INFO=0x2D0`, mask `0xF`, mode 4. Ainda há `DrawBackendRejected(UnsupportedState)`. Os vários frames CRTC com pixels não pretos e hashes diferentes pertencem ao caminho de scanout/memória e não demonstram PM4 rasterização; o PPM final do artefato é preto. PM4 presentation accepted continua zero. O gate de workflow de scanout, portanto, valida apenas que o CRTC lê buffers com conteúdo variável, não que o triângulo foi desenhado.

Foi localizado outro motivo para a mensagem genérica: `map_preflight_error` colapsava quase todas as variantes de `GuestDrawPreflightError` em `UnsupportedState`. O mapeamento agora conserva categorias distintas (`preflight-vertex-shader-decode`, `preflight-pixel-shader-decode`, `preflight-vertex-translation`, `preflight-pixel-translation`, `preflight-spirv-validation`, `preflight-vertex-fetch-translation`, `preflight-texture-fetch`, etc.). A asserção unitária foi atualizada para a nova variante. Commits de instrumentação/correção: `8c902984`, `8243168e`, `dfa0721b`, `265865f1`, `9fc60ca3`, `b05de922`, `31565eae`, `76cfb63f`; a CI ainda está sendo revalidada após correções de sintaxe/rustfmt. O commit `c927779b` teve probe M3 success, mas Rust CI failure apenas por rustfmt; o commit intermediário `31565eae` falhou em compilação por vírgula ausente no match arm, corrigida em `76cfb63f`.

**Próximo objetivo:** obter o novo artefato do trace pós-100 M e o erro categorizado do preflight; localizar o bloqueio do loop de apresentação com PC/LR/registradores. Não confundir a espera do splash com o loop principal. Não forçar RPTR/fence, nem inferir rasterização do CRTC. M3.6 permanece bloqueada.


### Diagnóstico conclusivo: `0x82048640` = `sleep()` genérico; triângulo rejeitado no gate in-IB `ib-draw-no-host-target` (2026-12-17)

**Origem da tarefa.** O agente anterior (ChatGPT) deixou como pendência: "o novo artefato precisa revelar se 0x82048640 é realmente o ponto de espera após a inicialização e qual etapa do preflight rejeita o primeiro triângulo". Nesta sessão (Claude Code), o artifact do run `50179547010` (commit `5dc0e78f`, probe M3 success, Rust CI `50179546992` success) foi baixado e conferido (`sha256sum -c` OK; XEX SHA-256 esperado = real).

**O que o artifact de `5dc0e78f` mostrou (e por que não respondia às perguntas).**
- A janela "pós-100M" foi capturada em 100.062.737 instruções, mas ainda no splash: loop de endereçamento tiled em `0x82043A08..0x82043B14` chamando `0x82042980`, típico de `draw_logo`. O splash dura até ~141,9 M instruções neste runtime, então o limiar de 100 M não separava o splash do loop principal.
- O erro continuou `UnsupportedState` genérico, apesar dos rótulos em `execute_guest_first_full_overwrite` e da correção de `map_preflight_error`.

**Fato 1 — por que o rótulo não aparecia.** O TRIANGLE_LIST está dentro do `INDIRECT_BUFFER` (parent RPTR 873). Em `rust/xenia-core/src/gpu.rs` (~2410), draws in-IB chamam `renderer.execute_draw_with_physical_memory_only`, cujo default chama `execute_draw_with_physical_memory`. Em `rust/xenia-vulkan/src/gpu_draw_bridge.rs`, essa função, para tipos diferentes de 1 (point) e 8 (rect), é um caminho diagnóstico: (a) exige `renderer.offscreen_target_extent()`, um alvo Vulkan host-only criado somente por `create_offscreen_target` nos caminhos RECTANGLE_LIST/first-overwrite; (b) valida raster, máscara RT0, EDRAM, superfície, coerência e preflight de fetch/shader; e (c) termina **sempre** em erro. Os rótulos anteriores estavam em `execute_draw_with_physical_memory_and_rptr` → `execute_guest_first_full_overwrite`, usado apenas por draws diretos no ring, nunca por este triângulo. Agora todos os retornos do caminho in-IB têm rótulos: `ib-draw-no-host-target`, `ib-draw-raster`, `ib-draw-color-mask`, `ib-draw-edram-target`, `ib-draw-surface`, `ib-draw-surface-address` e `ib-draw-no-completion-route` (o último significa "todos os gates passaram, mas não há rota de conclusão").

**Fato 2 — resultado na GPU física.** Execução local Fedora, RX 580 2048SP RADV POLARIS10 (`0x1002:0x6FDF`), binário release do working tree (`5dc0e78f` + esta entrega), XEX do artifact, comando `target/release/xenia-rust probe-title XEX --diagnostic-instruction-limit 143000000 --diagnostic-gpu-vulkan --diagnostic-trace-hot-loop` (sem `--diagnostic-gpu-present`), 2 min 05 s de wall clock, ~60 MB RSS. Log SHA-256 `20410a5d65e552a4355201069f78580cb104b4e5b465180486a992d76cb53490` (scratchpad local, não versionado; o CI do próximo commit deve reproduzir). Resultado: `stalled=Some(DrawBackendRejected { read_index: 873, header: 3221307136, error: UnsupportedStateAt("ib-draw-no-host-target") })`. Como nenhum RECTANGLE_LIST ou first-overwrite foi executado antes (só 48 point draws surface-less), não existe alvo host. Shaders, fetch e RT do draw não chegam a ser avaliados por esse caminho.

**Fato 3 — identidade de `0x82048640`.** Imagem PE reconstruída do XEX (sem criptografia, compressão basic, blocos `(0x2B000 dados, 0x5000 zeros)`, `(0x38000, 0x8000)`, `(0x1000, 0)`, a partir do offset de arquivo `0x1000`). `0x82048618` é `xsdk_thread_sleep(ms)`: `r9=(u32)r3*-10000`; `std r9,0x50(r1)`; `r3=1` (UserMode); `r4=0`; `r5=&intervalo`; `bl 0x82030020`. O thunk `0x82030020` contém o registro `0x0101005A` → `xboxkrnl` ordinal `0x5A` = `KeDelayExecutionThread` (o próprio log registra `syscall LEV2 at pc=0x82030020 ... ordinal=0x005A`). `0x82048640` é o endereço de retorno desse `bl`, com 19 chamadores no binário. Como cada quantum termina no syscall, os checkpoints de progresso sempre caem nesse PC, inclusive no splash (caller `0x82043B60`) e no loop principal. Logo, **não** é "o ponto de espera após a inicialização"; o PC sozinho não identifica o chamador.

**Fato 4 — quem espera e por quê.** Novo diagnóstico genérico no `probe-title`: quando dois checkpoints de 100 k repetem PC e SP, o CLI percorre a back-chain PPC32 SysV (`[sp]` = frame do chamador; LR salvo em `[frame_do_chamador+4]`) e imprime `stall backtrace ... returns=[...]` uma vez por cadeia distinta (máx. 8). Com `--diagnostic-trace-hot-loop`, ele também captura uma janela single-step de 128 instruções (máx. 4). Em 142.100.038 instruções: `pc=0x82048640 sp=0x0010FD20 returns=[0x820432A0,0x82030CCC,0x820311FC,0x00000000]`. Por desmontagem, `0x820432A0` é o retorno do `bl sleep` em `0x8204329C`, dentro de `xsdk_present_begin` (`0x820431DC`). A identificação se apoia em `lbz 0x70` = `assert(present.open)`, `release_splash` inline (offsets `0x71`, `0x180`, `0x184`, `0x198`, chamando `xsdk_splash_free` em `0x82043DA0`), `clock_gettime(4, &start)` em `0x82034200`, `mulli r29,r4,1000` e nas constantes de `elapsed_us`. A janela mostra `0x820432A0 lwz r9,0x180(r30)` com `r30=0x8207F578` (struct `present`): `r9=0` → **`present.flipped=0`**; `add. r9,r9,r31` → `-1` → loop continua. `clock_gettime` usa `mftb` e retorna `tv_sec=2`, por isso o timeout de 5000 ms (`BEGIN_TIMEOUT_MS`) ainda não foi atingido em 143 M. Também foi observado um stall curto em 139,2 M (`pc=0x82042F8C`, `returns=[0x82030BA0,...]`), antes do loop; ele não foi classificado porque não bloqueia.

**Cadeia causal (fonte XSDK `9e6de98`, `samples/triangle/main.c` e `src/present.c`).** `run()`: frame 0 → `xsdk_present_begin` (needed=0, sem espera) → `draw()` enfileira TRIANGLE_LIST + resolve no IB → `xsdk_present_end` grava `fences[0]`. Frame 1 → `XamInputGetState` → `xsdk_present_begin` (BUFFERS=2 → needed=1) espera `present.flipped>=1`. `flipped` só incrementa em `on_interrupt` (vblank) quando `xsdk_gpu_fence_done(fences[0])`. A fence 0 depende de o CP retirar o IB em RPTR 873, que está rejeitado. **Conclusão:** o stall do guest é consequência direta da rejeição do draw in-IB, não um bug independente de CPU/kernel. Não "consertar" o loop com fence/flip artificial.

**Hipóteses descartadas.** (a) "`0x82048640` é um loop de polling de fence/evento específico": descartada, é um `sleep` genérico. (b) "o erro vem de shader decode/translation/SPIR-V": descartada para este draw, porque o gate host-target falha antes de qualquer preflight de shader. (c) "a primeira captura pós-100 M descreve o loop principal": descartada, ainda era o splash.

**Testes.** Novo teste `indirect_triangle_without_host_target_reports_first_gate_and_writes_nothing`: estado do triângulo autêntico, sem alvo host; espera `ib-draw-no-host-target` via `execute_draw_with_physical_memory` e via o adaptador core `execute_draw_with_physical_memory_only`; verifica que memória, EDRAM e binding não mudam. Corrigido `physical_pm4_rejects_unhandled_raster_state_without_guest_writeback`, que **já falhava em GPU física no HEAD** (esperava `UnsupportedState` genérico, mas o caminho com RPTR retornava `draw-rb-modecontrol`; o CI não percebia porque pula testes sem dispositivo Vulkan). Duas outras falhas pré-existentes em GPU física foram registradas no Backlog do Tracker, sem correção (fora do escopo).

**Validação local desta entrega.** `cargo fmt --all -- --check` OK; `cargo build --release --workspace` sem warnings; `cargo test --workspace --all-targets`: xenia-core 564/564, xenia-rust 1/1, xenia-vulkan 237 ok + 2 falhas pré-existentes. **Clippy não executado localmente:** o Rust do Fedora (1.100.0) não tem clippy nem rustup; o toolchain fixado é 1.100.1. Depende do CI.

**Próximo passo (dentro de M3.5.3).** O draw elegível está identificado (TRIANGLE_LIST, 3 índices AutoIndex, IB em RPTR 873, `RB_SURFACE_INFO=0x14000500`, `RB_COLOR_INFO=0x2D0`, mode 4, máscara `0xF`). Falta registrar o snapshot completo do estado consumido: vertex fetch constants + bytes do vertex buffer, constantes ALU/literais VS/PS, viewport/scissor/VTE, RB_* e ring/RPTR/WPTR. Isso pode ser feito com o draw pendente (`pending_draw_diagnostic`), sem rasterizar. A rota in-IB de conclusão para TRIANGLE_LIST, com extensão derivada dos registradores guest e não de alvo host, pertence a M3.6.1 e não pode começar antes do aceite de M3.5.



### Atualização: dump de vertex fetch e achado dos shaders não traduzidos (2026-12-17)

Pergunta do usuário: "o próximo passo aproxima do objetivo da M3.5.3?". Resposta corrigida: o dump já existente (`first-draw reg[...]`, shaders, ring) cobria a maior parte do estado; faltavam apenas os **bytes do vertex buffer**. Foi adicionado em `rust/xenia-cli/src/main.rs` a decodificação dos fetch constants de vértice (32 grupos × 3 slots em `0x4800`, tipo 3 em dword0 bits 0..1, endereço = `dword0 & !3`, tamanho = `(dword1>>2) & 0x3FFFFFF` dwords, até 64 dwords) e leitura da memória física guest via `read_phys_word`. Nenhum valor é sintetizado. Resultado local: slot 95, `0x430000`, 15 dwords, vértices do `main.c` frame 0 (ver TRACKER). WPTR (954) e RPTR (873) já saíam no log.

**Descoberta relevante e fácil de perder:** `M2 first-vertex/first-pixel rejected reason=UnsupportedMicrocode` e o inventário (`uploads=6 unique=4 unsupported=2`) significam que o VS e o PS do **triângulo** (uploads seq 5 e 4, RPTR 873) não são traduzidos pelo tradutor Xenos→SPIR-V atual, ao contrário dos shaders de M2 (uploads 0–3, RPTR 61/88, RECTANGLE_LIST/ponto). O PS do triângulo (9 dwords) começa `0x00000000 0x2001C400 0x22000000 0xC8888000 …`. Isto é pré-requisito do M3.6.2 e independe do gate `ib-draw-no-host-target`. Hipótese não testada: o tradutor não cobre o formato de instrução ALU/fetch usado para interpolar a cor do vértice. Próximo ponto de retomada: confirmar o aceite de 3.5.3 no artefato do CI; depois 3.5.4 (RT válido a partir de registradores/memória e comparação com Canary).


**2026-12-17 — M3.5.3 CONCLUÍDO** (evidência: run `50204835585`, commit `7f7f57cc`). Próximo: 3.5.4. Lembrar que os shaders VS/PS do triângulo ainda não são traduzíveis (ver acima) e que o gate in-IB `ib-draw-no-host-target` é o primeiro bloqueio de M3.6.1.


### M3.5.4 — RT válido derivado de registradores e memória guest (2026-12-17)

**Pergunta do critério:** base/formato/pitch/dimensões/alias/faixa válidos, sem inferir RT de scanout, superfície sintética ou estado default. **Abordagem escolhida:** a base do RT é EDRAM e só o *resolve* (posterior ao draw, no mesmo IB) nomeia memória guest. Em vez de olhar só o registrador capturado do draw, o IB inteiro (234 dwords) foi decodificado e as escritas de registrador replayadas. Alternativas descartadas: (a) validar `RB_COPY_*` do estado do draw — estão zerados nessa hora, pois o resolve vem depois; (b) inferir o destino do scanout CRTC — proibido pelo critério e inconsistente (scanout em `0x420000`); (c) reaproveitar `validate_guest_pm4_copy_target` como está — rejeita o resolve real (ver divergência abaixo).

**IB decodificado (frame 0, dwords):** `[0]` MakeCoherent do vertex buffer (`COHER_SIZE_HOST=0x1000`, `COHER_BASE_HOST=0x430000`); `[20]` estado de depth/color/modecontrol (`RB_MODECONTROL=4`); `[34]` `RB_SURFACE_INFO/COLOR_INFO/DEPTH_INFO`; `[52]` viewport; `[62..67]` upload de PS/VS; `[72]` fetch constant do vertex buffer; `[83]` `DRAW_INDX_2 0x00030084` (o triângulo); `[89..]` MakeCoherent do resolve; `[100]` repete surface/color; `[117]` `RB_COPY_CONTROL..INFO`; `[125/127]` clear color `0xFF202020` (`CLEAR_ARGB` do `main.c`); `[129]` `RB_MODECONTROL=6`; `[185]` `DRAW_INDX_2 0x00030088` (RECTANGLE_LIST do resolve); `[193]` MakeCoherent `base=0x440000 size=0x398000`; `[230]` outro draw (estado do frame seguinte).

**Fatos comprovados (RX 580, log SHA-256 `10a8edd3…ad83a`):** `M3.5.4 rt-evidence VALID`, com todos os campos da tabela do Tracker. O tamanho de MakeCoherent (`0x398000 = 1280×736×4`) é um dado **independente do nosso código** que coincide com o footprint tiled calculado por `GuestColorSurface::footprint_end`. A região do destino é uma alocação exclusiva `[0x440000,0x7E0000)` (o alocador do kernel é `map_first_fit`, logo regiões vivas não se sobrepõem por construção); o vertex buffer está em outra `[0x430000,0x440000)`.

**Correção:** `0x00100300` é `RB_COPY_CONTROL`, não `RB_COPY_DEST_PITCH` (que é `0x02D00500`). Entradas anteriores deste arquivo e do Tracker que usam o nome errado devem ser lidas com essa correção; a lógica da correção de extent não muda.

**Divergência de nosso subconjunto vs guest/Canary (classificar em 3.5.5):** nosso `decode_copy_destination` exige `control==0`; o guest usa `copy_command=kConvert` + `color_clear` + `depth_clear`. Canary (`registers.h`: `copy_command` bits 20–21; `color_clear_enable` bit 8; `depth_clear_enable` bit 9; `copy_dest_swap` bit 24) trata isso como resolve com conversão e clear. Não implementado; é parte de M3.6.5. **Não confundir:** o clear do resolve não prova nada sobre o draw do triângulo; apenas prepara o próximo frame.

**Hipóteses/pontos em aberto:** (1) o scanout de `0x420000` 1280×720 não cabe na região `[0x420000,0x430000)` — causa não investigada, possivelmente o scanout usa outro pitch/tamanho no splash; (2) as `UnsupportedMicrocode` do VS/PS do triângulo (ver seção anterior) bloqueiam M3.6.2; (3) a comparação com o Canary foi só por leitura de fonte.

**Ponto de retomada:** confirmar o artefato do CI (linha `M3.5.4 rt-evidence VALID`) e marcar 3.5.4; depois **3.5.5** — comparar campos relevantes com o Canary, classificar divergências (incluindo `kConvert`+clear) e produzir snapshot tipado consumido pela bridge preservando a proveniência de cada campo. O módulo `guest_rt_evidence` já separa os campos por origem e é o ponto de partida natural para esse snapshot.

**2026-12-17 — M3.5.4 CONCLUÍDO** (commit `81e8fbf6`, run `50206971416`: o CI reproduz o `VALID` da RX 580). Próximo: 3.5.5.

### M3.5.5 — Canary + snapshot tipado do primeiro TRIANGLE_LIST (2026-12-17; CONCLUÍDO, CI 50210783353)

- Região do resolve vem dos 3 vértices do RECTANGLE_LIST em fetch constant 0 (physical `0x10400`, 6 dwords), não do pitch/altura de destino. `canary_resolve_rect` reproduz `GetResolveInfo`; resultado `0,0→1280×720`, igual ao assumido em 3.5.4. Comparação com o Canary é só estática.
- Vértices lidos com `read_phys_word` (big-endian); com endian 2 a palavra lida já é o float (`0xBF000000` = -0.5).
- `GuestDrawSnapshot` (`guest_draw_snapshot.rs`): campos com proveniência, `fingerprint()` FNV-1a64 (`0x697910F35A0C0E7D`, reproduzido em 2 execuções), `preflight()` só com palavras do snapshot; bridge: `preflight_guest_draw_snapshot`.
- Próximo gate real após 3.5: `VertexFetchTranslation(UnsupportedControlFlow)` (VS de 24 dwords) → 3.6.2.
- Divergências abertas: `RB_COPY_CONTROL` kConvert+clear (3.6.5), tradução de shaders (3.6.2), conclusão de draw em IB (3.6.3).
- Retomada: 3.5.6 (gate automatizado: aceita o trace autêntico; rejeita hash errado, sem draw, RT inválido, sem shader/geometria, valores não derivados do guest). M3.6 só após M3.5 completo.

### M3.5.6 — Gate automatizado (2026-12-17; CONCLUÍDO, CI 50213130766)

- `guest_trace_gate.rs`: verificador + `sha256_hex`; negativos para hash, sem draw, RT, shader/geometria e não-derivado-do-guest. Probe imprime `M3.5.6 gate PASS`; o workflow o exige. Local PASS, fingerprint `0x697910F35A0C0E7D`.
- M3.5 completo. Retomada: M3.6.1; o primeiro bloqueio técnico é a tradução do VS (`UnsupportedControlFlow`, 3.6.2).

### M3.6.1 — Dispatcher conectado ao snapshot (2026-12-18; CONCLUÍDO, CI 50214595056)

- `GpuDrawBackend::execute_indirect_draw` (core) + override na bridge: lê IB, cria `GuestDrawSnapshot` da memória viva (`GuestPhysicalMemory::region`), preflight só sobre o snapshot, `last_indirect_snapshot_fingerprint()` para evidência. Bloqueio real agora: `preflight-vertex-fetch-translation` (antes `ib-draw-no-host-target`). Fingerprint do dispatcher = `0x697910F35A0C0E7D` (igual ao M3.5).
- Se o preflight passar, ainda cai no caminho diagnóstico antigo; substituição em 3.6.3/3.6.4. Retomada: 3.6.2 (tradução do VS com `UnsupportedControlFlow`).

### M3.6.2 — Shaders do triângulo traduzidos e executados (2026-12-18; CONCLUÍDO, CI 50217486642)

- `xenos_translator.rs` (decodificação real, subset fechado, rejeições nomeadas), `guest_translated_draw.rs` (stream de vértices do snapshot + `verify_translated_draw_on_device` com referência CPU), `VulkanBackend::draw_translated_guest_triangle_diagnostic`. Snapshot `preflight` = tradução; dispatcher agora para em `ib-draw-no-host-target`.
- VS: fetch cor(57)@off2 → r1, posição(37)@off0 → r0; pos=(r0.x,r0.y,0,1); o0=r1. PS: color0=(r0.xyz,1). RX 580: 760/2472 amostras, erro máx 1.
- Falta (3.6.3/3.6.4): viewport/VTE do guest, RT/EDRAM derivados do snapshot em vez do alvo host. Retomada: 3.6.3 (RT/EDRAM persistentes aplicados a partir do snapshot).

### M3.6.3 — RT e EDRAM persistentes (2026-12-18; CONCLUÍDO, CI 50220270423)

- `guest_rt_draw.rs`: `decode_guest_rt_state` deriva extent, base/pitch de tiles EDRAM, viewport (scale/offset de `PA_CL_VPORT_*`, VTE `0x43F`, Y negativo → `flip_y`), scissor e máscara de cor dos registradores do snapshot. `draw_triangle_through_edram`: LOAD (EDRAM → anexo host) → draw com o viewport guest → verificação contra referência CPU independente (vértices do guest × viewport guest) → STORE (readback → EDRAM nos endereços de tile guest, `store_verified`). Se qualquer passo falha, a EDRAM fica intacta.
- Tradutor: `translate_vertex_shader_with(flip_y)` nega o Y exportado (adaptação do host ao Y negativo do Xenos).
- EDRAM nunca escrita pelo guest lê como zero (decisão **não verificada**, registrada em `CANARY_DIVERGENCES` como `Unverified`, fecha em 3.6.8); intervalo parcialmente escrito é rejeitado (`ib-draw-edram-ownership`).
- Dispatcher: o TRIANGLE_LIST in-IB agora completa com efeito só na EDRAM (memória guest, RPTR e fence intocados); o bloqueio passou a ser `ib-rect-list-copy-clear-decode` (resolve kConvert + clears, 3.6.5). O gate `ib-draw-no-host-target` deixou de existir nesse caminho.
- RX 580/RADV, 1280×720, tiles 720–1440: 228.828 pixels cobertos e 630.132 não cobertos conferidos, erro máx 1; segundo draw (triângulo espelhado) preserva os pixels não cobertos bit a bit. Dois testes antigos continuam falhando em GPU física (Backlog).
- CI `4308bf2f`: llvmpipe 228.828/630.132, erro 0; `0d0de7be` falhou no Clippy (`identity_op`). Retomada: 3.6.4 (rasterização em GPU física com viewport/scissor/depth/blend do guest).

### M3.6.4 — Rasterização Vulkan física (2026-12-18; CONCLUÍDO, CI 50221888185)

- `GuestPipelineState` (`guest_rt_draw.rs`) mapeia `RB_DEPTHCONTROL` (0 → sem depth) e `RB_BLENDCONTROL0` (ONE/ZERO/ADD, cor = alpha → blend desligado no host) dos registradores do snapshot; qualquer outra combinação é `ib-draw-pipeline-state` (fail-closed). Verificação agora respeita o scissor guest (fora do scissor = EDRAM anterior, exato).
- RX 580/RADV (`physical_device=true`): trace autêntico 228.828/630.132; scissor (320,100,640,400) 133.360/761.450; viewport 640×360 (scale 320/-180) 57.462/849.018; erro máx 1. O runner do CI usa llvmpipe: `physical_device` lá pode ser false, então a prova física é local (RX 580).
- Limites: só depth desligado e blend pass-through (o que o trace exige); sem depth attachment nem blend real. Retomada: CI do SHA e marcar 3.6.4; depois 3.6.5 (resolve kConvert + clears).

### M3.6.5–3.6.7 — Resolve, writeback atômico e causalidade PM4 (2026-12-18; CONCLUÍDO, CI 50228065961/62/73)

- `guest_resolve.rs`: `decode_resolve_plan` (RB_MODECONTROL=6, `RB_COPY_CONTROL=0x00100300` = RT0, amostra 0, kConvert + clear de cor + clear de depth; `RB_COLOR_CLEAR`==`_LO`; destino pelo `decode_copy_destination_layout`, formato 6 + swap = BGRA tiled big-endian). `stage` lê a EDRAM **antiga** (todas as amostras precisam existir), calcula 921.600 dwords e prepara o clear `0xFF202020` (RGBA `[0x20,0x20,0x20,0xFF]`, R no byte baixo). O clear de depth não tem efeito modelado (tiles de depth não sobrepõem a cor; `depth_clear_unmodelled=true`).
- Referência independente do tiling (`reference_tiled_offset`, fórmula de `TiledOffset2DOuter/Inner` do Xenia escrita em separado) bate com a produção nos 921.600 pixels; o teste do dispatcher lê de volta TODO o destino e compara com a EDRAM lida pelo resolve.
- Dispatcher: `execute_indirect_resolve` cruza registradores vivos × escritas do IB do snapshot, vértices vivos × evidência (`canary_resolve_rect` == retângulo cobrindo o RT), região de destino gravável + footprint `0x7D8000`; preflight do lote inteiro (`validate_u32_be_batch_writable`) → um único `write_u32_be_batch_atomic` → só então instala a EDRAM staged. Draw depth-only (`RB_MODECONTROL=5`) com `zfunc=NEVER`, sem escrita de depth/stencil, aposenta sem efeito (provado, não assumido).
- Efeito no probe real: o ring autêntico vai até WPTR (954 = RPTR), `fence=2`, `XE_SWAP consumed rptr=883 frontbuffer=0x00440000 1280x720`, `stalled=None`. `destination_hash` depende do rasterizador (RX 580 `0x9AB4451C149A45D1`, llvmpipe `0x0D6A2ABD75DE319D`; diferença de 1 nível de canal esperada).
- 3.6.6: testes de destino parcialmente mapeado/somente leitura e de rejeição *depois* do staging (memória e EDRAM intactas; a mesma operação conclui depois de restaurar a permissão). 3.6.7: `parent_rptr_and_fence_advance_only_after_the_resolve_is_committed` usa o `GuestGpuState` real: com destino somente leitura o RPTR/writeback ficam no INDIRECT_BUFFER e a fence do guest não é escrita; com destino gravável RPTR=WPTR, writeback e fence=2.
- Divergências abertas: EDRAM nunca escrita = zero (3.6.8), depth EDRAM não modelada. Retomada: CI do SHA, marcar 3.6.5–3.6.7; depois 3.6.8 e 3.6.9.

### M3 CONCLUÍDO (2026-12-18)

M3.5 e M3.6 aceitos; evidência física em `docs/evidence/m3.6.9-rx580.txt`. O frame do triângulo autêntico existe na memória guest (`0x440000`) e o ring executa inteiro. Próximo bloqueio global: `gpu presentation accepted=0 failures=0 observed=1` (apresentação do XE_SWAP; M4/M8), e o runtime da CPU para além do limite de 143M instruções (M5); `docs/Context.md` anterior descreve P05–P16 como não iniciados.

### M4 CONCLUÍDO para o XEX autêntico (2026-12-18)

A causa de `accepted=0` era a ausência do binding do frontbuffer resolvido (`swap-no-guest-render-target`); o resolve agora o instala após o commit. Retomada: M5 (runtime contínuo da CPU: o probe para em 143M instruções, `reason=instruction_limit`; P02–P09 não iniciados).

### M5 em andamento (2026-12-18)

`KeDelayExecutionThread` credita o sleep ao time base (50 MHz); o `triangle.xex` termina com `exit: status 0` aos 142,3M instruções. Probe M3/M4 limitado a 142,2M (antes do teardown da memória guest). Próximo: interrupções de vblank (callback de `VdSetGraphicsInterruptCallback`, bit 0 de `0x1951`) para o `xsdk_present_begin` obter flips (STATUS_IO_TIMEOUT hoje).

### M5: interrupções de display (2026-12-18)

`--diagnostic-display-interrupts` (padrão desligado) entrega vblank ao callback do guest. Com ele o guest submete o frame 2 (IB em RPTR 965, destino `0x7E0000`), cujo draw lê vértices zerados (`ib-draw-verification`, fail-closed). Investigar o endereço/escrita do stream do frame 2 antes de modelar; `0x231C`/`0x231D` são estado só de resolve.

### M5: frame loop contínuo (2026-12-18)

Com `--diagnostic-display-interrupts` o `triangle.xex` autêntico anima indefinidamente (546 swaps em 146M instruções, ring drenado, auto-testes PASS). Causas corrigidas: aliasing por fetch constant velho; NOP tipo 3 em IB. Pendente para M5: input (Back para sair), temporização determinística, P02–P09.

### M6: AES (2026-12-18)

`load_xex2_image_with_keys` + `--xex-key`; AES-128 próprio validado por FIPS 197/openssl; cópia cifrada do triangle reproduz o frame idêntico. Falta: LZX (compressão normal), XEX1, chaves verificadas contra título real, VFS/NT I/O, HID, APU, XAM.
