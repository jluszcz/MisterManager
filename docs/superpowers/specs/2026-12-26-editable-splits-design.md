# Editable splits

## Intent

Planning divides what is left after bills among three fixed splits and Goals. The owner treats
Retirement and Investment as one thing and wants to delete Retirement. Rather than hardcode a
different set, the splits become a list the owner edits. Goals is the one permanent entry: it takes
whatever the others leave, up to all of it.

## Goals

- Add, rename, reorder and delete splits on Planning. Zero splits is a supported state.
- Any one split, or none, can be the Fund source that Funds reads its next investment from.
- The gates draw from the splits in list order.
- An existing database plans exactly the same payday after the migration as before it.

## Non-goals

- Making Bills, Current Housing, Mom & Dad or the gates editable as a list.
- A different set or order of splits per profile. Only the percentages differ.
- Moving a deleted split's percentage to another split.
- More than one Fund source.

## Approaches

1. **A list of splits in its own table (chosen).** Any number, any order. Touches the database,
   the waterfall, Planning, paydays, the report and the import.
2. **Three configurable slots.** A smaller schema change, but never more than three splits, for
   most of the same code changes.
3. **Remove Retirement in code.** Smallest, but no reordering, and the next change needs code again.

## Behavior

### The list

- A split has a name, a position, an optional destination, and may be the Fund source. The list and its
  order are shared by every profile; each profile holds a percentage per split.
- A name is trimmed, at most `gate::NAME_LIMIT` characters, and unique in any case across splits,
  gates and the other Planning lines. Renaming a gate checks against splits too.
- Each percentage is within 0 to 100, and a profile's total may not pass 100. Goals has the rest.
- A new split goes last, with the typed percentage in the active profile, 0% in every other, and no
  destination. A new profile copies the active one's percentages.
- Deleting a split removes its percentage from every profile, so that share falls to Goals. Rows
  already written by past paydays stay as they are.

### Destinations

A split lands in a goal, in a cash account, or nowhere, which is a withdrawal. The code has a
setting for Retirement's and Investment's account today, but no screen writes it, so in practice
both are withdrawals. The destination list offers a split open cash accounts as well as goals,
leaving out the checking account the payday comes from.

A split naming a closed goal stops the payday when it moves money, as now. An account a split names
cannot be archived. A goal a split names is left out of the Goals spread, as now.

An account a split names can later become the checking account the payday leaves from. A payday that
moves money through that split is refused, naming the split and saying to point it at another
destination. The Destinations block draws the split in red whatever it moves, and `Enter` explains
it, as for a closed goal. A line or split landing in a goal held in checking, and a Goals spread held
there, plan and write as they always have.

### Gates

Emergency Fund and Roth, in their own priority order, each empty the first split before the second,
and so on. They never draw from Goals. When the active profile gives every split 0%, or there are no
splits, an unmet gate says on its Planning row that no split funds it.

The Goals Floor is unchanged: at or below it, everything goes to Goals.

### Funds

The next investment is the Fund source's line. `s` on Funds opens a list of the splits, plus `None`,
with the cursor on the current source; `Enter` sets it and `Esc` leaves it alone. Funds names the
source split beside the amount, and nothing on Planning shows or sets it. With no Fund source, the
planned amount is absent, and the amount typed with `i` still works. `INVESTMENT_ACCOUNT`, the account
to buy in, stays a separate setting.

Changing the Fund source clears the amount typed with `i`. `Enter` on the current source changes
nothing, so it keeps that amount.

The allocation title aims for 80 characters as drawn. A longer one shortens the split's name with a
trailing `…`, only as far as it needs to and to no fewer than 8 characters. Amounts, tickers, the
coverage note and `withdrawn` are never cut, so a title still too long is drawn whole.

A pinned payday that repaid checking records what the Fund source invested, as it does now for
Investment. Changing the Fund source, or deleting that split, clears that record.

## Planning screen

```
Split · Default
  Future Housing     1,500   30%
  Investment         2,000   40%
  Goals              1,500   30%
```

| Key | On the heading | On a split | On Goals |
|---|---|---|---|
| `a` | add a profile | add a split | add a split |
| `e` | rename the profile | edit name and percentage | refused, with a message |
| `d` | delete the profile | delete the split | refused, with a message |
| `←` / `→` | change profile | change profile | change profile |
| `Shift`+`↑` / `↓` | - | move the split | - |

- The Goals row becomes selectable, so a split can be added when there are none.
- `e` opens on the percentage, the field edited most.
- `a` and `d` on a split act on the profile today. The delete confirmation names the split, says its
  share goes to Goals in every profile, and says so if it is the Fund source.
- A destination is changed from the Destinations block, as it is for Future Housing now.
- The report draws the same rows in the same order.
- `--demo` masks split names, which are now text the owner typed.

## Data

- `split`: name, position, `goal_id` or `account_id` (never both), Fund source flag (at most one).
- `split_share`: profile, split, basis points. A missing pair reads as 0%.
- `split_profile` loses its three share columns.
- The migration creates Future Housing, Retirement and Investment in that order, with every
  profile's percentages and each destination from its setting, then removes those settings.
  Investment is the Fund source.
- A destination setting that names a missing row fails the migration, naming the setting. Dropping
  it would turn that money into a withdrawal without a word.

`calc` stays free of database types: it takes an ordered list of percentages and returns amounts in
the same order. `plan_line::Line` identifies a split by its id and no longer has variants for the
three. No code identifies a split by its name after the import.

## Import

- **First import.** When the list still holds exactly the three original names, the sheet's
  percentages go into the active profile. Future Housing is pointed at the sheet's Down Payment goal
  when it is a withdrawal, one left so on purpose included, and two such goals refuse the import.
  One that already lands in a goal or an account is left alone. A list with any other names is kept
  with its percentages, and `mm import` says it skipped the sheet's.
- **`--replace` over imported data** keeps the list, percentages, account destinations and Fund
  source.
  Goals are recreated, so a split's goal destination is reconnected when exactly one new open goal
  has the same name as the old one. Otherwise the split becomes a withdrawal and `mm import` names
  it.
- `--replace` with nothing imported yet behaves as a first import.

## Testing

- The workbook tests keep asserting the three original splits against the sheet, on a fresh import.
- Migration: percentages in every profile, destinations, the Fund source, and a missing destination row.
- Waterfall: zero, one and four splits; gates draining in list order; the back-to-checking search
  with zero splits and with Goals at 0%.
- `Retirement` deleted: its share reaches Goals in every profile, and a `--replace` does not bring
  it back.
- Funds with a source, with none, and after the source split is deleted under a pin.

`AGENTS.md`, the module `AGENTS.md` files, `README.md` and the in-app help change with the code.

## Calls made here

- Shared list, per-profile percentages.
- Cash accounts in the destination list, so the account destination can be used at all.
- The key table, including `a`/`d` changing meaning on a split row, and `s` on Funds.
- Mom & Dad is listed before the splits in transfers, so the splits stay together.
- The import rules for a customized list, a lost goal destination, and a failed migration.
- Known limit: the duplicate-payday warning matches a withdrawal by its description, so it can miss
  one written before the split was renamed.

## Left to the builder

Module layout, exact messages, and how to order the work.
