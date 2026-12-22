# Lumora
Open source lighting control for theatre and concerts. GPL-3.0-only.

## First milestone
Patch 24 Robe Forte LTX units using a verified fixture mode, select them and inspect output in Depence on an isolated network. This repository starts with an offline reference test. It contains no production lighting engine or fixture profile yet.

## Design
Separate deterministic playback from client windows. Model fixture identities independently from addresses. Route each calculated frame to an explicit interface and destination. Keep each user's preview isolated from physical output. Reserve public extension points for plugins and multiple AI providers. All core operations must work offline without AI.

## Development
Run bash test.sh with Python 3.9+. Read AGENTS.md before claiming an issue. The reference vector is synthetic. Confirm the manufacturer mode before mapping real fixtures.
