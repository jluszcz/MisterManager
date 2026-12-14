# Editing a Card Payment's Amount Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `e` on either leg of a card payment edits its amount; both legs follow, and the difference is
recorded against the Bill Payments goal as a new allocation.

**Architecture:** `db::txn` learns to find a payment leg's counterpart (the matching rule
`last_payments` already uses). `transfer` gains `card_payment` (recognise) and `adjust_payment`
(write, beside `pay_card`). The TUI's `TransferForm` gains an edit-payment mode whose only live field
is the amount; `open_edit` routes to it when the selected row is a payment leg.

**Tech Stack:** Rust, rusqlite (only in `src/db/`), ratatui.

**Spec:** `docs/superpowers/specs/2026-12-14-edit-card-payment-design.md`

## Global Constraints

- No migration; payments already in the database must be editable.
- `rusqlite` is named only in `src/db/`; `transfer` and `tui` reach rows through `db::txn` / `db::goal`.
- The original deduction is never read or rewritten; the correction is a new allocation of
  `old − new`, dated on the payment date, noted `"<card name> Payment adjustment"` (card *name*, not
  code, unmasked — the reason `pay_card`'s note gives).
- `adjust_payment` writes in one `Db::transaction`, no batch, and must be called at top level.
- Fixtures use the AGENTS.md vocabulary (`CC1`/`Card One`, invented round amounts).
- `cargo clippy --all-targets -- -D warnings` and `--all-features` both clean.

## Review Focus

- **The selected row is the card leg, not the cash leg** — both must open the payment form; tested in
  Task 1 and Task 3.
- **A cash row that merely looks like a payment's leg but whose counterpart is ambiguous** (two
  identical candidates) — not a payment; plain form opens. Tested in Task 1.
- **The amount raised rather than lowered** — the top-up is negative (a further deduction). Task 2.
- **An unchanged amount** — legs rewritten identically, no allocation. Task 2.
- **Payment from an account other than the goal's container, or a closed goal** — legs change, no
  allocation, status names no goal. Task 2.

---

### Task 1: Find a payment leg's counterpart in `db::txn`

**Files:**
- Modify: `src/db/txn.rs` (beside `last_payments`, ~line 321; tests in its `mod tests`)

**Interfaces:**
- Produces: `pub fn get(db: &Db, id: TxnId) -> Result<Txn>` — errors `"no transaction with id {id}"`
  when missing, modelled on `account::get`, using `select_txn!`.
- Produces: `pub fn payment_counterpart(db: &Db, leg: &Txn) -> Result<Option<Txn>>` — if `leg` is
  negative and in a cash account, the credit-account rows; if negative and in a credit account, the
  cash-account rows; each with the same date, cents and description. `Some` only when exactly one
  matches. Any other leg → `None`. Doc comment names `last_payments` as the same rule.

- [ ] **Step 1: Write the failing tests** (fixture: `CHK` cash, `CC1` credit, `txn::insert_transfer`
  of `Cents::from_dollars(250)` described `"CC1 Payment"`)
  - `a_payment_legs_counterpart_is_found_from_either_side`: from the cash leg returns the card leg's
    id; from the card leg returns the cash leg's id.
  - `a_cash_to_cash_transfer_has_no_payment_counterpart`: `CHK`→`SAV` transfer → `None` from both legs.
  - `two_identical_candidate_legs_make_no_payment_counterpart`: a second `CC1` row on the same date,
    cents and description → `None` from the cash leg.
  - `getting_a_missing_transaction_is_an_error`: `get(&db, TxnId(9_999))` is `Err`.

- [ ] **Step 2: Run** `cargo test --lib counterpart` — expected FAIL (functions undefined).
- [ ] **Step 3: Implement** both functions; the counterpart query is one `select_txn!` arm joining
  `account` for kind.
- [ ] **Step 4: Run** `cargo test --lib txn::` — expected PASS.

### Task 2: `transfer::card_payment` and `transfer::adjust_payment`

**Files:**
- Modify: `src/transfer.rs` (after `pay_card`, ~line 975; tests beside the `pay_card` tests, reusing
  `paying()`)

