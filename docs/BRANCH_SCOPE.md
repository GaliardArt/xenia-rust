# Escopo da branch `integration`

## Objetivo

Manter o ambiente de integração do ecossistema Xenia Rust. Esta branch receberá, de forma controlada, as versões de desenvolvimento do Core, Dashboard, HUD e Content Manager para validar seu funcionamento conjunto antes de qualquer promoção para `master`.

## Componentes integrados

- **Core:** branch `rust-rewrite`.
- **Dashboard:** branch `dashboard`.
- **HUD:** branch `hud`.
- **Content Manager:** branch `content-manager`.

## Responsabilidades

- Integrar versões compatíveis dos quatro componentes.
- Validar contratos, versões e compatibilidade das APIs compartilhadas.
- Executar testes de integração entre Dashboard, Content Manager e Core.
- Validar o fluxo de descoberta/importação, preparação, listagem e inicialização de jogos.
- Validar a comunicação e os estados de sessão entre Core, Dashboard e HUD.
- Detectar regressões causadas por mudanças de integração.
- Consolidar resultados de builds e testes em Windows e Linux.
- Registrar problemas de integração e encaminhá-los à branch responsável.

## Regras de integração

- Não usar esta branch como local principal de desenvolvimento de funcionalidades específicas.
- Integrar por commits/PRs revisáveis, preservando o histórico de cada componente.
- Não fazer alterações diretamente na branch `rust-rewrite` como parte de uma integração sem que o trabalho pertença ao Core e seja desenvolvido no fluxo próprio dele.
- Não promover automaticamente alterações para `master`.
- Manter explícitas as versões/commits dos componentes que foram validados em conjunto.
- Não considerar um componente integrado apenas porque compila isoladamente: os fluxos entre componentes também precisam ser testados.

## Requisitos de qualidade

- Executar validações automatizadas no GitHub Actions para Windows e Linux.
- Cobrir contratos e fluxos ponta a ponta com testes automatizados sempre que possível.
- Manter logs e relatórios que permitam identificar qual componente causou uma regressão.
- Não mascarar funcionalidades ausentes com resultados simulados nos testes de integração reais.

## Relação com `master`

A branch `integration` é a área de validação pré-estável. Somente versões integradas e aprovadas deverão ser propostas para `master`, mediante revisão explícita.

## Estado inicial

Esta branch estabelece as regras e os critérios de integração. Ela não implica que os quatro componentes já estejam implementados ou integrados.
