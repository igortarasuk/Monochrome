Ollama HTTP API answers, captured 2026-11-15 from the local server
(`ollama` 0.34.2 at 127.0.0.1:11434), byte for byte.

- `version.json`: `GET /api/version`.
- `tags.json`: `GET /api/tags`: chat models only, two of them cloud models
  (`remote_host` set). No entry has the `embedding` capability.
- `embed-not-supported.json`: `POST /api/embed` with `qwen2.5-coder:3b`
  (HTTP 501).
- `embed-no-model.json`: `POST /api/embed` with a model that is not
  installed (HTTP 404).
- `embed-nomic.json`: `POST /api/embed` with `nomic-embed-text` (pulled
  2026-11-15 for VEC step 0), input `["search_document: retry the push
  with backoff"]`, `truncate: true`: one vector of 768 numbers.
