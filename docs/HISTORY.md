### 2026-12-15 — Corrigir caminho publico do backend Vulkan na CLI
- Base 7122e45. Rust rewrite checks encontrou E0433: o tipo SynchronizedVulkanDrawBackend pertence a xenia_vulkan::gpu_draw_bridge. Corrigido import sem alterar criterios de draw. GPU.md/HISTORY.md atualizados no commit. Validar sete workflows novamente.

### 2026-12-15 — Formatar regressao de MMIO GPU fisico
- Base ba04ac1. Aplicadas as quebras de rustfmt observadas no teste do ponto real rejeitado. Sem mudanca de semantica. GPU.md e HISTORY.md no mesmo commit; sete workflows no novo SHA.

### 2026-12-15 — Connect CP_RB_WPTR PM4 execution to exclusive physical memory
- Base 09677725. CPU MMIO kick now uses GuestPhysicalMemory and transactional PM4 entrypoint rather than per-word callbacks. Add strict point-draw backend rejection before Vulkan/RT bootstrap. Opt-in probe-title --diagnostic-gpu-vulkan attaches host Vulkan without substituting synthetic guest evidence. Positive integration evidence: backend receives physical word and correct packet boundary; negative evidence: point rejection preserves pending draw, RPTR and fence.
- GPU.md/HISTORY.md updated together with code. Point Vulkan raster, independent RT/VS/PS/readback and physical device tests remain open. Acceptances 2/36; verify seven workflows on final SHA.

### 2026-12-15 — Corrigir rustfmt da regressao de draw real
- Base 55759360. O workflow Rust rewrite checks detectou apenas formatacao no assert negativo do probe; corrigida a quebra de linha, sem alterar semantica, RPTR/fence, RT ou Vulkan. GPU.md/HISTORY.md no mesmo commit; revalidar sete workflows.

### 2026-12-15 — Probe autentico do primeiro DRAW_INDX_2 do XSDK
- Base: 0189ca5a. Lidos os logs reais dos jobs de homebrew Linux/Windows: DrawBackendUnavailable no RPTR 769, primeiro DRAW_INDX_2 com primitiva 1 e count 1 (AutoIndex), nao triangle-list de tres indices. WPTR=876 no probe normal, fence=0. Gates RT/VS/PS/cobertura/readback nao executados.
- Novo gate observavel no probe + regressao positiva/negativa para a forma do draw; workflow exige o resultado do XEX real nos dois sistemas. Sem fake draw/RT, sem commit fisico, sem avancar RPTR/fence. P29/P30 em aberto; 2/36 aceitos.

### 2026-12-15 — Formatar regressão Vulkan de primeiro RT autenticado
- Base: 3737c568. Aplicadas 3 correções rustfmt no teste de primeiro RT, com GPU.md/HISTORY.md no mesmo commit.
- Sem mudança de semântica ou redução dos gates. Revalidar sete workflows.

### 2026-12-15 — P27/P29/P30: regressão de bootstrap real sem EDRAM prévia
- Base: 7515ac80. Na fixture de GPU, backend novo sem seed/binding recebe triângulo fullscreen gerado de vertex fetch guest.
- Negativo: modo no-op 0 falha com RPTR e geração de EDRAM intactos. Positivo: modo 4 exige Vulkan draw/readback verificado e publica pixels+RPTR=5 atomicos, geração=1 e binding autenticado.
- O teste executa a GPU quando Vulkan está disponível; CI sem Vulkan pode ignorar esse trecho. Não equivale a boot real.
- Código e GPU.md/HISTORY.md no mesmo commit; validar sete workflows.

### 2026-12-15 — P28/P29: RB_MODECONTROL color/depth explícito antes do PM4 retire
- **Base:** accb735d. Rejeitar draw físico em modo no-op 0 ou COPY 6 sem clear. Exigir modo 4 (color/depth) para primeiro overwrite e draws posteriores.
- **Regressões:** raster aceita modo color/depth 4 e recusa modo COPY 6; fixture Vulkan física marca seus draws como modo 4. Sem alteração de RPTR/fence sem prova.
- GPU.md e HISTORY.md no mesmo commit; revalidar sete workflows.

### 2026-12-15 — Formatação da prova Vulkan de primeiro overwrite guest
- Base: acd2cfaa. Aplicadas 17 correções rustfmt a gpu_draw_bridge.rs e pm4_raster_proof.rs a partir dos diffs do Rust rewrite checks.
- Sem liberação de amostras externas nem retirada de gates de EDRAM/RPTR/fence. GPU.md e HISTORY.md no mesmo commit.
- Revalidar sete workflows.

### 2026-12-15 — Sentinela anti-falso-positivo no bootstrap de RT
- **Base:** 087928b1. O attachment temporário Vulkan recebe uma cor de sentinela distinta em cada canal do resultado guest; readback idêntico a um attachment inalterado não satisfaz a prova integral.
- O sentinel é host-only e nunca cria EDRAM guest. GPU.md/HISTORY.md no mesmo commit, manter fail-closed.
- Validar os sete workflows no SHA final.

### 2026-12-15 — P27/P29/P30: autenticar primeiro RT por DRAW guest de cobertura integral
- **Base:** 9b5f8240. Novo oráculo independente com cobertura de todos os centros de pixel, cor uniforme derivada de PS guest e comparação integral do readback Vulkan.
- **Produção:** primeiro draw só cria binding com EDRAM geração zero e máscara total, shader/VS suportados, RT guest validado e batch atômico pixels físicos+RPTR confirmado; caso contrário permanece fail-closed.
- **Testes:** cor positiva, pixel forjado, máscara parcial, cobertura parcial e readback truncado; nenhuma amostra diagnóstica externa pode autenticar RT.
- **Sem falsa conclusão:** não há nova comprovação de boot/primeiro frame; kNull COPY não implementado. Código e GPU.md/HISTORY.md no mesmo commit.
- **CI:** validar os sete workflows do SHA final.

### 2026-12-15 — P27/P29: validação diferencial de COPY sem origem e regressão 32x32
- **Base:** 34fdda6e. O Xenia de referência aceita apenas `kRaw` e `kConvert` como resolve implementado; não assumir que `kNull` é um clear seguro sem origem anterior.
- **Correção:** o triângulo de clear da fixture Vulkan 32×32 agora cobre o canto extremo com margem maior que um pixel. Unit test positivo/negativo verifica que a geometria antiga é inadequada para 32×32, embora sirva para 32×16.
- **Limites:** sem nova autenticação de RT, progresso de RPTR/fence ou boot real. GPU.md e HISTORY.md atualizados no mesmo commit.
- **CI:** validar os sete workflows do novo SHA.

### 2026-12-15 — Clippy da API de COPY-clear transacional
- Base: d3f6b3d9. O método interno recebe oito argumentos do contrato PM4; adicionada anotação cirúrgica `#[allow(clippy::too_many_arguments)]`, mantendo todos os demais lints como errors.
- GPU.md/HISTORY.md no mesmo commit. Retomar sete workflows no SHA final.

### 2026-12-15 — Corrigir borrow após ampliar binding de geração EDRAM
- **Base:** ded21d54. Rust CI identificou E0382 no teste de identidade: `GuestRenderTargetBinding` agora contém snapshot de Vec e deixou de ser Copy. Corrigido com clone na fixture, preservando lógica de produção.
- GPU.md e HISTORY.md no mesmo commit; revalidar sete workflows.

### 2026-12-15 — Ajustar rustfmt do clear causal e da prova E2E
- **Base:** b262da1e. Correções exatas em edram_persistence.rs e gpu_draw_bridge.rs conforme o formato exigido pelo Rust rewrite checks. Não muda execução ou provas.
- **Documentação:** GPU.md e HISTORY.md no mesmo commit; executar novamente sete workflows.

### 2026-12-15 — P27/P29/P30: regressão guest COPY-clear -> Vulkan DRAW -> commit físico
- **Base:** b2fac3ac. A fixture Vulkan valida a sequência positiva autenticada: EDRAM antiga branca é resolvida ao guest físico, EDRAM nova recebe clear opaco, RPTR=3 é atômico; o draw seguinte restaura attachment preto, renderiza o PS guest, prova readback e publica RPTR=4.
- **Negativos:** COPY sem fetch válido, RPTR fora de ring, estados não suportados permanecem bloqueados. A inicialização sintética de RT permanece estritamente sob cfg(test).
- **Proveniência:** o primeiro clear autêntico partindo de EDRAM desconhecida ainda não pode ser certificado; não há frame real comprovado.
- **Documentação:** GPU.md e HISTORY.md no commit. Validar sete workflows completos.

### 2026-12-15 — P27/P29/P30: COPY+clear transacional sobre EDRAM pré-existente e autenticada
- **Base:** 55f7878e. Novo executor conservador COPY-mode RT0 raw para clear preto opaco; exige origem EDRAM já autenticada e geometria guest completa, scissor/viewport completos, sem cull.
- **Ordem causal:** stage de EDRAM pós-clear; commit físico atômico de EDRAM *anterior* e próximo RPTR; só depois instalar novo estado EDRAM. O binding registra a versão anterior escrita em físico, e o próximo draw valida essa versão antes de promover seu próprio resolve.
- **Limites:** não cria binding para primeiro RT desconhecido; não aceita comandos COPY com outras cores, clipping, depth, MSAA, outros formatos ou sem backing. Nenhum frame real demonstrado.
- **CI:** validar sete workflows no SHA final, corrigir regressões. Código, GPU.md e HISTORY.md no mesmo commit.

### 2026-12-15 — Ajustar rustfmt e deduplicar o fetch do inspector COPY
- **Base:** 7c85b415. Removida a validação redundante do fetch no inspector de bounding box, delegando ao leitor comum. Removida linha em branco reportada por rustfmt.
- **Efeitos:** mantém provas conservadoras e nenhum commit de CLEAR, RT, RPTR ou fence. GPU.md e HISTORY.md neste mesmo commit.
- **CI:** validar sete workflows do SHA final.

### 2026-12-15 — P27/P29/P30: cobertura real do COPY-clear, sem inferência por bounding box
- **Base:** 943c63f7. Novo `prove_guest_copy_clear_full_coverage` verifica todas as arestas contra quatro centros extremos e margem interior de um pixel, derivando os vértices do fetch físico guest.
- **Regressões:** triângulo com bbox completo mas cobertura de meia superfície é rejeitado; oversized com cobertura completa é aceito apenas como observação geométrica; degenerate, backing ausente, extent inválido são rejeitados.
- **Limite estrutural:** resolve copia EDRAM antiga para destino físico e depois limpa a EDRAM; o preflight de draw posterior não pode exigir igualdade desses dois estados após o clear sem gerenciar a geração separada. Não há produtor de `GuestRenderTargetBinding` de produção nem conclusão causal COPY+clear nesta entrega.
- **Documentos:** GPU.md e HISTORY.md no mesmo commit. Validar 7 workflows no SHA final.

### 2026-12-15 — Formatar regressão COPY-clear vs RPTR
- Base: fbaaea50. Aplicada correção rustfmt às duas atribuições de registradores na regressão de clear.
- Sem alteração de lógica ou de aceitação de DRAW_INDX_2; GPU.md/HISTORY.md no mesmo commit.
- Validar sete workflows do novo SHA.

### 2026-12-15 — P29/P30: COPY-mode clear não pode usar conclusão de draw comum
- Base: e76ee6df. Ampliado teste Vulkan transacional: após um draw positivo de fixture, um segundo comando com RB_MODECONTROL=COPY e color_clear_enable falha com UnsupportedState sem alterar centro de EDRAM, geração ou RPTR.
- Sem autenticar clears reais. Documentos GPU.md e HISTORY.md atualizados no mesmo commit.
- Validar sete workflows do SHA final.

### 2026-12-15 — Corrigir Clippy no teste de geometria PM4
- Base: 19193528. Removida operação identity_op da fixture de endian inválido; produção inalterada.
- GPU.md e HISTORY.md no mesmo commit. Validar sete workflows do novo SHA.

