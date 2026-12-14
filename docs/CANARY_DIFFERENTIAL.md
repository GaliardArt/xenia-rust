# Etapa 5 — validação diferencial contra Xenia Canary

## O que é executado

A branch `rust-rewrite` não incorpora arquivos C++. O workflow
[`canary-differential.yml`](../.github/workflows/canary-differential.yml)
faz um **checkout temporário e esparso** da branch C++
`canary_experimental` durante a job, em `canary-reference/`.
Nenhuma mudança é feita na branch de referência.

1. `cargo run --locked --quiet -p xenia-core --example canary_observations`
   produz observações determinísticas do kernel Rust.
2. `tools/canary_reference_diff.py` extrai contratos do código C++
   efetivamente versionado na branch de referência, verifica valores e
   grava um relatório JSON, com SHA de cada uma das duas revisões.
3. `tools/compare_runtime_traces.py` valida dois *traces reais*, quando
   coletados com a mesma fixture. Diferenças sem classificação explícita
   fazem o comando falhar; justificativas intencionais exigem o caminho
   exato da divergência. Testes automatizados exercitam o comparador.

Esses são **dois níveis diferentes de evidência**: comparação com contratos
extraídos dos fontes não equivale a rodar o emulador C++.

## Cobertura de contratos extraídos dos fontes

| Domínio | Evidência automatizada | Limitação |
|---|---|---|
| ABI | Tamanho de 9 estruturas extraído de `xthread.h` e observado no Rust | Ainda não compara todos os campos e offsets |
| Threads | Teto dinâmico, limiar realtime, boost acumulado e base negativa | Escalonamento sob carga requer trace real |
| Dispatcher objects | Evento auto-reset após wait bem-sucedido, `xevent.cc` | Eventos concorrentes, semáforos e mutexes exigem traces |
| Timers | Armamento, cancelamento e seleção one-shot/periódico, `xtimer.cc` | Cadência e callbacks precisam de observações de runtime |
| APC/DPC | Ordem de DPC caracterizada no Rust | Ainda não há trace equivalente do Canary |
| Syscalls | Export de frequência presente no Canary | Não há comparação de resultados de chamadas dos dois emuladores |
| Traps | Testes Rust próprios | Não há execução paralela de uma fixture no Canary |
| Loader | Testes Rust próprios | Não há fixture XEX comum executada nos dois runtimes |

O relatório JSON classifica como `matched`, `divergent`,
`rust_characterization` ou `blocked_no_canary_runtime_trace`.
Uma ausência de trace do Canary **não é aprovação**.

## Protocolo para comparação real

Os dois emuladores precisam gerar um arquivo JSON com o mesmo identificador
de fixture e as mesmas fronteiras de eventos observáveis. Esquema:

```json
{
  "schema": "xenia.kernel.trace.v1",
  "fixture": "nome-inequivoco-da-fixture-xex",
  "revision": "sha-do-emulador",
  "events": [
    {
      "domain": "syscalls",
      "event": "KeQueryPerformanceFrequency",
      "state": {
        "thread": 1,
        "status": 0,
        "return_value": 1000000000
      }
    }
  ]
}
```

Os campos do `state` devem ser normalizados pela fixture, não eliminados
para fazer o teste passar. Para relógios, registre ticks desde uma origem
virtual conhecida em vez de tempos de parede das máquinas de CI.

Execute:

```sh
python tools/compare_runtime_traces.py \
  --canary trace-canary.json \
  --rust trace-rust.json \
  --report differential-runtime.json
```

Se uma divergência for comprovadamente intencional, um arquivo de waivers
JSON pode mapear **somente seu caminho exato** à justificativa técnica,
e a comparação deve usar `--waivers waivers.json`. Waivers obsoletos falham
explicitamente.

## Experimento executável e limite da evidência (14/12/2026)

O workflow `canary-executable-probe.yml` baixa os executáveis C++
arquivados da execução 49163816972 e confirma que a árvore Git
`src` empregada na compilação coincide com a da branch
`canary_experimental`: `356f4012d89536fea9b1bcb1416dceff52b7ef4e`.
O checkout C++ é temporário; nenhum código C++ foi copiado para
`rust-rewrite`.

A fixture `synthetic-ppc-li42-nop-return-v1` é construída por
`tools/generate_synthetic_xex.py`, sem conteúdo comercial. Ela inclui a
assinatura DOS de quatro bytes que o Canary exige, o flag de título
`XEX_MODULE_TITLE`, uma seção PE32 PPC e as instruções
`li r3,42; nop; blr`. O CLI Rust executa as duas primeiras instruções
e publica um `xenia.kernel.trace.v1` com PC, GPR3, thread e loader.

