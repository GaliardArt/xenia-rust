# Kernel, runtime, loader e serviços — estado e problemas

> **Política vigente (M0, 2026-12-15):** somente Linux. Os critérios de aceite atuais estão em [TRACKER.md](TRACKER.md) e [CONTRATO_EXECUCAO.md](CONTRATO_EXECUCAO.md). Referências anteriores a Windows e gates incrementais abaixo documentam o histórico técnico, **não** definem tarefas do ciclo atual. O primeiro objetivo gráfico posterior ao M0 é reproduzir fielmente a semântica do comando real em RPTR=769, sem expansão de escopo.


> Xenia Rust | `rust-rewrite` | Revisão documental: 2026-12-14
> Fonte operacional: [TRACKER.md](TRACKER.md). Abrange B03, B04, B06–B09, B11 e dependências de B12; semântica de instrução é tratada em [CPU.md](CPU.md).

## Objetivo

Sustentar execução de títulos Xbox 360 com processos, threads Xenon, escalonamento, traps, syscalls, exceções e interrupções, temporização, objetos de sincronização, loader XEX, memória guest, VFS/NT I/O, áudio, controles e XAM, com ABI e efeitos observáveis compatíveis.

## Funcionalidade existente (não equivale a aceite)

- Handles com geração, objetos nomeados, eventos, semáforos, mutants, timers, wait-one/any/all e ciclo de vida de guest threads.
- Scheduler cooperativo com estado dos **seis hardware threads**; quanta PPC, save/restore de contexto e bridges para traps LEV=0/LEV=2.
- Estruturas guest e codecs big-endian para X_KTHREAD, KPCR/KPRCB, dispatcher/APC/DPC e testes de ABI.
- Catálogo de **922 exports xboxkrnl e 1.741 xam**; registro/resolução não significa implementação. Há shims parciais de syscalls, memória, arquivos e XAM.
- Parser e mapper XEX2 com suporte a imagens sem criptografia e compactação BASIC, imports em cenários suportados, testes sintéticos e rollback limitado.
- Memória com reserva/commit/release e algumas operações de decommit/protect, MMIO e física; VFS em memória e operações NT básicas.
- Integração sintética XEX/loader/traps/kernel encerrada com sucesso em Linux e Windows; runtime real e boot ainda não comprovados.

- **P07/P08 — estabilidade do teste de timestamp no Windows (incremental):** o teste `timestamp_bundle_refreshes_without_guest_quanta` agora aguarda, por ate 1 segundo, a atualizacao autonoma dos dois contadores pelo worker de clock, exigindo crescimento e monotonicidade e sem forcar ticks. Evita a suposicao incorreta de que `sleep(5 ms)` obrigatoriamente agenda o worker. Isso nao modifica o clock de producao nem fecha fidelidade temporal.\n\n## Lacunas por frente

| Frente | Problema | Pacotes |
| --- | --- | --- |
| B03 Kernel/XAM | Exports não implementados/sem efeito correto; ABI, lifecycle, callbacks e dispatcher incompletos | P05, P06, P07, P16 |
| B04 Memória | Permissões granulares, aliases, MMIO completo, coerência e semântica NT | P11 |
| B06 Loader XEX | Criptografia, NORMAL/LZX, patches, relocations/variantes e módulos de títulos reais | P10 |
| B07 VFS/NT I/O | Paths, volumes, dispositivos, diretórios, info/seek, offsets, async e handles | P12, P13 |
| B08 Runtime contínuo | Probe limitado; falta main loop completo, frontend, yield, encerramento e integração | P07, P08, P09 |
| B09 Exceções/interrupções | Entrada/retorno arquiteturais, SRR/MSR, DAR/DSISR, IRQL, DPC/IPI e preempção | P04, P06 |
| B11 APU/HID/XAM | Áudio, controllers, entrada, perfis, conteúdo e demais serviços | P14, P15, P16 |
| B12 Boot | Integração real de serviços, execução e GPU com frame | P35, P36 |

## Regras importantes de correção

1. **Não implementar export como success vazio.** ABI, buffers, alterações guest, erros NTSTATUS e ownership devem corresponder ao contrato.
2. **Não bypassar guest XSDK no loader normal.** O antigo loop recursivo TLS foi corrigido na CPU; histórico `sbrk` ainda contém risco upstream e diagnóstico opcional, não solução de compatibilidade.
3. **Não contar como boot** probe com limite de instruções, mensagens de startup, XEX inspecionado ou fluxo PM4 não apresentado.
4. Objetos APC/DPC: validar FIFO, rundown, cancelamento, terminação anormal e limpeza de referências guest/host.
5. Tempo: `Instant` monotônico, unidades NT, deadlines, DPC, quantum, prioridades/boost/decay e efeito real entre threads.
6. Exceções: não mascarar 0x300/0x600/0x700/0x800; registrar estado de entrada e retorno, corrigindo a causa raiz.
7. Toda mudança precisa de testes positivos/negativos e verificação Windows/Linux; comparação com Canary quando aplicável.

## Ordem recomendada

1. **P04–P08** — exceções, exports encontrados no probe, APC/DPC, temporização e execução contínua.
2. **P10–P13** — loader, memória e NT I/O para os casos efetivamente observados, sem adiar completude exigida.
3. **P09/P14–P16** — aplicação/frontend, controles, áudio e serviços XAM.
4. **P33/P35/P36** — diferencial real, integração e boot sem bypass nos dois sistemas.

Executar frentes independentes em paralelo, mas aceitar B08/B12 apenas com runtime e apresentação real.

## Evidência e fontes de aprofundamento

- [Cobertura de kernel Rust](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/kernel-rust-coverage.md).
- [Inventário de exports](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/kernel-export-inventory.md).
- [Contrato XEX](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/XEX_LOADER_CONTRACT.md).
- [Diagnóstico do homebrew XSDK/TLS](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/HOMEBREW_XSDK_SBRK_BOOT_BLOCKER.md).
- [Protocolo diferencial](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/CANARY_DIFFERENTIAL.md).
- [Critérios da Etapa 5](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/ETAPA_5_EXIT_CRITERIA.md).
