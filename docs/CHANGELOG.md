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

## 2026-12-15 — M1: primeiro DRAW guest no RPTR 769 — CONCLUÍDO

**Resultado implementado:** o primeiro point-list AutoIndex do XSDK tem `RB_MODECONTROL=4` (Color/Depth) e `RB_SURFACE_INFO.surface_pitch=0`. O Canary retorna sem raster para esta condição nos backends Vulkan e D3D12. Foi implementado um gate estreito para essa semântica, usando o writeback RPTR normal do PM4, sem fake EDRAM ou raster.

**Evidência autêntica Linux (código `9af5cd55`):** 24 draws com superfície ausente; engine RPTR 826; guest writeback RPTR 826; fence=0; 206 pacotes. O primeiro draw em 769 foi concluído sem emular um triângulo. CI Linux [49588535005](https://github.com/GaliardArt/xenia-rust/actions/runs/49588535005) e prova XEX [49588535092](https://github.com/GaliardArt/xenia-rust/actions/runs/49588535092) aprovados. Testes positivos/negativos validam que um draw subsequente com pitch não-zero permanece bloqueado e COPY mode não obtém a conclusão automática.

**Canary:** confronto de estado real do XEX com a implementação-fonte do Canary; **não houve execução diferencial do mesmo XEX no binário Canary**. Este limite não foi usado para inventar um no-op. O comportamento vem do early return explícito por pitch zero.

**Próximo bloqueio observado, sem iniciar novo trabalho:** RPTR 826, cabeçalho `0xC0043C00` (`UnsupportedPacket`). Os 36 pacotes formais permanecem no placar legado 2/36: M1 é uma fatia vertical concluída, não aceite de P17/P18/P29 completos.

## 2026-12-15 — M2: shaders reais do XSDK homebrew observado — CONCLUÍDO

- Vertex shader real de 24 DWORDs traduzido para SPIR-V (110 DWORDs) e pixel shader real de 9 DWORDs traduzido para SPIR-V (72 DWORDs), com máscaras/exportações comparadas ao código-fonte Canary e aceitas pelo validador Vulkan 1.0.
- O desenvolvedor executou ambos na GPU física AMD RX 580 (RADV POLARIS10) com readback de um pixel central RGBA zero e fundo preservado. Resultado do teste: 1 aprovado, 0 falhas; evidência fornecida na conversa, não no runner CI.
- **Fechamento do escopo real:** instrumentação de `IM_LOAD_IMMEDIATE` registra só uploads PM4 com RPTR concluído. [Prova XEX Linux 49602828368](https://github.com/GaliardArt/xenia-rust/actions/runs/49602828368): **4 uploads, 2 microcódigos únicos (VS/PS já traduzidos), 0 não suportados, sem truncamento**.
- [CI Linux 49603119804](https://github.com/GaliardArt/xenia-rust/actions/runs/49603119804) verde no SHA de código `965421cc` (format, Clippy, workspace, SPIR-V). Logs do XEX preservados no Actions, workflow temporário retirado.
- **Limite de aceitação:** marco concluído **para esse percurso do homebrew**, não para todas as possibilidades Xenos; não implica frame guest, EDRAM ou diferencial binário Canary. P01–P36 permanece 2/36. Próximo marco M3 só começa com comando guest real de render target e efeito rastreável, sem desenhar um frame artificial para melhorar métricas.

## 2026-12-18 — M3: pixels guest do XEX autêntico — CONCLUÍDO

M3.5 (trace e snapshot tipado com proveniência, gate automatizado) e M3.6 (dispatcher PM4→snapshot, tradução e execução de shaders, RT/EDRAM persistentes, raster físico, resolve kConvert+clears, writeback atômico, causalidade RPTR/fence, diferencial, prova final). Evidência: `docs/evidence/m3.6.9-rx580.txt` (código `5d327cc1`, RX 580/RADV, duas execuções idênticas, CI verde).

## 2026-12-18 — M4: frame guest do XEX autêntico apresentado — CONCLUÍDO

`XE_SWAP` do `triangle.xex` apresentado (`accepted=1`) na RX 580 e no CI (lavapipe), frame idêntico ao da memória guest. Evidência: `docs/evidence/m4-authentic-rx580.txt` (código `b3ab3784`).
