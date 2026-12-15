# CHANGELOG — marcos do Xenia Rust

> Histórico detalhado preservado no Git e em [archive/HISTORY_LEGACY_2026-12-15.md](archive/HISTORY_LEGACY_2026-12-15.md). Não atualizar por microcommit.

## 2026-12-15 — M0: nova metodologia — CONCLUÍDO

- Contrato Linux-only; Windows fora do escopo ativo.
- Planejamento reorganizado para marcos M0–M8; mapa antigo de 36 pacotes mantido como rastreabilidade.
- Política de **um objetivo até concluir**: sem escopo crescente, conclusão comprovada, estado explícito.
- Integrações e diferenciais de alto custo deslocados para o ciclo manual/programado, com CI Linux rápido.
- Checagens locais e toolchain fixado na versão usada pelo CI anterior.
- Primeiro DRAW real no RPTR 769 **permanece bloqueado**, sem primeiro frame comprovado.

## Referência anterior

SHA `7f81322f44c9691e76a58421afcc4ab89910a9b4`. Informações anteriores são históricas, não aprovação dos marcos novos.

### Evidência de conclusão do M0

- CI Linux único aprovado no SHA de código `fee141a7fa6d7ce61f40ff3a85815837f3aa79fe` (Actions run `49587281015`): verificador de pureza, rustfmt, Clippy, testes workspace e SPIR-V.
- Documentos posteriores são alterações apenas de Markdown e intencionalmente não disparam o CI rápido, conforme política de custo.
- Fluxos homebrew/Canary estão disponíveis via `workflow_dispatch` na `rust-rewrite`. **Limitação explícita:** `schedule` só dispara para workflows existentes na branch padrão do GitHub; os cron na `rust-rewrite` não equivalem a execução noturna comprovada. A ativação automática futura exigirá configuração separada, sem reabrir M0 nem impedir M1.
- Os hooks Git precisam ser ativados por clone com `git config core.hooksPath .githooks`; não houve execução local nesta sessão, mas seus comandos equivalentes passaram no CI Linux.
