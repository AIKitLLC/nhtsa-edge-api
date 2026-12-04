# Red-team doctrine (vendored)

This directory is a review-facing copy of the AI Kit red-team doctrine
(doctrine 0.1.0-draft, verdict schema 1). No signed tag exists yet.

- Source commit: `005aa7207445cc98a2c29428a137629681d304b4` (2026-10-29)
- `DOCTRINE.md` — charter. The source file points at
  `schema/verdict.schema.json`; that path is rewritten here to
  `verdict.schema.json` because the schema is vendored in this directory.
- `SPEC.md` — full spec (byte-identical to the source commit).
- `verdict.schema.json` — verdict contract (byte-identical to the source
  commit's `schema/verdict.schema.json`).

This copy is for reviewers and agents. It does not install a blocking CI
gate and does not need secrets. Pull-request review follows the doctrine:
one verdict of `pass`, `warn`, or `block`; every claim maps to evidence;
agents never merge. The owner merges.
