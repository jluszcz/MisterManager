//! The chain of schema edits, which `finance-utils`' `sqlite::migrate` applies.
//!
//! `schema.sql` is frozen at version 1 and is never edited again. Every
//! change since is an arm in [`MIGRATIONS`], and a fresh database takes the
//! baseline and then the whole chain -- the same SQL, in the same order, that
//! an existing database takes the tail of.
//!
//! One code path is the whole point. There is no second statement of the
//! schema for the chain to drift from, and every test in the crate builds its
//! database through `db::open_in_memory`, so the chain is replayed from
//! version 1 on every `cargo test`. An arm that stops working because a later
//! arm changed the ground under it fails the suite rather than waiting to
//! fail on the one database that has not been migrated yet.
//!
//! What that costs is a `schema.sql` that stops describing the database as it
//! actually is, once the chain is more than a few arms long. The remedy is to
//! squash: with the owner's database at the head version, dump the schema it
//! actually has into `schema.sql` as the new version 1, empty [`MIGRATIONS`],
//! and delete-and-reimport once. That is a periodic operation rather than a
//! one-off -- it is what keeps the staleness bounded, and never doing it is
//! what would turn "frozen" into a trap.

use anyhow::{Result, anyhow, ensure};
use jluszcz_finance_utils::sqlite::{Migration, Schema};
use rusqlite::{Connection, OptionalExtension};

/// The frozen baseline: the schema as it stood at version 1.
///
/// Never edit this to describe a change. A change is an arm in
/// [`MIGRATIONS`]; editing the baseline instead would give a fresh database a
/// schema no existing one can reach, which is the one failure this whole
/// arrangement exists to make impossible. It is rewritten only by a squash,
/// and then wholesale.
const SCHEMA: &str = include_str!("schema.sql");

