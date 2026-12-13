# How Peloton's GraphQL gateway behaves

What spinstack relies on, each item observed on a real account. Our own
notes (CLAUDE.md, clean-room): when an item changes, add the new
observation with its date rather than rewriting the old one.

`examples/writes.rs` re-checks items 1 to 4 and restores the account.

**Re-checked through the command line, 2026-12-13:** items 1 and 2 (a
class appended, then a two-class Stack restored exactly by emptying it
and adding each class), 5 and 6, and 7a (a move, then a move back, each
reading back at the requested second under a new id). Every write left
the account as it was found.

## The Stack

1. **`addClassToStack` appends.** The class goes to the end; the classes
   already there keep their order. (2026-12-12)
2. **`modifyStack` replaces the Stack with `pelotonClassIdList`.** A
   one-class list leaves exactly that class; an empty list empties it.
   No GraphQL errors. (2026-12-12. fitcoach's notes, citing another
   project's test of 2026-09-06, said it only clears; that was wrong, or
   has changed.)
   **Correction, same day, second run:** a list of **two or more** classes
   is silently ignored: no GraphQL errors, and the Stack is left as it was
   (a three-class list and then a two-class list both left a one-class
   Stack unchanged). Only lists of zero or one class take effect.
   `set_stack` therefore empties the Stack and adds each class; a brief
   switch to one multi-class `modifyStack` is what this run caught.
3. **`pelotonClassId` is a class token**, base64 of
   `{"home_peloton_id": null, "ride_id": "<id>", "studio_peloton_id": null, "type": "on_demand"}`
   with that exact spacing. The token spinstack builds is byte-identical to
   the REST API's `join_tokens.on_demand` on 20 of 20 classes checked.
   (2026-12-12)
4. **`numClasses` is not evidence.** It reads zero for an empty Stack and
   for a write that missed (fitcoach's notes, 2026-09-06), so spinstack
   checks `userStack.stackedClassList` only.

## The schedule

5. **`addClassToSchedule` then `userScheduledItemsList` round-trips.** A
   class scheduled a week ahead on a whole hour reads back with the same
   start, an end time, a source and a readable class token.
   (2026-12-12)
6. **`removeClassFromSchedule` takes the entry's own id**, not the class
   token, and the entry no longer reads back afterwards. (2026-12-12)
7. **Refusals are union members** in a 200 answer:
   `CannotScheduleClassError` (outside the window, no time),
   `ScheduledClassDoesNotExistError` (fitcoach's notes, 2026-09-19).
   spinstack returns them as `Error::Refused`.

7a. **`rescheduleClass(rescheduleClassInput: RescheduleClassInput!)`**
   returns `ScheduledClassResponse`; the input requires `id: ID!` and
   `scheduledStartTime: DateTime!`. `ScheduledClass`, `CannotScheduleClassError`
   and `ScheduledClassDoesNotExistError` pass validation as fragments on
   it; `CannotRescheduleClassError` does not exist. A `scheduledClass`
   query exists too: `scheduledClass(scheduledClassId: String!)`, also
   returning `ScheduledClassResponse`. Read from validation errors with
   introspection off (`examples/probe.rs`, 2026-12-12); nothing executed.
   **Live, same day:** `rescheduleClass` takes the calendar entry's own id
   (not the class token), moves it to the new time under a new id, and the
   old entry no longer reads back.
   `scheduledClass` finds an entry by its id, field for field the same as
   the calendar list's, and answers `ScheduledClassDoesNotExistError`
   once the entry is removed. (2026-12-12)
   **Exact times, same day:** after both `addClassToSchedule` and
   `rescheduleClass`, the entry reads back at the requested start to the
   second; the read-backs now require that, not just the id. (2026-12-12)

## Everywhere

8. **A document that fails validation answers HTTP 400**, with the
   errors in the body (Apollo Server). Introspection is off.
   (2026-12-12)
9. **Writes it ignores still answer success** (fitcoach's notes,
   2026-09-06): garbage identifiers get a 200 and a success payload. Every
   write in spinstack is read back (ADR-0001 §7).
