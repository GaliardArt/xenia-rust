# Documentação do Xenia Rust

> Branch `rust-rewrite`. Este índice separa o **estado operacional vigente** de **auditorias e registros históricos**, que podem descrever pontos de execução já superados.

## Documentos canônicos (iniciar por aqui)

| Arquivo | Responsabilidade |
| --- | --- |
| [TRACKER.md](TRACKER.md) | Fonte única de prioridades, sequência, critérios de aceite, 12 frentes, 8 objetivos, 36 pacotes e métricas |
| [CPU.md](CPU.md) | PPC/Xenon, ISA, FP/FPSCR, VMX/VMX128, exceções da CPU e diferenciais |
| [GPU.md](GPU.md) | Xenos/PM4, shaders, Vulkan, rasterização, sincronização e apresentação |
| [KERNEL.md](KERNEL.md) | Runtime, scheduler, syscalls, XAM, memória, XEX, VFS/NT I/O, APU e HID |

**Regras:** não adicionar novos itens ao denominador do tracker; toda correção entra em um Pxx já existente. Uma linha só fica concluída após cumprir integralmente os critérios com evidência Windows/Linux. CI verde não é boot real, e bootstrap Vulkan não é renderização.

## Documentos de referência e evidências

Os arquivos abaixo **não** definem o placar atual nem substituem o tracker. Permanecem consultáveis para manter detalhes técnicos, histórico e rastreabilidade.

| Documento | Finalidade |
| --- | --- |
| [BOOT_GERAL_BLOQUEIOS.md](BOOT_GERAL_BLOQUEIOS.md) | Histórico da investigação de boot, marcos de execução, sintomas e aceitação |
| [ETAPA_5_EXIT_CRITERIA.md](ETAPA_5_EXIT_CRITERIA.md) | Especificação detalhada dos oito objetivos e evidências anteriores |
| [ETAPA_5_TRACKER_MESTRE.md](ETAPA_5_TRACKER_MESTRE.md) | Tracker anterior preservado para comparação; **TRACKER.md é a referência vigente** |
| [CANARY_DIFFERENTIAL.md](CANARY_DIFFERENTIAL.md) | Metodologia de comparação e limites das evidências diferenciais |
| [CPU_INTERPRETER_COVERAGE.md](CPU_INTERPRETER_COVERAGE.md) | Inventário de instruções, análise detalhada da CPU e riscos |
| [vmx-vmx128-coverage.md](vmx-vmx128-coverage.md) | Cobertura e ressalvas VMX/VMX128 |
| [kernel-rust-coverage.md](kernel-rust-coverage.md) | Detalhes de ABI e implementação do kernel |
| [kernel-export-inventory.md](kernel-export-inventory.md) | Catálogo de exports xboxkrnl e XAM |
| [XEX_LOADER_CONTRACT.md](XEX_LOADER_CONTRACT.md) | Contrato de parsing, carregamento e segurança XEX |
| [HOMEBREW_XSDK_SBRK_BOOT_BLOCKER.md](HOMEBREW_XSDK_SBRK_BOOT_BLOCKER.md) | Investigação e correção da recursão TLS/XSDK |
| [RUST_REWRITE_PLAN.md](RUST_REWRITE_PLAN.md) | Roadmap histórico do rewrite; algumas seções são desatualizadas |
| [SUBSYSTEM_INVENTORY.md](SUBSYSTEM_INVENTORY.md) | Inventário de subsistemas do baseline |
| [TECHNICAL_AUDIT_PHASE_1.md](TECHNICAL_AUDIT_PHASE_1.md) | Auditoria inicial, riscos e comparação do baseline |

## Política editorial

1. Novos problemas: registrar no documento de subsistema adequado e vincular ao Pxx em `TRACKER.md`.
2. Mudanças em prioridade ou aceitação: editar primeiro `TRACKER.md`, mantendo contagem fixa.
3. Evidências: anotar SHA, workflow, Windows/Linux, teste e limitação; distinguir teste sintético de execução real.
4. Referências antigas: não apagar provas, logs ou diagnósticos sem migração explícita e revisão de vínculos.
5. Estado divergente entre documentos: prevalece o `TRACKER.md` **somente para planejamento/aceitação**; para afirmar um fato novo, confirmar em teste do SHA correspondente.