/// Every change to the schema since version 1, in order.
///
/// Adding one means appending an arm and nothing else: the head version is one
/// plus the length, so there is no separate constant to bump and therefore no
/// way to forget to. Empty is a legitimate state rather than an unfinished
/// one -- it is what the chain looks like just after a squash, and
/// `schema.sql` alone is then the whole schema.
///
/// Three rules, which replaying the chain from version 1 makes binding rather
/// than advisory:
///
/// - **An arm names the schema as it stood when the arm was written, never as
///   it stands today.** An arm two versions before a table is renamed still
///   calls that table by its old name, because that is the name the database
///   it runs against has.
/// - **An arm must survive replaying against an empty database**, which is
///   what a fresh install is: every arm runs there too, in order, with no rows
///   anywhere. A `data` half that finds nothing to move returns `Ok` rather
///   than erroring.
/// - **A change of meaning is an arm too** -- a `data` half with no `sql`. A
///   column whose type does not change but whose interpretation does leaves an
///   existing database holding values under the old reading, and only an arm
///   can put that right. Version 2 of this schema was exactly that case:
///   `account` stopped being an imported table, so its name, band and order
///   became the owner's rather than the importer's.
pub(super) const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 2,
        // The color an account's name draws in, on every screen that names it.
        // Nullable because that is the state every existing row is already in
        // and a real choice in its own right: `account::set_color` writes `NULL`
        // back, and `tui::style::account_color` draws it in the shade the id
        // derives, which is exactly what the app looked like before the column
        // existed. The `CHECK` list is `account::AccountColor::as_str` written
        // out, the way `kind`, `grp` and `interest_policy` are above it.
        sql: "ALTER TABLE account ADD COLUMN color TEXT \
          CHECK (color IN ('blue', 'copper', 'violet', 'teal', \
                           'rose', 'olive', 'indigo', 'tan'))",
        // Nothing to move: every account keeps the derived color it already had,
        // by holding no color at all.
        data: None,
    },
    Migration {
        version: 3,
        // Whether the Savings screen draws this goal's row as a band. The owner's
        // own mark, the way an account's color is -- so `NOT NULL DEFAULT 0`
        // rather than nullable: there is no third state between favorited and
        // not, and every existing goal is already in the second one.
        sql: "ALTER TABLE goal ADD COLUMN favorite INTEGER NOT NULL DEFAULT 0",
        // Nothing to move: the default is the state every existing goal is in.
        data: None,
    },
    Migration {
        version: 4,
        // A taxed goal stores what the item costs on the shelf and derives
        // what it costs at the register, so the column stops being the goal
        // and starts being the base the goal is computed from. Renaming it is
        // what makes the compiler visit every reader: a change of meaning is
        // one no `CHECK` can catch.
        //
        // `NOT NULL DEFAULT 0` rather than nullable, for the reason `favorite`
        // is: there is no third state between taxed and not.
        sql: "ALTER TABLE goal RENAME COLUMN goal_cents TO base_cents;
              ALTER TABLE goal ADD COLUMN taxed INTEGER NOT NULL DEFAULT 0",
        // Nothing to move, and nothing that *could* be moved. Every existing
        // goal's stored figure already is its target: an imported one came off
        // a sheet whose goal column holds whatever the owner put there, and a
        // picker-created one had `calc::tax` applied before the insert.
        // `taxed = 0` is exactly the reading those rows want.
        //
        // Deliberately no back-fill from `recurring_goal.taxed` through
        // `goal.recurring_goal_id`: those goals hold a taxed figure already,
        // so flagging them would tax it twice, and the lambda ceilings, so the
        // base cannot be recovered by inverting it.
        data: None,
    },
    Migration {
        version: 5,
        // Two codes differing only in case name one account, so the baseline's
        // `UNIQUE (code, kind)` is a case short of what `account::by_code`
        // matches on. It has to be an index rather than an edit to that
        // constraint -- SQLite cannot alter one, and the baseline is frozen --
        // and being stricter, it makes the constraint beside it redundant
        // rather than contradicted.
        //
        // The guard in `account::insert` is what an owner actually meets;
        // this is the backstop under it, and what makes a database holding
        // both `chk` and `CHK` in one kind unreachable rather than merely
        // unwritten. `by_code` would have to pick one of the two, and which
        // is not a question a row can answer.
        sql: "CREATE UNIQUE INDEX account_code_kind \
                ON account (code COLLATE NOCASE, kind)",
        // Nothing to move. A database already holding a pair the index
        // refuses has two rows for one account, and the arm failing here is
        // the first anything has said about it -- one of them has to be
        // renamed, and only the owner knows which.
        data: None,
    },
    Migration {
        version: 6,
        // `pay.period_days` is retired: the days between two paydays are
        // derived from `pay.periods_per_year` by `calc::period_days`, so the
        // sheet's `Constants!H2` is no longer read and nothing asks this key
        // anything. A retired key is a row holding an answer to a question
        // that is no longer put, and the two could disagree -- which is the
        // whole reason one of them went.
        //
        // An arm rather than left to `--replace`, which does clear `setting`:
        // an owner who never replaces would keep the row indefinitely, and
        // "it goes away next time you re-import" is not when a fact stops
        // being stored.
        sql: "DELETE FROM setting WHERE key = 'pay.period_days'",
        // The delete is the whole arm. A database that never held the key --
        // a fresh install replaying the chain -- deletes no rows and is
        // exactly where it should be.
        data: None,
    },
    Migration {
        version: 7,
        // Whether this goal's target follows its balance rather than standing
        // still. A goal the owner never intends to finish -- a brokerage
        // account, a rainy-day pot -- is at its target by definition, and the
        // base beside it says nothing.
        //
        // `NOT NULL DEFAULT 0` rather than nullable, for the reason `taxed`
        // and `favorite` are: there is no third state between a target that
        // follows the balance and one that does not.
        sql: "ALTER TABLE goal ADD COLUMN floating INTEGER NOT NULL DEFAULT 0",
        // Nothing to move. Every existing goal was funded towards a figure
        // somebody typed, which is exactly what `floating = 0` reads as.
        data: None,
    },
    Migration {
        version: 8,
        // The date alone. `txn::list` asks for a window -- `a.kind = ? AND
        // t.date BETWEEN ? AND ?`, ordered by date -- and usually names no
        // account, so the baseline's `txn_account_date` is only reachable
        // through the join: one probe per account of that kind, and the union
        // of them re-sorted in a temp B-tree because no single probe comes out
        // in the window's order. Led by the date, the window is one range scan
        // already in the order the screen wants. `date_range` reads `[` and
        // `]`'s bounds off its two ends rather than scanning the table.
        //
        // Not unique: several transactions a day is the ordinary case, and
        // `list` breaks the tie by `t.id` rather than expecting the date to.
        sql: "CREATE INDEX txn_date ON txn (date)",
        // Nothing to move: an index is derived from the rows already there.
        data: None,
    },
    Migration {
        version: 9,
        // Whatever the owner wants to remember about a goal -- which model,
        // which shop, what the quote covered. Prose rather than a flag, so it
        // is nullable where `taxed`, `favorite` and `floating` are
        // `NOT NULL DEFAULT 0`: having nothing to say is an ordinary state and
        // an empty string would be a second spelling of it.
        sql: "ALTER TABLE goal ADD COLUMN note TEXT",
        // Nothing to move. No sheet carries a note, so every existing goal is
        // one nobody has annotated yet, which is what `NULL` reads as.
        data: None,
    },
    Migration {
        version: 10,
        // Whether the Planning screen's Biweekly Expenses figure adds this
        // bill up. Not "is this an expense" -- every bill is a cost, and a
        // column asking that would be true of every row it ever holds. What
        // the owner marks is a membership: which of these costs are the ones
        // they think of as what a pay period has to carry.
        //
        // `NOT NULL DEFAULT 0` rather than nullable, for the reason
        // `favorite` and `floating` are: there is no third state between
        // counted and not. Zero rather than one because a figure that starts
        // out summing everything is a figure nobody chose.
        sql: "ALTER TABLE bill ADD COLUMN counts_as_expense INTEGER NOT NULL DEFAULT 0",
        // Nothing to move. No sheet carries the mark -- it is the owner's,
        // like a goal's favorite -- so every existing bill is one nobody has
        // counted yet.
        data: None,
    },
    Migration {
        version: 11,
        // The asset-allocation block is derived from each fund's published
        // composition now, not from a target the sheet carried per row, so
        // the table holds answers to a question nobody puts. Dropped here
        // rather than cleared by `--replace`, for the reason the retired
        // `pay.period_days` key was: an owner who never replaces would keep
        // the rows indefinitely.
        sql: "DROP TABLE IF EXISTS fund",
        // Nothing to move. A fresh install replaying the chain has no such
        // table, which `IF EXISTS` is what makes safe.
        data: None,
    },
    Migration {
        version: 12,
        // An investment account joins the two kinds already here, and brings
        // a band of its own: a group subdivides exactly one kind, and this
        // kind does not split, so `Group::Investment` is the whole of it the
        // way `Group::Credit` is. Both columns are `CHECK` lists and SQLite
        // cannot alter one, so the table is rebuilt rather than altered --
        // the first rebuild in this chain.
        //
        // `tax_treatment` is paired to the kind rather than left free: it is
        // an answer to a question nobody puts about a cash account and one
        // every investment account has to answer, so the screen never draws
        // a hole. A `CHECK` over both columns is what says that in the one
        // place both are visible at once; neither column alone can.
        //
        // The table is spelled as it stands at version 11 -- `color` from
        // arm 2, `interest_policy` and `UNIQUE (code, kind)` from the
        // baseline -- and every column is carried across by name. A widened
        // `CHECK` accepts everything the old one did, so nothing the copy
        // carries can be refused on the way in.
        //
        // Dropping `account` is an implicit delete of rows `goal`, `txn` and
        // `recurring_txn` all hold `REFERENCES` to, and the copy putting the
        // same ids back under the same name afterwards does not unsay it --
        // `defer_foreign_keys` still counts the drop's violations and finds
        // them outstanding at the commit. So [`apply`] runs the whole chain
        // with the enforcement off, which is what SQLite's own procedure for
        // a table rebuild asks for, and checks the database over at the end
        // of it instead.
        //
        // `account_code_kind` is arm 5's index, recreated verbatim after the
        // rename: an index belongs to the table it was built on and goes
        // with it, and `account::by_code` folds case on the strength of that
        // `COLLATE NOCASE`.
        sql: "CREATE TABLE account_new (
                id   INTEGER PRIMARY KEY,
                code TEXT    NOT NULL,
                name TEXT    NOT NULL,
                kind TEXT    NOT NULL CHECK (kind IN ('cash', 'credit', 'investment')),
                grp  TEXT    NOT NULL CHECK (grp IN ('checking', 'savings', 'credit', 'investment')),
                sort INTEGER NOT NULL DEFAULT 0,
                interest_policy TEXT CHECK (interest_policy IN ('pro_rata', 'manual')),
                color TEXT CHECK (color IN ('blue', 'copper', 'violet', 'teal',
                                            'rose', 'olive', 'indigo', 'tan')),
                tax_treatment TEXT CHECK (tax_treatment IN ('taxable', 'tax_deferred', 'tax_free')),
                CHECK ((kind = 'investment') = (tax_treatment IS NOT NULL)),
                UNIQUE (code, kind)
              );
              INSERT INTO account_new
                (id, code, name, kind, grp, sort, interest_policy, color, tax_treatment)
                SELECT id, code, name, kind, grp, sort, interest_policy, color, NULL
                  FROM account;
              DROP TABLE account;
              ALTER TABLE account_new RENAME TO account;
              CREATE UNIQUE INDEX account_code_kind
                ON account (code COLLATE NOCASE, kind);",
        // Nothing to move past the copy above, which is the arm's own SQL:
        // no existing account is an investment account, so every row comes
        // across holding no treatment, which is exactly what the pairing
        // asks of the two kinds that were here.
        data: None,
    },
    Migration {
        version: 13,
        // The funds held in each investment account, and the composition of
        // each fund.
        //
        // `UNIQUE (account_id, ticker)`: one ticker twice in one account is a
        // typo, while one ticker held in two accounts is ordinary — the same
        // shape as `UNIQUE (code, kind)` on `account`.
        //
        // `fund_mix` keys on the ticker rather than on a holding, because a
        // fund's composition is a property of the fund and not of who holds
        // it; `report_date` is per ticker because fund families file on their
        // own schedules and a screen has to quote an as-of date per row.
        sql: "CREATE TABLE holding (
                id            INTEGER PRIMARY KEY,
                account_id    INTEGER NOT NULL REFERENCES account(id),
                ticker        TEXT    NOT NULL,
                balance_cents INTEGER NOT NULL,
                sort          INTEGER NOT NULL DEFAULT 0,
                UNIQUE (account_id, ticker)
              );
              CREATE TABLE fund_mix (
                ticker      TEXT    NOT NULL,
                asset_class TEXT    NOT NULL CHECK (asset_class IN
                              ('us_stock','intl_stock','us_bond','intl_bond','cash','unclassified')),
                weight_bp   INTEGER NOT NULL,
                report_date TEXT    NOT NULL,
                PRIMARY KEY (ticker, asset_class)
              );",
        data: None,
    },
    Migration {
        version: 14,
        // What the fund calls itself, from the same filing the composition
        // came out of.
        //
        // On `fund_mix` rather than on `holding`, because it is a fact about
        // the fund and not about who holds it -- the same reason the table it
        // joins is keyed on the ticker. Repeated across a ticker's slice rows
        // exactly as `report_date` already is: both arrive together, are
        // rewritten together by `set_for_ticker`, and a second table for one
        // string per ticker would be a join to answer a label.
        //
        // Nullable, and every existing row starts that way: a name arrives
        // only with the next `g`, which is the state a holding nobody has
        // fetched is already in.
        sql: "ALTER TABLE fund_mix ADD COLUMN name TEXT;",
        data: None,
    },
    Migration {
        version: 15,
        // Whether the Retirement screen counts this account's holdings. The
        // owner's own mark, so `NOT NULL DEFAULT 0` for `favorite`'s reason,
        // and investment-only for `tax_treatment`'s: it describes holdings,
        // and only an investment account has any.
        sql: "ALTER TABLE account ADD COLUMN retirement INTEGER NOT NULL DEFAULT 0 \
              CHECK (retirement IN (0, 1) AND (retirement = 0 OR kind = 'investment'))",
        // Nothing to move: no account is retirement until the owner says so.
        data: None,
    },
    Migration {
        version: 16,
        // The part of an investment account held tax-free inside a treatment
        // that is otherwise not -- a workplace plan with a Roth side. A typed
        // whole percentage rather than a figure, because the owner reads it
        // off a statement and nothing here records the two sides' balances.
        // Strictly between the ends: 0 is no tax-free part, which is `NULL`,
        // and 100 is the `tax_free` treatment itself.
        //
        // Not paired with `tax_treatment` in the `CHECK`: a treatment changed
        // to `tax_free` under a percentage would then have to clear it in the
        // same write, and every reader already takes `tax_free` as the whole
        // balance whatever this says.
        sql: "ALTER TABLE account ADD COLUMN tax_free_percent INTEGER \
              CHECK (tax_free_percent IS NULL OR \
                     (kind = 'investment' AND tax_free_percent BETWEEN 1 AND 99))",
        // Nothing to move: no account is part tax-free until the owner says so.
        data: None,
    },
    Migration {
        version: 17,
        // The same tax-free part as a fixed amount, for an owner whose
        // statement states the Roth side in dollars. One or the other, never
        // both: the `CHECK` here is what makes the pair one fact, and the
        // one writer sets both columns in one statement so it never meets it.
        // An amount over the balance is allowed -- balances move -- and a
        // reader caps it at the balance.
        sql: "ALTER TABLE account ADD COLUMN tax_free_cents INTEGER \
              CHECK (tax_free_cents IS NULL OR \
                     (kind = 'investment' AND tax_free_cents > 0 AND tax_free_percent IS NULL))",
        // Nothing to move: no amount is stored until the owner types one.
        data: None,
    },
    Migration {
        version: 18,
        // What each account and each fund stood at, month by month. A month is
        // its first day, the shape every other date column has, and `CHECK`ed
        // to be one so no two spellings of a month can sit side by side under
        // the primary key.
        //
        // Two tables because the two halves come from different places: a
        // ledger account's balance is a sum `balance_snapshot` records, and
        // an investment account's is the sum of its funds, which is all
        // `holding_snapshot` records -- storing that sum as well would be
        // one fact twice. A fund is keyed by account and ticker rather than
        // by `holding.id`, because a holding can be deleted and its history
        // must outlive it.
        sql: "CREATE TABLE balance_snapshot (
                month      TEXT    NOT NULL CHECK (substr(month, 9) = '01'),
                account_id INTEGER NOT NULL REFERENCES account(id),
                cents      INTEGER NOT NULL,
                PRIMARY KEY (month, account_id)
              );
              CREATE TABLE holding_snapshot (
                month      TEXT    NOT NULL CHECK (substr(month, 9) = '01'),
                account_id INTEGER NOT NULL REFERENCES account(id),
                ticker     TEXT    NOT NULL,
                cents      INTEGER NOT NULL,
                PRIMARY KEY (month, account_id, ticker)
              );",
        // Nothing to move: the first `mm` run fills the ledger months in from
        // the ledger, and a fund has no history to recover.
        data: None,
    },
    Migration {
        version: 19,
        // The four Planning percentages -- `Planning!F19` and `F25:F27` --
        // are read as basis points rather than whole percent, so a split can
        // carry a fraction of a point. A change of meaning with no change of
        // column: a stored `30` would otherwise read as 0.30%, and the
        // waterfall would quietly hand nearly the whole remainder to Goals.
        //
        // Rescaled in Rust rather than by `CAST`, so a value is read exactly
        // the way `setting::get` would have read it: `'040'` and `'+40'` are
        // both 40% to an `i64` parse and to neither side of a `CAST`
        // round-trip. A value that does not parse was already a corrupt
        // setting `get` refuses by key, and is left to go on being refused
        // rather than turned into a plausible `0`.
        sql: "",
        data: Some(rescale_planning_percentages),
    },
    Migration {
        version: 20,
        // An account's tax-free part is stated in basis points rather than
        // whole percent, so a Roth side of 15.5% can be typed as itself.
        // Renamed to `tax_free_bp` as well as rescaled, because a stored `20`
        // read at the new scaling is 0.20% -- a plausible share, badly wrong
        // -- and a new name is what turns a reader left behind into a query
        // that fails. Strictly between the ends for arm 16's reason.
        //
        // A rebuild, for arm 12's reasons: the bound is a `CHECK`, and
        // `tax_free_cents`' own `CHECK` names the old column, so it can be
        // neither altered nor dropped in place. The table is spelled as it
        // stands at version 19 -- arm 12's, with `retirement`,
        // `tax_free_percent` and `tax_free_cents` from arms 15 to 17 -- and
        // `account_code_kind` goes with it and is recreated.
        sql: "CREATE TABLE account_new (
                id   INTEGER PRIMARY KEY,
                code TEXT    NOT NULL,
                name TEXT    NOT NULL,
                kind TEXT    NOT NULL CHECK (kind IN ('cash', 'credit', 'investment')),
                grp  TEXT    NOT NULL CHECK (grp IN ('checking', 'savings', 'credit', 'investment')),
                sort INTEGER NOT NULL DEFAULT 0,
                interest_policy TEXT CHECK (interest_policy IN ('pro_rata', 'manual')),
                color TEXT CHECK (color IN ('blue', 'copper', 'violet', 'teal',
                                            'rose', 'olive', 'indigo', 'tan')),
                tax_treatment TEXT CHECK (tax_treatment IN ('taxable', 'tax_deferred', 'tax_free')),
                retirement INTEGER NOT NULL DEFAULT 0
                  CHECK (retirement IN (0, 1) AND (retirement = 0 OR kind = 'investment')),
                tax_free_bp INTEGER
                  CHECK (tax_free_bp IS NULL OR
                         (kind = 'investment' AND tax_free_bp BETWEEN 1 AND 9999)),
                tax_free_cents INTEGER
                  CHECK (tax_free_cents IS NULL OR
                         (kind = 'investment' AND tax_free_cents > 0 AND tax_free_bp IS NULL)),
                CHECK ((kind = 'investment') = (tax_treatment IS NOT NULL)),
                UNIQUE (code, kind)
              );
              INSERT INTO account_new
                (id, code, name, kind, grp, sort, interest_policy, color, tax_treatment,
                 retirement, tax_free_bp, tax_free_cents)
                SELECT id, code, name, kind, grp, sort, interest_policy, color, tax_treatment,
                       retirement, tax_free_percent * 100, tax_free_cents
                  FROM account;
              DROP TABLE account;
              ALTER TABLE account_new RENAME TO account;
              CREATE UNIQUE INDEX account_code_kind
                ON account (code COLLATE NOCASE, kind);",
        // Nothing to move past the copy above, which rescales on the way
        // across: arm 16's `BETWEEN 1 AND 99` is exactly what lands inside
        // `BETWEEN 100 AND 9900` here.
        data: None,
    },
    Migration {
        version: 21,
        // The account a recurring transfer lands in, beside `account_id` as
        // the one it leaves. Nullable because `NULL` is an ordinary recurring
        // transaction, which every existing row is. Set, `cents` stops being
        // a signed ledger figure and becomes the magnitude moved -- each leg
        // is signed off its own account's kind at generation, the way
        // `txn::write_transfer` signs one -- so the `CHECK` holds it positive,
        // and refuses a transfer from an account to itself.
        sql: "ALTER TABLE recurring_txn ADD COLUMN to_account_id INTEGER \
          REFERENCES account(id) \
          CHECK (to_account_id IS NULL OR (to_account_id <> account_id AND cents > 0))",
        // Nothing to move: every existing row is a plain recurring
        // transaction, which is what `NULL` reads as.
        data: None,
    },
    Migration {
        version: 22,
        // What a goal transfer took off the source goal's base, so `U` can
        // put it back: the base is a column on `goal` rather than a row in a
        // batch, and deleting the batch's allocations alone would leave the
        // target lowered under money that came back. Both or neither, and a
        // positive amount, since a zero reduction is no reduction and is
        // written as `NULL`.
        sql: "ALTER TABLE batch ADD COLUMN lowered_goal_id INTEGER REFERENCES goal(id);
              ALTER TABLE batch ADD COLUMN lowered_base_cents INTEGER
                CHECK ((lowered_base_cents IS NULL) = (lowered_goal_id IS NULL)
                       AND (lowered_base_cents IS NULL OR lowered_base_cents > 0));",
        // Nothing to move: no existing batch lowered anything.
        data: None,
    },
    Migration {
        version: 23,
        // Named sets of the three Planning splits, one of them active, in
        // place of the three `planning.split_*` settings. A table rather than
        // keys because the owner creates as many as they like, and outside
        // `setting` because a `--replace` clears that table and these are the
        // owner's rather than the workbook's. The partial index is what holds
        // the active profile to one; the name index folds case, so `maxed`
        // and `Maxed` cannot be two entries in a cycle the owner reads by name.
        sql: "CREATE TABLE split_profile (
                id                INTEGER PRIMARY KEY,
                name              TEXT NOT NULL CHECK (length(trim(name)) > 0),
                future_housing_bp INTEGER NOT NULL CHECK (future_housing_bp BETWEEN 0 AND 10000),
                retirement_bp     INTEGER NOT NULL CHECK (retirement_bp BETWEEN 0 AND 10000),
                investment_bp     INTEGER NOT NULL CHECK (investment_bp BETWEEN 0 AND 10000),
                active            INTEGER NOT NULL DEFAULT 0 CHECK (active IN (0, 1))
              );
              CREATE UNIQUE INDEX split_profile_name ON split_profile (name COLLATE NOCASE);
              CREATE UNIQUE INDEX split_profile_one_active ON split_profile (active)
                WHERE active = 1;",
        data: Some(seed_split_profile),
    },
    Migration {
        version: 24,
        // The day a goal was closed with its balance owed to checking. One
        // column for the mark and for the order debts are repaid in, oldest
        // first. Only a closed goal carries one: an open goal's balance is
        // its own.
        sql: "ALTER TABLE goal ADD COLUMN back_to_checking TEXT \
          CHECK (back_to_checking IS NULL OR closed = 1)",
        // Nothing to move: every goal closed so far returned its value.
        data: None,
    },
    Migration {
        version: 25,
        // The goal an ending closed, so `U` can reopen it: `closed` is a
        // column on `goal` rather than a row in a batch, and nothing in the
        // batch's rows says which goal it ended. `NULL` is every batch that
        // ended nothing.
        sql: "ALTER TABLE batch ADD COLUMN closed_goal_id INTEGER REFERENCES goal(id)",
        // Nothing to move: a goal already closed has no batch, and its rows do
        // not say reliably which of them its ending wrote.
        data: None,
    },
    Migration {
        version: 26,
        // An account out of use, kept for the rows that name it.
        sql: "ALTER TABLE account ADD COLUMN archived INTEGER NOT NULL DEFAULT 0 \
          CHECK (archived IN (0, 1))",
        // Nothing to move: every account is in use until the owner says not.
        data: None,
    },
    Migration {
        version: 27,
        // The splits as a list the owner edits, shared by every profile, with
        // what each profile gives each one beside it. The two indexes are what
        // hold a name to one split in any case, and the Fund source to at most
        // one of them. The profile's three share columns and the splits'
        // destination settings go in the data half, which reads them first.
        sql: "CREATE TABLE split (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL CHECK (length(trim(name)) > 0),
                sort INTEGER NOT NULL,
                goal_id INTEGER REFERENCES goal(id),
                account_id INTEGER REFERENCES account(id),
                fund_source INTEGER NOT NULL DEFAULT 0 CHECK (fund_source IN (0, 1)),
                CHECK (goal_id IS NULL OR account_id IS NULL)
              );
              CREATE UNIQUE INDEX split_name ON split (name COLLATE NOCASE);
              CREATE UNIQUE INDEX split_one_fund_source ON split (fund_source)
                WHERE fund_source = 1;
              CREATE TABLE split_share (
                split_profile_id INTEGER NOT NULL REFERENCES split_profile(id),
                split_id INTEGER NOT NULL REFERENCES split(id),
                bp INTEGER NOT NULL CHECK (bp BETWEEN 0 AND 10000),
                PRIMARY KEY (split_profile_id, split_id)
              )",
        data: Some(seed_splits),
    },
    Migration {
        version: 28,
        // What a profile gives Goals over its goals' asks, ahead of the
        // splits. NULL is a profile whose splits divide the whole remainder,
        // which zero does not say.
        sql: "ALTER TABLE split_profile ADD COLUMN goals_overhead_cents INTEGER
                CHECK (goals_overhead_cents >= 0)",
        data: None,
    },
    Migration {
        version: 29,
        // What the owner expects to spend, save and earn, which the report's
        // Retirement tab works its targets out from. One row at most, and none
        // until the owner enters it. The salary those targets were once a
        // multiple of has no reader left.
        sql: "CREATE TABLE retirement_plan (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                everyday_cents INTEGER NOT NULL CHECK (everyday_cents >= 0),
                mortgage_cents INTEGER NOT NULL CHECK (mortgage_cents >= 0),
                mortgage_end_age INTEGER NOT NULL CHECK (mortgage_end_age BETWEEN 0 AND 120),
                health_pre65_cents INTEGER NOT NULL CHECK (health_pre65_cents >= 0),
                health_65plus_cents INTEGER NOT NULL CHECK (health_65plus_cents >= 0),
                health_growth_bp INTEGER NOT NULL CHECK (health_growth_bp BETWEEN 0 AND 10000),
                social_security_cents INTEGER NOT NULL CHECK (social_security_cents >= 0),
                social_security_age INTEGER NOT NULL
                  CHECK (social_security_age BETWEEN 0 AND 120),
                tax_rate_bp INTEGER NOT NULL CHECK (tax_rate_bp BETWEEN 0 AND 9999),
                savings_outside_cents INTEGER NOT NULL CHECK (savings_outside_cents >= 0),
                savings_401k_cents INTEGER NOT NULL CHECK (savings_401k_cents >= 0),
                return_working_bp INTEGER NOT NULL CHECK (return_working_bp BETWEEN 0 AND 10000),
                return_retired_bp INTEGER NOT NULL CHECK (return_retired_bp BETWEEN 0 AND 10000),
                plan_through_age INTEGER NOT NULL CHECK (plan_through_age BETWEEN 0 AND 120),
                target_age INTEGER NOT NULL CHECK (target_age BETWEEN 0 AND 120),
                price_year INTEGER NOT NULL CHECK (price_year BETWEEN 1900 AND 9999)
              );
              DELETE FROM setting WHERE key = 'retirement.annual_salary'",
        data: None,
    },
    Migration {
        version: 30,
        // A plan's amounts are read as today's dollars, so the year they were
        // typed in has no reader.
        sql: "ALTER TABLE retirement_plan DROP COLUMN price_year",
        data: None,
    },
    Migration {
        version: 31,
        // What a stored plan is raised by, and the year its amounts are from.
        // A plan from before either was read as today's dollars, so it takes
        // the year this arm runs in, and a rate its owner can change. The
        // year's default only fills the column until the `UPDATE`, since
        // SQLite adds a column with a constant one alone.
        sql: "ALTER TABLE retirement_plan ADD COLUMN inflation_bp INTEGER NOT NULL DEFAULT 250
                CHECK (inflation_bp BETWEEN 0 AND 10000);
              ALTER TABLE retirement_plan ADD COLUMN as_of_year INTEGER NOT NULL DEFAULT 1900
                CHECK (as_of_year BETWEEN 1900 AND 9999);
              UPDATE retirement_plan
                SET as_of_year = CAST(strftime('%Y', 'now', 'localtime') AS INTEGER)",
        data: None,
    },
];

