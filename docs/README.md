# Documentação ativa — Xenia Rust

| Documento | Papel |
| --- | --- |
| [CONTRATO_EXECUCAO.md](CONTRATO_EXECUCAO.md) | Linux-only, objetivo fechado, estado de encerramento e fail-closed |
| [Rules.md](Rules.md) | Regras operacionais obrigatórias: escopo, commits, validação, Actions e relatório/continuidade |
| [Context.md](Context.md) | Memória geral do projeto: objetivos, decisões, ambiente, histórico, estado e retomada |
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

## Ativar verificações locais

Após clonar no Linux, execute `git config core.hooksPath .githooks`. O pre-commit verifica formatação e o pre-push executa `sh scripts/check.sh` (fmt, Clippy e testes). Os hooks não substituem CI; precisam ser habilitados por clone. Na falta de toolchain local, declarar a limitação e corrigir falhas no CI, sem declarar validação local inexistente.

**Limite de automação:** `workflow_dispatch` está disponível na branch de trabalho; agendamentos `schedule` só operam automaticamente quando o workflow está presente na branch padrão do GitHub. Não contar cron configurado em `rust-rewrite` como execução noturna verificada.


M3 XEX provenance: see [`docs/TRACKER.md`](TRACKER.md) and [`docs/Context.md`](Context.md) for the pinned upstream XSDK triangle identity, SHA-256, Linux build recipe and execution evidence.
