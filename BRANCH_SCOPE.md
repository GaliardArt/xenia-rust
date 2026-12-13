# Escopo da branch `dashboard`

## Objetivo

Desenvolver o **Xenia Dashboard**, a interface principal do ecossistema Xenia Rust. O objetivo visual é recriar, com alta fidelidade de layout e comportamento, o dashboard do **Xbox 360 da geração 2011–2012** (a interface Metro apresentada na quarta faixa da imagem de referência fornecida pelo usuário). Este projeto não tem como alvo o NXE de 2008, o dashboard Blades ou a interface do Xbox One.

A aplicação será independente do emulador e do Content Manager, implementada em Rust e preparada para Windows e Linux. A tecnologia de interface escolhida é **Slint**, com a apresentação declarada em `.slint` e a lógica da aplicação em Rust. A arquitetura e as validações técnicas estão registradas em `docs/TECHNICAL_EVALUATION.md`.

O plano de evolução completo está definido em `docs/DASHBOARD_ROADMAP.md`, dividido em sete etapas com entregáveis e critérios de conclusão.

## Direção visual e experiência

- Usar como referência principal o dashboard Xbox 360 2011–2012: composição escura/panorâmica, navegação superior por seções, blocos/tiles de conteúdo e painéis contextuais.
- Reproduzir a hierarquia visual, proporções, espaçamentos, tipografia, paleta, estados de foco/seleção, transições e animações características dessa geração.
- Priorizar navegação por controle, com foco visual claro e movimentação previsível entre seções e tiles.
- Oferecer suporte complementar a teclado e mouse sem comprometer a experiência de controle.
- Considerar áreas equivalentes às seções de jogos, social, mídia, aplicativos e configurações, respeitando os recursos realmente disponíveis no Xenia.
- Tratar o Xbox Guide como elemento de experiência apenas se fizer parte do escopo funcional posteriormente definido; não confundi-lo com o HUD, que permanece em branch separada.
- Utilizar assets próprios, licenciados ou substitutos criados para o projeto. Não copiar código proprietário nem redistribuir assets protegidos da Microsoft/Xbox sem autorização.

## Responsabilidades

- Apresentar e permitir navegar pela biblioteca de jogos.
- Exibir capas, títulos, metadados, histórico e estado de cada jogo.
- Fornecer navegação principal e painéis de conteúdo inspirados no dashboard Xbox 360 2011–2012.
- Oferecer perfis e preferências da aplicação.
- Disponibilizar configurações gerais e atalhos para recursos do ecossistema.
- Solicitar ao Core a inicialização e o encerramento de jogos por meio de uma API pública.
- Solicitar ao Content Manager operações de catálogo, instalação e gerenciamento, sem implementar essas operações internamente.
- Preparar a integração futura com o HUD, mantendo-o como aplicação/componente separado.

## Limites

- Não implementar CPU, kernel, GPU, áudio, controles ou filesystem do Xbox 360: essas responsabilidades pertencem à branch `rust-rewrite`.
- Não incorporar o mecanismo de downloads, instalação ou gerenciamento de fontes: isso pertence à branch `content-manager`.
- Não incorporar a sobreposição apresentada durante a execução dos jogos: isso pertence à branch `hud`.
- Não depender diretamente de módulos internos do Core ou do Content Manager.
- Não implementar ou anunciar funcionalidades do Xbox Live, serviços online ou recursos de console que não tenham backend/contrato correspondente; estados indisponíveis ou simulados devem ser identificados claramente.

## Desenvolvimento inicial

O Dashboard pode avançar antes da API real usando interfaces e dados simulados (Mock API). Os contratos usados pelos mocks devem ser documentados e preparados para substituição por adaptadores reais, sem acoplar a interface à implementação interna do emulador.

## Requisitos de qualidade

- Manter suporte a Windows e Linux.
- Ter testes e builds próprios no GitHub Actions para as duas plataformas.
- Manter a interface utilizável sem o Core em execução, deixando explícitos os estados indisponíveis ou simulados.
- Não presumir que funcionalidades ainda não implementadas pelo Core já existem.
- Manter a implementação da interface em Rust com Slint; qualquer dependência externa para janela, renderização ou entrada deve ser justificada e documentada.

## Integração

A comunicação com o Core e com o Content Manager deverá ocorrer por contratos/API versionados e documentados. A integração conjunta será validada na branch `integration`.

## Estado inicial

Esta branch estabelece o escopo do Dashboard, sua direção visual baseada no Xbox 360 2011–2012, a escolha de Slint e o roadmap de sete etapas. A implementação funcional será desenvolvida nesta branch, isoladamente das demais.