### 2026-12-15 — Formatação do inspector de geometria de resolve
- Base: 7b15762c. Corrigidas três diferenças rustfmt no inspector segundo o workflow Rust rewrite checks.
- GPU.md e HISTORY.md no mesmo commit. Sem alteração de semântica de PM4, RT ou RPTR/fence.
- Revalidar os sete workflows do SHA final.

### 2026-12-15 — P27/P29: geometria de resolve obtida do vertex fetch guest
- **Base:** 2f94470a. Novo inspector lê os três vértices float2 do fetch constant zero e valida o bounding box completo; não cria binding nem escreve EDRAM.
- **Testes:** geometria full-surface, tamanho diferente, memória ausente, endian incompatível e NaN.
- **Limite:** o bbox é apenas necessário, sem provar cobertura após clipping nem side effects COPY+clear. RPTR/fence permanecem imutáveis.
- **Documentação:** GPU.md e HISTORY.md atualizados no mesmo commit. Revalidar sete workflows.

### 2026-12-15 — Correção rustfmt do decoder de COPY-mode
- Base: 2fac3d3b. Corrigida formatação de importações no teste de guest clear conforme Rust rewrite checks.
- Código, GPU.md e HISTORY.md no mesmo commit; nenhuma mudança na segurança PM4 nem autenticação de EDRAM.
- Validar sete workflows no SHA corrigido.

### 2026-12-15 — P27/P29/P30: distinguir COPY-mode color clear de escrita de registrador
- **Base:** 71ac0680. Registradores Xenos validados contra os nomes e bitfields de Xenia (RB_MODECONTROL=0x2208, RB_COPY_CONTROL=0x2318, RB_COLOR_CLEAR=0x231e).
- **Código:** decodificação restrita de intenção de color clear em modo COPY; nenhuma instrução de inicialização guest ou binding é inventada. Bridge PM4 rejeita essa intenção na via de draw comum, preservando RPTR/fence.
- **Testes:** candidato RT0 positivo, comandos sem clear, modo incorreto, outros RT/depth/MSAA e flags desconhecidas, registros truncados. Documentação GPU.md no mesmo commit.
- **Bloqueio:** resolve autêntico requer geometria de fetch e cópia dos pixels anteriores antes da limpeza de EDRAM. O produtor de binding PM4 permanece ausente, portanto DRAW_INDX_2 segue fail-closed.
- **CI:** confirmar os sete workflows do commit final antes de qualquer aceite.

### 2026-12-15 — Ajustar rustfmt e import duplicado da integração PM4
- Base: 1d1e3c7b. Corrigidas as diferenças de rustfmt e removida importação duplicada de EdramColorTarget; sem mudança de lógica.
- GPU.md e HISTORY.md atualizados no mesmo commit. Manter fail-closed e reexecutar os sete workflows.

### 2026-12-15 — P27/P29/P30: teste integrado Vulkan com clear autenticado sintético
- Base: 80b7ffa0. Regressão Vulkan de DRAW_INDX_2 no método transacional, com estado inicial EDRAM sintético exclusivamente de teste.
- Execução positiva: shaders guest e fetch físico, draw Vulkan, readback verificado por oráculo de raster guest, commit EDRAM+cor+RPTR no mesmo batch. Negativo: RPTR inválido não reapresenta nem altera geração.
- O produtor do clear autenticado existe **apenas sob cfg(test)**; nenhum histórico diagnóstico pode autenticar RT guest em produção. Não habilita boot real.
- GPU.md e HISTORY.md no mesmo commit; validar sete workflows.

### 2026-12-15 — P27/P29/P30: caminho Vulkan guest vinculado ao RT autenticado
- Base: 85a4d1dc; código, regressões, GPU.md e HISTORY.md no mesmo commit.
- Backend físico transacional agora exige RT guest autenticado que corresponda ao EDRAM RT0 e ao RB_COPY destino; sem inicialização comprovada falha antes de submeter.
- Com vínculo: valida destino e RPTR, restaura conteúdo EDRAM físico coerente, prepara VS/PS de microcódigo guest, cria attachment no tamanho RT, submete Vulkan, verifica readback por raster oracle independente e faz commit atômico pixels+RPTR e EDRAM.
- Segurança: nenhum comando PM4 de inicialização do RT está implementado e o caminho diagnóstico não pode produzir o vínculo; a produção continua fail-closed sem liberação artificial de DRAW_INDX_2, RPTR/fence.
- Testes: vínculo de EDRAM e destino físico, ausência de RT inicializado e readbacks/cobertura negativos existentes. Validar sete workflows no SHA final.

### 2026-12-15 — Formatar prova raster e integração no readback
- Base: 45b0003a; correção exata das cinco diferenças reportadas por cargo fmt --check no workflow Rust rewrite checks.
- Código e GPU.md/HISTORY.md no mesmo commit; aguardar sete workflows de Windows/Linux antes de aceitar regressões.
- Sem mudanças semânticas nem liberação de DRAW_INDX_2/RPTR/fence.

### 2026-12-15 — P24/P27/P29: verificar cobertura raster e cor guest no readback Vulkan
- **Base:** 84cb1f64. Código, regressões, GPU.md e HISTORY.md nos mesmos commits.
- **Código:** nova referência raster independente de dados de readback; usa saídas de VS guest, PS de ADDv de constantes e os estados conservadores de viewport. Rejeita estados de cull, clipping, cor não exata e readbacks inconsistentes; testa todos os pixels distantes das bordas e exige foreground/background.
- **Integração:** a transação diagnóstica físico/EDRAM de primeiro draw valida o readback Vulkan antes do commit. O guest PM4 não recebe autorização, pois o target offscreen diagnóstico não está ainda associado causalmente ao RT guest.
- **Testes:** casos positivos e negativos de readback adulterado, formato/truncamento, shader e raster não suportados.
- **CI:** sete workflows devem concluir no SHA resultante; nenhum aceite fictício P29/P30.

### 2026-12-15 — Correção Clippy de índices no teste do oráculo
- Base: eb77704e; corrigidos os índices constantes do teste segundo o erro `clippy::identity_op` do workflow 49564647577, sem alterar produção.
- GPU.md e HISTORY.md atualizados no mesmo commit; teste completo e sete workflows devem terminar no SHA final.

### 2026-12-15 — Formatação e reserva explícita do verificador de pixels
- Base: 1b29b6cf; rustfmt corrigido conforme o workflow. O verificador da referência CPU ainda não é invocado no PM4 nem no caminho diagnóstico para evitar selecionar coordenadas de prova não causais; a reserva está explícita.
- Sem alteração do aceite, RPTR/fence ou comportamento Vulkan; GPU.md/HISTORY.md no mesmo commit.
- Revalidar os sete workflows.

### 2026-12-15 — P24/P27/P29: referência interna para prova de pixels
- **Base:** 9748f661; o oráculo CPU deriva a saída constante do shader Xenos real e não depende do readback; aceita somente o subconjunto UNORM8 exato (0 ou 255).
- **Código:** referência transportada pela preparação do shader e função de verificação de foreground/background com tamanho e posições válidos. Não há ligação prematura ao retire de PM4.
- **Regressões:** positivos para 0/1 e leitura consistente; negativos para constantes fracionárias/NaN, código inválido, pixels alterados, background incorreto, truncamento e amostras duplicadas.
- **Segurança:** nenhum acesso do chamador pode fabricar prova a partir dos pixels lidos; bridge Vulkan permanece fail-closed enquanto não houver rasterização/RT guest e posicionamento de provas causais.
- **CI:** validar sete workflows após o commit e corrigir falhas.

### 2026-12-15 — Corrigir rustfmt do batch físico e contrato PM4
- Base: 1ce3936c; duas correções identificadas pelo job Format, test, and lint. Sem mudança semântica.
- GPU.md e HISTORY.md atualizados no mesmo commit; revalidar sete workflows do SHA final.

### 2026-12-15 — P27/P29/P30: estágio atômico EDRAM/cor/RPTR sem aceite diagnóstico
- **Base:** ad04660f. Código, testes, GPU.md e HISTORY.md no mesmo commit.
- **Código:** commit conjunto de todos os pixels físicos e RPTR, com instalação de geração EDRAM apenas após confirmação do batch; rejeição de RPTR inválido/alias. Bridge implementa o método transacional de PM4 com preflight físico, ainda fail-closed enquanto não houver prova guest Vulkan independente.
- **Testes:** sucesso de batch com RPTR, rollback quando memória rejeita, RPTR desalinhado/fora do aperture/sobreposto, prova de cor forjada e bridge sem confirmação de draw.
- **Limites:** nenhuma amostra diagnóstica externa é aceita como prova PM4. DRAW_INDX_2, RPTR/fence e frames seguem bloqueados.
- **CI:** validar sete workflows no SHA final e corrigir regressões.

### 2026-12-15 — Ajustar mocks ao contrato de retire físico e rustfmt
- Base: 2ad3d50a. Corrigida a formatação assinalada pelo workflow e adaptado o mock PhysicalOnly para testar o novo método transacional `execute_draw_with_physical_memory_and_rptr`, preservando o assert de RPTR e a rejeição de draw.
- Produção mantém default UnsupportedState; documentação incluída no mesmo commit.
- Revalidar a matriz de sete workflows no SHA resultante.

### 2026-12-15 — P29/P30: contrato de conclusão atômica da transação PM4
- **Base:** 8ddc74dc. Código e documentação atualizados no mesmo commit.
- **Implementação:** `GpuDrawBackend::execute_draw_with_physical_memory_and_rptr` oferece o próximo RPTR ao backend; quando existe writeback PM4 físico, o executor exige o novo contrato e suprime escrita RPTR posterior. O default falha fechado.
- **Testes:** mock transacional confirma RPTR via batch atômico; backend legado que retorna sucesso não pode aposentar DRAW_INDX_2 nem atualizar RPTR.
- **Limite:** backend Vulkan ainda precisa implementar render target guest, prova interna Vulkan/readback, staging EDRAM e batch atômico de pixels+RPTR para chamar Ok. Nenhum frame real comprovado.
- **CI:** sete workflows do SHA resultante devem ser inspecionados.

### 2026-12-15 — P27/P29/P30: impedir vertex fetch de ler o próprio resolve
- **Base:** 3863c195. Esta entrada pertence ao mesmo commit que o código e GPU.md.
- **Implementação:** a leitura física do vertex fetch no preflight PM4 rejeita endereços de pixels visíveis no próprio destino RB_COPY; separa corretamente padding e palavras de pixel. Usa ResourceUnavailable antes da fila Vulkan e do commit de EDRAM/memória.
- **Regressões:** alias em ambas as linhas de uma superfície com pitch, padding aceito, intervalo vazio.
- **Gate de aceite:** ainda falta a prova de conclusão da transação Vulkan/EDRAM/GuestPhysicalMemory sem provas de pixels externas; DRAW_INDX_2 permanece UnsupportedState e RPTR/fence não progridem.
- **CI:** verificar os sete workflows do SHA produzido, inclusive Windows e Linux.

### 2026-12-15 — Formatar teste de isolamento ring/writeback
- Base: bce2aa27. Corrigido o único hunk de rustfmt informado no workflow Rust rewrite checks (run 49557457515).
- Sem mudança na semântica de proteção; GPU.md e HISTORY.md no mesmo commit.
- Validar novamente os sete workflows no SHA final.

### 2026-12-15 — P27/P29/P30: geometria física e isolamento de ring/writeback
- **Base:** bb0ba016; esta entrada está no mesmo commit de guest_pm4_target.rs e GPU.md.
- **Alterações:** pré-flight do destino RB_COPY valida size_log2 e alinhamento real do ring, block_size_log2 do RPTR e proíbe que ring sobreponha RPTR/fence; protege os metadados de comando antes de qualquer operação gráfica.
- **Testes:** casos positivos e negativos para geometria, alinhamento, overlaps e writeback malformado.
- **Segurança:** nenhum PM4 DRAW_INDX_2 aceito, RPTR/fence imóveis sem transação causal completa. Workflows do SHA resultante devem ser verificados.

