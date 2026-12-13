# Etapa 5 — critérios obrigatórios de saída

A Etapa 5 (Kernel e runtime Xbox 360) só pode ser encerrada quando todos os sete
objetivos abaixo estiverem implementados, integrados e validados. Marcar uma
frente como concluída exige evidência reproduzível no código, testes e CI.

## Objetivos obrigatórios

1. **Loop principal e despacho de quanta/traps**
   - Um único caminho de execução deve coordenar seleção de thread, restauração
     do contexto PPC, execução limitada, traps LEV=0/LEV=2, persistência do
     contexto e yield/preempção.
   - O despacho deve continuar determinístico nos seis hardware threads Xenon.

2. **Exceções de hardware**
   - O caminho de execução deve receber exceções arquiteturais, construir o
     estado de entrada (SRR0/SRR1/MSR/PC), transferir o controle aos vetores
     corretos e preservar o contexto interrompido.
   - Exceções ainda não implementadas pelo interpretador devem permanecer
     explicitamente pendentes; não podem ser tratadas como instruções comuns.

3. **Loader de processos e módulos XEX**
   - Carregar imagens XEX para um processo, aplicar layout e proteções, resolver
     imports por nome/ordinal contra módulos registrados, fazer patch das
     thunks e conectar a inicialização do processo ao runtime.
   - Formatos, criptografia, compressão e patches não suportados devem falhar
     explicitamente, sem deixar mapeamentos parciais.

4. **APC rundown e limpeza de callbacks**
   - Na terminação, executar os rundown routines válidos dos APCs ainda
     enfileirados quando o contrato do kernel exigir; limpar flags/listas guest,
     filas host e callback frames pendentes.
   - A limpeza deve ser transacional e não deixar callbacks apontando para
     threads/processos já destruídos.

5. **Fidelidade temporal do kernel**
   - Validar interrupt/system time, timers one-shot e periódicos, expiração/DPC,
     prioridade/boost/decay, quantum e transições de IRQL.
   - O relógio deve ser monotônico e a conversão de unidades NT deve ser testada.

6. **Validação diferencial contra Xenia Canary**
   - Comparar resultados observáveis e transições de estado para ABI, syscalls,
     dispatcher objects, threads, timers, APC/DPC, traps e loader.
   - Cada divergência deve ser classificada: corrigida, intencional ou ainda
     bloqueadora.

7. **Testes de integração e boot de títulos**
   - Testar os subsistemas juntos em fixtures XEX sintéticas e legalmente
     seguras, incluindo carregamento, imports, execução PPC, syscalls,
     callbacks, exceções e encerramento.
   - O boot de título real só pode ser declarado validado com fixture legal,
     resultado reproduzível e registro do título/configuração usada.

## Regras de aceitação

- CI verde em Linux e Windows: format, check/build, Clippy e todos os testes.
- Testes novos para cada correção de regressão e para cada contrato de ABI.
- Nenhuma alegação de boot/compatibilidade sem evidência reproduzível.
- O código C++ permanece intacto e é a referência comportamental.
- A etapa continua aberta enquanto qualquer objetivo estiver parcial, sem teste
  ou sem evidência.

## Estado após a auditoria e alterações desta execução

- Loop/quanta: o runtime despacha quanta nos seis processadores e agora faz
  rotação determinística entre threads de mesma prioridade, com teste de
  regressão. Ainda falta integrar esse caminho ao loop principal do emulador e
  validar preempção/tempo real com carga de título.
- Exceções: o caminho FP pendente é encaminhado aos vetores FP correspondentes,
  com teste no quantum. Exceções de armazenamento, alinhamento, programa,
  interrupção externa e demais causas Xenon continuam incompletas.
- XEX: o parser do optional header ImportLibraries valida limites, nomes,
  versões e endereços de descritores. O loader consegue mapear transacionalmente
  e patchar function thunks para o bridge LEV=2, retornando o vínculo
  thunk/syscall. Imports de variáveis ainda recebem sentinelas, e o vínculo não
  está persistido automaticamente no processo; inicialização de processo/thread
  a partir do entry point também não está integrada. Criptografia, LZX e delta
  continuam explicitamente fora do perfil suportado.
- APC: a terminação via trap PPC ExTerminateThread agora é adiada enquanto
  existirem APCs pendentes. Cada APC é removido da fila e desmarcado antes da
  execução da rundown routine como callback PPC; a thread só é finalizada após
  o retorno dos callbacks. Há teste de integração para um callback e limpeza
  guest/host. Ainda falta cobertura de múltiplos APCs, callbacks que falham ou
  terminam abruptamente e todas as demais rotas de terminação.
- Tempo: prioridade-base e dinâmica agora são separadas; boosts respeitam o
  limite dinâmico e a prioridade decai ao fim do quantum sem cruzar a base.
  Timers periódicos avançam a partir do deadline anterior, evitando drift
  acumulado quando a expiração é observada tarde. Os testes unitários cobrem
  decaimento e cadence. Ainda faltam fidelidade do quantum em tempo real,
  regras completas de boosts/decay por wait reason, transições IRQL e
  comparação do relógio com referência.
- Diferencial/boot: não há ainda uma suíte diferencial executada contra Xenia
  Canary nem evidência reproduzível de inicialização de títulos reais.
