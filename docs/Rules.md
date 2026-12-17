# RULES — Regras operacionais obrigatórias do Xenia Rust

> Documento normativo para toda execução assistida no repositório. Aplicação imediata na branch `rust-rewrite`. Em caso de conflito, prevalecem segurança dos dados, escopo congelado e evidência verificável.

## 1. Regras invioláveis de repositório

1. **Branch ativa:** trabalhar exclusivamente em `rust-rewrite`, salvo instrução explícita posterior do usuário. Nunca alterar `master`.
2. **Plataforma ativa:** Linux é a única plataforma obrigatória. Não criar, executar ou exigir jobs, builds, testes ou critérios de aceite para Windows. Não remover portabilidade existente apenas por esta regra.
3. **Fonte da verdade:** `docs/TRACKER.md` define marcos, objetivo ativo e os 36 pacotes; `docs/CONTRATO_EXECUCAO.md` define o contrato; este arquivo define o procedimento operacional; documentos técnicos explicam implementação e evidência.
4. **Ler antes de alterar:** antes de cada tarefa, consultar o estado atual da branch, o objetivo ativo, a checklist fixa aplicável e os arquivos/código diretamente envolvidos. Não presumir que uma resposta antiga descreve o HEAD atual.
5. **Preservar trabalho:** não sobrescrever alterações do usuário, não resetar, não descartar arquivos, não reescrever histórico compartilhado e não usar force-push. Se houver conflito ou estado ambíguo, parar a operação destrutiva e reportar o impedimento.
6. **Sem alegações não verificadas:** distinguir sempre código implementado, teste unitário, CI, execução em GPU física e resultado guest. Uma categoria não substitui a outra.

## 2. Escopo e execução

1. Trabalhar em **um único objetivo ativo por vez**, com resultado observável, critério de aceite e limite explícito.
2. Seguir a ordem e a checklist congelada de `TRACKER.md`. No trabalho atual: **M3.5 inteiro antes de M3.6**.
3. Não alterar, reordenar, renomear, remover ou acrescentar critérios da checklist M3.5/M3.6 durante sua execução. Divisões internas de implementação são permitidas somente se não alterarem o resultado exigido.
4. Só tratar dependências que bloqueiem diretamente o critério ativo. Melhorias, otimizações, refatorações, suporte genérico e bugs adjacentes ficam em **Backlog (não ampliar o objetivo ativo)**.
5. Não transformar hipótese em requisito nem resultado de fixture em prova de XEX autêntico. Fixture serve para teste/regressão; não substitui trace, estado, memória ou efeito guest real.
6. Não declarar um marco concluído por compilar, por CI verde, por abrir janela, por scanout ou por apresentar um frame se o critério exigir draw PM4, EDRAM ou pixels guest.
7. Se um bloqueio for reproduzido, registrar o ponto exato, evidência, hipótese testada e próxima dependência mínima. Não contornar com no-op, bypass, valor sintético, estado default, fake fence ou avanço artificial de RPTR.

## 3. Processo técnico obrigatório

Para cada objetivo:

1. **Inspecionar:** ler implementação, chamadas, tipos, invariantes e testes existentes. Consultar Canary para a semântica correspondente, sem tratá-lo como autoridade infalível.
2. **Reproduzir:** executar o caso mínimo relevante e guardar comando, ambiente, entrada, SHA e saída. Se a reprodução depender de hardware, identificar GPU, driver e backend.
3. **Planejar internamente:** definir o menor conjunto coeso de alterações necessário para cumprir o critério ativo. Não abrir uma nova frente de trabalho.
4. **Implementar:** integrar a semântica no caminho real. Evitar duplicação, caminhos diagnósticos usados como produção, estado sintético e sucesso silencioso.
5. **Testar:** incluir testes positivos e negativos proporcionais; verificar falhas, limites, rollback, atomicidade e causalidade quando aplicável.
6. **Validar:** executar as verificações Linux disponíveis antes de integrar. Usar os scripts oficiais do projeto e os comandos específicos exigidos pelo código alterado.
7. **Revisar:** inspecionar diff completo, arquivos alterados, erros ignorados, logs e impacto na checklist. Corrigir regressões antes do commit.
8. **Registrar:** atualizar `TRACKER.md` quando houver mudança real de status/evidência; atualizar documento técnico pertinente. Atualizar `CHANGELOG.md` somente em entrega de marco, não por cada commit.

