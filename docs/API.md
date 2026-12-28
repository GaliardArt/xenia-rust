# API do Content Manager, versão 1

Há duas formas de usar, com as mesmas operações:

- **Em Rust:** depender da crate `xenia-content` e chamar `api::handle(&manager, Request::…)`, ou os métodos de `ContentManager`.
- **De outro processo:** executar `xenia-content serve` e trocar mensagens JSON, uma por linha, pela entrada e saída padrão. O processo termina quando a entrada é fechada.

Só um processo por vez pode abrir a biblioteca; os outros recebem `library_locked`.

## Mensagens

```json
{"version": 1, "id": 7, "method": "get_game", "params": {"id": "9f2c…"}}
{"version": 1, "id": 7, "result": {…}}
{"version": 1, "id": 7, "error": {"code": "not_found", "message": "…"}}
```

`id` é devolvido como veio. `params` pode faltar nos métodos sem parâmetros. O número da versão só muda se um cliente existente deixar de funcionar; campos novos podem aparecer e devem ser ignorados por quem não os conhece.

## Métodos

| Método | Parâmetros | Resultado |
|---|---|---|
| `info` | | versões e pasta da biblioteca |
| `list_games` | | lista de jogos, por título |
| `get_game` | `id` | jogo |
| `rename_game` | `id`, `title` | jogo |
| `remove_game` | `id`, `delete_files` | `null` |
| `prepare_launch` | `id` | como o Core abre o jogo |
| `record_played` | `id` | jogo |
| `scan` | `path` | `games` e `problems`; não importa nada |
| `import` | `path`; opcionais `mode`, `title`, `title_id`, `sha256` | operação |
| `import_manifest` | `path` | `jobs` e `problems` |
| `verify_game` | `id` | operação |
| `list_jobs` | | operações, inclusive o histórico |
| `get_job`, `pause_job`, `resume_job`, `cancel_job` | `id` | operação |
| `clear_history` | | `null` |

`remove_game` só apaga com `delete_files: true`, e apenas a cópia feita pela biblioteca. Para um jogo referenciado, `delete_files` tem de ser `false`: o arquivo do usuário nunca é apagado.

### Jogo

`id`, `title`, `title_id`, `media_id`, `disc_number`, `disc_count`, `format` (`iso`, `stfs`, `god`, `xex`), `kind` (`game`, `demo`, `dlc`, `title_update`, `save_game`, `other`), `storage`, `size`, `sha256`, `added_at`, `verification`, `last_played_at`, `play_count`, `path`, `available`, `core_support` (`supported`, `unsupported_format`, `not_a_title`) e `icon` (caminho de um PNG, ou `null`; só pacotes trazem ícone).

Horários são segundos Unix. Discos do mesmo jogo têm o mesmo `title_id` e `disc_number` diferente.

### Operação

`id`, `operation`, `status` (`queued`, `running`, `paused`, `completed`, `failed`, `cancelled`), `done_bytes`, `total_bytes`, `created_at`, `finished_at`, `game_id` e `error`. Não há avisos: o cliente acompanha o progresso repetindo `get_job`. Pausar ou cancelar uma operação em andamento leva um instante, e a resposta ainda pode trazer `running`.

### Iniciar um jogo

`prepare_launch` confere se o arquivo está lá, inteiro e em formato que o Core lê. Não inicia nada:

```json
{
  "game_id": "9f2c…", "title": "Jogo", "title_id": "58411234", "format": "iso",
  "path": "/home/eu/jogos/jogo.iso",
  "arguments": ["run", "/home/eu/jogos/jogo.iso"]
}
```

`arguments` são os argumentos do executável `xenia-rust`. Quando o Dashboard for ligado, o Play será: `prepare_launch`, executar o Core, `record_played`.

## Códigos de erro

`io`, `unknown_format`, `malformed`, `integrity`, `not_found`, `duplicate`, `conflict`, `disk_space`, `library_locked`, `not_launchable`, `invalid_request`, `unsupported_version`. Os códigos são estáveis; as mensagens não.
