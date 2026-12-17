# Contrato de execução — Xenia Rust

## Plataforma

**Linux é obrigatório em todas as etapas. Windows deve ser OMITIdo** Cada alteração de código deve preservar compilação e validação de testes nas duas plataformas; Linux não é opcional nem secundário. Probes que dependem de GPU Vulkan física ou de infraestrutura específica podem ser Linux-only, desde que isso seja explicitamente limitado ao probe e não substitua a matriz multiplataforma do workspace.

## Objetivo único e escopo fechado

1. Definir antecipadamente **resultado observável**, critério de conclusão e escopo mínimo.
2. Reproduzir o problema real e consultar o Canary no início, sem investigar indefinidamente caminhos irrelevantes ao XEX.
3. Implementar a solução até o resultado definido; testes positivos/negativos são obrigatórios, mas proporcionais.
4. Resolver novos bloqueios apenas se forem dependências diretas. Melhorias opcionais, bugs adjacentes e grandes refatorações vão ao backlog; não adicionar tarefas infinitamente.
5. Validar fmt/Clippy/testes **antes** de integrar em Windows e Linux. Preferir branch de trabalho e squash, com um commit por mudança funcional, não commits de rustfmt.
6. Encerrar o objetivo com **CONCLUÍDO** (efeito e provas), **BLOQUEADO** (impedimento técnico reproduzido) ou **SUBSTITUÍDO** (nova abordagem justificada). Identificar o bloqueio não equivale a concluir a implementação.

## Invariantes

- Nenhum bypass silencioso, sucesso vazio em export, no-op inventado ou fake fence.
- RPTR, fence, EDRAM e IRQ avançam somente com efeito guest concluído e verificado.
- CI verde, shader sintético e framebuffer host-only **não** comprovam primeiro frame guest.
- GPU física Linux e trace/proveniência são necessários para aceitar rasterização real; isso não dispensa build e testes Windows.
- O Canary é referência diferencial, não verdade infalível: divergências corrigidas, intencionais ou bloqueadoras devem ser classificadas.

## Forma de entrega

**SHA · objetivo · resultado observado · prova · CI Linux · estado final.** Não avançar para outro objetivo com o anterior aberto. `CHANGELOG.md` somente por marco; `git log` registra os commits.
