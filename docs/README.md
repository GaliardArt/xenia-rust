# Documentação ativa — Xenia Rust

| Documento | Papel |
| --- | --- |
| [CONTRATO_EXECUCAO.md](CONTRATO_EXECUCAO.md) | Linux-only, objetivo fechado, estado de encerramento e fail-closed |
| [TRACKER.md](TRACKER.md) | Marcos M0–M8 e rastreabilidade congelada P01–P36 |
| [CHANGELOG.md](CHANGELOG.md) | Entregas e decisões **por marco** |
| [CPU.md](CPU.md) | Referência técnica CPU |
| [GPU.md](GPU.md) | Referência técnica GPU |
| [KERNEL.md](KERNEL.md) | Referência técnica kernel/serviços |
| [archive/HISTORY_LEGACY_2026-12-15.md](archive/HISTORY_LEGACY_2026-12-15.md) | Histórico antigo integral |

## Manutenção

1. O marco ativo é a única prioridade; problemas laterais ficam no backlog.
2. `CHANGELOG.md` registra marcos, não cada commit. O histórico fino é do Git.
3. Antes de integrar: `sh scripts/check.sh`; CI e provas apenas Linux.
4. CI verde não equivale a boot; sem efeito Vulkan/EDRAM guest real não há frame.
5. Referências Windows nos documentos técnicos legados são informações históricas, fora do ciclo atual.