### 2026-12-15 — Corrigir fixture negativa de backing truncado
- Base: 513946f6. O novo teste esperava erro no segundo pixel, mas seu callback retornava zero para o primeiro. A fixture passa a conservar o valor verdadeiro do primeiro pixel e testa apenas o backing insuficiente.
- Testes: regressão do bridge deve ser revalidada; código de produção inalterado.
- GPU.md e HISTORY.md seguem no mesmo commit; sem aceitar PM4 ou avançar RPTR/fence.

### 2026-12-15 — Correção rustfmt da regressão de coerência física
- Base: 9d72e64f; ajuste apenas da formatação do array na regressão, conforme diff de cargo fmt --check no job 152576602007.
- GPU.md e HISTORY.md acompanham a correção neste mesmo commit. Sem alteração de aceite, PM4 continua bloqueado.
- Validação: executar novamente os sete workflows neste SHA.

### 2026-12-15 — P27/P29/P30: guard de coerência física pré-PM4
- Base: b41abe80; esta entrada acompanha o código e GPU.md no mesmo commit.
- Implementação: preflight PM4 serializado, comparação de EDRAM persistente com todos os pixels guest físicos resolvidos; reutilização do guard na continuação diagnóstica.
- Testes: comparação positiva e negativos para leitura ausente, divergência e backing truncado.
- Limite: PM4 DRAW_INDX_2 permanece bloqueado em UnsupportedState; RPTR, fence e frame não são liberados.
- CI: verificar os sete workflows do novo SHA, inclusive Windows/Linux.

# HISTORY — Xenia Rust

> Branch: `rust-rewrite` | Histórico operacional de alterações mantido pelo assistente.
>
> **Regra:** toda alteração futura executada pelo assistente deve incluir a atualização deste arquivo **no mesmo commit** (não criar commit separado apenas para anunciar outro). Os commits anteriores à adoção desta regra são apenas um resumo retrospectivo, não uma reconstrução completa da história do repositório.

## Modelo obrigatório de registro

```md
### AAAA-MM-DD — <escopo e resumo>
- **Commit:** referenciar o SHA anterior quando aplicável; o SHA deste registro é o do próprio commit Git.
- **Pacotes/frentes:** Pxx / Bxx (ou "documentação", "CI", "infra").
- **Alterações:** o que mudou concretamente.
- **Validação:** workflows, SO, evidências e resultado; "pendente" se não executado/concluído.
- **Bloqueios e próximos passos:** problema real ainda observado e próximos IDs.
```

Manter entradas em ordem **mais recente primeiro**. Não alterar os totais de tarefas sem mudança formal do `TRACKER.md`. Não afirmar execução de testes que não ocorreu.

## Registros

### 2026-12-15 — Rustfmt do teste de viewport deslocado
- **Commit:** parent `6c0e1c5b`; codigo e HISTORY.md no mesmo commit.
- **Alteracoes:** corrigir quebra de linha do assert no run 49549850069, sem alterar comportamento.
- **Validacao:** sete workflows a reexecutar no SHA final; PM4 permanece fail-closed.


### 2026-12-15 — P28/P29: viewport XY Xenos limitado para Vulkan
- **Commit:** parent `a4c5ca79`; codigo, testes, GPU.md e HISTORY.md juntos.
- **Pacotes:** P27/P28/P29/P30 parciais, aceite formal 2/36, 1/12, 0/8.
- **Alteracoes:** aceitar viewport em XY com PA_CL_VTE_CNTL 0x0f, escala/offset floats validados em limites inteiros, traducao para vk::Viewport e fail-closed para campos Z/formato, estados nao finitos e out-of-bounds. Testar decoder positivo/negativo e rasterizacao Vulkan com viewport deslocado.
- **Validacao:** sete workflows SHA a validar; nenhum aceite PM4 ou prova de boot.
- **Bloqueios:** sem semantica geral de depth/blend e sem prova causal DRAW_INDX_2, RPTR/fence imoveis.


### 2026-12-15 — Rustfmt da importacao do decoder raster
- **Commit:** parent `74444b66`; codigo GPU e HISTORY.md juntos.
- **Alteracoes:** aplicar unica linha de importacao exigida por Rust rewrite checks 49470730494.
- **Validacao:** sete workflows do SHA a executar; o contrato PM4 continua bloqueado.


### 2026-12-15 — Clippy: remover import redundante apos gate raster
- **Commit:** parent `57c4ece8`; codigo Rust e HISTORY.md no mesmo commit.
- **Alteracoes:** remover import nao utilizado validate_no_unhandled_raster_state; decode_supported_raster_subset ja executa essa validacao internamente.
- **Validacao:** Rust rewrite checks 49470551980 passou 157 testes e falhou somente no unused import com -D warnings. Revalidar sete workflows no SHA atual.
- **Pacotes:** P27/P28/P29/P30 permanecem abertos, 2/36 aceitos.


### 2026-12-15 — Atualizar fixture raster para novos registradores Xenos
- **Commit:** parent `52011138`; pm4_raster_state.rs e HISTORY.md no mesmo commit.
- **Alteracoes:** a fixture antiga usava a lista global de registradores aceitos; apos adicionar scissor/cull, o zip associou valor RB_COPY a PA_SU_SC_MODE_CNTL. Fixar indices originais e seus 7 valores independentes do novo conjunto permitido.
- **Validacao:** run 49470456972 apontou 156 testes aprovados e esta fixture falhando; reexecutar sete workflows do SHA final.
- **Status:** PM4 DRAW_INDX_2 permanece fail-closed; 2/36 pacotes aceitos.


### 2026-12-15 — Rustfmt do pipeline scissor/cull Xenos
- **Commit:** parent `a8430370`; codigo Vulkan e HISTORY.md no mesmo commit.
- **Alteracoes:** aplicar diferencas exatas do rustfmt do workflow 49470366945; nenhum efeito semantico.
- **Validacao:** sete workflows do novo SHA a revalidar; PM4 ainda bloqueado.


### 2026-12-15 — P28: aplicar scissor/cull do Xenos ao pipeline Vulkan de EDRAM
- **Commit:** parent `bdd48376`; Rust, testes, GPU.md e HISTORY.md no mesmo commit.
- **Pacotes:** P27/P28/P29/P30 parciais; 2/36 formais.
- **Alteracoes:** conectar SupportedRasterSubset ao raster Vk, traduzir scissor retangular, cull front/back e orientacao front face no draw fisico, inclusive primeiro draw CLEAR e continuacao LOAD. Nao extrapolar depth/blend/VTE nao suportados; manter PM4 fail-closed.
- **Testes:** scissor exclui pixels, cull de ambas faces nao muda a imagem, cull nenhum rasteriza; testes unitarios do decoder cobrem limites e bits reservados.
- **Validacao:** sete workflows no novo SHA a verificar.


### 2026-12-15 — P28/P29: decodificar scissor e culling Xenos sem assumir defaults
- **Commit:** parent `38fe3dfb`; pm4_raster_state.rs, gpu_draw_bridge.rs, GPU.md, HISTORY.md.
- **Pacotes:** P27/P28/P29/P30 ainda abertos, 2/36 aceitos.
- **Alteracoes:** decoder de scissor TL/BR e cull front/back/face baseado nos registros da referencia C++; rejeitar bits reservados e states depth/blend/viewport ainda nao traduzidos. Executor fisico recusa modos nao conectados ao raster Vulkan. Testes positivos e negativos.
- **Validacao:** sete workflows do SHA a executar; nenhuma prova PM4/RPTR/fence afirmada.


### 2026-12-15 — Rustfmt do primeiro draw com mascara RT0
- **Commit:** parent `ddd88a9b`; arquivo GPU bridge e HISTORY.md no mesmo commit.
- **Alteracoes:** aplicar dois diffs exatos do cargo fmt do workflow 49467966793 sem mudar semantica de write mask.
- **Validacao:** sete workflows a revalidar no novo SHA; P27/P28/P29/P30 abertos.


### 2026-12-15 — P27/P28/P29: impedir primeiro draw fisico ignorar RB_COLOR_MASK
- **Commit:** parent `4b173b6c`; codigo e testes, GPU.md e HISTORY.md no mesmo commit.
- **Pacotes:** P27/P28/P29/P30 parciais; aceite 2/36, 1/12, 0/8.
- **Alteracoes:** aplicar write mask RT0 Vulkan tanto no primeiro draw fisico CLEAR quanto na continuacao LOAD. Validar estado raster antes de qualquer submissao. Teste negativo mostra mascara zero rejeitada pela prova de pixels sem alterar EDRAM ou memoria; positivo habilita RGBA e efetua primeiro resolve fisico.
- **Validacao:** sete workflows SHA atual a conferir. Nao equivale a primeira rasterizacao de titulo real nem libera RPTR/fence.
- **Bloqueio:** viewport, scissor, depth, blend e cull Xenos nao traduzidos completamente; PM4 continua fail-closed.


### 2026-12-15 — Rustfmt do path RB_COLOR_MASK guest EDRAM
- **Commit:** parent `d16dabac`; codigo e HISTORY.md juntos.
- **Alteracoes:** aplicar os dois diffs de formato exigidos por Rust rewrite checks 49466683624, sem mudar comportamento.
- **Validacao:** sete workflows do novo SHA a revalidar. P27/P28/P29/P30 continuam abertos.


### 2026-12-15 — P28/P29: mascara RT0 na continuacao fisica EDRAM/Vulkan
- **Commit:** parent `6aed8515`; codigo, regressao, GPU.md e HISTORY.md no mesmo commit.
- **Pacotes:** P28/P29 parciais; P27/P30 abertos; 2/36 formalmente aceitos.
- **Alteracoes:** thread de RB_COLOR_MASK do banco Xenos ao guest-fetch SPIR-V/Vulkan preservando attachment LOAD; validacao de raster antes de upload; regressao de mascara zero sem escrita, com EDRAM e writeback fisicos preservados.
- **Validacao:** sete workflows do novo SHA a executar, incl. Windows/Linux; sem alegar prova de PM4 ou first frame.
- **Bloqueio:** execute_draw_with_physical_memory continua fail-closed porque viewport/scissor/depth/cull/blend ainda nao traduzidos; RPTR/fence imoveis.


### 2026-12-15 — Rustfmt do RT0 RB_COLOR_MASK
- **Commit:** parent `5d0473a2`; codigo e HISTORY.md no mesmo commit.
- **Alteracoes:** formatacao literal apontada pelo Rust rewrite checks 49465904793, sem alterar a traducao de mascara nem a seguranca PM4.
- **Validacao:** sete workflows a verificar no novo SHA; P28/P29 permanecem parciais.


### 2026-12-15 — P28/P29: RT0 RB_COLOR_MASK convertido para Vulkan
- **Commit:** parent `2f979a19`; codigo, testes, GPU.md e HISTORY.md no mesmo commit.
- **Pacotes:** P28/P29 parciais; P27/P30 ainda abertos; aceite formal 2/36, 1/12, 0/8.
- **Alteracoes:** validar 4 bits RGBA de RT0 em 0x2104 e rejeitar masks RT1–RT3; converter a mascara para Vulkan color_write_mask em uma rota diagnostica com LOAD. Testar mascara R|B no readback, conservando G/A e fundo, mais rejeicao de bits invalidos.
- **Validacao:** sete workflows Windows/Linux no SHA a observar, sem declarar evidencias de GPU fisica.
- **Bloqueios:** PM4 `execute_draw_with_physical_memory` continua fail-closed ate traduzir viewport/scissor/cull/depth e prova causal do resolve; RPTR/fence inalterados.


