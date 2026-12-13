# Escopo da branch `hud`

## Objetivo

Desenvolver o **Xenia HUD**, uma interface independente de sobreposição (*in-game overlay*) acessível durante a execução de um jogo. O HUD será separado do Dashboard e não deverá ser tratado como uma tela ou seção interna obrigatória dele.

## Responsabilidades

- Apresentar um menu rápido durante a execução dos jogos.
- Exibir informações de desempenho e estado do emulador quando disponíveis.
- Disponibilizar controles rápidos de áudio e outras opções de sessão.
- Permitir ações como retornar ao Dashboard, solicitar pausa quando suportada e encerrar a sessão.
- Apresentar configurações rápidas sem substituir as configurações completas do Dashboard.
- Comunicar-se com o Core por uma API pública, recebendo apenas os dados e comandos previstos no contrato.

## Limites

- Não implementar o Dashboard, sua biblioteca, loja ou navegação principal: isso pertence à branch `dashboard`.
- Não implementar downloads, catálogo ou instalação de jogos: isso pertence à branch `content-manager`.
- Não implementar mecanismos internos de emulação ou acessar diretamente estruturas privadas do Core: isso pertence à branch `rust-rewrite`.
- Não presumir que pausa, telemetria ou qualquer comando já esteja disponível no Core; cada capacidade deverá ser negociada e documentada na API.

## Desenvolvimento inicial

O HUD poderá ser desenvolvido com um backend/adaptador simulado (Mock API), permitindo construir e testar a interface antes de existir integração real. Os estados simulados deverão ser identificáveis e não poderão ser apresentados como telemetria real.

## Requisitos de qualidade

- Manter suporte a Windows e Linux.
- Ter testes e builds próprios no GitHub Actions para as duas plataformas.
- Ser independente do ciclo de vida visual do Dashboard, embora possa solicitar sua abertura ou retorno por meio de uma interface de integração definida.
- Evitar interferir na execução do jogo e manter baixo impacto de desempenho quando integrado.

## Integração

A comunicação com o Core deverá usar contratos/API versionados. A coordenação com Dashboard e Core será validada na branch `integration`.

## Estado inicial

Esta branch estabelece o escopo do HUD. A implementação funcional será desenvolvida posteriormente, em paralelo ao Core e às demais entidades.
