# Escopo da branch `content-manager`

## Objetivo

Desenvolver o **Xenia Content Manager**, uma entidade/aplicação independente responsável por catalogar, importar, baixar quando houver autorização, verificar, instalar e organizar os conteúdos de jogos utilizados pelo Xenia Rust.

O Content Manager não será uma seção obrigatoriamente acoplada ao Dashboard e deverá poder operar de forma independente.

## Responsabilidades

- Manter catálogo local de jogos e metadados.
- Permitir importar arquivos e instalações que o usuário já possui.
- Oferecer suporte progressivo aos formatos e estruturas aceitos pelo Core, incluindo ISO e GOD, conforme especificações verificadas.
- Organizar os arquivos em uma estrutura previsível de armazenamento.
- Identificar conteúdo, validar estrutura e verificar integridade quando houver hashes ou metadados confiáveis.
- Gerenciar filas, progresso, pausa, retomada, cancelamento e histórico de operações.
- Manter adaptadores/provedores desacoplados para catálogos e fontes externas.
- Automatizar a preparação dos arquivos para que o Core possa localizá-los e executá-los.
- Fornecer ao Dashboard informações de biblioteca, instalação e progresso por meio de uma API/contrato público.

## Fontes e direitos de conteúdo

A integração com fontes externas deverá respeitar permissões, termos de uso, direitos autorais e legislação aplicável. O Content Manager poderá catalogar fontes e automatizar downloads de conteúdo autorizado ou disponibilizado legalmente; não deverá hospedar, redistribuir ou facilitar a obtenção não autorizada de jogos protegidos.

## Limites

- Não implementar a interface principal do Dashboard: isso pertence à branch `dashboard`.
- Não implementar o overlay durante os jogos: isso pertence à branch `hud`.
- Não executar nem emular o conteúdo: isso pertence ao Core na branch `rust-rewrite`.
- Não presumir suporte a formatos que o Core ainda não consiga montar ou ler. A compatibilidade deverá ser negociada por contrato e documentada.

## Desenvolvimento inicial

O Content Manager poderá começar com catálogo local, importação de arquivos, dados de teste e adaptadores simulados. A integração real com o Core será feita quando os contratos de filesystem, formatos e inicialização estiverem disponíveis.

## Requisitos de qualidade

- Manter suporte a Windows e Linux.
- Ter testes e builds próprios no GitHub Actions para as duas plataformas.
- Proteger operações de arquivo contra corrupção, interrupção e duplicação.
- Não sobrescrever ou apagar conteúdo do usuário sem uma operação explícita e verificável.
- Separar metadados do catálogo dos arquivos originais dos jogos.

## Integração

Dashboard e Core deverão consumir as capacidades do Content Manager por contratos/API versionados, sem depender de sua implementação interna. A validação conjunta será feita na branch `integration`.

## Estado inicial

Esta branch estabelece o escopo do Content Manager. A implementação funcional será desenvolvida posteriormente, em paralelo ao Core e às demais entidades.
