# Archiving accounts

Issue #36.

## Intent

An account no longer in use should stop being offered and stop taking up room, without losing the
rows that are its history. Archiving is refused while money is still routed through the account, so
it can never strand a payday or change Net.

## Goals

- `c` on Accounts archives the selected account; `c` again brings it back.
- A refusal lists every reason at once, each naming what to fix.
- Nothing can write to an archived account. Its past rows still show its name and color.

## Non-goals

- Deleting accounts, or merging one into another.
- An archive date, or a history of archiving.

## Approaches

1. **A flag, and a refusal at each write (chosen).** The balance must be zero to archive and nothing
   can write to the account afterwards, so it stays zero and can be hidden anywhere.
2. **A flag that only filters the pickers.** Smaller, but regeneration, an undo or an edited old row
   could still move the balance of an account no screen shows.
3. **Allow a balance, and keep showing the account until it is empty.** Rejected in discussion: Net
   would depend on a hidden or half-hidden account.

## What refuses an archive

- A balance other than zero today, or any holding.
- A ledger row dated after today.
- A recurring transaction on either side of a transfer that has not ended.
- An open goal in the account, or a closed one whose balance is still owed to checking.
- Being the `Checking` band's account.
- Being named by a setting: a Planning destination, a `t`/`p` default, a `Savings` block, or the
  `Investment` line's account.

Unarchiving is never refused.

## Behavior once archived

- Gone from the Overview (except when scrubbed back to a day it still held money), the ledgers' `Tab` filter, the Savings containers, and every form that
  picks an account.
- Still named on past ledger rows, on ended recurring transactions, in the balance history and in
  the report's ledgers.
- Still on Accounts, in its place, with `archived` in the `Band` column. `e` is refused until it is
  brought back.
- `e` on an ended recurring transaction that names it is refused; `d` is not.
- Editing or deleting one of its past rows is refused, as is a `U` that would touch a goal in it.
- A card payment whose other leg is in an archived account is edited as a lone row.

## Import

`--replace` keeps accounts, so it keeps the flag, and still loads old rows into an archived account.
An archived account that the import leaves with a reason above comes back unarchived, and
`mm import` says which.

## Calls made here

- `c` because it already ends the selected thing on Savings.
- No confirmation, since the same key reverses it.