### 2026-12-15 — Rustfmt da regressao de estado grafico PM4
- **Commit:** parent `c86e4449`; codigo e HISTORY.md neste commit.
- **Alteracoes:** dois diffs de formato do run 49465196672 no teste de memoria fisica, sem alterar logica.
- **Validacao:** sete workflows do SHA a reexecutar; aceite 2/36.


### 2026-12-15 — PM4 raster state rejeita side effects no backend fisico
- **Commit:** parent `c42da79b`; teste e HISTORY.md juntos.
- **Alteracoes:** teste com `RB_COLOR/RB_COPY` validos e estado raster nao suportado confirma `UnsupportedState` antes do fetch, EDRAM e memory writeback.
- **Validação:** sete workflows do SHA novo a verificar; sem prova de conclusao de DRAW_INDX_2.
- **Aceite:** 2/36.


### 2026-12-15 — Rustfmt do guard de raster PM4
- **Commit:** parent `4a6b5397`; codigo e HISTORY.md neste commit.
- **Alteracoes:** aplicar quatro diffs de cargo fmt do run 49465043515, sem alterar semantica do preflight.
- **Validacao:** sete workflows a revalidar no novo SHA; DRAW_INDX_2 permanece bloqueado.


### 2026-12-15 — P28/P29: bloquear estado grafico guest nao traduzido
- **Commit:** parent `7eb8eef0`; codigo, testes, GPU.md e HISTORY.md neste mesmo commit.
- **Pacotes:** P28/P29 parciais, P27/P30 bloqueados; aceite formal 2/36, 1/12, 0/8.
- **Alteracoes:** `pm4_raster_state.rs` verifica integralidade do banco render 0x2000..0x23ff e rejeita registradores nao-zero nao traduzidos pelo pipeline Vulkan fixo; aceita somente os campos RB_COLOR/RB_COPY validados separadamente. Regressao positiva e negativas de estado desconhecido e banco truncado.
- **Validacao:** sete workflows do SHA a observar. Nenhuma prova de estado raster Xenos completo.
- **Seguranca:** a guarda e somente condicao necessaria; execute_draw_with_physical_memory permanece fail-closed, sem progresso ficticio de DRAW_INDX_2/RPTR/fence.


### 2026-12-15 — Rustfmt do guard de coerencia P27/P30
- **Commit:** parent `53004fff`; codigo e HISTORY.md atualizados juntos.
- **Mudanca:** aplicar formatacao do workflow Rust rewrite checks 49464448532 ao preflight de pixels e rejeicao `StalePhysicalResolve`.
- **Validacao:** sete workflows devem ser reexecutados no SHA final.
- **Aceite:** 2/36, sem avance de RPTR/fence.


### 2026-12-15 — P27/P29/P30: impedir restore Vulkan de EDRAM obsoleta
- **Commit:** parent `0709815b`; alteração de código, teste de regressão, GPU.md e HISTORY.md neste mesmo commit.
- **Pacotes:** P27/P29/P30 parciais, P28 ainda sem estados Xenos completos; aceite inalterado 2/36.
- **Alterações:** mutex de transação para as rotas diagnósticas que persistem EDRAM, verificação integral de bytes persistidos contra words reais em GuestPhysicalMemory antes de upload Vulkan LOAD; falha específica `StalePhysicalResolve`, sem commit e sem progresso PM4. Regressão negativa com mutação guest entre dois draws e positiva após restauração.
- **Validação:** workflows do SHA a acompanhar, sem alegação de first frame ou fidelidade gráfica completa.
- **Bloqueio:** execute_draw_with_physical_memory ainda retorna UnsupportedState; DRAW_INDX_2, RPTR/fence e IRQ permanecem fail-closed.


### 2026-12-15 — Rustfmt do teste end-to-end 2 draws EDRAM
- **Commit:** parent `18def6cc`; teste Rust e HISTORY.md no mesmo commit.
- **Alteracoes:** formatacao exata do diff no run 49462718620; nenhum comportamento de GPU alterado.
- **Validacao:** sete workflows a revalidar no novo SHA; P27/P28 seguem parciais.


### 2026-12-15 — Teste integrado: snapshot de vertex fetch com borrow controlado
- **Commit:** parent `b04a21e8`; codigo e HISTORY.md no mesmo commit.
- **Alteracoes:** usar RefCell na copia de GuestAddressSpace do teste para modificar vertices entre draws sem reter borrow mutavel pelo closure de leitura.
- **Validacao:** matriz do SHA final a acompanhar; nenhuma mudanca de semantica de producao.


### 2026-12-15 — Prova integrada de duas rasterizacoes com EDRAM e writeback fisico
- **Commit:** parent `bd1f65ed`; codigo e testes, GPU.md e HISTORY.md no mesmo commit.
- **Pacotes:** P27/P28 parciais; P29/P30 bloqueados; 2/36 aceitos.
- **Alteracoes:** teste Vulkan opcional com shader fetch real em memoria fisica mapeada, writeback batch atomico em superficie guest 32x32, persistencia EDRAM e segundo draw clipped com attachment LOAD. Prova centro e background restaurados; caso negativo sem samples existentes nao modifica guest.
- **Validacao:** sete workflows do SHA a monitorar, sem generalizacao para boot em hardware Xenos.
- **Proibicao:** diagnostico nao retorna `Ok` de `GpuDrawBackend::execute_draw_with_physical_memory`; RPTR/fence continuam bloqueados.


### 2026-12-15 — Correção final rustfmt do teste EDRAM/Vulkan
- **Commit:** parent `08e8704e`; gpu_draw_bridge.rs e HISTORY.md.
- **Alteracoes:** aplicar formatacao exigida pelo workflow 49462374691, sem alterar semantica da restauracao de pixels.
- **Validacao:** sete workflows do SHA final a revalidar; P27/P28 seguem parciais.


### 2026-12-15 — Testar restauracao persistente e preservacao do framebuffer
- **Commit:** parent `79910026`; correcoes de estilo, assinatura do pipeline, testes Vulkan e GPU.md/HISTORY.md no mesmo commit.
- **Pacotes:** P27/P28 parciais; 2/36 aceitos.
- **Alteracoes:** corrigir rustfmt e draw diagnostic false, extrair restore_persistent_target_locked; testar estado ausente sem mutar attachment, upload de samples verificados e render pass LOAD preservando pixel de fundo apos rasterizacao.
- **Validacao:** workflows do SHA final a monitorar; PM4 ainda rejeita DRAW_INDX_2.


### 2026-12-15 — P27/P28: restaurar EDRAM antes de segundo draw Vulkan
- **Commit:** parent `1fe073f5`; codigo, GPU.md e HISTORY.md neste commit.
- **Pacotes:** P27/P28 parciais; P29/P30 bloqueados; 2/36 aceitos.
- **Alteracoes:** novo caminho de continuacao fisico diagnostico usa samples EDRAM persistentes para upload Vulkan, render pass LOAD, readback e persist_resolve_and_commit atomico. Serializacao de renderer/EDRAM mantida. Fail-closed para pixels persistentes ausentes.
- **Validacao:** novo SHA requer sete workflows; teste de upload/readback em Vulkan continua a prova instrumental.
- **Limite:** shaders/raster state ainda subset diagnostico e prova de dois pixels fornecida externamente; PM4 execute_draw_with_physical_memory continua rejeitando DRAW_INDX_2, RPTR/fence inalterados.


### 2026-12-15 — P27/P28: upload sincronizado de pixels EDRAM para attachment Vulkan
- **Commit:** parent `017ca31a`; codigo, testes, GPU.md e HISTORY.md no mesmo commit.
- **Pacotes:** P27/P28 parciais; 2/36 aceitos.
- **Alteracoes:** `upload_offscreen_rgba8` copia RGBA8 por staging buffer host-coherent, transita a imagem Vulkan com barreiras e espera conclusao da queue. Erros de tamanho nao alteram a imagem. Teste de roundtrip e substituicao verifica readback de pixels reais.
- **Limitacao:** attachment ainda diagnostico, sem traducao geral de pipeline Xenos; nao concede sucesso ao PM4 ou RPTR/fence.
- **Validacao:** sete workflows do SHA a conferir.


### 2026-12-15 — P27: restaurar retangulo RGBA8 da EDRAM persistente
- **Commit:** parent `52b18ec6`; codigo, teste, GPU.md e HISTORY.md no mesmo commit.
- **Pacotes:** P27/P28 parciais, 2/36 aceitos.
- **Alteracoes:** `read_visible_rgba8` produz snapshot linear exacto dos samples EDRAM existentes, com deteccao de missing/alias e sem modificar generation. Testes exercitam sucesso e falhas.
- **Validacao:** sete workflows do SHA a conferir; ainda nao e prova de raster guest ou conclusao PM4.


### 2026-12-15 — Windows CI: corrigir teste temporal nao deterministico sem simular clock
- **Commit:** parent `0ce17ecb`; kernel.rs, KERNEL.md, GPU.md e HISTORY.md no mesmo commit.
- **Pacotes/frentes:** P07/P08 infraestrutura de teste e P27/P28/P29 aguardando validacao; aceite 2/36, 1/12, 0/8.
- **Alteracoes:** substituir sleep fixo de 5 ms por polling com deadline de 1 segundo, monotonicidade e crescimento real dos timestamps compartilhados; sem alterar a implementação do relógio.
- **Validacao:** Rust CI run 49461196490 falhou no runner Windows em `timestamp_bundle_refreshes_without_guest_quanta` (499/500 testes passados), Linux passou. Nova matriz sete workflows necessária.
- **Bloqueios:** DRAW_INDX_2 segue sem RT EDRAM guest; RPTR/fence retidos; sem prova Vulkan fisica.


### 2026-12-15 — Rustfmt do preflight tiled EDRAM P27
- **Commit:** parent `d7d8af6e`; codigo e HISTORY.md neste mesmo commit.
- **Alteracoes:** corrigir dois pontos de formatação no preflight do resolve EDRAM, conforme run 49461098495.
- **Validacao:** sete workflows do SHA final a revalidar; sem prova de GPU fisica.
- **Pacotes:** P27/P28/P29 ainda parciais; 2/36 pacotes.


### 2026-12-15 — P27/P28/P29: verificar colisao de tiles EDRAM antes do Vulkan
- **Commit:** parent `7b4c6749`; codigo e testes, GPU.md e HISTORY.md no mesmo commit.
- **Pacotes:** P27/P28/P29 parciais, P30 bloqueado; 2/36 pacotes, 1/12 frentes, 0/8 objetivos formalmente aceitos.
- **Alteracoes:** novo preflight do layout tiled 1x RGBA8, capacidade dos 2048 tiles e unicidade no enderecamento circular; integracao no entrypoint PM4 fisico e diagnosticos readback/resolve. Testes positivos e negativos.
- **Validacao:** 7 workflows do SHA atual a observar; sem prova de GPU fisica Windows/Linux.
- **Bloqueio:** render target Vulkan host ainda nao corresponde a EDRAM guest com estado grafico completo, e DRAW_INDX_2 permanece fail-closed com RPTR/fence retidos.


### 2026-12-15 — Rustfmt das duas fixtures de backend fisico
- **Commit:** parent `c3087af1`; correcoes Rust e HISTORY.md no mesmo commit.
- **Alteracoes:** restaurar indentacao rustfmt de dois metodos de teste com clippy::too_many_arguments, sem modificar semantica.
- **Validacao:** run 49459131664 falhou em formatacao, revalidar sete workflows no novo SHA.
- **Pacotes:** P27/P29/P30 parciais.


### 2026-12-15 — Clippy do contrato exclusivo GuestPhysicalMemory
- **Commit:** parent `a5c0dc00`; codigo e HISTORY.md no mesmo commit.
- **Alteracoes:** explicitar excecao localizada de Clippy para o contrato PM4 que transporta contexto completo de draw e remover deref redundante; nenhuma liberacao de RPTR/fence.
- **Validacao:** run 49458950833 passou testes Rust e SPIR-V, mas falhou em too_many_arguments e explicit_auto_deref; sete workflows a revalidar no SHA atual.
- **Pacotes:** P27/P29/P30 parciais, 2/36 aceitos.