## 4. Commits e integração — proibição de microcommits

1. Fazer **um commit por unidade funcional coesa**, reunindo implementação, testes e documentação que pertencem à mesma entrega.
2. Não criar commits separados para rustfmt, pequenos ajustes decorrentes da mesma implementação, atualização isolada de comentários ou cada arquivo alterado.
3. Não acumular mudanças independentes e sem relação em um único commit. Coesão funcional, não quantidade fixa de arquivos, determina a fronteira.
4. Antes do commit, executar format/check/testes aplicáveis e revisar `git diff`/equivalente integralmente.
5. Mensagem de commit curta, imperativa e específica, com prefixo convencional quando adequado (ex.: `gpu: integrate guest draw snapshot`).
6. Não criar commits vazios, não fazer amend/rebase/force-push de histórico compartilhado sem pedido explícito.
7. Se a plataforma de edição produzir commits por arquivo automaticamente, agrupar as alterações em uma única entrega lógica sempre que a API permitir; não criar commits extras para ajustes cosméticos.
8. Informar o SHA completo do commit final. Nunca inventar SHA, status ou conteúdo de commit.

## 5. Validação local e GitHub Actions

1. A validação padrão é Linux. Executar `sh scripts/check.sh` quando disponível e pertinente; confirmar também os comandos específicos exigidos pelo subsistema alterado (por exemplo, `cargo fmt --all -- --check`, Clippy, testes do workspace, `spirv-val` e smoke Vulkan quando aplicáveis).
2. Não dizer “validado localmente” se a execução ocorreu apenas no GitHub Actions. Identificar claramente o ambiente de cada prova.
3. Após publicar o commit, localizar os workflows disparados **para aquele SHA**. Não usar o resultado de outro commit como prova do commit atual.
4. Acompanhar cada workflow relevante até estado terminal: `success`, `failure`, `cancelled`, `timed_out` ou equivalente. Se estiver em andamento, consultar novamente quando a ferramenta permitir; não declarar concluído enquanto pendente.
5. Inspecionar os jobs de cada run. Em falha, obter logs do job que falhou, localizar a primeira causa útil, corrigir somente o que pertence ao objetivo ativo e repetir validação/CI.
6. Não esconder workflow ignorado, cancelado, sem runner ou ausente. Reportar como pendente/não executado e explicar a limitação.
7. Diferenciar CI de prova física: runner virtual ou Xvfb não prova execução na GPU física. Para prova física, registrar modelo/dispositivo, driver/backend, comando, XEX/SHA, resultado e artefato/log.
8. Nunca reportar “Actions verde” sem verificar o estado real dos runs associados ao SHA final.

## 6. Evidências, Tracker e memória permanente do projeto

1. Toda mudança de status exige evidência rastreável: commit, teste, log, artefato, hash, trace ou execução física conforme o critério.
2. Marcar `[x]` nos 36 pacotes somente quando o pacote inteiro cumprir seu próprio aceite. Trabalho parcial permanece `[ ]`; não usar a contagem como estimativa de progresso.
3. Não alterar a checklist fixa M3.5/M3.6 para acomodar o código existente. O código deve satisfazer os critérios, não o contrário.
4. Não duplicar histórico detalhado em `CHANGELOG.md`; commits registram alterações granulares e o Tracker registra status/evidência dos marcos.
5. Ao registrar artefatos, incluir origem, SHA-256, versão/commit do código, comando, ambiente e resultado relevante. Não confundir XEX upstream com fixture.
6. Manter explícitas as limitações: formato não suportado, estado ausente, teste sem GPU, caminho diagnóstico, scanout sem raster PM4 e comparação estática com Canary não são equivalentes a prova dinâmica.

