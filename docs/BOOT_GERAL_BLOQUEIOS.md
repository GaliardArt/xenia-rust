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
- [ ] **B02 — Instruções/fluxo do PowerPC:** foram corrigidas as operações X-form RS/RA; implementadas MD/MDS 64-bit rotates, `lwarx/ldarx/stwcx./stdcx.`, `mfcr/mfocrf/mtcrf`, `sld/srd/srad`. Também foram acrescentados `mfspr/mftb` para TB/TBU e `mulld/mulldo`. O XEX alcançou 85.552 instruções. **Pendente:** rastrear falha atual de cálculo de ponteiro em `0x82310D90`, cobertura de toda ISA, clock compartilhado com o kernel, e reservas atômicas entre núcleos.
- [ ] **B03 — Kernel/XAM:** exports registrados com catálogo completo, mas a maioria não tem shim. Foram acrescentados `NtCreateFile`, `NtReadFile`, `NtWriteFile`, `NtClose`, exportações físicas e shims XAM de bootstrap. **Pendente:** demais chamadas efetivamente encontradas, validade de ABI, efeitos e ciclo de vida.
- [ ] **B04 — Gerência de memória:** reserve/commit/release e algumas proteções funcionam; `MEM_DECOMMIT` parcial e alocação física CPU-visível foram adicionados, com regressões. Existe MMIO GPU big-endian de 64 KiB por janela compartilhada. **Pendente:** proteção granular arbitrária, coerência de aliases, side effects de registradores GPU, MMIO generalizado e fidelidade NT completa.
- [ ] **B05 — CPU Xenon completa:** exceções, instruções inteiras, FP/FPSCR, VMX/VMX128, CR/XER e ISA completa exigem auditoria sistemática e diferenciais com Canary. Cobertura de dispatch VMX não equivale a semântica correta.
- [ ] **B06 — Loader XEX completo:** unencrypted + BASIC são suportados; **pendente:** criptografia, normal/LZX, patches, outros módulos/variants e validação de imagem comercial.
- [ ] **B07 — VFS/NT I/O completo:** existe VFS em memória com volumes virtuais limitados, rejeição de traversal, e operações create/open/read/write/close conectadas. **Pendente:** montagens seguras, paths, diretórios, dispositivos, `NtQueryInformationFile`, seek/overlapped, bytes de offset na ABI, sincronização e limpeza de handles por processo.
- [ ] **B08 — Runtime contínuo:** o `probe-title` ainda é deliberadamente limitado; **pendente:** ciclo de execução do título com scheduler, traps, callbacks, eventos, parada e integração a frontend.
- [ ] **B09 — Interrupções/exceções:** matriz arquitetural/sintética implementada em parte; **pendente:** handlers e retorno preciso no fluxo de homebrew real, preempção, DPC/IPI/IRQL e semântica de alinhamento verificada com hardware/Canary.
- [ ] **B10 — GPU:** já existe `gpu.rs` backend-neutral com estado de ring buffer, read pointer writeback, callback, banco MMIO de 64 KiB e shims `Vd` em conformidade com os stubs do Canary. **Pendente:** processador de pacotes/comandos, efeitos reais de registradores, sincronização, DMA/aliases, shaders, surfaces, apresentação de frames e backend Vulkan/D3D para Windows e Linux. Registros MMIO não constituem uma GPU funcional.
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
- Com TB/TBU e `mulld`, o XEX real sem bypass alcançou **85.552 instruções** e encontrou um Data Storage em `SRR0=0x82310D90`, `DAR=0x0021A7C9`, opcode `0x88E90100` (`lbz`), indicando cálculo de ponteiro inválido na rotina guest. A causa aritmética ainda não foi identificada: não é seguro mapear o DAR ou tratar exceção como sucesso.
- Referências de validação: [homebrew original Windows/Linux #49346658305](https://github.com/GaliardArt/xenia-rust/actions/runs/49346658305), [Rust rewrite checks #49346658445](https://github.com/GaliardArt/xenia-rust/actions/runs/49346658445). Verificar sempre o último commit antes de usar estes resultados.

## Bloqueio de CPU atual e plano de diagnóstico específico

**Rastrear sem modificar a memória guest:** registrar registradores de origem (`r6`–`r20`) e os efeitos de `mulhwu/mulhw`, `srawi`, `subf` e `add` no trecho `0x82310D14..0x82310D90`; comparar endereços efetivos e registros em Canary e Rust, acrescentando teste da instrução ou do cálculo responsável. O endereço `0x0021A7C9` não deve ser artificialmente alocado, e a exceção Data Storage deve permanecer observável. As hipóteses de divisão, ponteiro ou GPU não são defeitos confirmados sem diferencial.

## Critério para fechar o pacote

**Não remover nenhum [ ] por sucesso isolado de CI.** Marcar B02/B05/B09 somente com rastreio de instruções e semântica, B03/B07/B11 conforme cobertura real comprovada, e B08/B10/B12 somente após execução funcional. `0x300`, `0x600`, `0x700`, `0x800` e erros `UnsupportedInstruction` devem continuar diagnosticáveis, nunca ignorados.

A meta é um boot funcional com API de core integrável, sem confundir a fase de compatibilidade com a fase posterior de renderização/execução completa de jogos comerciais.
