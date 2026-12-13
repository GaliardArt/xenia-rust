# Escopo da branch `dashboard`

## Objetivo

Desenvolver o **Xenia Dashboard**, a interface principal do ecossistema Xenia Rust. Ele será uma aplicação independente do emulador e do Content Manager, com experiência inspirada nas funcionalidades e na navegação de um console Xbox 360, sem tentar reproduzir integralmente sua interface proprietária.

## Responsabilidades

- Apresentar a biblioteca de jogos e permitir navegar por ela.
- Exibir capas, títulos, metadados, histórico e estado de cada jogo.
- Oferecer navegação principal, perfis e preferências da aplicação.
- Disponibilizar configurações gerais e atalhos para recursos do ecossistema.
- Solicitar ao Core a inicialização e o encerramento de jogos por meio de uma API pública.
- Solicitar ao Content Manager operações de catálogo, instalação e gerenciamento, sem implementar essas operações internamente.
- Preparar a integração futura com o HUD, mantendo-o como aplicação/componente separado.

## Limites

- Não implementar CPU, kernel, GPU, áudio, controles ou filesystem do Xbox 360: essas responsabilidades pertencem à branch `rust-rewrite`.
- Não incorporar o mecanismo de downloads, instalação ou gerenciamento de fontes: isso pertence à branch `content-manager`.
- Não incorporar a sobreposição apresentada durante a execução dos jogos: isso pertence à branch `hud`.
- Não depender diretamente de módulos internos do Core ou do Content Manager.

## Desenvolvimento inicial

O Dashboard pode avançar antes da API real usando interfaces e dados simulados (Mock API). Os contratos usados pelos mocks devem ser documentados e preparados para substituição por adaptadores reais, sem acoplar a interface à implementação interna do emulador.

## Requisitos de qualidade

- Manter suporte a Windows e Linux.
- Ter testes e builds próprios no GitHub Actions para as duas plataformas.
- Manter a interface utilizável sem o Core em execução, deixando explícitos os estados indisponíveis ou simulados.
- Não presumir que funcionalidades ainda não implementadas pelo Core já existem.

## Integração

A comunicação com o Core e com o Content Manager deverá ocorrer por contratos/API versionados e documentados. A integração conjunta será validada na branch `integration`.

## Estado inicial

Esta branch estabelece o escopo do Dashboard. A implementação funcional será desenvolvida posteriormente, em paralelo ao Core e às demais entidades.
