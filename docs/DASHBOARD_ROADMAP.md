# Roadmap de evolução — Xenia Dashboard

Este documento define as sete etapas de desenvolvimento do Xenia Dashboard na branch `dashboard`. A sequência leva a aplicação de uma fundação executável até uma versão estável, integrada por contratos públicos e preparada para distribuição.

## Regras gerais de execução

- Todo o trabalho descrito aqui deve ocorrer exclusivamente na branch `dashboard`.
- Não alterar, fazer cherry-pick, merge ou commit em `rust-rewrite`, `hud`, `content-manager`, `integration` ou qualquer outra branch durante a execução destas etapas.
- A interface será desenvolvida em Rust com Slint; a avaliação técnica de Winit, renderização e `gilrs` está em `docs/TECHNICAL_EVALUATION.md`.
- Cada etapa deve ser concluída integralmente antes de ser considerada encerrada. Não avançar deixando entregáveis obrigatórios para trás.
- Todas as etapas devem preservar build e execução em Windows e Linux. Linux é plataforma de primeira classe, incluindo validação de Wayland e X11 quando aplicável.
- Não presumir APIs ou recursos ainda inexistentes no Core ou no Content Manager. Usar mocks explícitos e contratos versionados até haver integração real autorizada.
- Não copiar código proprietário nem redistribuir assets protegidos da Microsoft/Xbox sem autorização. Usar assets próprios, licenciados ou substitutos.
- Cada etapa deve atualizar a documentação técnica necessária e manter testes automatizados compatíveis com o estágio do projeto.

---

## Etapa 1 — Fundação técnica e aplicação executável

**Objetivo:** criar a base real do aplicativo e provar que a stack escolhida funciona nas duas plataformas.

### Entregáveis

- Estrutura Cargo do Dashboard, com organização clara entre aplicação Rust, arquivos `.slint` e recursos.
- Integração inicial com Slint e backend de janela Winit.
- Configuração explícita das features de renderização escolhidas, com caminho alternativo de software renderer quando aplicável.
- Inicialização, ciclo de vida e encerramento limpo da aplicação.
- Janela redimensionável, suporte a tela cheia e comportamento correto de DPI/escala.
- Configuração de logs e tratamento básico de erros.
- CI própria com build e testes em Windows e Linux.
- Instruções reproduzíveis de dependências e execução para os dois sistemas.

### Critérios de conclusão

- O aplicativo abre e fecha corretamente em Windows e Linux.
- O pipeline de CI compila e executa os testes nas duas plataformas.
- O backend Linux é validado em Wayland e X11 quando o ambiente de teste permitir; limitações devem ser registradas, nunca presumidas como suporte validado.
- Não há dependência do Core, HUD ou Content Manager para iniciar a aplicação.

## Etapa 2 — Sistema visual e shell Xbox 360 2011–2012

**Objetivo:** construir a identidade visual e a estrutura persistente do dashboard de referência.

### Entregáveis

- Tokens visuais centralizados: cores, tipografia, espaçamentos, dimensões, bordas, transparências e tempos de animação.
- Janela principal com composição panorâmica/escura e layout de referência 16:9, com escala adequada a diferentes resoluções e DPI.
- Barra de navegação superior e seções principais.
- Componentes reutilizáveis para tiles, faixas/carrosséis, painéis contextuais, cabeçalhos e indicadores de seleção.
- Estados visuais de foco, seleção, hover, indisponibilidade e carregamento.
- Animações e transições de navegação, seleção e abertura de painéis.
- Recursos gráficos de demonstração próprios ou licenciados.

### Critérios de conclusão

- A estrutura visual corresponde à geração Xbox 360 2011–2012, e não ao NXE 2008, Blades ou Xbox One.
- Os componentes principais são reutilizáveis e não telas monolíticas.
- Layout e tipografia continuam utilizáveis em resoluções e escalas diferentes.
- A tela principal funciona com dados de demonstração sem depender de serviços externos.

## Etapa 3 — Sistema de navegação e entrada

**Objetivo:** tornar o Dashboard navegável de forma consistente por controle, teclado e mouse.

### Entregáveis

- Camada de entrada independente da UI, com abstração de comandos semânticos.
- Integração de gamepad via `gilrs`, incluindo detecção, conexão/desconexão e identificação de dispositivos.
- Navegação direcional por D-pad e analógicos, com dead zones e repetição configuráveis.
- Ações de confirmar, voltar, detalhes e busca, com mapeamento configurável quando apropriado.
- Navegação por teclado e mouse como alternativas completas.
- Gerenciamento explícito de foco e ordem espacial entre tiles, abas e painéis.
- Prevenção de bloqueios do event loop visual durante leitura de controles ou outras tarefas.
- Tela ou painel para visualizar o controle detectado e ajustar opções básicas de entrada.