/// Arm 27's data half: the three fixed splits become the list's first three
/// rows, with every profile's share of each and the destination its setting
/// names. The columns and settings they are read out of are then dropped.
///
/// A fresh database has the seeded `Default` profile and no destination set,
/// so it gets three withdrawals.
fn seed_splits(conn: &Connection) -> Result<()> {
    // Name, share column, destination column, the table that column
    // references, destination setting, and whether it is the Fund source.
    const SPLITS: [(&str, &str, &str, &str, &str, bool); 3] = [
        (
            "Future Housing",
            "future_housing_bp",
            "goal_id",
            "goal",
            "planning.goal.down_payment_id",
            false,
        ),
        (
            "Retirement",
            "retirement_bp",
            "account_id",
            "account",
            "planning.account.retirement_id",
            false,
        ),
        (
            "Investment",
            "investment_bp",
            "account_id",
            "account",
            "planning.account.investment_id",
            true,
        ),
    ];
    for (sort, (name, share, column, table, key, fund_source)) in (0_i64..).zip(SPLITS) {
        let destination = split_destination(conn, key, table)?;
        conn.execute(
            &format!(
                "INSERT INTO split (name, sort, {column}, fund_source) VALUES (?1, ?2, ?3, ?4)"
            ),
            (name, sort, destination, fund_source),
        )?;
        conn.execute(
            &format!(
                "INSERT INTO split_share (split_profile_id, split_id, bp)
                 SELECT id, ?1, {share} FROM split_profile"
            ),
            [conn.last_insert_rowid()],
        )?;
    }
    for (_, share, _, _, key, _) in SPLITS {
        conn.execute(
            &format!("ALTER TABLE split_profile DROP COLUMN {share}"),
            [],
        )?;
        conn.execute("DELETE FROM setting WHERE key = ?1", [key])?;
    }
    Ok(())
}

