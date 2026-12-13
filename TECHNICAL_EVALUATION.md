# Avaliação técnica — Xenia Dashboard

## Decisão

- UI: **Slint**, com a interface declarada em arquivos `.slint` e a lógica da aplicação em Rust.
- Prioridade: equilíbrio entre fidelidade visual ao Xbox 360 2011–2012, desempenho e manutenção.
- Backend de janela: **Winit**.
- Renderização a avaliar como caminho principal: **FemtoVG + WGPU**.
- Renderização alternativa: **software renderer** do Slint, para compatibilidade e diagnóstico em ambientes sem aceleração funcional.
- Gamepad: **gilrs**, isolado atrás de uma camada própria de entrada do Dashboard.

Esta decisão é específica da branch `dashboard`. Não autoriza alterações ou dependências nas branches `rust-rewrite`, `hud`, `content-manager`, `integration` ou qualquer outra.

## Compatibilidade de plataforma

O backend Winit do Slint documenta suporte a Windows e Linux, incluindo Wayland e X11. No Linux, a configuração de build deve habilitar explicitamente os backends de janela necessários para os ambientes que serão suportados. A CI deve compilar e testar ao menos Windows e Linux; no Linux, validar Wayland e X11 quando a infraestrutura de CI permitir.

O renderer FemtoVG com WGPU utiliza APIs gráficas multiplataforma: Direct3D no Windows e Vulkan no Linux são os caminhos de referência. O renderer de software do Slint será mantido como opção de compatibilidade. A seleção e o fallback efetivos devem ser testados no executável final, e não presumidos apenas pela compilação.

## Arquitetura proposta

Separar a aplicação em camadas com fronteiras explícitas:

1. **Presentation (`.slint`)** — composição visual, layout, tipografia, cores, estados visuais, animações e componentes reutilizáveis.
2. **Application (Rust)** — estado de navegação, seleção, foco, comandos do usuário, preferências e coordenação dos casos de uso.
3. **Input (Rust)** — abstração de teclado, mouse e gamepad; conversão de eventos físicos em comandos sem acoplar a UI ao dispositivo.
4. **Domain (Rust)** — modelos de jogos, perfis, biblioteca, configurações e estados da aplicação.
5. **Ports/adapters (Rust)** — interfaces para Core e Content Manager, inicialmente implementadas por mocks; integração real somente por contratos públicos e versionados.

A UI não deve acessar diretamente módulos internos do Core ou do Content Manager. Nenhuma implementação do emulador será copiada para esta branch.

## Gamepad e navegação

Usar `gilrs` para enumerar controles, receber eventos, detectar conexão/desconexão e normalizar botões/eixos. A documentação do gilrs registra suporte a Windows e Linux, mapeamentos compatíveis com SDL e hotplug.

A camada de entrada deve traduzir os eventos para comandos semânticos, por exemplo `NavigateLeft`, `NavigateRight`, `NavigateUp`, `NavigateDown`, `Confirm`, `Back`, `Details` e `Search`. O estado de foco e a navegação espacial ficam sob controle da aplicação, não do mapeamento específico de um controle.

O polling de gamepad não deve bloquear o event loop visual. A comunicação com a UI deve ocorrer de forma segura no event loop do Slint, usando seus mecanismos de despacho para chamadas originadas de outras threads. Testar controles Xbox e dispositivos genéricos em Windows e Linux; documentar permissões `udev`/`libudev` necessárias no Linux e a configuração de backend de entrada no Windows.

## Fidelidade visual e animações

Slint permite animações declarativas de propriedades com duração, easing, atraso, repetição e direção. Isso é adequado para transições de abas, movimento do carrossel/tiles, mudanças de foco, expansão de painéis e estados de seleção.

A fidelidade visual dependerá também de decisões de design e assets, não apenas do framework. Criar tokens visuais centralizados para paleta, tipografia, espaçamento, dimensões, sombras e tempos de animação. Componentes principais devem ser reutilizáveis: barra de navegação, tile, faixa/carrossel, painel de detalhes, cabeçalho de perfil e camada de notificações.

A referência é o dashboard Xbox 360 2011–2012 indicado pelo usuário. Não usar NXE 2008, Blades ou Xbox One como alvo. Utilizar assets originais do projeto, licenciados ou criados especificamente; não redistribuir assets protegidos da Microsoft sem autorização.

## Desempenho e responsividade

- Manter operações de I/O, leitura de metadados e acesso a dados fora do event loop visual.
- Atualizar modelos da UI em lotes quando houver alterações na biblioteca, evitando atualizações individuais excessivas.
- Carregar capas e imagens sob demanda, com cache e placeholders.
- Evitar reconstruções completas da tela para alterações locais de foco/seleção.
- Definir orçamento de animação e medir frame pacing em Windows e Linux.
- Validar resoluções 16:9 comuns e escalonamento de DPI; não fixar dimensões em pixels físicos sem considerar escala.

## Build, CI e distribuição

A CI da branch deve compilar e executar testes em Windows e Linux. No Linux, instalar as dependências de desenvolvimento do backend Winit para X11/Wayland conforme os recursos ativados. Incluir ao menos `cargo fmt --check`, `cargo clippy` e `cargo test`, além de build de release para as plataformas-alvo.

Manter configuração de features do Slint explícita no `Cargo.toml`, evitando habilitar renderers/backends desnecessários. Verificar tamanho do artefato e dependências de runtime antes de decidir o renderer final.

A licença do Slint precisa ser conferida em conjunto com a licença que o repositório adotar. As opções documentadas incluem GPLv3 e licença royalty-free para aplicações desktop; a decisão de distribuição deve ser registrada antes de publicar binários.

## Riscos e validações pendentes

1. **Renderer e drivers:** medir a estabilidade do FemtoVG/WGPU nos drivers gráficos de Windows e Linux; testar software renderer como alternativa.
2. **Gamepad:** verificar latência, repetição de navegação, dead zones, hotplug e mapeamentos de diferentes controles.
3. **Threading:** garantir que eventos de gamepad e tarefas assíncronas atualizem a UI apenas pelo mecanismo seguro do Slint.
4. **Fidelidade:** construir um protótipo com navegação superior, tiles e painel de detalhes antes de implementar todas as seções.
5. **Licenciamento:** confirmar a combinação de licenças do Slint e das dependências com a licença final do Xenia Dashboard.
6. **Wayland/X11:** testar ambos no Linux; não considerar uma compilação bem-sucedida como prova de compatibilidade de runtime.

## Sequência recomendada de implementação

1. Criar o esqueleto Rust + Slint e a matriz de build Windows/Linux.
2. Criar a janela principal, layout-base 16:9, tema visual e componentes de navegação.
3. Implementar estado de foco e navegação por teclado/controle com `gilrs`.
4. Construir a primeira tela funcional com tiles, animações e dados mockados.
5. Validar renderização, desempenho, DPI e gamepad nas duas plataformas.
6. Expandir biblioteca, perfis, configurações e adaptadores mock para os contratos do Core e Content Manager.

## Fontes técnicas

- Slint Winit backend: https://docs.slint.dev/latest/docs/slint/guide/backends-and-renderers/backend_winit/
- Slint backends and renderers: https://docs.slint.dev/latest/docs/slint/guide/backends-and-renderers/backends_and_renderers/
- Slint animations: https://docs.slint.dev/latest/docs/slint/reference/language/animations/
- Slint Rust API: https://docs.slint.dev/latest/docs/rust/slint/
- gilrs: https://docs.rs/gilrs/latest/gilrs/
- Slint licensing: https://www.slint.dev/legal/royalty-free/
