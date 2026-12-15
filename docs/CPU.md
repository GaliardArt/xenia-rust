# CPU Xenon — estado, problemas e critérios

> **Política vigente (M0, 2026-12-15):** somente Linux. Os critérios de aceite atuais estão em [TRACKER.md](TRACKER.md) e [CONTRATO_EXECUCAO.md](CONTRATO_EXECUCAO.md). Referências anteriores a Windows e gates incrementais abaixo documentam o histórico técnico, **não** definem tarefas do ciclo atual. O primeiro objetivo gráfico posterior ao M0 é reproduzir fielmente a semântica do comando real em RPTR=769, sem expansão de escopo.


> Xenia Rust | `rust-rewrite` | Revisão documental: 2026-12-14
> Fonte operacional: [TRACKER.md](TRACKER.md). Esta página cobre B02 e B05; exceções/scheduler compartilhados com [KERNEL.md](KERNEL.md).

## Objetivo

Executar corretamente a ISA PowerPC do Xenon com estado arquitetural observável, incluindo inteiros 32/64-bit, ponto flutuante/FPSCR, VMX/VMX128, condição CR/XER, time base, instruções atômicas, traps e exceções. A implementação Rust deve ser comparada com Xenia Canary, sem assumir que um opcode decodificado seja semanticamente correto.

## Estado verificado e limites

- **B02 — parcial; B05 — parcial.** Há interpretador PPC determinístico e execução de milhões de instruções em probes limitados de homebrew, mas não há aceitação global da ISA.
- Corrigido bug de operandos RS/RB nas oito instruções lógicas X-form. O `mr r9,r3` do homebrew armazenava uma chave TLS incorreta e causava recursão até esgotar a pilha; a correção eliminou essa recursão em Windows e Linux.
- Foram incorporados grupos MD/MDS de rotações 64-bit, lwarx/ldarx/stwcx./stdcx., transferências CR, shifts sld/srd/srad, mfspr/mftb (TB/TBU) e mulld/mulldo. Isso **não** comprova equivalência em todas as condições de overflow, carry, registro ou multicore.
- Scalar FP/FPSCR possui implementação significativa, porém faltam rounding binário64 dirigido com precisão, FR/FI completos, payloads NaN, exceções FP precisas e estimativas recíprocas Xenon.
- VMX/VMX128 possui inventário e rotas de dispatch, mas sem conformidade semântica comprovada de todas as operações; atenção a VSCR.NJ, precisão de estimativas e pack/unpack D3D.
- Erros e instruções não suportadas devem permanecer explícitos. Não corrigir boot suprimindo exceções ou forçando sucesso.

## Problemas ainda abertos

| ID | Problema | Critério de encerramento |
| --- | --- | --- |
| CPU-01 | Cobertura incompleta das instruções PPC/Xenon, incluindo variantes 64-bit e OE/Rc | Matriz opcode/forma/flags, testes e execução dos títulos-alvo sem fallback silencioso |
| CPU-02 | FP/FPSCR sem fidelidade integral | Testes para arredondamento, flags, NaN, exceções e estimativas |
| CPU-03 | VMX/VMX128: dispatch não prova semântica | Vetores comparativos por instrução e flags/estado VSCR |
| CPU-04 | CR, XER, branch, SPR e time base sujeitos a divergências | Testes de transições precisas, TB/TBU sincronizado com relógio do kernel |
| CPU-05 | Reservas atômicas e acessos de memória multicore | Testes entre as seis hardware threads, exclusividade e invalidação de reserva |
| CPU-06 | Exceções arquiteturais e retirement preciso | PC/SRR0/SRR1/MSR/DAR/DSISR corretos; contrato com kernel B09 |
| CPU-07 | Ausência de validação diferencial ampla contra Canary | Fixtures comuns, traces de registradores/memória/efeitos, divergências classificadas |

## Sequência de implementação

1. **P02** — normalizar inventário de opcode/forma/flags e encerrar lacunas inteiras, FP e VMX com testes positivos e negativos.
2. **P03** — produzir traces diferenciais repetíveis por instrução, classe e causa; incluir TB/TBU, atomização e estado de memória.
3. **P04** — finalizar construção de traps/exceções, retorno e estado arquitetural em conjunto com kernel.
4. **P08/P33** — validar seis threads sob runtime persistente e repetir diferenças contra Canary.

## Aceite

B02/B05 só podem ser marcadas concluídas quando o conjunto exigido de instruções apresentar semântica comprovada, comportamento multicore correto e diferenciais reproduzíveis. Não inferir porcentagem pela quantidade de braços de dispatch.

## Evidências e documentação de origem

- [Cobertura do interpretador](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/CPU_INTERPRETER_COVERAGE.md) — inventário detalhado e riscos arquiteturais.
- [Cobertura VMX/VMX128](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/vmx-vmx128-coverage.md) — mapeamento de dispatch versus semântica.
- [Diagnóstico de recursão TLS](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/HOMEBREW_XSDK_SBRK_BOOT_BLOCKER.md) — causa raiz e regressões.
- [Validação diferencial](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/CANARY_DIFFERENTIAL.md) — método e limites das provas.
- [Bloqueios gerais históricos](https://github.com/GaliardArt/xenia-rust/blob/9dcbf4368ccaf6c946e25cfb539ef98d17179d52/docs/BOOT_GERAL_BLOQUEIOS.md) — sequência de marcos observados.