### 2026-12-15 — Ajustar fixture de renderer ao contrato PM4 fisico
- **Commit:** parent `39acb742`; codigo e HISTORY.md no mesmo commit.
- **Alteracoes:** fixture CountingRenderer do teste de RPTR passa a implementar explicitamente execute_draw_with_physical_memory, sem reativar fallback do backend real.
- **Validacao:** run 49458840054 falhou no teste antigo apos o default fail-closed. Retestar sete workflows no SHA desta correcao.
- **Pacotes:** P27/P29/P30 parciais; 2/36 permanece.


### 2026-12-15 — P27/P29/P30: entregar contexto fisico exclusivo ao backend PM4
- **Commit:** parent `24588775`; codigo, regressao, GPU.md e HISTORY.md no mesmo commit.
- **Pacotes:** P27/P29/P30 parciais; P28 ainda em aberto; aceite 2/36, 1/12, 0/8.
- **Alteracoes:** adicionar contrato de backend PM4 com GuestPhysicalMemory mutavel e snapshot; dispatch do executor fisico por contexto exclusivo; defaults falham fechados. Bridge verifica registradores RB_COLOR/RB_COPY, destino seguro e gravavel e preflight de vertices fisicos, sem anunciar draw concluido. Teste positivo de contexto real e negativo de bloqueio de RPTR/fence.
- **Validacao:** workflows do SHA novo a executar. Hardware Vulkan Windows/Linux ainda sem prova.
- **Bloqueios:** falta RT guest e states graficos abrangentes; nenhum DRAW_INDX_2 ou frame novo aceito.


### 2026-12-15 — Rustfmt do teste de bloqueio causal RPTR
- **Commit:** parent `21d6994c`; codigo e HISTORY.md neste commit.
- **Alteracoes:** corrigir exatamente dois diffs rustfmt no novo teste de destino de writeback.
- **Validacao:** run 49457406109 apontou falha de formatacao; matriz sete workflows a revalidar no SHA novo.
- **Pacotes:** P29/P30 parciais, aceite formal inalterado.


### 2026-12-15 — P29/P30: proteger side effects PM4 quando RPTR fisico nao pode ser gravado
- **Commit:** parent `b06fabc3`; codigo GPU, testes, GPU.md e HISTORY.md no mesmo commit.
- **Pacotes:** P29/P30 parciais; P27/P28 ainda em aberto; aceite 2/36, 1/12, 0/8.
- **Alteracoes:** preflight do dword de RPTR usando GuestPhysicalMemory antes de executar qualquer pacote PM4 com memoria fisica. Testes simulam RPTR ausente, readonly, e destino liberado; rejeicoes nao executam DRAW_INDX_2, nao alteram progresso nem disparam efeitos.
- **Validacao:** sete workflows no novo SHA a executar e observar, sem prova Vulkan fisica.
- **Bloqueio:** interface de draw PM4 ainda so recebe callback de leitura; nao existe contrato para vincular readback/resolve EDRAM ao writeback fisico e a conclusao causal geral.


### 2026-12-15 — Rustfmt do preflight fisico P27/P29/P30
- **Commit:** parent `910ada8a`; alteracoes Rust e HISTORY.md no mesmo commit.
- **Alteracoes:** aplicar as duas correcoes exatas de rustfmt apontadas pelo workflow Rust rewrite checks run 49456509484 (array de enderecos e Vec::with_capacity).
- **Validacao:** sete workflows a revalidar no novo SHA; sem afirmar prova de GPU fisica.


### 2026-12-15 — P27/P29/P30: preflight atomico do destino fisico antes do draw Vulkan
- **Commit:** parent `b942604e`; codigo, GPU.md e HISTORY.md no mesmo commit.
- **Pacotes:** P27/P29/P30 parciais; aceite 2/36, 1/12, 0/8.
- **Alteracoes:** preflight sem mutacao de todos os dwords da superficie de resolve antes do upload/submissao Vulkan; mesmo criterio de backing e permissao do batch atomico; adaptador de alias fisico com testes de varias linhas, regiao ausente, duplicatas e alinhamento.
- **Validacao:** sete workflows do novo SHA a observar, sem afirmar execucao GPU fisica.
- **Bloqueios:** PM4 DRAW_INDX_2 continua rejeitado, sem avance RPTR/fence; sem render target/EDRAM guest geral, sinais causais ou frame real.


### 2026-12-15 — P27/P29/P30: validar geometria do ring no preflight fisico
- **Commit:** parent `3702cc68`; codigo, GPU.md e HISTORY.md no mesmo commit.
- **Pacotes:** P27/P29/P30 parciais; aceite formal inalterado 2/36, 1/12, 0/8.
- **Alteracoes:** rejeitar ring PM4 fisico com base desalinhada ou tamanho nao potencia de dois antes do resolve diagnostico; adicionar dois cenarios negativos mantendo o caminho positivo existente.
- **Validacao:** GitHub Actions do SHA deste commit a verificar; nenhum teste de GPU fisica Windows/Linux reivindicado.
- **Bloqueios:** DRAW_INDX_2 continua fail-closed; falta render target guest real, writeback causal PM4 e prova Vulkan nativa nos dois sistemas.


### 2026-12-15 — Eliminar warning Clippy no guard de RPTR
- **Commit:** parent `5117d5c3`; correcao e HISTORY.md no mesmo commit.
- **Pacotes:** P27/P29/P30 parciais.
- **Alteracoes:** descartar o campo de offset fence nao usado no primeiro ramo da validacao, mantendo a verificacao de fence em cada linha do destino.
- **Validacao:** run 49451965197 falhou no Clippy com unused variable; revalidacao do SHA final requerida.


### 2026-12-15 — Rustfmt de protecao de destino PM4
- **Commit:** parent `3a95fa69`; codigo e HISTORY.md no mesmo commit.
- **Pacotes:** P27/P29/P30 permanecem parciais.
- **Alteracoes:** aplicar formatacao rustfmt aos testes e ao validador de overlap fisico de ring/RPTR/fence.
- **Validacao:** workflow 49451859414 falhou na formatação; nova matriz 7/7 requerida.


### 2026-12-15 — P27/P29/P30: proteção física de ring, RPTR e fence
- **Commit:** parent `fe8313a6`; codigo, testes, GPU.md e HISTORY.md no mesmo commit.
- **Pacotes/frentes:** P27/P29/P30 permanecem parciais; aceite 2/36, 1/12, 0/8.
- **Alteracoes:** `guest_pm4_target` decodifica superficie RB_COPY e compara cada linha com ring fisico, RPTR e fence fisico; diagnostico de writeback fisico exige snapshot e executa guarda antes do GPU. Regioes com sobreposicao falham sem executar shaders ou gravar memoria.
- **Validacao:** testes positivos/negativos de seguranca de destino mais os sete workflows Windows/Linux a confirmar.
- **Bloqueios:** estados raster gerais, render target EDRAM fisico, prova Vulkan real e writeback causal em PM4; sem aceite de DRAW_INDX_2.


### 2026-12-14 — Rustfmt da transacao PM4 memoria fisica
- **Commit:** parent `66efab03`; codigo e HISTORY.md no mesmo commit.
- **Pacotes:** P29/P30 parciais.
- **Alteracoes:** formatacao rustfmt dos testes de NOP, RPTR e DRAW_INDX_2 contra GuestPhysicalMemory real.
- **Validacao:** run 49448179866 falhou em formatacao; revalidar sete workflows.


### 2026-12-14 — P29/P30: PM4 usando aliases fisicos reais sem liberar draw
- **Commit:** parent `fdc09ca0`; codigo, testes, GPU.md e HISTORY.md neste commit.
- **Pacotes/frentes:** P29/P30 ainda parciais.
- **Alteracoes:** `execute_known_pm4_prefix_with_physical_memory` compartilha GuestPhysicalMemory exclusivo nas leituras e escritas PM4; testes positivos de NOP e RPTR causal, negativos de DRAW_INDX_2 bloqueado sem writeback mesmo em retry.
- **Limite:** comandos grafico Vulkan continuam nao comprovados e retornam erro antes de RPTR/fence.


### 2026-12-14 — Rustfmt do adaptador GPU physical aperture
- **Commit:** parent `10617114`; arquivo Rust e HISTORY.md no mesmo commit.
- **Pacotes:** P27/P29/P30 continuam parciais.
- **Alteracoes:** aplicar diffs rustfmt do mapeamento fisico explicitamente associado a GuestAddressSpace e bridge diagnostica.
- **Validacao:** run 49447998996 falhou em formatacao; reexecutar todos sete workflows.


### 2026-12-14 — P27/P29/P30: adaptador de endereco fisico para alias guest
- **Commit:** parent `51a13d48`; codigo, testes, GPU.md, HISTORY.md no mesmo commit.
- **Pacotes/frentes:** P27/P29/P30 B10 parciais, checklist 2/36, 1/12, 0/8.
- **Alteracoes:** modulo core physical_memory com enderecamento GPU fisico em 0xA0000000, leitura/commit em lote por GuestAddressSpace explicitamente mapeado; bridge de Vulkan reutiliza funcao generica para writeback diagnostico com adaptador fisico ou virtual.
- **Testes:** sucesso alias fisico em duas regioes, endian, readonly/unmapped/out-of-aperture/misaligned e rollback.
- **Pendencias:** PM4 ainda nao oferece contrato de read/write atomico no trait, mapeamento real de todos os formatos e rastreabilidade de render target; sem submissao nativa confirmada e sem frame.


### 2026-12-14 — Teste negativo: distinguir fraude de pixel e falha atomica
- **Commit:** parent `a63f4a92`; teste Rust e HISTORY.md no mesmo commit.
- **Pacotes:** P27/P29/P30 parciais.
- **Causa:** teste de rollback adulterava um pixel amostrado e era corretamente rejeitado antes do batch com `UnverifiedReadback`, nao `AtomicWriteRejected`.
- **Correção:** testar primeiro a rejeicao de pixel falsificado e depois adulterar pixel fora das amostras para exercitar rollback de regioes read-only.
- **Validação:** run 49447285435 falhou na expectativa do teste; nova rodada dos 7 workflows requerida.


### 2026-12-14 — Rustfmt teste de commit atomico guest
- **Commit:** parent `fc68696c`; alteracoes e HISTORY.md no mesmo commit.
- **Pacotes:** P27/P29/P30 parciais.
- **Alteracoes:** formatar fixtures de adapter de memoria guest com diffs exatos do cargo fmt.
- **Validacao:** check de formatacao falhou no run 49447204035; nova rodada no SHA resultante.


### 2026-12-14 — Teste integrado AtomicGuestColorMemory / GuestAddressSpace
- **Commit:** parent `f3ad5422`; teste e HISTORY.md no mesmo commit.
- **Pacotes:** P27/P29/P30, parciais.
- **Alteracoes:** teste do adaptador real com resolve linear em duas regioes, bytes big-endian, bloqueio por protecao readonly e verificacao de rollback total.
- **Limite:** diagnostico com GuestAddressSpace virtual, sem provar alias fisico guest nem operacao PM4/Vulkan no hardware.


### 2026-12-14 — Rustfmt do batch guest mapeado e bridge
- **Commit:** parent `40bf42b0`; código e HISTORY.md no mesmo commit.
- **Pacotes:** P27/P29/P30, parciais.
- **Correções:** aplicar diff rustfmt de GitHub Actions para preflight de regioes e transacao diagnostica Vulkan.
- **Validação:** run 49446962179 reportou falha de formatacao, nova rodada necessaria.
- **Integridade:** nenhum RPTR/fence ou frame e declarado concluido.


