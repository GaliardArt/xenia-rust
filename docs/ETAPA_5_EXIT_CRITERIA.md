# Etapa 5 — critérios obrigatórios de saída

A Etapa 5 (kernel, runtime e GPU Xenos completa do Xbox 360) só pode ser encerrada
quando **todos os oito objetivos** abaixo estiverem implementados, integrados e
validados. Os sete objetivos originais continuam obrigatórios; a GPU completa
foi incorporada como oitavo objetivo em 14/12/2026. Marcar uma frente como
concluída exige evidência reproduzível no código, testes e CI.
As 12 frentes detalhadas B01–B12 em `BOOT_GERAL_BLOQUEIOS.md` permanecem critérios
obrigatórios adicionais, sem dispensas.

## Objetivos obrigatórios

1. **Loop principal e despacho de quanta/traps**
   - Um único caminho de execução deve coordenar seleção de thread, restauração
     do contexto PPC, execução limitada, traps LEV=0/LEV=2, persistência do
     contexto e yield/preempção.
   - O despacho deve continuar determinístico nos seis hardware threads Xenon.

2. **Exceções de hardware**
   - O caminho de execução deve receber exceções arquiteturais, construir o
     estado de entrada (SRR0/SRR1/MSR/PC), transferir o controle aos vetores
     corretos e preservar o contexto interrompido.
   - Exceções ainda não implementadas pelo interpretador devem permanecer
     explicitamente pendentes; não podem ser tratadas como instruções comuns.

3. **Loader de processos e módulos XEX**
   - Carregar imagens XEX para um processo, aplicar layout e proteções, resolver
     imports por nome/ordinal contra módulos registrados, fazer patch das
     thunks e conectar a inicialização do processo ao runtime.
   - Formatos, criptografia, compressão e patches não suportados devem falhar
     explicitamente, sem deixar mapeamentos parciais.

4. **APC rundown e limpeza de callbacks**
   - Na terminação, executar os rundown routines válidos dos APCs ainda
     enfileirados quando o contrato do kernel exigir; limpar flags/listas guest,
     filas host e callback frames pendentes.
   - A limpeza deve ser transacional e não deixar callbacks apontando para
     threads/processos já destruídos.

5. **Fidelidade temporal do kernel**
   - Validar interrupt/system time, timers one-shot e periódicos, expiração/DPC,
     prioridade/boost/decay, quantum e transições de IRQL.
   - O relógio deve ser monotônico e a conversão de unidades NT deve ser testada.

6. **Validação diferencial contra Xenia Canary**
   - Comparar resultados observáveis e transições de estado para ABI, syscalls,
     dispatcher objects, threads, timers, APC/DPC, traps e loader.
   - Cada divergência deve ser classificada: corrigida, intencional ou ainda
     bloqueadora.

7. **Testes de integração e boot de títulos**
   - Testar os subsistemas juntos em fixtures XEX sintéticas e legalmente
     seguras, incluindo carregamento, imports, execução PPC, syscalls,
     callbacks, exceções e encerramento.
   - O boot de título real só pode ser declarado validado com fixture legal,
     resultado reproduzível e registro do título/configuração usada.

8. **GPU Xenos completa integrada ao core e boot**
   - Processador de comandos PM4 e ring buffer com semântica correta de
     registradores, buffers indiretos, DMA, sincronização, eventos, writeback,
     interrupções e fences. Um pacote não suportado não pode ser descartado
     silenciosamente nem sinalizar trabalho concluído.
   - Tradução e execução de shaders Xenos, gerenciamento de recursos, texturas,
     render targets/EDRAM, depth/stencil, estado gráfico, rasterização,
     draw calls, framebuffer, swap e apresentação de frames efetivos.
   - Backend Vulkan funcional nos **dois hosts obrigatórios: Windows e Linux**.
     D3D12 pode ser adicionado posteriormente, mas não substitui Vulkan.
   - Comparação diferencial dos comandos e resultados observáveis com Canary,
     testes de regressão positivos e negativos e artefatos de imagem/frame
     reproduzíveis; a GPU só pode ser aprovada após produzir frames reais
     durante a execução de um homebrew aberto, não só em fixtures sintéticas.
   - O trabalho gráfico **não é transferido para a Etapa 6**. Esta etapa só
     encerra quando B10 e B12 demonstrarem a execução visual funcional.