**Interfaces:**
- Consumes: Task 1's `txn::get`, `txn::payment_counterpart`.
- Produces:
  ```rust
  #[derive(Clone, Debug, PartialEq, Eq)]
  pub struct CardPayment { pub cash: Txn, pub card: Txn }
  impl CardPayment { pub fn cents(&self) -> Cents } // magnitude: -cash.cents
  pub fn card_payment(db: &Db, leg: &Txn) -> Result<Option<CardPayment>>
  pub fn adjust_payment(db: &Db, payment: &CardPayment, cents: Cents) -> Result<Option<Goal>>
  ```
  `adjust_payment` returns the goal topped up, `None` when no allocation was written.

`adjust_payment`, inside one `db.transaction`: re-read both legs with `txn::get` and `ensure!` they
are still each other's counterparts (refuse "the payment changed since the form opened"); `ensure!`
`cents > 0`; sign the new legs with `txn::transfer_legs(cash.account_id, card.account_id, cents)` and
`txn::update` each, keeping date, account and description; resolve the Bills goal with
`resolve_goal(db, key, Reading::Strict)` filtered exactly as `pay_card` does (open, container is the
cash leg's account); if found and `old − new != 0`, `goal::insert_allocation(goal, date, old − new,
Some(note), None)`.

- [ ] **Step 1: Write the failing tests** (each pays `Cents::from_dollars(250)` with `pay_card` on
  `day(2026, 8, 20)` first)
  - `lowering_a_payment_moves_both_legs_and_tops_the_goal_up`: adjust to `$200` → both balances
    `-$200`; goal history is `[-$250 "Card One Payment", +$50 "Card One Payment adjustment"]`, both
    dated 2026-08-20; returns `Some(bills)`.
  - `raising_a_payment_deducts_the_difference_from_the_goal`: adjust to `$300` → second allocation
    `-$50`.
  - `an_unchanged_amount_writes_no_allocation`: adjust to `$250` → one allocation; returns `None`.
  - `adjusting_twice_leaves_two_top_ups_netting_to_the_final_amount`: `$200` then `$180` → allocations
    sum to `-$180`.
  - `adjusting_a_payment_from_another_account_moves_only_the_legs`: paid from `account::checking`;
    adjust to `$200` → legs `-$200`, no allocations, `None`.
  - `a_closed_bill_payments_goal_is_not_topped_up`: close the goal after paying → no new allocation.
  - `card_payment_recognises_either_leg`: `card_payment` on each leg → same `CardPayment`; on a
    plain row → `None`.
  - `a_payment_whose_legs_were_edited_apart_refuses_the_adjustment`: `txn::update` the card leg to
    `$240` after reading the `CardPayment` → `adjust_payment` errs, balances unchanged.

- [ ] **Step 2: Run** `cargo test --lib transfer::tests` — expected FAIL (undefined).
- [ ] **Step 3: Implement**; doc comments carry the why (dated on the payment date so the goal and
  container reconcile on every day; original deduction untouched so the goal's history shows both
  figures; no batch, as `pay_card`).
- [ ] **Step 4: Run** `cargo test --lib transfer::tests` — expected PASS.

### Task 3: `e` on a payment leg opens the payment-edit form

**Files:**
- Modify: `src/tui/ledger_form.rs` (`TransferKind`, `TransferForm`, its `FormFields` impl; unit tests
  in its `mod tests`)
- Modify: `src/tui/app/ledger.rs` (`open_edit` ~line 181, `commit_transfer_form` ~line 302; tests near
  `p_from_the_bill_payments_container_deducts_the_payment_from_that_goal`, reusing
  `with_bill_payments` and `commit_amount`)
- Modify: `src/tui/AGENTS.md` only if it lists what `e` does per screen.

**Interfaces:**
- Consumes: Task 2's `CardPayment`, `card_payment`, `adjust_payment`.
- Produces:
  - `TransferKind::EditPayment(CardPayment)`.
  - `pub(super) fn TransferForm::edit_payment(accounts: Vec<account::Account>, payment: CardPayment) -> Result<TransferForm>`
    — from/to opened on the legs' accounts (lists as `payment` builds them), date `DateField::given`,
    description `Field::given`, amount `Field::given(payment.cents().to_string())`, focus `Amount`.
  - `pub fn TransferForm::editing_payment(&self) -> Option<&CardPayment>`.
  - In `EditPayment` mode `move_focus` and `cycle` are no-ops; title
    `"Edit payment — Enter save · Esc cancel"`.

`open_edit`: if `transfer::card_payment(&self.db, &row)?` is `Some`, open `edit_payment` with
`account::list_ledger`; otherwise as now. `commit_transfer_form`: when `editing_payment()` is some,
call `adjust_payment` with the committed cents; do **not** move `entry_date` (an edit, per
`commit_txn_form`); status `"updated {description} {amount} on {date}"` plus `", to {goal}"` when a
top-up was written.

- [ ] **Step 1: Write the failing tests** in `src/tui/app/ledger.rs` (pay `10` with `p` on the Credit
  ledger first, then select that row):
  - `e_on_a_card_payment_opens_the_payment_form_on_its_amount`: modal is `Modal::Transfer` with
    `editing_payment().is_some()` and focus `TransferField::Amount`; same from the Cash ledger's leg.
  - `editing_a_payments_amount_moves_both_legs_and_tops_up_bill_payments`: `Ctrl`+`U`, type `8`,
    Enter → both legs `Cents(-800)`; goal's last allocation `Cents(200)` noted
    `"Card One Payment adjustment"`; status contains `"Bill Payments"`.
  - `tab_and_arrows_leave_a_payment_edits_other_fields_alone`: Tab and `→` keep focus on Amount and
    the date unchanged.
  - `e_on_an_ordinary_row_still_opens_the_plain_form`: `Modal::Txn`.
  - `editing_a_payment_does_not_move_the_date_the_next_add_opens_on`.
- [ ] **Step 2: Run** `cargo test --lib tui::app::ledger` — expected FAIL.
- [ ] **Step 3: Implement** as specified above.
- [ ] **Step 4: Run** `cargo test --lib tui::app::ledger` — expected PASS.
- [ ] **Step 5: Full check**: `cargo test`, `cargo clippy --all-targets -- -D warnings`,
  `cargo clippy --all-targets --all-features -- -D warnings` — all clean.
- [ ] **Step 6: Commit** spec, plan and code together with the `jluszcz:commit` skill (it creates the
  feature branch off `main`).

### Task 4: Replace the payment form with a `Linked` toggle on the ordinary edit form

Implements the spec's Screen section and approach A over A2.

**Files:** `src/transfer.rs`, `src/tui/ledger_form.rs`, `src/tui/app/ledger.rs`, `src/tui/help.rs`,
`AGENTS.md`.

**Interfaces:**
- `pub struct PaymentEdit { pub date: NaiveDate, pub description: String, pub cents: Cents }`
- `pub fn adjust_payment(db: &Db, payment: &CardPayment, edit: &PaymentEdit) -> Result<Option<(Goal, Cents)>>`
  — rewrites both legs' date, description and amount; the top-up is dated `edit.date`.
- `TxnField::Linked`; `TxnForm::with_link(self, payment: CardPayment, spelling: Vec<account::Account>) -> TxnForm`;
  `TxnForm::fields(&self) -> &'static [TxnField]`; `TxnForm::linked_payment(&self) -> Option<&CardPayment>`
  (`Some` only while in step).
- `TransferForm`'s edit mode is removed.

- [ ] Tests (transfer): `moving_a_payments_date_and_description_moves_both_legs_and_leaves_the_goal_alone`;
  `a_top_up_lands_on_the_payments_new_date`.
- [ ] Tests (TUI): `e_on_a_card_payment_opens_the_edit_form_linked_in_step` (both ledgers);
  `editing_a_linked_payments_amount_moves_both_legs_and_tops_up_bill_payments`;
  `editing_a_linked_payments_date_moves_both_legs`; `switching_the_link_off_edits_the_row_alone`;
  `the_account_is_held_while_the_link_is_in_step`; `e_on_an_ordinary_row_has_no_linked_field`;
  plus the existing status-direction and entry-date tests carried over.
- [ ] Full check: `cargo test`, `cargo test --all-features`, both clippy runs, `cargo fmt --check`.
