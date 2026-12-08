# 0011 — Links to a frozen mail lie at the other object

- Status: accepted (module 0.13): points 1 to 4 are built; the views of point 5 are partly
  planned.
- Date: 2026-12-08

## Context

A frozen mail (see [0010](0010-freeze-mails-with-kernel-0-12.md)) keeps every reference it holds
itself, with its attachments and nested mails: `mailbox`, `carrier`, `duplicateOf`, `concerns`
(of `dms:Document`), `letterhead`. The kernel refuses to link or unlink them (`object.frozen`) and
refuses to delete an object a frozen mail points to. A link whose reference is held by the other
object stays free and does not change the frozen mail. Other modules want to relate their objects
to mails long after the mails froze: a task about a mail, a project, a binder. The kernel has no
exception per reference.

## Decision

1. The module never writes `concerns` and offers no operation for it. At a frozen mail `concerns`
   can no longer be set or ended; what was set before the mail froze stays.
2. A module that relates its objects to a mail holds the reference on its own side (an attribute
   of its type that points to the mail). Such a link stays free at a frozen mail and gives the mail
   no new version.
3. The module's own references made after a mail froze lie at the new object as well: an archive
   PDF and an archive task point to their mail (`source`), a further origin too (`mail:Source`).
   `forwarded` and `campaign` stay ids. The link to a letterhead ends before the mail freezes:
   with the drone's report `sent`, and in `freezeStock` for mails sent by earlier versions.
4. The module's guards refuse links and deletes only at mails that are queued, cancelled while
   still in the send window, or wait for TNEF (`mail.module_only`). At a frozen mail they let everything pass, so that the caller gets the
   kernel's `object.frozen`.
5. Views show `waitsFor` at the mail. A file dropped into the folder `attachments` creates an
   attachment only at a mail that is not frozen. Showing whether a mail is frozen, and a tab of
   the objects of other types that point to a mail, are planned: the first needs the kernel to
   resolve `_frozen` in view paths, the second a general form in the user interface, since the
   module cannot know the reference ends of other modules.

## Alternatives considered

- **An exception per reference (a reference that does not freeze):** the kernel has none, and a
  mail whose classification changes is no longer the record it was.
- **An operation of `mail` that sets `concerns`:** it would write into the record, and only before
  the mail freezes, which is at once for received mail.
- **Reversing the direction of `concerns` in `dms`:** a matter of `dms`, not of this module.

## Consequences

The mailbox of a frozen mail and its room can no longer be deleted; nor the original a frozen
mail points to as `duplicateOf` (also when that original lies in `Junk`), nor objects a frozen mail
points to through `concerns`. Modules such as tasks or projects that classify mail have to carry
the reference in their own types. A binder of the `dms` the module is built against today collects
its documents through their `concerns`, so a frozen mail cannot be filed into it; a later `dms`
(0.5) holds a binder's documents in `items` at the binder, and filing a frozen mail works there
without change to this module.
