# 0007 — Reports of drones and workers are checked against the caller and written as the carrier

- Status: accepted; point 1 superseded by [0010](0010-freeze-mails-with-kernel-0-12.md)
- Date: 2026-11-29

## Context

Drones and workers need a right to lock the objects they work on, which in the kernel means a
write right. That right must not let them change anything else, and two programs reporting on the
same object (after a lock expired, for example) must not both be counted.

## Decision

1. Drone and worker profiles give write rights only while the object is in their work list
   (`reportable`, `needsDeposit`, `needsArchivePdf`, `tnefOpen`).
2. A report operation first checks, in the caller's identity, that the object is readable, in the
   right state and writable by the caller; then it writes as the carrier `system`.
3. The write expects the version it checked: a second report on the same state fails with
   `version.changed` and counts nothing.
4. Hooks refuse direct writes of what only reports may change (queue states, deposits, TNEF
   state).
5. A worker's upload is assigned by the carrier only when the caller passed it in the request.
   Messages the module builds itself (`send`, `sendRendered`) are stored through uploads of the
   carrier, so the carrier's order never depends on an upload of the caller it was not handed.

## Alternatives considered

- **Reports written in the caller's identity:** the profiles would need wide write rights.
- **No version check:** retries and expired locks would double-count tries.

## Consequences

Since module 0.13 ([0010](0010-freeze-mails-with-kernel-0-12.md)) profiles carry no conditions: an
object with work lies in the program's work room as well, the program's write right names that
room, and a report is taken only for an object in the work room from a caller who may create the
marker type `mail:Report` at it.

A drone's mistakes stay within its work list. Only reports count as tries: a program that stops
without reporting leaves the object waiting, so it is taken again.
