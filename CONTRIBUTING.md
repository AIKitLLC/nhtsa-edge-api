# Contributing

Thanks for helping. Issues labelled
[`good first issue`](https://github.com/AIKitLLC/nhtsa-edge-api/labels/good%20first%20issue)
are small and self-contained; bigger work is labelled `help wanted`.

## Set up

Requirements: Node.js 22, [pnpm](https://pnpm.io), and [Bun](https://bun.sh) for the data scripts.

```sh
pnpm install
pnpm typecheck
pnpm test        # Vitest against the real bundled vPIC data
pnpm dev         # builds the data assets, then runs wrangler dev locally
```

`pnpm parity -- --size=200` compares the decoder with the live vPIC API (needs internet).

## Pull requests

1. Open or pick an issue first for anything larger than a typo, so we can agree on the approach.
2. Keep a pull request to one change. Add or update tests for behavior changes.
3. `pnpm typecheck && pnpm test` must pass; CI runs the same checks on every pull request.
4. Explain **why** in the description, not only what changed.
5. Do not commit secrets, API keys, or personal data. Files under `data/vpic/` are generated
   by the weekly data workflow; do not edit them by hand.

Deploys happen only from `main` through GitHub Actions, never from a local machine.
A maintainer reviews and merges.

## Code of conduct

This project follows the [Contributor Covenant](CODE_OF_CONDUCT.md).

## License

By contributing you agree that your contribution is licensed under the [MIT License](LICENSE).