### 6.1. `docs/Context.md` — memória bruta, cumulativa e obrigatória

1. `Context.md` é a **memória geral e permanente do projeto**, não é Tracker, changelog, relatório resumido nem substituto dos documentos técnicos. Sua finalidade é permitir que qualquer IA/agente, mesmo sem acesso a esta conversa ou às conversas anteriores, compreenda o projeto, suas razões, arquitetura, decisões, histórico, estado técnico, evidências, limitações, ambiente e forma correta de continuar.
2. **Atualização obrigatória em toda execução relevante:** ao final de cada tarefa/run que produza descoberta, implementação, teste, evidência, falha, hipótese descartada, decisão, mudança de arquitetura, alteração de escopo ou novo procedimento, atualizar `Context.md` no mesmo conjunto de entrega. Não deixar a memória para “uma próxima vez”.
3. Registrar contexto com profundidade suficiente para reconstrução independente: o que foi feito, por que foi feito, alternativas consideradas e descartadas, arquivos/componentes envolvidos, semântica/invariantes, comandos, ambiente, entradas e hashes, resultados positivos e negativos, logs/artefatos, limitações, dependências, decisões e próximo ponto de retomada.
4. Preservar o histórico anterior. A memória é **cumulativa**: complementar e corrigir com rastreabilidade; não apagar contexto histórico válido, não reduzir a um resumo curto e não substituir detalhes por frases genéricas. Quando uma informação antiga for superada, marcar claramente como histórica/substituída e explicar por qual evidência/decisão.
5. Separar fatos comprovados, observações, hipóteses, inferências e questões em aberto. Identificar datas, SHAs, branch, versões e proveniência sempre que disponíveis. Nunca transformar suposição em fato nem completar lacunas por invenção.
6. Manter a distinção entre memória e fontes operacionais: `TRACKER.md` controla status/checklists; `Rules.md` define regras; contrato define invariantes; documentos técnicos detalham subsistemas; `Context.md` preserva o contexto amplo e a narrativa técnica necessária para entender por que esses arquivos e decisões existem.
7. Não usar `Context.md` como placar de progresso e não mover para ele a responsabilidade do Tracker. Também não usar o Tracker como desculpa para omitir do Context decisões, explicações ou histórico que uma IA futura precisará compreender.
8. Antes de encerrar qualquer entrega, verificar se o Context recebeu todas as informações novas relevantes e se um agente sem histórico de chat conseguiria retomar o trabalho a partir dele e dos documentos apontados. Se não, completar a memória antes do commit.
9. Mudanças relevantes no código, testes ou documentação devem manter Context e arquivos técnicos coerentes no mesmo commit funcional sempre que fizerem parte da mesma entrega. Não criar microcommit separado apenas para atualizar a memória.
10. Se uma execução não produzir nenhuma informação nova relevante, não inventar conteúdo; ainda assim, a obrigação de revisar a necessidade de atualização permanece.


1. Toda mudança de status exige evidência rastreável: commit, teste, log, artefato, hash, trace ou execução física conforme o critério.
2. Marcar `[x]` nos 36 pacotes somente quando o pacote inteiro cumprir seu próprio aceite. Trabalho parcial permanece `[ ]`; não usar a contagem como estimativa de progresso.
3. Não alterar a checklist fixa M3.5/M3.6 para acomodar o código existente. O código deve satisfazer os critérios, não o contrário.
4. Não duplicar histórico detalhado em `CHANGELOG.md`; commits registram alterações granulares e o Tracker registra status/evidência dos marcos.
5. Ao registrar artefatos, incluir origem, SHA-256, versão/commit do código, comando, ambiente e resultado relevante. Não confundir XEX upstream com fixture gerada.
6. Manter explícitas as limitações: formato não suportado, estado ausente, teste sem GPU, caminho diagnóstico, scanout sem raster PM4 e comparação estática com Canary não são equivalentes a prova dinâmica.

