# 0008 — Every outgoing message is built in one place, from Markdown, optionally in a letterhead

- Status: accepted, amended by [0013](0013-letterheads-are-template-series.md) (letterheads are template series of `tpl`)
- Date: 2026-12-05

## Context

Drafts, replies, deposits, letters of other modules and mailings all produce messages. Built in
several places, they would differ in headers, encodings and HTML, and every fix would have to be
made several times. People and agents write text, not MIME.

## Decision

1. Every message the module writes (`send`, `depositPreview`, `compose`, `reply`, the items of
   `sendRendered`) is built by one builder, the `compose` feature of the kernel's text library.
2. The text is Markdown; it becomes a text part and an HTML part. The items of `sendRendered`
   arrive as finished text and HTML parts and are assembled by the same builder.
3. A letterhead (`mail:Letterhead`) frames the text; its images, stylesheets and fonts are
   embedded from its own files. Remote references and SVG images are refused.
4. The module adds `Message-ID`, `Date` and cleaned addresses; Bcc never goes into a sent message.

## Alternatives considered

- **Each operation builds its own message:** divergent output, repeated fixes.
- **Templates with placeholders in the module:** rendering belongs to the modules that own the
  data; mailings come rendered (`sendRendered`).

## Consequences

Messages look the same whichever path made them. Whoever edits a letterhead controls what every
mail framed by it shows. Without a letterhead, images must be absolute web links.
