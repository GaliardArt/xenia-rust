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
- [ ] **B02 — Instruções/fluxo do PowerPC:** foram corrigidas as operações X-form RS/RA; implementadas MD/MDS 64-bit rotates, `lwarx/ldarx/stwcx./stdcx.`, `mfcr/mfocrf/mtcrf`, `sld/srd/srad`. Testes pontuais passam e o XEX avançou de 800 a mais de 26 mil instruções. **Pendente:** cobertura de todas as instruções e rigor de reservas atômicas entre núcleos.
- [ ] **B03 — Kernel/XAM:** exports registrados com catálogo completo, mas a maioria não tem shim. Foram acrescentados `NtCreateFile`, `NtReadFile`, `NtWriteFile`, `NtClose` e shims XAM de bootstrap. **Pendente:** demais chamadas efetivamente encontradas, validade de ABI, efeitos e ciclo de vida.
- [ ] **B04 — Gerência de memória:** reserve/commit/release e algumas proteções funcionam; **pendente:** `MEM_DECOMMIT`, proteção granular, MMIO/aliases e fidelidade NT completa.
- [ ] **B05 — CPU Xenon completa:** exceções, instruções inteiras, FP/FPSCR, VMX/VMX128, CR/XER e ISA completa exigem auditoria sistemática e diferenciais com Canary. Cobertura de dispatch VMX não equivale a semântica correta.
- [ ] **B06 — Loader XEX completo:** unencrypted + BASIC são suportados; **pendente:** criptografia, normal/LZX, patches, outros módulos/variants e validação de imagem comercial.
- [ ] **B07 — VFS/NT I/O completo:** existe VFS em memória com volumes virtuais limitados, rejeição de traversal, e operações create/open/read/write/close conectadas. **Pendente:** montagens seguras, paths, diretórios, dispositivos, `NtQueryInformationFile`, seek/overlapped, bytes de offset na ABI, sincronização e limpeza de handles por processo.
- [ ] **B08 — Runtime contínuo:** o `probe-title` ainda é deliberadamente limitado; **pendente:** ciclo de execução do título com scheduler, traps, callbacks, eventos, parada e integração a frontend.
- [ ] **B09 — Interrupções/exceções:** matriz arquitetural/sintética implementada em parte; **pendente:** handlers e retorno preciso no fluxo de homebrew real, preempção, DPC/IPI/IRQL e semântica de alinhamento verificada com hardware/Canary.
- [ ] **B10 — GPU:** comando da GPU, registros, GPU memory, shaders, surfaces, pipelines e backends Vulkan/host Windows+Linux ainda não existem integrados ao core Rust.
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
- Código de `XamLoaderGetLaunchDataSize`/`XamLoaderGetLaunchData` (sem dados para título lançado diretamente) adicionado e em revalidação.

## Critério para fechar o pacote

**Não remover nenhum [ ] por sucesso isolado de CI.** Marcar B02/B05/B09 somente com rastreio de instruções e semântica, B03/B07/B11 conforme cobertura real comprovada, e B08/B10/B12 somente após execução funcional. `0x300`, `0x600`, `0x700`, `0x800` e erros `UnsupportedInstruction` devem continuar diagnosticáveis, nunca ignorados.

A meta é um boot funcional com API de core integrável, sem confundir a fase de compatibilidade com a fase posterior de renderização/execução completa de jogos comerciais.