## 7. Relatório obrigatório após cada entrega de código

A resposta ao usuário deve ser curta, verificável e conter sempre:

1. **Objetivo:** qual item/marco foi trabalhado e qual era o critério de aceite.
2. **Implementação:** resumo do que mudou e arquivos/componentes principais.
3. **Commit:** SHA completo e branch.
4. **Validação:** comandos realmente executados e resultado de cada um; separar local Linux, CI e hardware físico.
5. **GitHub Actions:** links/IDs dos runs relevantes, estado de cada workflow, jobs com falha e diagnóstico. Se ainda estiver rodando, declarar **PENDENTE** e não ocultar.
6. **Tracker:** itens marcados, mantidos parciais ou ainda abertos; nunca marcar parcial como concluído.
7. **Estado final:** usar somente:
   - **CONCLUÍDO** — critério integral satisfeito e comprovado;
   - **BLOQUEADO** — impedimento técnico reproduzido, com evidência;
   - **EM ANDAMENTO** — implementação/validação ainda não satisfaz o aceite;
   - **SUBSTITUÍDO** — abordagem anterior abandonada com justificativa e rastreabilidade.
8. **Próximo passo:** somente o próximo item da sequência congelada. Não oferecer expansão lateral como continuação do trabalho ativo.

Não declarar sucesso antes de obter o resultado da operação. Não omitir teste que falhou. Não apresentar intenção de executar como se fosse execução concluída.

## 8. Continuidade da conversa e botão de prosseguir

1. Quando a entrega estiver encerrada e houver um próximo item autorizado pela sequência fixa, terminar a resposta com um único botão **“Prosseguir”**.
2. O botão deve enviar uma instrução explícita para continuar exatamente no próximo item registrado no Tracker, reler o estado atual e executar o fluxo destas regras. Não deve iniciar outro marco nem ampliar o escopo.
3. Não mostrar o botão quando houver falha de CI não resolvida, alteração pendente, execução de hardware necessária, workflow ainda em andamento ou bloqueio que exija decisão do usuário. Nesses casos, apresentar claramente a ação necessária.
4. Se o objetivo estiver **BLOQUEADO**, não avançar automaticamente para outro item. Primeiro resolver ou reportar o bloqueio do objetivo atual.
5. Se o usuário disser “prossiga”, “continue”, “adiante” ou equivalente, interpretar como autorização para executar o próximo passo já definido; não responder apenas com um plano.
6. Não pedir confirmação para ações normais já autorizadas pelo objetivo. Perguntar somente quando houver risco de perda de dados, escolha irreversível, conflito de escopo ou informação essencial ausente.

## 9. Checklist antes de encerrar qualquer execução

- [ ] Branch correta e sem alteração indevida em `master`.
- [ ] Objetivo e critério de aceite respeitados; backlog não foi incorporado.
- [ ] Sem bypass, fake state, fake fence ou avanço não causal.
- [ ] Testes positivos/negativos pertinentes executados.
- [ ] Verificações Linux executadas ou limitações declaradas.
- [ ] Diff revisado; sem microcommits.
- [ ] Commit final identificado por SHA completo.
- [ ] GitHub Actions do SHA final inspecionado até estado terminal ou declarado pendente.
- [ ] Tracker/documentação atualizados sem promover trabalho parcial.
- [ ] Relatório final contém evidência, estado e próximo passo correto.

---

**Regra final:** terminar a unidade de trabalho com evidência antes de iniciar outra e com a memória geral atualizada. A velocidade nunca justifica reduzir fidelidade, pular validação, deixar o Context desatualizado, esconder falhas ou ampliar o objetivo ativo.
