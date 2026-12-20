# One goal panel on Savings

## Intent

`e` (the goal form) and `Enter` (the allocation history) on Savings are two modals about one goal,
and each lacks what the other shows: the form has no balance, the history has no target. They become
one panel: the goal's details, its allocations, and its progress.

## Goals

- Details, allocations and progress are on screen together, whichever key opened the panel.
- A quick goal edit costs the same keystrokes as today: `e`, type, `Enter`, back on Savings.
- Starting or finishing an edit moves nothing on the panel.

## Non-goals

- Adding an allocation from inside the panel (`a` on Savings does that).
- Ending, transferring or favoriting a goal from the panel.
- The report's history modal. No schema change.

## Anti-goals

- A key that silently acts on the half the owner is not looking at.
- Fewer editable fields, or weaker refusals, than the two modals have today.

## Approaches

- **A. Two-column details grid above the allocations (chosen).** Compact, so more history stays
  visible. Costs a two-column field layout no other form has.
- B. The existing seven-line form above the allocations. Least new code, but three more lines gone
  on a short terminal.
- C. Details beside the allocations. Full-height history, but a full-length goal note takes it to
  nearly the whole of `MIN_WIDTH` and squeezes the allocation notes.

## Design

```
┌ Vacation 2027 — e edit · d delete · ⇧↑ goal · Esc close ────────────────┐
│  Name       Vacation 2027                              Floating  no      │
│  Target     4,000                                      Taxed     no      │
│  Goal Date  2027-06-01                                 Interest  yes     │
│  Note       book flights by March                                        │
├──────────────────────────────────────────────────────────────────────────┤
│  Date        Note                                                 Amount │
│  2026-08-01  opening                                            1,000.00 │
│> 2026-11-13  Payday                                               450.00 │
│                                                                          │
│  1,450.00 of 4,000 · 36% · 213 a paycheck                                │
└──────────────────────────────────────────────────────────────────────────┘
```

**Opening.** `Enter` on Savings opens the panel browsing, on the newest allocation. `e` opens the
same panel with the details already being edited, caret in Name.

**Browsing.** One half is highlighted. `Shift`+`↑`/`↓` switch halves (not `Tab`,
which is the next field while editing); the scroll keys move through
the allocations. `e` edits the highlighted half. `d` deletes the highlighted allocation after the
usual confirmation; on the details it writes nothing and the status line points at `c`. `Esc`
closes. `Enter` stays unbound while browsing, since it commits the editors a keystroke away.

**Editing the details.** The fields are edited in place, with today's `GoalForm` rules and `Tab`
order: Name, Target, Date, Floating, Taxed, Interest, Note. `Enter` saves, `Esc` discards. Both
return to where the edit began: Savings if `e` was pressed there, the panel if pressed in it. A
refused save leaves the form open with the reason in the status line. `Shift`+`↓` goes straight to the
allocations wherever the edit began, unless something typed is unsaved, when it stays and says so.

**Editing an allocation.** Unchanged: the existing allocation form over the panel, returning to it.

**`n`.** The same details grid on its own, titled with its container, with no allocations or
progress. Saving or cancelling returns to Savings.

### Builder's calls

- With Floating on, Target and Taxed draw blank in place and `Tab` skips them, so nothing shifts.
- The progress line reads the goal's derived target, percent and `$/Pay` as the Savings row does,
  leaving out any part the row has none of. While the details are being edited it shows saved
  figures. The tax note stays beside Target.
- After a write, the panel re-reads its goal by id from every loaded goal, not the filtered rows: a
  rename or a new date can drop the goal out of the screen's filter with the panel still open.
- The panel stays 76 wide. The allocations take the remaining height and scroll.
- The panel is the history modal grown a details-editing mode, holding a `GoalForm`.
  `Modal::Goal` remains for `n` alone.
- Figures and owner-entered text go through the `--demo` mask as they do now.
- The Help tables, the footers and `src/tui/AGENTS.md`'s account of `Enter` are updated to match.

### Tests

Both ways in; each edit's way back on save and on cancel; a refused save; `Shift`+arrows and what `e` and `d`
act on in each half; a floating goal's blank fields; a rename that leaves the active search; a goal
with no allocations; the widest fields and figures whole at `MIN_WIDTH`; the demo sweeps.
