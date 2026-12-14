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
- [ ] **B10 — GPU:** já existe `gpu.rs` backend-neutral com ring buffer, read pointer writeback, callback, banco MMIO de 64 KiB e shims `Vd`. O expoente do tamanho do ring foi corrigido para unidades de 8 bytes conforme Canary. Há um decoder PM4 com rejeição de pacotes truncados e uma primeira execução de `ME_INIT`, `NOP` e escritas de registradores acionada por `CP_RB_WPTR`. Pacotes sem semântica implementada interrompem o processamento sem alterar o fence. **Pendente:** `INVALIDATE_STATE`, carregamento de shader `IM_LOAD_IMMEDIATE`, buffers indiretos, esperas de coerência, efeitos de registradores, DMA/aliases, rendering, surfaces, apresentação de frames e backends Vulkan/D3D. Isso não constitui uma GPU funcional.
- [ ] **B11 — APU/HID/XAM:** timezone em formato Xbox (172 bytes), consulta de launch data e TLS/dispatcher básicos avançaram; **pendente:** áudio, controle, input, perfis, serviços de conteúdo/XAM e compatibilidade.
- [ ] **B12 — Boot demonstrado:** executar homebrew aberto e legal com menu/loop de eventos e prova reproduzível nos dois hosts, sem bypass. Em seguida, acrescentar matriz de compatibilidade de títulos de origem legal.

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
- O decode verificado do ring identifica `ME_INIT=0x48`, `INVALIDATE_STATE=0x3B`, `IM_LOAD_IMMEDIATE=0x2B`, escritas de registradores, `INDIRECT_BUFFER=0x3F` e `EVENT_WRITE_SHD=0x58`. O processador inicial só confirma os pacotes suportados, não sinaliza fences para shaders, sincronização ou rendering ausentes.
- Evidência: [homebrew autêntico Windows/Linux #49357481870](https://github.com/GaliardArt/xenia-rust/actions/runs/49357481870), [decodificação PM4 #49358169401](https://github.com/GaliardArt/xenia-rust/actions/runs/49358169401). Os resultados de novas revisões devem sempre ser verificados pelo SHA, inclusive quando o workflow está verde.

## Bloqueio de GPU atual e plano de diagnóstico específico

**Raiz comprovada:** o guest produz comandos PM4 mas a GPU Rust ainda não tem a semântica de execução suficiente para concluir o fence de inicialização. O timeout `0xC00000B5` origina a falha da splash e o encerramento do homebrew; aumentar o limite de instruções ou devolver sucesso fictício não resolve.

**Próximas exigências:** comparar nos dois hosts o avanço real do ponteiro de leitura e o primeiro `UnsupportedPacket`; implementar semântica de `INVALIDATE_STATE`, `IM_LOAD_IMMEDIATE` (shader/microcode) e `WAIT_REG_MEM`, acesso físico seguro em buffers indiretos e efeitos dos registradores de coerência. Só executar `EVENT_WRITE_SHD` e escrever fence após efetiva conclusão dos comandos anteriores. Preservar teste de regressão, regressão negativa (opcode desconhecido não consome ring) e traces reproduzíveis sem bypass em Windows e Linux.

## Critério para fechar o pacote

**Não remover nenhum [ ] por sucesso isolado de CI.** Marcar B02/B05/B09 somente com rastreio de instruções e semântica, B03/B07/B11 conforme cobertura real comprovada, e B08/B10/B12 somente após execução funcional. `0x300`, `0x600`, `0x700`, `0x800` e erros `UnsupportedInstruction` devem continuar diagnosticáveis, nunca ignorados.

A meta é um boot funcional com API de core integrável, sem confundir a fase de compatibilidade com a fase posterior de renderização/execução completa de jogos comerciais.
