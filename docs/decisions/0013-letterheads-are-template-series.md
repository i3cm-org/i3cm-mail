# 0013 — Letterheads are template series of `tpl`, marked by a part type of the module

- Status: accepted
- Date: 2026-12-25

## Context

Letterheads were types of this module (`mail:Letterhead` with `mail:LetterheadFile`). Letters
made by the template module `tpl` need the same frames, and `tpl` already keeps series of
numbered, frozen editions with assets, authors, publication and retirement. Keeping a second kind
of letterhead in mail would mean two places to design the same paper. `tpl` 0.5 has no kind for
letterheads (`kind` is `letter`, `invoice`, `dunning`, `minutes`, `report` or `other`), and its
`purpose` is unique per room, so neither can tell several letterheads apart from other series.

The kernel drops nothing at an update: a type a new version no longer declares stays in the
database but is gone for the API, so its objects could no longer be read to bring them over.

## Decision

1. A letterhead is a series `tpl:Template` with `kind` `other`, marked by the part type
   `mail:LetterheadSeries` (`@requires(tpl:Template)`). The mark has no required attribute, so an
   author attaches it as it is; its only attribute, `convertedFrom`, is written by the module.
2. A published edition holds the HTML frame as its content; its asset `letterhead.txt` is the text
   frame, its other assets are the files the frame names. The frame rules are unchanged
   (`{{ content }}`, no other values, no remote references, no SVG). The edition's technique is
   what `tpl` requires of every edition; no drone renders a letterhead.
3. A draft points to the series (`letterheadSeries`); the hook `checkLetterheadSeries` asks for
   the mark, an edition in force, a series that is not retired and a writer who reads it, since
   the hooks of `tpl` do not look at part types of other modules. `send` builds in the edition in
   force and records it in `letterheadEdition`; a mail built again keeps that edition while it
   points to the series.
4. `prepareStock` makes a series with a published edition 1 of every letterhead of an earlier
   version, through `tpl:publish` (only the carrier of `tpl` freezes editions), and moves the
   drafts. The old types stay declared, kept for the stock, and are dropped by a later version.

## Alternatives considered

- **A new reference at the old name `letterhead`:** the kernel keeps a reference's storage by its
  name; pointing the same name to another type would mix links of both. The new end is
  `letterheadSeries`, the old one stays for the stock.
- **Wait for a kind `letterhead` in `tpl`:** it may come; the mark works without it, and a later
  version can use both.
- **Edition frozen by the module itself:** `tpl` refuses every freeze but its carrier's
  (`tpl.publish_only`), so the upgrade calls `tpl:publish`.
- **Drop the old types in this version:** their objects would be gone for the API before they
  are brought over.

## Consequences

- One place to design letterheads for letters and mails; authors work with the rights and
  operations of `tpl`, and a published edition never changes under a sent mail.
- mail requires `tpl` (and through it `tasks`) and reads its series, editions and assets in the
  room `tpl` for drafters, senders and mailbox users.
- A letterhead series could be asked for as a document through `tpl:request`; its technique would
  then fail at the drone. The mark tells mail's series apart; `tpl` does not know it.
- Whether a published frame can be used is checked when a mail is built, not at publication.