## Regras de aceitação

- CI verde em Linux e Windows: format, check/build, Clippy e todos os testes.
- GPU funcional e primeira apresentação real de frame, com inicialização completa, menu/loop de eventos e prova reproduzível **sem bypass** em ambos os hosts. Executar apenas o XEX, incrementar o RPTR ou armazenar microcódigo **não** conclui a Etapa 5.
- Testes novos para cada correção de regressão e para cada contrato de ABI.
- Nenhuma alegação de boot/compatibilidade sem evidência reproduzível.
- A branch original em C++ permanece intacta como referência comportamental;
  a branch rust-rewrite não contém o código herdado C++.
- A etapa continua aberta enquanto qualquer objetivo estiver parcial, sem teste
  ou sem evidência. Oito objetivos obrigatórios devem ser aceitos, assim como as
  12 frentes B01–B12; a conclusão por "CI verde" isoladamente é proibida.

## Estado após a auditoria e alterações desta execução

- Loop/quanta: além da rotação determinística e do despacho de traps já
  existente, há agora um coordenador XenonExecutionLoop que mantém seis
  interpretadores e executa uma rodada limitada nos seis processadores. Teste
  de integração verifica seleção por afinidade, execução PPC e persistência de
  contexto nos seis. Ainda falta conectá-lo a um loop de aplicação/front-end
  persistente e validar preempção temporal sob carga real.
- Exceções: FP pendente é encaminhada aos vetores FP correspondentes;
  falhas de fetch entram no vetor Instruction Storage (0x400); falhas de
  leitura/escrita de dados entram no vetor Data Storage (0x300), preservando
  SRR0, DAR e DSISR, com o bit de store identificado. DAR/DSISR também são
  acessíveis por mfspr/mtspr. Testes de integração executam lwz/stw contra
  endereços não mapeados e verificam o vetor e o estado salvo. Exceções de
  alinhamento, programa, interrupção externa, decrementer e demais causas
  Xenon continuam incompletas.
- XEX: o parser do optional header ImportLibraries valida limites, nomes,
  versões e endereços de descritores. O loader mapeia transacionalmente e
  patcha function thunks para o bridge LEV=2. Imports de variáveis agora
  exigem um endereço guest registrado para o ordinal e recebem esse endereço;
  imports sem backing registrado falham sem commitar o mapeamento. A nova API
  load_xex_process_from_bytes conecta parsing, processo, imagem, stack,
  KTHREAD, KPCR e thread inicial Ready. Testes cobrem bootstrap e execução PPC
  no entry point sintético. Ainda faltam registrar/backear as variáveis
  canônicas do kernel, persistir a tabela thunk/syscall por processo e validar
  layout/relocação em XEXs reais. Criptografia, LZX e delta continuam
  explicitamente fora do perfil suportado.
- APC: a terminação via trap PPC ExTerminateThread agora é adiada enquanto
  existirem APCs pendentes. Cada APC é removido da fila e desmarcado antes da
  execução da rundown routine como callback PPC; a thread só é finalizada após
  o retorno dos callbacks. O teste de integração percorre dois APCs em FIFO,
  trap, callbacks e limpeza guest/host. Ainda faltam callbacks que falham ou
  terminam abruptamente e todas as demais rotas de terminação.