/// The row of `table` that `key` names, or `None` where the key is unset.
///
/// Refuses a value naming no row, by key: read as unset, it would turn that
/// split's money into a withdrawal without a word. The chain's own reference
/// check would catch a dangling id too, but can only name the tables.
fn split_destination(conn: &Connection, key: &str, table: &str) -> Result<Option<i64>> {
    let stored: Option<String> = conn
        .query_row("SELECT value FROM setting WHERE key = ?1", [key], |r| {
            r.get(0)
        })
        .optional()?;
    let Some(stored) = stored else {
        return Ok(None);
    };
    let id: i64 = stored
        .parse()
        .map_err(|_| anyhow!("setting {key} is not an integer: {stored:?}"))?;
    let exists: bool = conn.query_row(
        &format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE id = ?1)"),
        [id],
        |r| r.get(0),
    )?;
    ensure!(
        exists,
        "setting {key} names {table} {id}, which is not there"
    );
    Ok(Some(id))
}

/// Arm 23's data half: the three stored splits become the one active
/// profile, and the keys go.
///
/// Every database gets the row, a fresh one included, because the waterfall
/// reads the active profile and has no default of its own to fall back on.
/// An unset key takes the default the waterfall used for it when it was a
/// setting. An unparsable one takes that default too, which is a departure
/// from arm 19 leaving such a value to be refused by key: there the key
/// survived the arm and `setting::get` could go on refusing it, where this arm
/// deletes the key, so the only alternatives are a default or an error that
/// stops every screen opening over one Planning figure. The default is drawn
/// on the Split block, where a wrong share is in plain view. A share outside
/// `0..=100` predates the rules that refuse one and is clamped, for the same
/// reason: the table's `CHECK` would otherwise refuse to open the database.
fn seed_split_profile(conn: &Connection) -> Result<()> {
    const KEYS: [(&str, i64); 3] = [
        ("planning.split_down_payment_pct", 3_000),
        ("planning.split_retirement_pct", 2_000),
        ("planning.split_investment_pct", 1_000),
    ];
    let mut shares = [0_i64; 3];
    for (share, (key, default)) in shares.iter_mut().zip(KEYS) {
        let stored: Option<String> = conn
            .query_row("SELECT value FROM setting WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?;
        *share = stored
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(default)
            .clamp(0, 10_000);
    }
    conn.execute(
        "INSERT INTO split_profile (name, future_housing_bp, retirement_bp, investment_bp, active)
         VALUES ('Default', ?1, ?2, ?3, 1)",
        shares,
    )?;
    for (key, _) in KEYS {
        conn.execute("DELETE FROM setting WHERE key = ?1", [key])?;
    }
    Ok(())
}

/// Arm 19's data half: every stored Planning percentage, whole percent to
/// basis points.
///
/// A fresh install replaying the chain holds none of the keys, so the loop
/// finds nothing and the arm is where it should be.
fn rescale_planning_percentages(conn: &Connection) -> Result<()> {
    const KEYS: [&str; 4] = [
        "planning.bill_payment_pct",
        "planning.split_down_payment_pct",
        "planning.split_retirement_pct",
        "planning.split_investment_pct",
    ];
    for key in KEYS {
        let stored: Option<String> = conn
            .query_row("SELECT value FROM setting WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?;
        let Some(percent) = stored.and_then(|v| v.parse::<i64>().ok()) else {
            continue;
        };
        let Some(bp) = percent.checked_mul(100) else {
            continue;
        };
        conn.execute(
            "UPDATE setting SET value = ?2 WHERE key = ?1",
            (key, bp.to_string()),
        )?;
    }
    Ok(())
}

/// The last thing to tell an owner whose database this build will not open.
///
/// A rebuild is a way out only where the build has an importer, and both
/// paths that name it are ones where the owner is already stuck: handing them
/// `mm import` on a build whose binary has no such subcommand spends the only
/// instruction they get on a command that cannot run.
#[cfg(feature = "import")]
const REMEDY: &str =
    "delete the file and re-run `mm import <workbook>`, then re-enter the recurring transactions";
#[cfg(not(feature = "import"))]
const REMEDY: &str = "delete the file and rebuild it with a build carrying the `import` feature, \
     then re-enter the recurring transactions";

/// This build's schema, which `finance-utils`' `sqlite::migrate` brings a
/// database up to.
///
/// The chain runs with foreign keys off and `pragma_foreign_key_check` in
/// their place, because an arm that rebuilds a table drops one three others
/// hold `REFERENCES` to. What an arm loses by that is `ON DELETE CASCADE`:
/// `allocation`'s is the one the schema declares, so **an arm that means to
/// delete a parent deletes the children itself**, in its own SQL, above the
/// parent.
pub(super) const DATABASE: Schema = Schema {
    baseline: SCHEMA,
    seed: "",
    chain: MIGRATIONS,
    remedy: Some(REMEDY),
};

/// The version this build's chain leaves a database at, for the tests that
/// assert a database came out at the right one.
#[cfg(test)]
pub(super) const SCHEMA_VERSION: i64 = DATABASE.head();

/// Bring `conn` up to this build's schema, for the tests that hold a bare
/// `Connection`.
#[cfg(test)]
pub(super) fn run(conn: &Connection) -> Result<()> {
    jluszcz_finance_utils::sqlite::migrate(conn, &DATABASE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Datelike;

    /// Run `chain` over `baseline` as this build would, for a test that
    /// stops the real chain partway or drives a synthetic one.
    fn apply(conn: &Connection, baseline: &str, chain: &[Migration]) -> Result<()> {
        jluszcz_finance_utils::sqlite::migrate(
            conn,
            &Schema {
                baseline,
                chain,
                ..DATABASE
            },
        )
    }

    fn version(conn: &Connection) -> i64 {
        conn.query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap()
    }

    /// The first arm with rows of its own to put right, so the first that can
    /// be wrong about an existing database rather than only about a fresh one.
    /// Driven through the real baseline and the real chain: the database is
    /// brought to the version just below the arm, given the row an owner's
    /// database would be holding, and then taken the rest of the way.
    ///
    /// Found by version rather than by index, so appending arm 7 does not
    /// quietly turn this into a test of arm 6 and 7 together.
    #[test]
    fn the_arm_retiring_pay_period_days_clears_it_from_an_existing_database() {
        const RETIRED_AT: i64 = 6;
        let at = MIGRATIONS
            .iter()
            .position(|arm| arm.version == RETIRED_AT)
            .expect("the arm that retires pay.period_days");

        let conn = Connection::open_in_memory().unwrap();
        apply(&conn, SCHEMA, &MIGRATIONS[..at]).unwrap();
        conn.execute(
            "INSERT INTO setting (key, value) VALUES ('pay.period_days', '14')",
            [],
        )
        .unwrap();

        apply(&conn, SCHEMA, MIGRATIONS).unwrap();

        let left: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM setting WHERE key = 'pay.period_days'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0, "the retired key outlived the arm that retires it");
    }

    /// A split stored as whole percent before the Planning percentages were
    /// basis points has to come out of the arm meaning the same share, or a
    /// stored `30` reads as 0.30% and Goals takes nearly everything. A value
    /// that was never an integer is left exactly as it was, so `setting::get`
    /// goes on refusing it by key rather than reading a rescaled `0`.
    #[test]
    fn the_arm_rescaling_the_planning_percentages_keeps_each_share() {
        const RESCALED_AT: i64 = 19;
        let at = MIGRATIONS
            .iter()
            .position(|arm| arm.version == RESCALED_AT)
            .expect("the arm that rescales the Planning percentages");

        let conn = Connection::open_in_memory().unwrap();
        apply(&conn, SCHEMA, &MIGRATIONS[..at]).unwrap();
        conn.execute_batch(
            "INSERT INTO setting (key, value) VALUES
               ('planning.bill_payment_pct', '40'),
               ('planning.split_down_payment_pct', '30'),
               ('planning.split_retirement_pct', '+020'),
               ('planning.split_investment_pct', 'ten'),
               ('tax.rate_bp', '625')",
        )
        .unwrap();

        // Through this arm and no further: a later arm moves the three
        // splits out of `setting` altogether.
        apply(&conn, SCHEMA, &MIGRATIONS[..=at]).unwrap();

        let value = |key: &str| -> String {
            conn.query_row("SELECT value FROM setting WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .unwrap()
        };
        assert_eq!(value("planning.bill_payment_pct"), "4000");
        assert_eq!(value("planning.split_down_payment_pct"), "3000");
        assert_eq!(
            value("planning.split_retirement_pct"),
            "2000",
            "a form `setting::get` read as 20 is rescaled as 20"
        );
        assert_eq!(value("planning.split_investment_pct"), "ten");
        assert_eq!(value("tax.rate_bp"), "625", "a key the arm never named");
    }

    /// The arm moving the splits into `split_profile`, against a database
    /// holding them as settings: the shares arrive as the `Default` profile,
    /// active, and the keys are gone so nothing can go on reading them.
    #[test]
    fn the_split_profile_arm_seeds_default_from_the_stored_splits_and_drops_the_keys() {
        let conn = at_split_profile_arm(
            "('planning.split_down_payment_pct', '1050'),
             ('planning.split_retirement_pct', '2050'),
             ('planning.split_investment_pct', '6900')",
        );
        assert_eq!(
            seeded(&conn),
            ("Default".to_string(), 1_050, 2_050, 6_900, 1)
        );
        let left: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM setting WHERE key LIKE 'planning.split_%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
    }

    /// A share the form and the import would both have refused can still sit
    /// in a database written before either rule, and the table's `CHECK`
    /// would refuse to hold it -- so the arm clamps rather than leaving the
    /// owner a database that will not open.
    #[test]
    fn a_stored_split_outside_a_share_is_clamped_rather_than_failing_the_open() {
        let conn = at_split_profile_arm(
            "('planning.split_down_payment_pct', '15000'),
             ('planning.split_retirement_pct', '-600')",
        );
        assert_eq!(seeded(&conn), ("Default".to_string(), 10_000, 0, 1_000, 1));
    }

    /// A database brought to just below the split-profile arm, given `rows`
    /// of `setting`, then taken through that arm and no further: a later one
    /// moves the shares into a table of their own.
    fn at_split_profile_arm(rows: &str) -> Connection {
        const SPLIT_PROFILE_AT: i64 = 23;
        let at = MIGRATIONS
            .iter()
            .position(|arm| arm.version == SPLIT_PROFILE_AT)
            .expect("the arm that adds split_profile");
        let conn = Connection::open_in_memory().unwrap();
        apply(&conn, SCHEMA, &MIGRATIONS[..at]).unwrap();
        conn.execute_batch(&format!("INSERT INTO setting (key, value) VALUES {rows}"))
            .unwrap();
        apply(&conn, SCHEMA, &MIGRATIONS[..=at]).unwrap();
        conn
    }

    /// A database brought to just below the split arm, given `rows`, then
    /// taken through that arm and no further.
    fn at_split_arm(rows: &str) -> (Connection, Result<()>) {
        const SPLIT_AT: i64 = 27;
        let at = MIGRATIONS
            .iter()
            .position(|arm| arm.version == SPLIT_AT)
            .expect("the arm that adds split");
        let conn = Connection::open_in_memory().unwrap();
        apply(&conn, SCHEMA, &MIGRATIONS[..at]).unwrap();
        conn.execute_batch(rows).unwrap();
        let applied = apply(&conn, SCHEMA, &MIGRATIONS[..=at]);
        (conn, applied)
    }

    /// Name, goal, account and Fund source flag of every split, in order.
    fn splits(conn: &Connection) -> Vec<(String, Option<i64>, Option<i64>, bool)> {
        conn.prepare("SELECT name, goal_id, account_id, fund_source FROM split ORDER BY sort")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    /// One profile's shares, in split order.
    fn shares_of(conn: &Connection, profile: &str) -> Vec<i64> {
        conn.prepare(
            "SELECT bp FROM split_share
               JOIN split ON split.id = split_id
               JOIN split_profile ON split_profile.id = split_profile_id
              WHERE split_profile.name = ?1 ORDER BY split.sort",
        )
        .unwrap()
        .query_map([profile], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
    }

    #[test]
    fn the_split_arm_carries_every_profiles_shares_and_each_destination() {
        let (conn, applied) = at_split_arm(
            "INSERT INTO account (id, code, name, kind, grp)
               VALUES (7, 'SAV', 'Rainy Day', 'cash', 'savings'),
                      (9, 'BKR', 'Brokerage', 'cash', 'savings');
             INSERT INTO goal (id, name, container_account_id, base_cents)
               VALUES (5, 'Vacation', 7, 100000);
             INSERT INTO split_profile (name, future_housing_bp, retirement_bp, investment_bp)
               VALUES ('Maxed', 1000, 4000, 2000);
             INSERT INTO setting (key, value) VALUES
               ('planning.goal.down_payment_id', '5'),
               ('planning.account.retirement_id', '7'),
               ('planning.account.investment_id', '9')",
        );
        applied.unwrap();
        assert_eq!(
            splits(&conn),
            [
                ("Future Housing".to_string(), Some(5), None, false),
                ("Retirement".to_string(), None, Some(7), false),
                ("Investment".to_string(), None, Some(9), true),
            ]
        );
        assert_eq!(shares_of(&conn, "Default"), [3_000, 2_000, 1_000]);
        assert_eq!(shares_of(&conn, "Maxed"), [1_000, 4_000, 2_000]);
    }

    #[test]
    fn the_split_arm_drops_the_share_columns_and_the_three_destination_settings() {
        let (conn, applied) = at_split_arm(
            "INSERT INTO account (id, code, name, kind, grp)
               VALUES (7, 'SAV', 'Rainy Day', 'cash', 'savings');
             INSERT INTO goal (id, name, container_account_id, base_cents)
               VALUES (5, 'Vacation', 7, 100000);
             INSERT INTO setting (key, value) VALUES
               ('planning.goal.down_payment_id', '5'),
               ('planning.account.retirement_id', '7'),
               ('planning.account.investment_id', '7'),
               ('planning.goal.housing_id', '5')",
        );
        applied.unwrap();
        let read = |sql: &str| -> Vec<String> {
            let mut stmt = conn.prepare(sql).unwrap();
            let rows = stmt.query_map([], |r| r.get(0)).unwrap();
            rows.collect::<rusqlite::Result<_>>().unwrap()
        };
        assert_eq!(
            read("SELECT name FROM pragma_table_info('split_profile') ORDER BY cid"),
            ["id", "name", "active"]
        );
        assert_eq!(
            read("SELECT key FROM setting WHERE key LIKE 'planning.%_id'"),
            ["planning.goal.housing_id"],
            "a key the arm never named stays"
        );
    }

    #[test]
    fn the_split_arm_gives_a_fresh_database_three_withdrawals() {
        let (conn, applied) = at_split_arm("");
        applied.unwrap();
        assert_eq!(
            splits(&conn),
            [
                ("Future Housing".to_string(), None, None, false),
                ("Retirement".to_string(), None, None, false),
                ("Investment".to_string(), None, None, true),
            ]
        );
        assert_eq!(shares_of(&conn, "Default"), [3_000, 2_000, 1_000]);
    }

    /// Dropping the setting instead would turn that split's money into a
    /// withdrawal without a word.
    #[test]
    fn the_split_arm_refuses_a_destination_naming_a_row_that_is_gone() {
        for key in [
            "planning.goal.down_payment_id",
            "planning.account.retirement_id",
            "planning.account.investment_id",
        ] {
            for value in ["999", "gone"] {
                let (conn, applied) = at_split_arm(&format!(
                    "INSERT INTO setting (key, value) VALUES ('{key}', '{value}')"
                ));
                let err = format!("{:#}", applied.unwrap_err());
                assert!(err.contains(key), "{value}: {err}");
                assert_eq!(version(&conn), 26, "the database is left as it was");
            }
        }
    }

    fn seeded(conn: &Connection) -> (String, i64, i64, i64, i64) {
        conn.query_row(
            "SELECT name, future_housing_bp, retirement_bp, investment_bp, active \
               FROM split_profile",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap()
    }

    #[test]
    fn every_arm_declares_the_version_its_position_gives_it() {
        DATABASE.check_versions().unwrap();
    }

    /// The real chain rather than the synthetic one, because this arm renames
    /// a column that existing rows carry values in: what matters is that the
    /// values are still there afterwards, under the new name and under the
    /// reading `taxed = 0` gives them.
    ///
    /// `MIGRATIONS[..2]` is where a database written by the previous build
    /// sits -- the head of a two-arm chain is version 3.
    #[test]
    fn arm_four_renames_the_goal_column_and_leaves_every_goal_untaxed() {
        let conn = Connection::open_in_memory().unwrap();
        apply(&conn, SCHEMA, &MIGRATIONS[..2]).unwrap();
        assert_eq!(version(&conn), 3);
        conn.execute(
            "INSERT INTO account (id, code, name, kind, grp)
             VALUES (1, 'SAV', 'Rainy Day', 'cash', 'savings')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO goal (id, name, container_account_id, goal_cents)
             VALUES (1, 'Couch', 1, 106500)",
            [],
        )
        .unwrap();

        apply(&conn, SCHEMA, MIGRATIONS).unwrap();

        assert_eq!(version(&conn), SCHEMA_VERSION);
        let (base, taxed): (i64, i64) = conn
            .query_row("SELECT base_cents, taxed FROM goal WHERE id = 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(base, 106_500, "the figure did not survive the rename");
        assert_eq!(
            taxed, 0,
            "an existing goal already holds its target, so it is not taxed"
        );
    }

    /// The real chain again, because what this arm adds is a constraint on
    /// rows an existing database already holds: a code differing from one
    /// there only in case has to stop being insertable, and one differing in
    /// more than case has to go on being inserted.
    #[test]
    fn arm_five_makes_a_code_unique_within_its_kind_whatever_its_case() {
        let conn = Connection::open_in_memory().unwrap();
        apply(&conn, SCHEMA, &MIGRATIONS[..3]).unwrap();
        conn.execute(
            "INSERT INTO account (id, code, name, kind, grp)
             VALUES (1, 'CHK', 'Everyday', 'cash', 'checking')",
            [],
        )
        .unwrap();

        apply(&conn, SCHEMA, MIGRATIONS).unwrap();

        assert_eq!(version(&conn), SCHEMA_VERSION);
        let clash = conn.execute(
            "INSERT INTO account (id, code, name, kind, grp)
             VALUES (2, 'chk', 'Everyday Again', 'cash', 'checking')",
            [],
        );
        assert!(
            clash.is_err(),
            "two codes differing only in case name one account"
        );
        // The same code under the other kind is what the index is keyed on
        // two columns to allow: one bank is both a checking account and the
        // card drawn on it.
        conn.execute(
            "INSERT INTO account (id, code, name, kind, grp)
             VALUES (3, 'chk', 'Everyday Card', 'credit', 'credit')",
            [],
        )
        .unwrap();
    }

    /// The whole chain, then every account column read back through the
    /// types rather than as raw SQL: `from_row`'s indices, `AccountColor`
    /// and `InterestPolicy`'s round trips, and the `CHECK` lists behind
    /// them, against the schema a migrated database actually has.
    ///
    /// It does **not** exercise the rebuild's copy, and is not the test that
    /// would catch a botched one: `open_in_memory` has already run the
    /// chain, so `apply` returns at the head-version check and no arm
    /// executes. `the_account_rebuild_carries_an_existing_row_across` below
    /// is what brings a database to version 11 and makes arm 12 do its work.
    #[test]
    fn a_migrated_database_reads_every_account_column_back() {
        use crate::db::account::{self, AccountColor, InterestPolicy, Kind};

        let db = crate::db::open_in_memory().unwrap();
        let id = account::insert(&db, "SAV", "Rainy Day", Kind::Cash, 3, None).unwrap();
        account::set_color(&db, id, Some(AccountColor::ALL[2])).unwrap();
        account::set_interest_policy(&db, id, InterestPolicy::ProRata).unwrap();

        // Replay the whole chain against the database that already holds the
        // row. `open_in_memory` has already run it, so the rebuild is being
        // asked to be a no-op here rather than to run twice.
        crate::db::migration::run(&db.conn).unwrap();

        let account = account::get(&db, id).unwrap();
        assert_eq!(
            account.id, id,
            "the row id moved, and three tables reference it"
        );
        assert_eq!(account.code, "SAV");
        assert_eq!(account.name, "Rainy Day");
        assert_eq!(account.sort, 3);
        assert_eq!(account.color, Some(AccountColor::ALL[2]));
        assert_eq!(account.group, account::Group::Savings);
        assert_eq!(
            account::interest_policy(&db, id).unwrap(),
            InterestPolicy::ProRata
        );
    }

    #[test]
    fn only_a_closed_goal_may_be_marked_back_to_checking() {
        let conn = Connection::open_in_memory().unwrap();
        apply(&conn, SCHEMA, MIGRATIONS).unwrap();
        conn.execute_batch(
            "INSERT INTO account (id, code, name, kind, grp)
             VALUES (4, 'SAV', 'Rainy Day', 'cash', 'savings');
             INSERT INTO goal (id, name, container_account_id, base_cents, closed)
             VALUES (1, 'Couch', 4, 100000, 0), (2, 'Rug', 4, 100000, 1);",
        )
        .unwrap();
        let mark = |id: i64| {
            conn.execute(
                "UPDATE goal SET back_to_checking = '2026-08-12' WHERE id = ?1",
                [id],
            )
        };
        let refused = mark(1).unwrap_err().to_string();
        assert!(refused.contains("CHECK constraint failed"), "{refused}");
        assert_eq!(mark(2).unwrap(), 1);
    }

    /// The whole point of running the chain with the enforcement off is that
    /// the rows three tables point at survive a rebuild of the table they
    /// point at. A child row is what would be lost -- or orphaned -- if the
    /// copy carried an id the children do not name.
    #[test]
    fn a_goal_still_names_its_container_after_the_account_rebuild() {
        let at = MIGRATIONS
            .iter()
            .position(|arm| arm.version == 12)
            .expect("the arm that rebuilds account");

        let conn = Connection::open_in_memory().unwrap();
        apply(&conn, SCHEMA, &MIGRATIONS[..at]).unwrap();
        conn.execute(
            "INSERT INTO account (id, code, name, kind, grp)
             VALUES (4, 'SAV', 'Rainy Day', 'cash', 'savings')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO goal (id, name, container_account_id, base_cents)
             VALUES (1, 'Couch', 4, 106500)",
            [],
        )
        .unwrap();

        apply(&conn, SCHEMA, MIGRATIONS).unwrap();

        let container: i64 = conn
            .query_row(
                "SELECT container_account_id FROM goal WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(container, 4, "the goal lost the container it names");
        let named: i64 = conn
            .query_row("SELECT count(*) FROM account WHERE id = 4", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(named, 1, "the container the goal names is gone");
    }

    /// The same rebuild against a database that is actually *at* the version
    /// below it, which is the only shape the copy is ever really exercised
    /// in: a fresh database takes the arm over an empty table and would pass
    /// whatever the `SELECT` list said.
    #[test]
    fn the_account_rebuild_carries_an_existing_row_across() {
        const REBUILT_AT: i64 = 12;
        let at = MIGRATIONS
            .iter()
            .position(|arm| arm.version == REBUILT_AT)
            .expect("the arm that rebuilds account");

        let conn = Connection::open_in_memory().unwrap();
        apply(&conn, SCHEMA, &MIGRATIONS[..at]).unwrap();
        conn.execute(
            "INSERT INTO account (id, code, name, kind, grp, sort, interest_policy, color)
             VALUES (7, 'SAV', 'Rainy Day', 'cash', 'savings', 3, 'pro_rata', 'violet')",
            [],
        )
        .unwrap();

        apply(&conn, SCHEMA, MIGRATIONS).unwrap();

        assert_eq!(version(&conn), SCHEMA_VERSION);
        let row: (
            i64,
            String,
            String,
            String,
            String,
            i64,
            String,
            String,
            Option<String>,
        ) = conn
            .query_row(
                "SELECT id, code, name, kind, grp, sort, interest_policy, color, tax_treatment
                 FROM account WHERE id = 7",
                [],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(
            row,
            (
                7,
                "SAV".to_string(),
                "Rainy Day".to_string(),
                "cash".to_string(),
                "savings".to_string(),
                3,
                "pro_rata".to_string(),
                "violet".to_string(),
                None
            )
        );
        // The index goes with the table it was built on, so the rebuild has
        // to put it back -- and it is what `account::by_code`'s case-folding
        // rests on.
        let clash = conn.execute(
            "INSERT INTO account (id, code, name, kind, grp)
             VALUES (8, 'sav', 'Rainy Day Again', 'cash', 'savings')",
            [],
        );
        assert!(
            clash.is_err(),
            "account_code_kind did not survive the rebuild"
        );
    }

    /// A part stored as whole percent before arm 20 has to come out of it
    /// meaning the same share, or a stored `20` reads as 0.20%; and the
    /// rebuild has to carry every other column across with it.
    #[test]
    fn the_arm_rescaling_the_tax_free_part_keeps_each_share() {
        const RESCALED_AT: i64 = 20;
        let at = MIGRATIONS
            .iter()
            .position(|arm| arm.version == RESCALED_AT)
            .expect("the arm that rescales the tax-free part");

        let conn = Connection::open_in_memory().unwrap();
        apply(&conn, SCHEMA, &MIGRATIONS[..at]).unwrap();
        conn.execute_batch(
            "INSERT INTO account
               (id, code, name, kind, grp, sort, color, tax_treatment, retirement,
                tax_free_percent, tax_free_cents)
             VALUES
               (3, 'RET', 'Long Haul', 'investment', 'investment', 2, 'teal',
                'tax_deferred', 1, 20, NULL),
               (4, 'BRK', 'Holdings', 'investment', 'investment', 3, NULL,
                'taxable', 0, NULL, 500000)",
        )
        .unwrap();

        apply(&conn, SCHEMA, MIGRATIONS).unwrap();

        assert_eq!(version(&conn), SCHEMA_VERSION);
        let row = |id: i64| -> (i64, Option<String>, String, i64, Option<i64>, Option<i64>) {
            conn.query_row(
                "SELECT sort, color, tax_treatment, retirement, tax_free_bp, tax_free_cents
                 FROM account WHERE id = ?1",
                [id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                },
            )
            .unwrap()
        };
        assert_eq!(
            row(3),
            (
                2,
                Some("teal".into()),
                "tax_deferred".into(),
                1,
                Some(2_000),
                None
            )
        );
        assert_eq!(row(4), (3, None, "taxable".into(), 0, None, Some(500_000)));
        let clash = conn.execute(
            "INSERT INTO account (id, code, name, kind, grp, tax_treatment)
             VALUES (5, 'ret', 'Long Haul Again', 'investment', 'investment', 'taxable')",
            [],
        );
        assert!(
            clash.is_err(),
            "account_code_kind did not survive the rebuild"
        );
    }

    /// Version 29 is where a stored plan starts, `price_year` included.
    #[test]
    fn a_plan_already_stored_takes_an_inflation_rate_and_the_year_it_is_migrated_in() {
        let conn = Connection::open_in_memory().unwrap();
        let at = MIGRATIONS.iter().position(|m| m.version == 29).unwrap();
        apply(&conn, SCHEMA, &MIGRATIONS[..=at]).unwrap();
        conn.execute_batch(
            "INSERT INTO retirement_plan VALUES \
             (1, 1, 1, 60, 1, 1, 1, 1, 68, 1, 1, 1, 1, 1, 90, 60, 2026)",
        )
        .unwrap();
        apply(&conn, SCHEMA, MIGRATIONS).unwrap();
        let took: (i64, i64) = conn
            .query_row(
                "SELECT inflation_bp, as_of_year FROM retirement_plan",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let this_year = i64::from(chrono::Local::now().year());
        assert_eq!(took, (250, this_year));
    }

    #[test]
    fn the_fund_table_is_gone_after_the_chain() {
        let db = crate::db::open_in_memory().unwrap();
        let count: i64 = db
            .conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'fund'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 0, "the fund table survived the migration chain");
    }
}
