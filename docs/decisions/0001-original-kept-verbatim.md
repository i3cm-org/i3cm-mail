# 0001 — The original message is kept verbatim; header data and texts are derived from it

- Status: accepted
- Date: 2026-11-28

## Context

Mail is evidence: a business must be able to show what it received and what it sent, byte for
byte. Parsers improve, character sets are guessed wrongly, HTML is cleaned differently over the
years. Anything derived from a message may need to be made again; the message itself cannot be
fetched again once the server has deleted it.

## Decision

1. The content of a `mail:Mail` is the original message (`message/rfc822`) exactly as the importer
   handed it over, or exactly as `send` built and queued it.
2. Header data are attributes derived from it, decoded and on one line each; the bodies are kept
   verbatim as the texts `txt` and `html`; `md` and `mdplain` are derived for reading and search.
3. Attachments and nested mails are stored as objects of their own, but the original still
   contains them; nothing derived replaces it.
4. Mails over 16 MiB are stored whole from the upload and cut by a drone
   ([decision 0012](0012-large-mails-are-cut-by-a-drone.md)); nothing replaces the original.

## Alternatives considered

- **Store only parsed parts:** smaller, but the message could never be reproduced or re-parsed.
- **Store the original outside the object store:** two places to keep consistent and to secure.

## Consequences

Every derived value can be rebuilt from the original. The archive PDF and the duplicate key are
made from it. Storage holds each attachment twice (in the original and as its own file); the
kernel stores contents once by hash, which limits the cost for repeated files.