- Tempo: o relógio do runtime utiliza `Instant` monotônico e converte os
  ticks/FILETIME com aritmética racional verificada. O worker periódico
  contabiliza intervalos de 1 ms por tempo monotônico decorrido, sem depender
  apenas da quantidade de despertares do host. O decaimento por quantum de
  20 ms agora aplica o acumulador de boost no primeiro vencimento, conforme
  `XThread::CheckQuantumAndDecay` de Canary. Boosts de prioridade variável
  respeitam o teto 17 e não são aplicados na faixa de tempo real (18+); a
  prioridade-base negativa é normalizada para zero. Timers one-shot e
  periódicos preservam o deadline anterior para evitar deriva, suportam
  entrega de DPC e não perdem um armamento existente quando um novo deadline
  transborda. O loop PPC possui limite por contagem de instruções e limite
  por tempo decorrido, persistindo o contexto nos yields e nas falhas.
  As transições de IRQL atualizam o KPCR e preservam o comportamento
  observável dos exports de Canary mesmo quando o verbo raise/lower está
  invertido (com rejeição explícita de valores fora da faixa emulada).
  A suite cobre prioridades, decaimento, clock, timer, DPC, IRQL,
  preempção e fontes de erro em Windows e Linux. A comparação de fontes
  com `clock.cc`, `xtimer.cc`, `xthread.cc` e
  `xboxkrnl_threading.cc` foi realizada contra a branch C++ original.
  Não confundir essa comparação estática e os testes Rust com a futura
  validação diferencial por execução do Canary, objetivo independente 6.
  A implementação Rust fornece um relógio interrupt uniforme nos dois
  sistemas: Canary usa APIs de host distintas entre Windows e POSIX.

- Diferencial (objetivo 6): a CI independente `canary-differential.yml`
  consulta a branch original C++ por checkout esparso, captura observações
  determinísticas Rust, compara contratos de ABI, thread/prioridade,
  dispatcher event e timer diretamente contra os fontes e publica uma
  matriz de divergências. O comparador `compare_runtime_traces.py` valida
  eventos de execução reais com correspondência estrita de fixture,
  classificação de diferenças bloqueadoras e waivers intencionais
  justificados. Até agora, as verificações baseadas em fontes não substituem
  a execução do Canary e os traces de runtime continuam ausentes. O
  objetivo 6 permanece ABERTO: ver `docs/CANARY_DIFFERENTIAL.md`.
- Diferencial/boot: há agora uma verificação ABI explícita contra as
  definições C++ de Xenia Canary na branch C++ original, em src/xenia/kernel/xthread.h: tamanhos XAPC
  e XDPC e offsets/tamanho de X_KPRCB. A auditoria temporal também consultou
  src/xenia/base/clock.{cc,h}, clock_posix.cc, clock_win.cc,
  src/xenia/kernel/xtimer.cc e kernel_state.cc. A implementação do timestamp
  bundle, clock configurável e worker periódico já cobre parte dessas
  diferenças; ainda faltam comparar os resultados de APIs temporais e relógio
  absoluto com execução real do Canary. A fixture
  XEX sintética percorre parsing, mapeamento, resolução/patch de import,
  criação do processo/thread e execução PPC no entry point através de um
  quantum. Ainda não há suíte diferencial comportamental executada contra
  Xenia Canary nem evidência reproduzível de inicialização de títulos reais.


## Objetivo 7 — evidências novas de integração (14/12/2026)

O workflow independente
[`synthetic-title-integration.yml`](../.github/workflows/synthetic-title-integration.yml)
executa em **Windows e Linux**, falhando quando qualquer um dos testes abaixo
não passa, e publica manifest, trace real da CLI Rust e relatório reproduzível
por plataforma.

- **Bootstrap XEX / trap / exceção / encerramento no mesmo processo:** o teste
  `integrated_synthetic_xex_boot_syscall_exception_and_shutdown` lê os bytes
  de um XEX sintético, carrega a imagem, inicializa o processo e sua thread,
  executa `li r3,42`, encaminha uma syscall PPC LEV=0 do xboxkrnl,
  confirma o vetor Data Storage e SRR0 após acesso inválido, e verifica
  o encerramento de thread e processo.
- **Imports do kernel executáveis:** o teste
  `integrated_xex_import_thunk_branches_into_kernel_syscall` aplica o
  patch de thunk do export `KeQueryPerformanceFrequency` na imagem de
  teste, executa o `bl` do título para o thunk, recebe `sc` LEV=2
  e verifica o retorno para LR e a frequência guest específica do host.
- **Rundown de APCs:** a suíte inclui
  `process_termination_runs_rundown_and_waits_for_active_callbacks`,
  verificando as rotinas PPC e a limpeza de filas no encerramento,
  mas ainda como fixture de kernel separada do XEX integrado.