### 2026-12-14 — P27/P29/P30: atomicidade real no GuestAddressSpace e ponte Vulkan
- **Commit:** parent `5567a079`; codigo, testes, GPU.md e HISTORY.md neste commit.
- **Pacotes/frentes:** P27/P29/P30 em B10 parciais; criterios formais 2/36, 1/12, 0/8.
- **Alteracoes:** inserir escrita batch transacional no GuestAddressSpace, prevalidar todas regioes/backing, enderecos, permissao e duplicatas; adaptador AtomicGuestColorMemory de memoria mapeada real; caminho diagnostico integrado Vulkan -> readback -> EDRAM persistente -> commit atomico, sem PM4 Ok.
- **Testes positivos/negativos:** cross-region big-endian, unmapped, readonly, decommitted, limite parcial, duplicata, rollback sem escrita, shader/EDRAM anteriores.
- **Pendencias:** validacao GitHub Actions nos sete workflows Windows/Linux; alias fisico real e porta de writeback PM4 nao conectados, dispositivo Vulkan ausente nos runners anteriores, nenhum frame guest.


### 2026-12-14 — P29: blindar plano de writeback contra prova forjada
- **Commit:** parent `c22a4493`; código/testes/HISTORY.md no mesmo commit.
- **Pacotes:** P27/P29/P30 parciais.
- **Alterações:** revalidar ambos pixels e coordenadas do plano de resolve contra os valores BE exatos antes de entregar lote para AtomicGuestColorMemory. Inclui teste negativo em que pixel do plano é adulterado, sem mudar memoria.
- **Validação:** workflows a revalidar no SHA final.
- **Sem efeito PM4:** writeback apenas em implementador transacional e fixture; nenhum sucesso falso, RPTR/fence sem alteração.


### 2026-12-14 — Formatar request e erro de commit atomico
- **Commit:** parent `5dab9898`, com HISTORY.md e codigo no mesmo commit.
- **Pacotes:** P27/P29/P30 parciais.
- **Alteracoes:** rustfmt em GuestColorCommitRequest, AtomicGuestWriteError e testes de rollback.
- **Validação:** rustfmt falhou em 49445814002; nova matriz necessaria.
- **RPTR/fence:** sem mudanca.


### 2026-12-14 — Clippy do contrato EDRAM atomico
- **Commit:** parent `a3f18e87`; código e HISTORY.md no mesmo commit.
- **Pacotes:** P27/P29/P30 parciais.
- **Alteracoes:** agrupar parametros em GuestColorCommitRequest, criar AtomicGuestWriteError tipado e remover parenteses superfluos, sem suppressao de lints.
- **Validação:** tests/fmt/spirv-val passaram no run 49445650140; Clippy falhou nessas tres questoes; revalidar SHA.
- **RPTR/fence:** permanecem bloqueados.


### 2026-12-14 — Formatar bridge EDRAM e testes de commit atomico
- **Commit:** parent `8fe707f8`; correcoes rustfmt e HISTORY.md no mesmo commit.
- **Pacotes:** P27/P28/P29/P30 ainda parciais.
- **Alteracoes:** aplicar diffs de formatacao do readback integrado, contrato de escrita atomica e testes de rollback.
- **Validação:** primeira CI falhou no fmt; revalidar SHA resultante.
- **RPTR/fence:** sem alteracao.


### 2026-12-14 — P27/P29: bridge persistente e duas fases EDRAM+writeback
- **Commit:** parent `5af0b6b7`; codigo, testes, GPU.md e HISTORY.md no mesmo commit.
- **Pacotes/frentes:** P27/P28/P29/P30 em B10, parciais.
- **Alteracoes:** bridge de readback diagnostico agora atualiza state EDRAM persistente apos prova tiled/linear e validacao do destino registrado, mutex para estado. API `persist_resolve_and_commit` usa copia candidata e `AtomicGuestColorMemory` para garantir rollback simultaneo em commit negado.
- **Testes:** commit positivo, commit injetado com falha, registrador destino invalido sem efeitos; Windows/Linux CI a validar no SHA final.
- **Limites:** PM4 ainda so possui read/write por palavra, sem transacao; nenhum writeback guest do titulo, RPTR/fence inalterados e 0 frame guest.


### 2026-12-14 — Aplicar rustfmt ao estado EDRAM persistente
- **Commit:** parent `e897d3cb`; alterações e histórico neste commit.
- **Pacotes:** P27/P29/P30 permanecem parciais.
- **Alterações:** formatação estrita de persistência EDRAM, decoder PM4 copy e fixtures de teste.
- **Validação:** workflow 49445315721 falhou no cargo fmt; reexecutar sete workflows após esta correção.
- **Sem mudança de aceite:** nenhum draw guest, RPTR ou fence comprovado.


### 2026-12-14 — P27/P29/P30: persistencia EDRAM e contrato de writeback atomico
- **Commit:** parent `2a3a7b09`; codigo, testes, GPU.md e HISTORY.md no mesmo commit.
- **Pacotes/frentes:** P27/P29/P30 em B10, parciais; 2/36 pacotes, 1/12 frentes, 0/8 objetivos aceitos.
- **Alteracoes:** persistir samples EDRAM RGBA8 1x num mapa de tiles com substituicao atomica e geracoes; decodificar RB_COPY_CONTROL/DEST_BASE/PITCH/INFO usando cadastro Xenia; construir writeback linear por pitch atraves de interface com commit em lote atomico e validacao de enderecos. Rejeitar modos nao mapeados.
- **Testes positivos e negativos:** persistencia entre submissoes, pitch, endian, erro de amostra, endereco incorreto e rollback sem mutacao no commit injetado.
- **Limitacoes:** writeback so provado em memoria simulada transacional; interface PM4 real ainda nao expoe transacao, falta ligacao ao Vulkan e estados completos Xenos, RPTR/fence permanecem bloqueados, 0 frame guest. CI 7/7 a confirmar no SHA publicado.


### 2026-12-14 — Clippy: div_ceil no pitch EDRAM
- **Commit:** parent `5e404e04`; correcao e HISTORY.md no mesmo commit.
- **Pacotes/frentes:** P27 B10 parcial.
- **Alteracoes:** substituir formula manual de arredondamento por u32::div_ceil para pitch de tiles, sem alteracao semantica.
- **Validacao:** Rustfmt, testes e spirv-val passaram no run 49444132366; Clippy requer revalidacao.
- **Bloqueios:** PM4 sem EDRAM guest real, sem frame.


### 2026-12-14 — Corrigir rustfmt do mapeamento EDRAM 1x
- **Commit:** parent `323f882e`; código e HISTORY.md no mesmo commit.
- **Pacotes/frentes:** P27/P28/P29 B10 parciais.
- **Alterações:** ajustar módulos tiled/bridge aos diffs do cargo fmt estrito.
- **Validação:** primeiro run 49444054512 falhou em formatação; nova CI requerida.
- **Bloqueios:** persistência EDRAM, layout/formato/MSAA gerais, sincronização guest e frame.


### 2026-12-14 — P27 registro Xenos e mapeamento tiled RGBA8/1xMSAA
- **Commit:** parent `729c45c5`; código/testes/GPU.md/HISTORY.md incluídos no mesmo commit.
- **Pacotes/frentes:** P27/P28/P29 B10 continuam parciais; aceites 2/36, 1/12, 0/8.
- **Alterações:** decodificar RB_SURFACE_INFO(0x2000) e RB_COLOR_INFO(0x2001), pitch/base em tiles, offsets EDRAM 80x16 de 32bpp com endereçamento circular em 2048 tiles; roundtrip de readback para plano de resolve linear guest sem writeback. Bridge valida registradores antes de acessar guest, faz transação diagnóstica sincronizada, verifica amostras e retorna apenas plano de writes.
- **Testes:** positivos/negativos para pitch, wrap, endian, MSAA/format/bias, alias e readback adulterado; CI Windows/Linux e sete workflows a validar no SHA final.
- **Bloqueios:** formatos/MSAA/depth, persistência EDRAM guest, registro de destino resolve real, side effects transacionais, draw e fence/RPTR em hardware; sem frame guest.


### 2026-12-14 — Rustfmt de entrada de readback agrupada
- **Commit:** parent `d422b166`; alteracao de formato e HISTORY.md no mesmo commit.
- **Pacotes/frentes:** P27/P28/P29 / B10 parciais.
- **Alteracoes:** formatacao estrita de destructuring e teste de GuestDrawReadbackRequest, sem alterar o contrato da bridge ou completude PM4.
- **Validacao:** Clippy too_many_arguments corrigido em d422b166, rustfmt falhou no run 49442820222; validar nova CI.
- **Bloqueios:** EDRAM tiled nao implementada, sem draw/frame guest.


### 2026-12-14 — Clippy: agrupar entrada de draw/readback diagnostic
- **Commit:** parent `8db3f519`; bridge e HISTORY.md no mesmo commit.
- **Pacotes/frentes:** P27/P28/P29 / B10, parciais.
- **Alteracoes:** estrutura emprestada GuestDrawReadbackRequest reduz aridade de metodo de 9 para 2 sem permissao global de lint, mantendo lifetime de read_physical confinado a transacao.
- **Validacao:** testes e spirv-val aprovados no run 49442681937, Clippy alertou too_many_arguments; revalidacao do SHA corrigido necessaria.
- **Bloqueios:** layout EDRAM tiled ainda sem suporte, nenhum guest draw aceito.


### 2026-12-14 — P27: ajuste rustfmt dos testes de surface/readback
- **Commit:** parent `25c8f511`; arquivos Rust e HISTORY.md no mesmo commit.
- **Pacotes/frentes:** P27/P28/P29 / B10, todos parciais.
- **Alteracoes:** aplicar diff rustfmt do validador linear, bridge e teste GPU-nativo condicional, sem mudar semantica de render-target guest.
- **Validacao:** check de formatacao do run 49442597841 falhou; nova matriz Windows/Linux requerida.
- **Bloqueios:** EDRAM tiled, resolve fisico, integracao PM4/fence, frame real.


### 2026-12-14 — P27: plano de superficie RGBA8 e readback com evidencia (sem EDRAM guest)
- **Commit:** parent `5f93410b`; codigo/testes/GPU.md/HISTORY.md no mesmo commit.
- **Pacotes/frentes:** P27/P28/P29 / B10 permanecem parciais; aceite formal nao muda.
- **Alteracoes:** descriptor de surface linear validado para guest aperture, staging de writes em big-endian com pitch e sem side effects, rejeicao explicita de layout EDRAM tiled. Bridge serializada permite draw diagnostico, wait, readback e verifica dois pixels antes de preparar writes; nao executa writes guest nem conclui PM4.
- **Validacao:** testes positivos/negativos unitarios e GPU-native condicional; CI Windows/Linux e os sete workflows a conferir no SHA final.
- **Bloqueios:** mapear RB_COLOR_INFO/RB_SURFACE_INFO ao EDRAM tiled real, depth/resolve, writeback guest transacional, dispositivo Vulkan real em Windows/Linux, RPTR/fence e frame.


### 2026-12-14 — Rustfmt bridge de Mutex P29
- **Commit:** parent `5640f153`; ajuste de formatacao e HISTORY.md no mesmo commit.
- **Pacotes/frentes:** P24/P26/P28/P29, parciais.
- **Alteracoes:** aplicar diffs rustfmt exatos de gpu_draw_bridge e ordenacao de modulo do lib.rs.
- **Validacao:** primeiro run da bridge falhou em formatacao; nova CI requerida.
- **Bloqueios:** PM4 guest render target/EDRAM, fences e frame.


### 2026-12-14 — P29: bridge Mutex para transacao Vulkan host, guest fail-closed
- **Commit:** parent `e6b7fa62`; codigo, testes, GPU.md e HISTORY.md no mesmo commit.
- **Pacotes/frentes:** P24/P26/P28/P29 / B10 (parciais).
- **Alteracoes:** `SynchronizedVulkanDrawBackend` usa Mutex para manter a propriedade exclusiva do contexto durante upload+draw+queue_wait_idle host-only. PM4 faz preflight de dados reais, mas retorna erro ate existir guest RT/EDRAM; nenhuma conclusao prematura.
- **Validacao:** testes de mapeamento de erro e rejeicao PM4; workflows Windows/Linux a validar no SHA deste commit.
- **Bloqueios:** EDRAM/render target guest, estados de PS, fences e RPTR, GPU fisica; nenhum frame.


