# Xenia Rust

Reimplementação experimental em Rust do emulador Xenia Canary para Xbox 360.

**Status:** em desenvolvimento. O projeto ainda não executa jogos comerciais de forma reproduzível.

## Escopo desta branch

A branch `rust-rewrite` contém exclusivamente o workspace Rust, documentação técnica da reimplementação e fluxos de CI de Rust. A implementação original em C++ permanece preservada na branch `canary_experimental`, que serve como referência arquitetural e comportamental.

## Estrutura

- `rust/xenia-core` — CPU PowerPC, memória, loader XEX, kernel e interfaces do runtime.
- `rust/xenia-cli` — interface de linha de comando.
- `docs/TRACKER.md` — **fonte de marcos M0–M8 e rastreabilidade P01–P36**.
- `docs/CPU.md` — lacunas e validações da CPU Xenon.
- `docs/GPU.md` — implementação e bloqueios da GPU Xenos.
- `docs/KERNEL.md` — kernel, runtime, memória, loader XEX, VFS, APU/HID e XAM.
- `docs/README.md` — índice da documentação ativa.
- `docs/CONTRATO_EXECUCAO.md` — contrato Linux-only, objetivos fechados e fail-closed.
- `docs/CHANGELOG.md` — registro por marco; histórico antigo em `docs/archive/`.
- Referências técnicas antigas permanecem recuperáveis no histórico Git (commit `9dcbf4368cca`).
- `.github/workflows/` — CI rápido Linux e integrações/diferenciais manuais ou programados no Linux.

## Compilar e testar

Requer Rust stable (edição 2024, versão mínima 1.85).

```sh
cargo fmt --all -- --check
cargo check --workspace --all-targets
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release --workspace
```

A plataforma ativa é Linux exclusivamente. Windows está fora do escopo atual.

## Referência e licenciamento

O desenvolvimento se baseia no comportamento documentado dos projetos [Xenia](https://github.com/xenia-project/xenia) e [Xenia Canary](https://github.com/xenia-canary/xenia-canary). O código C++ não faz parte desta branch. Preservamos atribuição e avisos de licença pertinentes.

Licença do workspace: BSD-3-Clause (ver `LICENSE`).