### Critérios de conclusão

- Todas as áreas navegáveis podem ser utilizadas sem mouse.
- Foco nunca desaparece nem fica preso em componentes inacessíveis durante a navegação normal.
- Hotplug, desconexão, dead zones e repetição são tratados de forma previsível.
- Teclado, mouse e gamepad não produzem estados divergentes da aplicação.
- Testes de entrada e validação manual são realizados em Windows e Linux com dispositivos disponíveis.

## Etapa 4 — Biblioteca de jogos e experiência de descoberta

**Objetivo:** entregar a principal experiência funcional do Dashboard: visualizar, organizar e selecionar jogos.

### Entregáveis

- Modelo de domínio para jogos, metadados, capas, origem, estado e histórico de execução.
- Biblioteca visual em tiles e faixas, com navegação e seleção.
- Seções para jogos recentes e biblioteca completa.
- Painel de detalhes do jogo com metadados disponíveis e ações contextuais.
- Pesquisa, filtros e ordenação básicos.
- Carregamento sob demanda de capas, placeholders e cache local de imagens.
- Repositório/mock de biblioteca com dados de demonstração identificados como simulados.
- Ação de iniciar jogo encaminhada a uma interface de aplicação/porta do Core, inicialmente com adaptador mock e estados de sucesso, falha e indisponibilidade.

### Critérios de conclusão

- A biblioteca pode ser explorada integralmente com controle.
- Pesquisa, filtros, ordenação e detalhes refletem o mesmo estado de dados.
- Capas ausentes, metadados incompletos e jogos indisponíveis têm apresentação adequada.
- A ação de iniciar jogo não simula sucesso silenciosamente: o resultado do adaptador é apresentado corretamente.
- O Dashboard permanece utilizável quando o Core não está disponível.

## Etapa 5 — Perfis, preferências e configurações

**Objetivo:** transformar a interface em uma aplicação pessoalizável, com estado persistente e experiência consistente entre sessões.

### Entregáveis

- Perfis locais do Dashboard, com seleção e identificação visual.
- Persistência local de preferências e perfil ativo.
- Configurações de interface: escala, modo de janela/tela cheia, opções visuais e comportamento de navegação.
- Configurações de entrada: dispositivo preferido, sensibilidade/dead zones e repetição de navegação.
- Preferências de áudio da interface, caso efeitos sonoros originais/licenciados sejam incluídos.
- Gestão de estados de primeira execução, ausência de perfil e recuperação de configuração inválida.
- Feedback visual consistente para alterações aplicadas, erros e reinicializações necessárias.

### Critérios de conclusão

- Preferências persistem após fechar e reabrir o aplicativo.
- Perfis locais podem ser criados, selecionados, editados e removidos sem corromper os demais dados.
- Configurações inválidas são tratadas com valores seguros e mensagens claras.
- Nenhuma funcionalidade dependente de Xbox Live é apresentada como serviço real sem backend correspondente.

## Etapa 6 — Serviços, contratos e integração por adaptadores

**Objetivo:** preparar e implementar a comunicação do Dashboard com os demais componentes do ecossistema sem acoplamento interno.

### Entregáveis

- Contratos/API versionados e documentados para operações necessárias do Core e do Content Manager.
- Adaptadores separados para biblioteca, inicialização/encerramento de jogos, estado do Core e operações delegadas de catálogo/instalação.
- Mocks substituíveis por adaptadores reais sem alterar os componentes visuais.
- Estados explícitos de serviço conectado, desconectado, ocupado, indisponível e erro.
- Operações assíncronas sem bloquear a interface, com cancelamento/timeout quando aplicável.
- Tratamento de erros, tentativas controladas e atualização coerente do estado da biblioteca.
- Testes de contrato usando implementações falsas e cenários de falha.

### Critérios de conclusão

- A UI depende apenas de interfaces próprias do Dashboard, não de módulos internos do Core ou Content Manager.
- Os mocks e adaptadores reais respeitam os mesmos contratos.
- A indisponibilidade de um serviço não impede navegar pela biblioteca local e pelas configurações.
- Nenhuma operação de instalação/download é implementada dentro do Dashboard: ela é delegada ao Content Manager.
- A integração conjunta com outras branches fica reservada à branch `integration`, mediante processo próprio e autorização; esta etapa não altera outras branches.

## Etapa 7 — Fidelidade final, estabilização e distribuição

**Objetivo:** consolidar a experiência, remover inconsistências e preparar uma versão utilizável e distribuível.

### Entregáveis

