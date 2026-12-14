# Editing a card payment's amount

## Intent

A card payment is entered with `p` when the statement arrives, as a putative figure. The card's
"Payment Scheduled" notice later restates the amount (credits posted since the statement), almost
never the date. Today correcting it is three manual steps: edit the cash leg, edit the card leg, and
allocate the difference back to the Bill Payments goal from unallocated. `p` already writes all
three as one act (`transfer::pay_card`); correcting the amount should be one act too.

## Goals

- `e` on either leg of a card payment opens a payment form whose only editable field is the amount.
- Committing it rewrites both legs to the new amount and records the difference against the Bill
  Payments goal as a new allocation, in one transaction.
- Works on payments already in the database (no migration).

## Non-goals

- Changing a payment's date, card, or source account. (Delete and re-enter with `p`.)
- Linking the rows in the schema.

## Anti-goals

- Updating the legs while silently leaving the goal deduction at the old figure.
- Rewriting the original deduction. It stays as written; the correction is its own row, so the
  goal's history shows what was set aside at the statement and what came back at the notice.

## Approaches

- **A. Payment-aware `e` (chosen).** Recognise a payment by matching and open a payment form instead
  of the plain row form. No new key; the plain form still opens for anything that isn't a payment.
- B. A separate key for "adjust payment". Same engine, one more key to remember for a per-statement
  chore.
- C. Link the rows at write time (migration). Exact, but existing putative payments would be
  unlinked, and it is schema the matching already makes unnecessary.

## Design

**Recognising a payment** (in `transfer`, beside `pay_card`). Given a selected ledger row, find its
counterpart: a credit leg with negative cents and a cash leg on the same date, same description,
same cents — the rule `txn::last_payments` already uses. The selected row may be either leg. If
there is not exactly one counterpart, it is not a payment and `e` opens the plain form.

**The top-up.** Resolve `Line::Bills`' goal strictly, as `pay_card` does, and apply `pay_card`'s own
condition: the goal is open and contained in the cash leg's account. If so, insert one allocation of
`old − new` — positive when the notice came in lower (money back to the goal), negative when higher
(a further deduction). Otherwise only the legs change. A zero difference writes nothing.

The original deduction is never looked up, so editing the same payment twice just adds a second
top-up, and a hand-edited deduction does not block anything.

*Builder's calls:* the top-up is dated on the payment date, so the goal and its container reconcile
on every day rather than diverging between the payment and the edit; its note is
`"<card name> Payment adjustment"`, beside `pay_card`'s `"<card name> Payment"`. The condition is
read at edit time, so a payment written before the goal was its container's gets a top-up anyway —
accepted, since that is the state the screen shows.

**Writing.** One `Db::transaction` updates both legs through `txn::update` (signs from
`txn::transfer_legs`, so a credit leg's sign stays right) and inserts the top-up through
`goal::insert_allocation`. The goal is resolved inside that transaction, as `pay_card` reads it under
the write's lock. Not a batch, for the reason `pay_card`'s allocation is not.

**Screen.** The form reuses `TransferForm` in a payment-edit mode: from, card and date shown but not
editable, amount focused. The status line after commit names the new amount and, when one was
topped up, the goal, like `commit_transfer_form` does.

## Left to the builder

- Exact names of the new `transfer` functions and form mode.
- Tests: either leg opens the payment form; a non-payment opens the plain form; lowering tops the goal
  up and raising deducts further, original deduction untouched; paid from another account updates
  legs only; an unchanged amount writes no allocation; two edits leave two top-ups netting to the
  final amount.