### 2026-12-14 — P24 formatacao VS fetch SPIR-V e staging
- **Commit:** parent `d5b10557`; rustfmt e HISTORY.md no mesmo commit.
- **Pacotes/frentes:** P24/P26/P28/P29, parciais.
- **Alteracoes:** ajustar imports, guardas e testes do tradutor VS e caminho de staging aos diffs do cargo fmt CI.
- **Validacao:** primeira rodada falhou em formatacao; workflows do SHA corrigido necessarios.
- **Bloqueios:** sem validacao de render-target guest nem raster real, manter fail-closed no PM4.


### 2026-12-14 — P24 GPU vertex fetch/temporarios e transacao host Vulkan
- **Commit:** parent `f6e6e8d3`; codigo, testes, GPU.md e HISTORY.md neste commit.
- **Pacotes/frentes:** P24/P26/P28/P29 / B10 (parciais).
- **Alteracoes:** shader Xenos fetch r2 + duas operacoes ADDv convertidas em SPIR-V GPU com atributos Location 0; stager valida bytes r2 contra export CPU referencial, uploader Vulkan copia entrada bruta e pipeline host desenha apos `queue_wait_idle`. `GpuDrawBackend` continua falhando sem efeitos de guest render target.
- **Validacao:** positivos/negativos e teste `spirv-val --target-env vulkan1.0` exigido no workflow Linux; execucao GPU real depende de ICD.
- **Bloqueios:** formatos e instrucoes VS genericas, stage constants, render target/EDRAM guest, sincronizacao e primeiro frame real.


### 2026-12-14 — Fix: erro de upload nao implementa Copy
- **Commit:** parent `2c66e9a6`; correcao e historico no mesmo commit.
- **Pacotes/frentes:** P26/P28 / B10 (parciais).
- **Alteracoes:** remover derive Copy de DiagnosticDrawError por carregar VertexBufferUploadError nao-Copy.
- **Validacao:** formatacao passou no run 49440320134; compilacao falhou em E0204, correcao submetida a nova CI.
- **Bloqueios:** draw PM4 real, sincronizacao e GPU fisica.


### 2026-12-14 — Corrigir rustfmt na transacao Vulkan staged
- **Commit:** parent `5d183efa`, documentacao no mesmo commit das correcoes.
- **Pacotes/frentes:** P24/P26/P28/P29 / B10, parciais.
- **Alteracoes:** aplicar diffs exatos de rustfmt para preflight guest e testes de raster, sem alterar as condicoes de conclusao PM4.
- **Validacao:** formatacao falhou no run 49440189930, nova CI requerida.
- **Bloqueios:** tradutor VS completo, EDRAM, sincronizacao e GPU real.


### 2026-12-14 — P24/P29: VS guest fetch/temporarios por staging e transacao Vulkan diagnostica
- **Commit:** parent `767d97d2`; codigo, testes, GPU.md e HISTORY.md no mesmo commit.
- **Pacotes/frentes:** P24/P26/P28/P29 / B10, todos parciais.
- **Alteracoes:** pre-flight staged usa interpretador VS guest com fetch, temporarios e export 62; PS Xenos restrito convertido para SPIR-V, validado antes de ler guest. Caminho host-only mutavel faz upload de posicoes, cmdDraw e espera de fila com guardas contra dados adulterados; `GpuDrawBackend` continua fail-closed.
- **Validacao:** testes positivos/negativos, teste nativo condicional e sete workflows Windows/Linux a observar no SHA do commit.
- **Bloqueios:** VS fetch -> SPIR-V completo, render target guest/EDRAM, sincronizacao PM4 real, GPU fisica nos runners e primeiro frame.


### 2026-12-14 — P29 pré-flight valida shader antes de ler guest memory
- **Commit:** parent `4186302b`; código e histórico no mesmo commit.
- **Pacotes/frentes:** P24/P29 / B10 (parciais).
- **Alterações:** rejeitar VS/PS Xenos não suportados e SPIR-V inválido antes de acessar a memória guest ou emitir posições; evita que a avaliação CPU antecipe erro de tradução e torna casos negativos transacionais.
- **Validação:** 110/111 testes passaram no run 49437122486, com falha no negativo VS por ordem de validação; CI do novo SHA necessária.
- **Bloqueios:** P29 ainda sem conclusão de draw, RPTR/fence inalterados e sem frame real.


### 2026-12-14 — Rustfmt/Clippy após ponte de pré-flight guest
- **Commit:** parent `e89730a0`; correções e histórico no mesmo commit.
- **Pacotes/frentes:** P24/P29 / B10 (parciais).
- **Alterações:** aplicar os diffs rustfmt do pré-flight e integração `GpuDrawBackend`, remover import não usado, restringir helper diagnóstico aos testes e retirar operação bitwise identitária do fixture VS.
- **Validação:** SPIR-V Tools `spirv-val --target-env vulkan1.0` aprovou ambos os módulos no run 49436833238; Clippy do run anterior expôs avisos corrigidos. Nova CI exigida.
- **Bloqueios:** recurso Vulkan físico não disponível nos runners e nenhuma conclusão de draw PM4/frame guest.


### 2026-12-14 — P29 pré-flight guest VS/PS/vertex buffer, fail-closed
- **Commit:** parent `d9eb629d`; código e HISTORY/GPU.md no mesmo commit.
- **Pacotes/frentes:** P24/P26/P28/P29 / B10 (sem novo aceite).
- **Alterações:** `prepare_guest_triangle` combina plano PM4, avaliação VS real em guest memory, encoding de posições e traduções SPIR-V restritas, sem mutações de estado GPU. `GpuDrawBackend::execute_draw_with_guest_memory` usa o resultado mas retorna erro até existir submissão Vulkan e sincronização com render-target válido.
- **Validação:** testes positivos/negativos adicionados; sete workflows Windows/Linux a verificar no SHA de push.
- **Bloqueios:** ainda faltam VS fetch/ALU extensos, PS real, upload e draw vinculados a transação PM4, EDRAM e primeiro frame.


### 2026-12-14 — Rustfmt do primeiro VS SPIR-V real
- **Commit:** parent `b9ebce33`; formatação e histórico no mesmo commit.
- **Pacotes/frentes:** P24/P28 / B10 (parciais).
- **Alterações:** corrigir hunks de `cargo fmt --check` do VS e do teste `spirv-val`, mantendo semântica.
- **Validação:** rustfmt falhou no run 49436736169; reexecução no SHA deste commit. Nenhuma evidência de frame.
- **Bloqueios:** `spirv-val`, Clippy e matriz Windows/Linux ainda requerem confirmação; P29 não aceito.


### 2026-12-14 — P24: vertex ADDv/export-62 SPIR-V, validação Vulkan 1.0
- **Commit:** parent `e32d40f5`; registro no mesmo commit de shaders, tests, workflow e GPU.md.
- **Pacotes/frentes:** P24/P26/P28/P29 / B10 (sem novos aceites).
- **Alterações:** tradutor VS Xenos restrito constante+constante e export slot62 em gl_Position via OpFAdd, integração diagnóstico VS/PS no pipeline existente, verificação estrutural SPIR-V e novo job spirv-val Vulkan 1.0 obrigatório no Linux. P29 segue fail-closed (sem RPTR/fence artificial); `GpuDrawBackend` não aceita conclusões de pré-flight sem submissão real.
- **Validação:** CI 7/7 no SHA final a verificar. Testes positivos/negativos e validação externa spirv-val adicionados.
- **Bloqueios:** VS com fetch/registers, render target e PS de título real, estado e apresentação, submissão/sincronização PM4, hardware Vulkan Windows/Linux.


### 2026-12-14 — Clippy: remover borrow redundante na integração P24
- **Commit:** parent `99c5849b`; correção e histórico no mesmo commit.
- **Pacotes/frentes:** P24/P28 / B10, sem novo aceite.
- **Alterações:** passar fatia de SPIR-V sem empréstimo redundante a `valid_spirv_structure`, conforme lint `needless_borrow`.
- **Validação:** testes passaram no run 49429381290; Clippy falhou no diagnóstico da linha 227. Revalidar workflows no SHA corrigido.
- **Bloqueios:** SPIR-V sem prova `spirv-val` ou GPU física; PM4 e primeiro frame pendentes.


### 2026-12-14 — Correção rustfmt e fixture CF do tradutor P24
- **Commit:** parent `1b38ede6`, mesmo commit da alteração e HISTORY.md.
- **Pacotes/frentes:** P24 / B10, sem novo aceite.
- **Alterações:** corrigir formatação exigida por cargo fmt e tornar negativo de CF realmente alterar o opcode da primeira instrução em vez da segunda palavra CF.
- **Validação:** primeira rodada falhou em formatação, execução da nova rodada deve ser confirmada no SHA final.
- **Bloqueios:** compilação, teste/spirv-val e GPU física, tradução VS completa e draw PM4 guest.


### 2026-12-14 — P24: traduzir ADDv/export pixel Xenos para OpFAdd SPIR-V
- **Commit:** parent `5eb3a6f6`; este registro pertence ao commit com código e GPU.md.
- **Pacotes/frentes:** P24/P26/P28/P29, B10 (todos parciais).
- **Alterações:** frontend Xenos real valida ALU ADDv de duas constantes, export color 0 completo e EXEC_END único; gera SPIR-V OpFAdd e conecta fragment shader resultante ao pipeline Vulkan de triângulo com VS passthrough host-only. Negativos rejeitam instrução, máscara, scalar e constantes incompatíveis. Nenhum comando PM4 concluído ou fence antecipado.
- **Validação:** testes positivos/negativos adicionados; estado de CI do SHA resultante deve ser consultado nos workflows, inclusive Windows/Linux. Sem prova física de raster ou boot.
- **Bloqueios e próximos passos:** ampliar P24 VS/PS, validar SPIR-V por spirv-val, parametrizar estados reais e integrar à rota P29 guest com sincronização e P27.


### 2026-12-14 — rustfmt do primeiro pipeline gráfico diagnóstico
- **Commit:** parent `c19cb618`; correção no próprio commit junto a HISTORY.md.
- **Pacotes/frentes:** P24/P26/P28/P29 / B10, sem novo aceite.
- **Alterações:** aplicar os 22 hunks de formatação indicados por rustfmt nos arquivos `diagnostic_pipeline.rs` e `lib.rs`; sem alterações de semântica pretendidas.
- **Validação:** check de formatação falhou no run 49428407953; reexecutar CI no SHA da correção.
- **Bloqueios:** P24 tradução de Xenos, P28/P29 draw guest e frame real.


### 2026-12-14 — P26/P24/P28/P29: primeiro pipeline Vulkan offscreen diagnóstico
- **Commit:** parent `8efa8d8a`; registro está no mesmo commit que código e GPU.md.
- **Pacotes/frentes:** P26/P24/P28/P29 / B10; nenhum pacote aceito ainda.
- **Alterações:** SPIR-V restrito gerado em Rust (vertex passthrough, fragment branco), pipeline gráfico Vulkan com bind do buffer P26, render pass, draw de triângulo host-only e readback; casos negativos para recursos ausentes, contagem e SPIR-V malformado. PM4 continua recusando draws reais, sem fence fictício.
- **Validação:** novos testes adicionados; CI Windows/Linux e workflows a conferir após push do SHA deste commit. Execução native Vulkan é condicional à disponibilidade do dispositivo.
- **Bloqueios e próximos passos:** tradução Xenos -> SPIR-V P24, raster guest P28/P29, device-local/staging P26, P27 EDRAM e reexecução do boot real.