- **Traps e exceções:** o teste
  `guest_data_load_and_store_faults_route_to_data_storage_vector`
  cobre leitura e escrita inválidas e DAR/DSISR.
- **Trace de execução CLI:** `tools/generate_synthetic_xex.py` produz
  uma fixture distribuível sem conteúdo comercial.
  `tools/verify_synthetic_title_boot.py` confere identidade SHA-256,
  instruções PPC, schema do trace, entrypoint, contagem de quanta e
  GPR3. A verificação rejeita evidência inexistente, adulterada ou
  apresentada como boot comercial.

**Evidência CI da primeira validação:** execução
[`49227814494`](https://github.com/GaliardArt/xenia-rust/actions/runs/49227814494),
aprovada em Windows e Linux.

**Escopo ainda aberto:** não foi demonstrado um único título que execute
imports, syscalls, APC/DPC, exceções e encerramento em sequência completa.
Também **não há evidência de boot de título comercial real**, nem uma matriz
de compatibilidade de jogos com origem, configuração e resultado repetíveis.
As fixtures Rust e do comparador Canary são sintéticas. Portanto, este
objetivo possui integração substancial comprovada, mas permanece **parcial**
nos critérios de boot de título real; não deve ser rotulado como 100%.


## Objetivo 7 — auditoria end-to-end e probe de homebrew público

**Execução sintética unificada:** o teste
`synthetic_title_single_process_imports_syscalls_fault_apc_and_shutdown`
exercita, **na mesma thread e no mesmo processo XEX**, o patch do thunk
xboxkrnl, o branch-and-link para syscall LEV=2 e retorno por LR, a
syscall LEV=0, uma exceção PPC Data Storage com SRR0/DAR preservados,
a terminação com APC rundown executado em código PPC da própria imagem,
a remoção da APC guest/host e a finalização sem threads residuais.
A suíte foi validada em
[`Synthetic title integration #49232300728`](https://github.com/GaliardArt/xenia-rust/actions/runs/49232300728)
**Windows e Linux: success**. O
[`Rust CI #49232300694`](https://github.com/GaliardArt/xenia-rust/actions/runs/49232300694)
passou nas mesmas plataformas.

**XEX real de origem rastreável:** o workflow
[`open-homebrew-xex-audit.yml`](../.github/workflows/open-homebrew-xex-audit.yml)
baixa transitoriamente o release público
[xenosworks/homebrew-app-store v0.1.0.0](https://github.com/xenosworks/homebrew-app-store/releases/tag/v0.1.0.0),
valida o ZIP pela SHA-256
`43eaec792e733b5cacb85e299af93ac9bac00891e5abd816da65e9db0f929d33`
e obtém `homebrew_app_store.xex` (SHA-256
`0b0aa7c227be84426bb6ae5eda3382ca7474e00093d251767e3139b161a8193e`).
O XEX não é incorporado nem redistribuído pela branch Rust.
`inspect-xex` passa nos dois sistemas: o decoder agora corresponde ao
Canary ao preservar caudas de páginas inicializadas com zeros em
compressão XEX BASIC. `probe-title` valida a criação do processo e
executa **no máximo um** quantum de uma instrução; seu resultado é
sempre classificado como *diagnóstico*, nunca como boot concluído.
A auditoria foi aprovada em
[`#49232300677`](https://github.com/GaliardArt/xenia-rust/actions/runs/49232300677)
no sentido de **coleta de evidência**, não execução de título.

**Bloqueio real identificado:** o XEX público usa ordinais registrados
de xboxkrnl cujos endereços guest de variáveis ainda não existem no
kernel Rust: `ExThreadObjectType` (`0x001B`),
`ExLoadedCommandLine` (`0x01AE`) e `ExLoadedImageName`
(`0x01AF`). O boot não foi demonstrado; `probe-title` falha
explicitamente com `ExportNotFound` na inicialização, antes de executar
a primeira instrução. A correção dessas variáveis deve preservar a ABI
e os backing objects reais, evitando registrar ponteiros fictícios.

**Aceitação restante:** iniciar o homebrew real com todas as variáveis
backed, prosseguir no loop de emulação executando seu código convidado
e registrar saída/estado reproduzíveis nos dois hosts. Enquanto essas
condições não estiverem atendidas, o item 7 segue **parcial** quanto
a boot de título real; a integração sintética completa está aprovada.


## Objetivo 7 — backings guest reais e execução de homebrew (14/12/2026)

Esta evidência **substitui o bloqueio de `ExportNotFound` acima**.

- `ExThreadObjectType` (`0x001B`) agora tem um `X_OBJECT_TYPE`
  guest big-endian de 0x1C bytes, com `pool_tag=0x65726854` e
  região acessível pelas tabelas de processos. O registro não usa
  endereços fixos inventados: o endereço é retornado pela alocação
  da memória compartilhada do kernel. Os cinco ponteiros de callbacks
  de alocação/fechamento/liberação ainda não possuem trampolines Rust,
  permanecem nulos e **não devem ser tratados como Object Manager
  completo**.
- `ExLoadedCommandLine` (`0x01AE`) e `ExLoadedImageName`
  (`0x01AF`) possuem buffers guest independentes, de 1024 e 256
  bytes (tamanhos obtidos do Canary C++), com conteúdo real,
  terminado em NUL e atualizado antes do processamento dos imports.
  Testes verificam mapeamento compartilhado acessível pelo título,
  conteúdo, independência dos endereços e proteção contra entradas
  malformadas.
- O diagnóstico `probe-title` agora percorre até **128 instruções PPC**
  e resolve imports LEV=2 usando as informações de importação
  efetivamente patchadas na memória guest. O interpretador também
  passou a executar as instruções PowerPC DS-form
  `ld/ldu/lwa/std/stdu`, exigidas pelo código do homebrew.
  Testes cobrem big-endian, deslocamentos assinados, endereço atualizado
  após escrita, variantes ilegais e endereços inválidos.
- Evidência de execução do release público `homebrew_app_store.xex`
  nos **dois hosts**:
  [`#49234356671`](https://github.com/GaliardArt/xenia-rust/actions/runs/49234356671).
  Ambos resolveram todos os imports (96 entradas, 0 exports
  desconhecidos e 0 variáveis sem backing), criaram processo real guest,
  executaram 128 instruções e alcançaram PC `0x82343CE0`,
  `reason=instruction_limit`. O teste de CPU/ABI e a matriz sintética
  seguem aprovados no
  [`#49234356609`](https://github.com/GaliardArt/xenia-rust/actions/runs/49234356609)
  e
  [`#49234356611`](https://github.com/GaliardArt/xenia-rust/actions/runs/49234356611).
- **Próximos bloqueios conhecidos:** a função `RtlInitializeCriticalSection`
  (`xboxkrnl.exe`, ordinal `0x012E`) é invocada pelo título real,
  mas aparece como `implemented=false`. Também é acionado
  `KeTlsAlloc` (`0x0152`, `implemented=true`).
  A execução de 128 instruções é apenas um probe limitado; **não
  demonstra a inicialização completa da homebrew, menu ou game loop**.

O item 7 permanece **parcial para boot de um título real**.

## Objetivo 8 — situação atual da GPU (14/12/2026)

A GPU `gpu.rs` já oferece MMIO, ring buffer e read pointer writeback,
decodificação de PM4 e execução limitada de comandos reconhecidos. A execução
autêntica do XEX avançou até **179 pacotes, RPTR=769**, carregando **24 dwords
de shader de vértice e 9 de pixel**, com o mesmo estado final em Windows e Linux.
O primeiro comando bloqueador é `PM4_DRAW_INDX_2` (opcode `0x36`);
**fence 0 e nenhum frame apresentado**. Evidência:
[homebrew real Windows/Linux #49360536554](https://github.com/GaliardArt/xenia-rust/actions/runs/49360536554)
no commit `7f933802`. O workflow está aprovado enquanto os critérios de
boot real e renderização permanecem **abertos**.

Para fechar o objetivo 8 são obrigatórios, em conjunto, processador PM4 completo
com sincronização causal, tradução/execução de shaders, pipeline de draw,
resource/memory model, rasterização e apresentação reais, backend Vulkan
Windows/Linux e demonstração funcional reproduzível. Não interpretar o
carregamento de microcódigo como execução dos shaders.
