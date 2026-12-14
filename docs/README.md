# Documentação ativa — Xenia Rust

Este diretório contém apenas os documentos necessários à operação corrente. O Git mantém o histórico técnico detalhado removido da árvore ativa.

| Documento | Responsabilidade |
| --- | --- |
| [TRACKER.md](TRACKER.md) | Fonte única de prioridades, ordem, 12 frentes, 36 pacotes, critérios de aceite |
| [CPU.md](CPU.md) | ISA PowerPC/Xenon, VMX, FP e conformidade |
| [GPU.md](GPU.md) | Xenos, PM4, shaders, Vulkan e apresentação |
| [KERNEL.md](KERNEL.md) | Kernel, XEX, runtime, memória, VFS, I/O, APU, HID e XAM |
| [HISTORY.md](HISTORY.md) | Registro cronológico das alterações, provas e pendências |

## Histórico técnico preservado

Os 13 relatórios anteriores (cobertura, auditoria, loader, diferenciais, problemas de boot e critérios históricos) foram removidos **somente da árvore ativa** para eliminar duplicações. Permanecem no [snapshot documental anterior à limpeza](https://github.com/GaliardArt/xenia-rust/tree/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs). Links para fontes específicas dentro de CPU/GPU/KERNEL/TRACKER apontam para esse commit fixo.

## Regras de manutenção

1. **Atualizar HISTORY.md no mesmo commit de cada alteração realizada pelo assistente**, inclusive código, testes, CI e documentação. Registrar data, escopo Pxx/Bxx, efeito, evidências e pendências. Para commits externos, não alegar atualização automática; reconciliar no próximo acompanhamento.
2. TRACKER.md continua a única fonte de prioridade/aceitação, com denominadores congelados: **12 frentes, 8 objetivos e 36 pacotes**.
3. Documentar comportamento novo no documento do subsistema correspondente. Detalhes operacionais e critérios ficam no TRACKER.
4. Sem teste no SHA certo, relatar "não validado"; CI verde não equivale a boot, Vulkan inicializado não equivale a draw.
5. Revisões históricas devem ser consultadas como evidência de época, não como estado vigente.