### 2026-12-14 — Clippy P26: helper antes do módulo de testes
- **Commit:** parent `02a5dfdb`; correção registrada no próprio commit.
- **Pacotes/frentes:** P26 / B10, sem aceite.
- **Alterações:** mover `validate_position_stream` antes de `#[cfg(test)]` para resolver `clippy::items_after_test_module` sem alterar a implementação.
- **Validação:** `cargo fmt` e testes passaram no run 49427585636; Clippy falhou com a regra citada. Novo CI disparado para correção.
- **Próximos passos:** revalidar todos os workflows no SHA novo; P24/P26/P29 abertos.


### 2026-12-14 — Ajuste rustfmt do upload Vulkan P26
- **Commit:** parent `635fb87b`; este registro faz parte do commit de correção.
- **Pacotes/frentes:** P26 / B10; aceite permanece parcial.
- **Alterações:** ordenação de módulos/imports e formatação do vertex buffer conforme diff de `cargo fmt --check` no run 49427499515; nenhum comportamento gráfico alterado.
- **Validação:** run anterior falhou exclusivamente na formatação; revalidação no novo SHA necessária.
- **Próximos passos:** corrigir qualquer erro real de CI Windows/Linux; P24/P26/P29 permanecem abertos.


### 2026-12-14 — P26: materializar vertex buffer Vulkan a partir do VS
- **Commit:** parent `a3c6f8a1`; SHA deste registro é o commit que contém esta entrada.
- **Pacotes/frentes:** P21/P26 / B10; P24 segue pendente.
- **Alterações:** ponte de exports Xenos slot 62 para buffer Vulkan real, mapeado e coerente, com ownership, substituição segura e validação de stride/posições; não executa draw nem avança fence.
- **Validação:** regressões positivas e negativas adicionadas, teste Vulkan nativo condicional; CI Windows/Linux aguardando execução no SHA resultante.
- **Bloqueios e próximos passos:** P24 SPIR-V, P26 bind/staging e P29 raster real; DRAW_INDX_2 ainda sem evidência de superação.


### 2026-12-14 — Corrigir rustfmt da ponte VS→stream (mesmo commit)
- **Pacotes/frentes:** P21/P26 / B10 — sem mudança de aceite.
- **Alterações:** ordem de módulos e formatação dos testes ajustadas conforme diff do rustfmt em `lib.rs`, `vertex_position_stream.rs` e `vertex_shader_reference.rs`.
- **Validação:** `daa3437b` falhou somente em `Check formatting` do workflow Rust rewrite checks (run 49423706406); código funcional ainda depende dos testes Windows/Linux do commit corrigido.
- **Bloqueios:** sem draw real; P24/P26/P28/P29 seguem abertos.

### 2026-12-14 — Ponte tipada de exports VS para stream de vértices (mesmo commit)
- **Pacotes/frentes:** P21/P26 / B10 — ainda parciais. P24/SPIR-V continua pendente.
- **Alterações:** criado `vertex_position_stream.rs` para extrair posição do export 62 e codificar 4 componentes little-endian em ordem de draw (inclusive índices repetidos); validação de exports ausentes/não finitos; regressões diretas e prova integrada no `vertex_shader_reference.rs`; módulo exportado no `lib.rs`; atualizado `GPU.md`.
- **Validação:** testes e GitHub Actions para Windows/Linux deste commit a verificar após publicação. Não há dispositivo Vulkan real, SPIR-V ou frame guest produzido.
- **Bloqueios e próximos passos:** conectar stream a buffers Vulkan e criar pipeline real em P24/P26/P28/P29. Último bloqueio real conhecido: `PM4_DRAW_INDX_2` / RPTR 769 / fence 0 / zero frames.

### 2026-12-14 — Formatar permutações endian conforme rustfmt (mesmo commit)
- **Pacotes/frentes:** P18/P21/B10, aceitação inalterada.
- **Alterações:** ajustado o estilo dos dois braços do `match` de byte order no `vertex_fetch.rs`, conforme relatório do `cargo fmt --check`.
- **Validação:** o commit `44ff7b8b` falhou apenas em formatação no workflow `Rust rewrite checks` (run 49423014119); este novo SHA requer nova validação completa.
- **Bloqueios:** nenhum frame guest real; P18/P21 continuam parciais.

### 2026-12-14 — Modos completos de endian para vertex fetch float32 (mesmo commit)
- **Pacotes/frentes:** P18/P21 / B10 — **parciais**, sem mudança no placar.
- **Alterações:** inclusão de `Swap8In16` e `Swap16In32` na decodificação de buffers de vértice; mapeamento integral dos quatro modos de endian do fetch constant; testes de valores binários e integração com `GuestMemory`; teste negativo preservando registradores em formato/endian inválidos; atualização de `GPU.md`.
- **Validação:** workflows Windows/Linux deste SHA a verificar; teste sintético não é draw nem boot comprovado.
- **Bloqueios:** sem nova evidência de frame; último bloqueio real documentado permanece `PM4_DRAW_INDX_2` em RPTR 769, fence 0.

### 2026-12-14 — Snapshot coerente de dwords físicos para fetch gráfico (mesmo commit)
- **Pacotes/frentes:** P18/P26 / B10 — permanecem parciais.
- **Alterações:** `PhysicalGuestReader::read_bytes` agora lê cada dword físico alinhado apenas uma vez, usa staging antes de atualizar o destino e rejeita intervalos que cruzem a janela física sem executar callbacks. Três regressões adicionadas, `GPU.md` atualizado.
- **Validação:** compilação/testes Windows/Linux e workflows Canary exigidos neste commit; resultado ainda não presumido.
- **Bloqueios:** sem evidência de mudança no `PM4_DRAW_INDX_2` de RPTR 769; Vulkan draw/present ainda pendentes.

### 2026-12-14 — Corrigir expectativa de lane z na regressão ALU (mesmo commit)
- **Pacotes/frentes:** P20/P21, B10 — sem mudança de aceite.
- **Alterações:** corrigido o valor esperado da componente `z` de ADDv: `r0.z` é zero, pois o índice guest é injetado somente em `r0.x`. Sem alteração da semântica do executor.
- **Validação:** teste do commit `c34f3141` falhou por expectativa incorreta (`Rust rewrite checks`, run 49421011921); nova rodada neste SHA ainda não comprovada.
- **Bloqueios:** sem mudança do bloqueio real de desenho/presentação.

### 2026-12-14 — Regressão integrada de coemissão ALU no vertex shader (mesmo commit)
- **Pacotes/frentes:** P20/P21, B10 — permanecem parciais.
- **Alterações:** adicionado teste de integração do interpretador de vertex shader cobrindo instrução ALU vetorial+escalar coemitida, máscaras de escrita e isolamento entre vértices; atualizado `GPU.md`.
- **Validação:** teste submetido; resultados de CI Windows/Linux deste commit pendentes até verificação. Este teste não prova draw, SPIR-V ou Vulkan em hardware.
- **Bloqueios:** último bloqueio real documentado `PM4_DRAW_INDX_2`, RPTR 769, fence 0, nenhum frame.

### 2026-12-14 — Corrigir fixtures de CALL/RETURN após CI (mesmo commit)
- **Pacotes/frentes:** P19/B10; sem mudança de aceite.
- **Alterações:** corrigidas as duas fixtures de fluxo de controle para colocar `EXEC_END` depois dos destinos CALL e preservar o alcance do decodificador; encadeamento de retorno aninhado agora percorre CF0→CF3→CF5→CF4→CF1→CF6.
- **Validação:** o commit anterior `0b264a19` falhou em duas regressões (`InvalidLoopTarget`) no `Rust rewrite checks` (run 49419883351); nova execução Windows/Linux exigida neste SHA.
- **Bloqueios:** GPU sem draw real/frame, P19 permanece parcial.

### 2026-12-14 — Validar retorno aninhado e impedir término com chamada pendente (mesmo commit)
- **Pacotes/frentes:** P19 / B10 — permanecem parciais.
- **Alterações:** `shader_loop.rs` rejeita `EXEC_END` quando há call frames sem `RETURN`, com erro `UnmatchedCall`; regressões para chamadas aninhadas LIFO e término inválido; atualizado `GPU.md` e comentário do módulo.
- **Validação:** aguardando o resultado dos workflows Windows/Linux deste SHA; não confundir regressão sintética com draw ou boot.
- **Bloqueios:** último bloqueio real registrado `PM4_DRAW_INDX_2` RPTR 769, fence 0 e nenhum frame; P19/P20/P24/P26–P31 pendentes.

### 2026-12-14 — Ajuste rustfmt após CI (mesmo commit)
- **Pacotes/frentes:** P19/B10, sem alteração de aceite.
- **Alterações:** removida linha em branco extra no teste novo para satisfazer `cargo fmt --all -- --check`.
- **Validação:** workflow anterior `Rust rewrite checks` falhou na etapa de formatação (run 49419226154); revalidação deste commit iniciada, resultado ainda não assumido.
- **Bloqueios:** mesmo bloqueio gráfico real anterior; correção puramente de formatação.

### 2026-12-14 — Rejeitar RETURN órfão no scheduler de shader (mesmo commit)
- **Pacotes/frentes:** P19 / B10 — permanecem **parciais**.
- **Alterações:** `shader_loop.rs` rejeita `RETURN` sem `CALL` com `UnmatchedReturn`; adicionado teste de regressão para `RETURN` seguido de `EXEC_END`; atualizado `GPU.md`.
- **Validação:** código e teste submetidos; CI Windows/Linux deste commit a confirmar após publicação; nenhum teste Vulkan em GPU física executado.
- **Bloqueios:** `PM4_DRAW_INDX_2`, RPTR 769/fence 0/sem frame permanece o último bloqueio real registrado; continuar P19/P20/P21/P24, P26–P31.

### 2026-12-14 — Limpeza dos documentos legados e adoção do histórico (este commit)
- **Pacotes/frentes:** documentação/organização; **nenhum Pxx/Bxx encerrado**.
- **Alterações:** removidos 13 arquivos documentais redundantes da árvore ativa; mantidas referências estáveis ao [snapshot histórico anterior](https://github.com/GaliardArt/xenia-rust/tree/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs), preservando o conteúdo integral no Git; simplificados índices e criado `HISTORY.md`.
- **Validação:** estrutura e referências verificadas por inspeção de arquivos; resultado de CI deste commit a conferir após publicação.
- **Bloqueios e próximos passos:** status técnico não modificado; seguir `TRACKER.md` (B10, primeiro draw real, e frentes de CPU/kernel em paralelo).

### 2026-12-14 — Criação dos quatro documentos operacionais
- **Commits:** `1e772323` (CPU), `b344b9e1` (GPU), `4909bae5` (KERNEL), `a521c2cc` (TRACKER), `b9edd416` (README), `9dcbf436` (índice).
- **Pacotes/frentes:** documentação; nenhum critério de aceite novo.
- **Alterações:** centralização de CPU, GPU, kernel e tracker de 36 pacotes; atualização da navegação.
- **Validação:** arquivos confirmados na branch; novas execuções CI disparadas sem conclusão assumida nesta entrada.
- **Bloqueios:** não houve mudança do boot efetivo.

### 2026-12-14 — Última revisão de código registrada antes da organização
- **Commit:** `6f4f778a` — `test(xenos): fix shader boolean clause addresses to match packed fixture`.
- **Pacotes/frentes:** testes de controle de fluxo de shader, P19/P20 (parciais), B10 (parcial).
- **Alterações:** correções das fixtures relacionadas a cláusulas booleanas e endereçamento dos shaders Xenos.
- **Validação:** sete workflows do commit foram verificados concluídos com sucesso; incluíram Rust CI, checks, integrações sintéticas e canaries. Compilação e testes em Windows/Linux não comprovam rasterização.
- **Bloqueios:** último probe real documentado: `PM4_DRAW_INDX_2` em RPTR 769, fence 0, nenhum frame.
