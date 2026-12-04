# Security policy

## Supported versions

Only the code on `main`, as deployed to https://data.ai-kit.net, is supported.

## Reporting a vulnerability

Please **do not open a public issue** for a security problem.

Report it privately through GitHub:
[Security → Report a vulnerability](https://github.com/AIKitLLC/nhtsa-edge-api/security/advisories/new).
This opens a private security advisory that only the maintainers can see.

Please include:

- the endpoint or file affected,
- steps or a request that reproduces the problem,
- what an attacker could do with it.

We aim to acknowledge a report within 3 business days and to agree on a fix and
disclosure date with you. We credit reporters in the advisory unless you prefer not.

## Scope

In scope: this repository's code and workflows, and the Worker at data.ai-kit.net.
Out of scope: NHTSA, EPA, RDW and Have I Been Pwned services that some endpoints proxy,
denial of service by volume (the API is rate limited), and reports from automated
scanners without a working proof.
