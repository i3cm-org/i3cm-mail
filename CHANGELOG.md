# Changelog

## 0.14.1

- Views: the mail node no longer shows `cutStatus` and `cutRound`. They are attributes of the part
  type `mail:CutRecord`, which a path at `mail:Mail` cannot name; the kernel's model refuses such
  an aspect when the catalog is loaded (`aspect.unknown_name`), so 0.14.0 does not load. The
  filter `waitingForCut` shows the state of a cut.