- Revisão visual sistemática contra a referência Xbox 360 2011–2012 em todas as seções implementadas.
- Polimento de animações, transições, sons licenciados/originais e estados de foco.
- Otimização de carregamento, cache, memória, uso de GPU e frame pacing.
- Testes de regressão, integração dos adaptadores, navegação e persistência.
- Matriz de validação Windows/Linux, incluindo Wayland/X11 no Linux quando aplicável.
- Empacotamento e instruções de instalação/execução para as plataformas suportadas.
- Documentação de arquitetura, configuração, limitações conhecidas e solução de problemas.
- Revisão de licenças de Slint e dependências, bem como procedência/licenciamento de assets.

### Critérios de conclusão

- Builds de release e testes passam em Windows e Linux.
- Fluxos principais funcionam: iniciar, navegar, selecionar jogo, consultar detalhes, ajustar preferências e lidar com serviços indisponíveis.
- Não há falhas críticas conhecidas em navegação, persistência, inicialização ou encerramento.
- Desempenho e uso de recursos foram medidos em hardware real e os limites conhecidos estão documentados.
- Pacotes e documentação permitem que outra pessoa compile e execute o Dashboard sem instruções informais.
- O resultado permanece independente das branches de Core, HUD e Content Manager, integrado somente por contratos públicos.

---

## Definição de conclusão do projeto Dashboard

O Dashboard será considerado completo quando as sete etapas tiverem seus critérios de conclusão atendidos, com evidências de testes/builds Windows e Linux e documentação atualizada. Uma etapa não será marcada como concluída apenas por ter arquivos criados ou uma tela demonstrativa: seus fluxos e critérios precisam estar validados.

## Registro de execução — Etapa 1

- Criados `Cargo.toml`, `build.rs`, `src/main.rs` e `ui/main.slint`.
- Criada CI própria para Windows e Linux com formatação, Clippy, testes e build de release.
- Adicionadas instruções de dependências e execução para Fedora e Ubuntu/Debian.
- A validação de runtime em Windows, X11 e Wayland permanece pendente até execução dos artefatos em ambientes gráficos reais; build verde, isoladamente, não comprova abertura/encerramento da janela.

## Estado atual

- Etapa 1: em andamento — esqueleto Cargo/Slint e CI Windows/Linux adicionados; aguardando validação automatizada e runtime.
- Etapa 2: em andamento — shell visual Slint, navegação por seções, tiles reutilizáveis, tokens visuais e estados de seleção implementados; validação de compilação e revisão visual pendentes.
- Etapa 3: em andamento — camada semântica de entrada, mapeamento inicial de gamepad via `gilrs`, polling por timer e navegação por teclado implementados; hotplug/status básico e testes de mapeamento adicionados. Validação CI Windows/Linux e testes manuais com controles físicos pendentes.
- Etapa 4: não iniciada.
- Etapa 5: não iniciada.
- Etapa 6: não iniciada.
- Etapa 7: não iniciada.


## Registro de execução — Etapa 2

- Substituída a tela técnica inicial por um shell panorâmico inspirado no Xbox 360 2011–2012.
- Criados componentes reutilizáveis `DashboardTab` e `DashboardTile`.
- Criado arquivo de tokens visuais `ui/theme.slint` e conectado à janela principal.
- Adicionadas seis seções de navegação, mosaico principal, perfil local demonstrativo e legenda de comandos.
- Implementada seleção visual de seção e tile por clique; a navegação por controle permanece para a Etapa 3.
- Dados e estados apresentados são demonstrativos; não representam integração real com Xbox Live, Core ou Content Manager.
- A compilação Slint e a validação visual em Windows/Linux ainda precisam ser confirmadas pela CI e execução gráfica.


## Registro de execução — Etapa 3 (em andamento)

- Criado módulo `src/input.rs` para traduzir eventos físicos em comandos semânticos independentes de dispositivo.
- Adicionado `gilrs` para eventos de gamepad, com mapeamento inicial de D-pad, analógico esquerdo, A/B/X/Y (mapeamento padrão South/East/West/North) para navegar, confirmar, voltar, detalhes e busca.
- O polling ocorre por `slint::Timer` repetido no event loop da UI; não foi criada thread de polling bloqueante.
- Adicionada navegação por teclado via eventos de tecla do Winit/Slint e indicador de estado de entrada na interface.
- A navegação atual cobre seções e tiles de demonstração; ações de confirmar/detalhes/busca são registradas em log e ainda não abrem fluxos funcionais de biblioteca.
- Repetição configurável, dead zones configuráveis, painel de configuração do controle e validação física de hotplug em Windows/Linux ainda estão pendentes.