A execução do processo Canary foi comprovada em Windows e Linux, mas
o simples retorno do processo (ou esgotamento de timeout) **não prova**
que a fixture chegou ao entrypoint PPC. A referência arquivada não
exporta os mesmos campos guest `PC/GPR` no seu log convencional.
É necessário instrumentar o runtime Canary, ou disponibilizar outra
captura verificada desses campos no mesmo ponto da fixture. Os probes
existentes registram exit code, log, revisão e timeout, sem inventar
resultados de execução convidada.

As seis categorias de comparação real indicadas pelo relatório continuam
bloqueadas até existirem pares de traces obtidos dos dois executáveis.
O status `success` de um *smoke-test* de inicialização não pode alterar
essa classificação.

## Novo experimento com checkpoint instrumentado

O workflow `canary-instrumented-differential.yml` compila um checkout C++
**descartável** de `canary_experimental` em Windows e Linux. Antes da
compilação, `tools/instrument_canary_guest.py` adiciona um registro de
`entry_pc`, `gpr3` e `thread` após o retorno de uma chamada de função PPC
real do Canary. Essa modificação não é commitada nem incorporada à
`rust-rewrite`.

`tools/extract_canary_guest_checkpoint.py` exige um marcador real de retorno
da função com o entrypoint da fixture; um processo que apenas inicia ou sai
sem tal marcador **falha**. Ele deriva dois traces comparáveis limitados ao
invariante `entry_pc` e `gpr3` da fixture sintética. A comparação usa
`tools/compare_runtime_traces.py`, e qualquer divergência gera erro.

**Limite explícito:** o trace Rust registra o estado após `li r3,42; nop`,
enquanto o marcador Canary é capturado depois que a função retorna por
`blr`. Esses são checkpoints temporais distintos, por isso somente o
valor GPR3 (que deve permanecer inalterado pelo `blr`) e o entrypoint
estático são comparados. O marcador Canary não representa o PC pós-retorno
nem um trace instrução a instrução. O diagnóstico só demonstra paridade
desses campos, se a fixture for efetivamente executada e os traces forem
capturados. Não conclui a cobertura de ABI, syscalls, dispatcher, timers,
APC/DPC, traps, loader ou equivalência completa de CPU.

## Validação isolada do núcleo PPC sem dependência da interface Canary

Após a prova de que o executável gráfico Canary não produz um checkpoint
em CI (timeout no Windows e falha de inicialização no Linux), o workflow
`canary-instrumented-differential.yml` passou a usar o executável
**`xenia-cpu-ppc-tests` já existente no Canary** em um checkout temporário.
Ele exercita o núcleo real de execução PPC do Canary, mas **não é o loader
de XEX do aplicativo**.

O script `tools/prepare_canary_cpu_fixture.py` extrai exatamente os
12 bytes `li r3,42; nop; blr` da imagem PE contida na mesma fixture XEX.
A identidade SHA-256 do XEX e o header opcional de entrypoint são
verificados antes de criar os arquivos temporários `.bin`, `.map` e
`.s` consumidos pelo teste existente do Canary. O endereço de entrada
do módulo PPC de teste é fixado em `0x82001000`, igual ao XEX.
O resultado GPR3 e o endereço de entrada são registrados **pela execução
real da função convidada no Canary**; um código de saída diferente de zero,
ausência de registro ou duplicidade rejeita a comparação. O Rust executa
os dois primeiros opcodes, e o Canary executa também o `blr`; GPR3
é o invariante comparado, e não um PC posterior divergente.

Para evitar reconstruções integrais, apenas o alvo
`xenia-cpu-ppc-tests` é compilado, e o diretório `build` é armazenado
no cache do Actions com chave baseada em plataforma, revisão C++
e script de instrumentação. O cache é salvo **logo após a compilação**
mesmo que a comparação posterior falhe. Em hit de cache, o passo de
compilação é dispensado.

**Limitação essencial:** a comparação assim obtida cobre o núcleo PPC
da fixture, não a aceitação do contêiner XEX, kernel, carregamento de
módulos, importação, boot, gráficos ou execução de um jogo.
O workflow gráfico `canary-executable-probe.yml` continua coletando
evidências do aplicativo completo separadamente. A Etapa 6 não deve
ser considerada integralmente concluída por um teste PPC verde.

## Critério de conclusão do objetivo 6

O objetivo **não está completo** enquanto faltarem traces de execução real
do Canary com fixtures equivalentes para ABI, syscalls, dispatcher objects,
threads, timers, APC/DPC, traps e loader. Para concluir, é necessário:

- definir fixtures comuns legalmente seguras, com estado inicial controlado;
- obter instrumentação ou execução do Canary C++ para registrar resultados;
- coletar traces Rust da mesma fixture e executá-los no comparador;
- corrigir diferenças bloqueadoras e documentar exceções intencionais;
- publicar relatórios e validar em Windows e Linux.

Nenhum resultado é rotulado como validação de boot de jogo comercial.
