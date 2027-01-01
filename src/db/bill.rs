//! The `bill` table: the monthly recurring costs of `Planning!C6:E12`.
//!
//! Two categories rather than one list with a flag, because `calc::planning`
//! reports `housing_biweekly` and `other_bills_biweekly` separately and only
//! the first reaches `lines.current_housing`. The split is therefore
//! load-bearing, not presentation.

use super::{BillId, Db};
use crate::money::Cents;
use anyhow::{Context, Result, ensure};
use jluszcz_finance_utils::text_enum;
use rusqlite::{OptionalExtension, Row, params};

/// Which subtotal a bill belongs to.
///
/// The variants are exactly the schema's `CHECK (category IN (...))` list:
/// keep the two in step, or an insert that type-checks will fail against the
/// constraint.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Category {
    Housing,
    Other,
}

text_enum!(
    Category,
    "bill category",
    /// Both categories, for callers that must cover each.
    [
        Housing => "housing",
        Other => "other",
    ]
);

/// A bill to be recorded, before it has an id.
#[derive(Clone, Debug)]
pub struct NewBill {
    pub label: String,
    /// The monthly figure, as sheet column D holds it. The biweekly column is
    /// derived by `calc::biweekly` and never stored.
    pub cents: Cents,
    pub category: Category,
    pub sort: i64,
}

/// The editable half of a bill. `sort` is not a field here: [`reorder`] sets
/// it, and [`update`] derives it for a bill that changes category.
#[derive(Clone, Debug)]
pub struct BillEdit {
    pub label: String,
    pub cents: Cents,
    pub category: Category,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bill {
    pub id: BillId,
    pub label: String,
    pub cents: Cents,
    pub category: Category,
    pub sort: i64,
    /// Whether the Planning screen's Biweekly Expenses figure adds this bill
    /// up. The owner's mark, not the sheet's: no import writes it, and
    /// [`set_counts_as_expense`] is its one writer.
    pub counts_as_expense: bool,
}

// Column order is fixed by `select_bill!` below -- keep the two in sync.
fn from_row(row: &Row<'_>) -> rusqlite::Result<Bill> {
    let category: String = row.get(3)?;
    Ok(Bill {
        id: row.get(0)?,
        label: row.get(1)?,
        cents: Cents(row.get(2)?),
        category: category
            .parse()
            .expect("schema CHECK guarantees a valid category"),
        sort: row.get(4)?,
        counts_as_expense: row.get(5)?,
    })
}

/// A `SELECT` of the columns [`from_row`] reads, in the order it reads them,
/// with `$tail` appended. See [`crate::db`] for the idiom.
macro_rules! select_bill {
    ($tail:literal) => {
        concat!(
            "SELECT id, label, cents, category, sort, counts_as_expense FROM bill ",
            $tail
        )
    };
}

pub fn insert(db: &Db, bill: &NewBill) -> Result<BillId> {
    db.conn.execute(
        "INSERT INTO bill (label, cents, category, sort) VALUES (?1, ?2, ?3, ?4)",
        params![bill.label, bill.cents.0, bill.category.as_str(), bill.sort],
    )?;
    Ok(BillId(db.conn.last_insert_rowid()))
}

/// One category's bills, in the owner's order, which starts as the sheet's.
pub fn list(db: &Db, category: Category) -> Result<Vec<Bill>> {
    let mut stmt = db
        .conn
        .prepare(select_bill!("WHERE category = ?1 ORDER BY sort, id"))?;
    let rows = stmt.query_map(params![category.as_str()], from_row)?;
    super::collect_rows(rows)
}

/// Just the amounts, in the same order -- what `PlanInputs` takes.
pub fn amounts(db: &Db, category: Category) -> Result<Vec<Cents>> {
    Ok(list(db, category)?.into_iter().map(|b| b.cents).collect())
}

/// One bill by id. A missing bill is an error, not `None` -- the same
/// rule as [`super::account::get`]: an id read off another row is a foreign
/// key, and a dangling one is a corrupt database.
pub fn get(db: &Db, id: BillId) -> Result<Bill> {
    db.conn
        .query_row(select_bill!("WHERE id = ?1"), params![id], from_row)
        .optional()?
        .with_context(|| format!("no bill with id {id}"))
}

/// Where a newly added bill lands: at the end of its own category.
pub fn next_sort(db: &Db, category: Category) -> Result<i64> {
    let next: i64 = db.conn.query_row(
        "SELECT COALESCE(MAX(sort) + 1, 0) FROM bill WHERE category = ?1",
        params![category.as_str()],
        |r| r.get(0),
    )?;
    Ok(next)
}

/// A bill that changes category goes last in the new one, as an added bill
/// does: its `sort` is a place among the bills it left.
pub fn update(db: &Db, id: BillId, edit: &BillEdit) -> Result<()> {
    let stored = get(db, id)?;
    let sort = if stored.category == edit.category {
        stored.sort
    } else {
        next_sort(db, edit.category)?
    };
    let changed = db.conn.execute(
        "UPDATE bill SET label = ?2, cents = ?3, category = ?4, sort = ?5 WHERE id = ?1",
        params![id, edit.label, edit.cents.0, edit.category.as_str(), sort],
    )?;
    ensure!(changed == 1, "no bill with id {id}");
    Ok(())
}

/// Mark or unmark one bill as a biweekly expense, which is what `f` on the
/// Planning screen presses.
///
/// This column's one writer. It is deliberately not a field on [`BillEdit`],
/// for the reason `favorite` is not one on a goal's: the bill form has no box
/// for it, so an `e` that rewrote the whole row would clear a mark the owner
/// never touched.
pub fn set_counts_as_expense(db: &Db, id: BillId, counts: bool) -> Result<()> {
    let changed = db.conn.execute(
        "UPDATE bill SET counts_as_expense = ?2 WHERE id = ?1",
        params![id, counts],
    )?;
    ensure!(changed == 1, "no bill with id {id}");
    Ok(())
}

/// Moves a bill to `position` among its category's. [`super::renumber_sort`]
/// says where a position past the end lands.
pub fn reorder(db: &Db, id: BillId, position: usize) -> Result<()> {
    let category = get(db, id)?.category;
    db.transaction(|db| {
        let ordered: Vec<BillId> = list(db, category)?.into_iter().map(|b| b.id).collect();
        super::renumber_sort(db, "bill", &ordered, id, position)
    })
}

pub fn delete(db: &Db, id: BillId) -> Result<()> {
    let removed = db
        .conn
        .execute("DELETE FROM bill WHERE id = ?1", params![id])?;
    ensure!(removed == 1, "no bill with id {id}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    fn housing(label: &str, cents: i64, sort: i64) -> NewBill {
        NewBill {
            label: label.to_string(),
            cents: Cents::from_dollars(cents),
            category: Category::Housing,
            sort,
        }
    }

    fn other(label: &str, cents: i64, sort: i64) -> NewBill {
        NewBill {
            label: label.to_string(),
            cents: Cents::from_dollars(cents),
            category: Category::Other,
            sort,
        }
    }

    /// The workbook's whole bill block, in sheet order.
    fn seeded() -> db::Db {
        let db = db::open_in_memory().unwrap();
        insert(&db, &housing("Mortgage", 1_200, 0)).unwrap();
        insert(&db, &housing("HOA", 300, 1)).unwrap();
        insert(&db, &other("Plumber", 90, 0)).unwrap();
        insert(&db, &other("Phone", 60, 1)).unwrap();
        insert(&db, &other("Newspaper", 25, 2)).unwrap();
        insert(&db, &other("Coworking", 1_000, 3)).unwrap();
        db
    }

    #[test]
    fn category_as_str_and_from_str_round_trip() {
        for category in Category::ALL {
            assert_eq!(category.as_str().parse::<Category>().unwrap(), category);
        }
        assert!("rent".parse::<Category>().is_err());
    }

    /// The enum and the schema's `CHECK (category IN (...))` are two
    /// independent lists of the same two strings. A variant missing from the
    /// constraint type-checks and then fails at runtime.
    #[test]
    fn every_category_satisfies_the_schema_constraint() {
        let db = db::open_in_memory().unwrap();
        for category in Category::ALL {
            insert(
                &db,
                &NewBill {
                    label: "Anything".to_string(),
                    cents: Cents::from_dollars(1),
                    category,
                    sort: 0,
                },
            )
            .unwrap_or_else(|e| panic!("{category:?} is not in the schema's CHECK list: {e}"));
        }
    }

    /// Distinct values in every field, so a transposed `select_bill!` ordering
    /// cannot pass.
    #[test]
    fn insert_and_list_round_trip_every_field() {
        let db = db::open_in_memory().unwrap();
        let id = insert(&db, &housing("Mortgage", 1_200, 7)).unwrap();

        let found = get(&db, id).unwrap();
        assert_eq!(found.id, id);
        assert_eq!(found.label, "Mortgage");
        assert_eq!(found.cents, Cents::from_dollars(1_200));
        assert_eq!(found.category, Category::Housing);
        assert_eq!(found.sort, 7);
    }

    /// Housing and the other bills are two separate subtotals in the
    /// waterfall, and only the first reaches `lines.current_housing`. A
    /// `list` that leaked one into the other would move money between two
    /// transfer instructions.
    #[test]
    fn list_is_scoped_to_its_category_and_ordered_by_sort() {
        let db = seeded();
        let labels = |category| -> Vec<String> {
            list(&db, category)
                .unwrap()
                .into_iter()
                .map(|b| b.label)
                .collect()
        };
        assert_eq!(labels(Category::Housing), ["Mortgage", "HOA"]);
        assert_eq!(
            labels(Category::Other),
            ["Plumber", "Phone", "Newspaper", "Coworking"]
        );
    }

    /// `PlanInputs` takes bare amounts, in sheet order. These are
    /// `Planning!D7:D12`.
    #[test]
    fn amounts_are_the_column_d_figures_in_sheet_order() {
        let db = seeded();
        let d = Cents::from_dollars;
        assert_eq!(
            amounts(&db, Category::Housing).unwrap(),
            vec![d(1_200), d(300)]
        );
        assert_eq!(
            amounts(&db, Category::Other).unwrap(),
            vec![d(90), d(60), d(25), d(1_000)]
        );
    }

    #[test]
    fn amounts_of_a_database_with_no_bills_is_empty() {
        let db = db::open_in_memory().unwrap();
        assert!(amounts(&db, Category::Housing).unwrap().is_empty());
    }

    #[test]
    fn next_sort_is_one_past_the_last_bill_of_its_category() {
        let db = seeded();
        assert_eq!(next_sort(&db, Category::Housing).unwrap(), 2);
        assert_eq!(next_sort(&db, Category::Other).unwrap(), 4);

        let empty = db::open_in_memory().unwrap();
        assert_eq!(next_sort(&empty, Category::Housing).unwrap(), 0);
    }

    #[test]
    fn update_rewrites_the_label_amount_and_category() {
        let db = db::open_in_memory().unwrap();
        let id = insert(&db, &other("Coworking", 1_000, 3)).unwrap();

        update(
            &db,
            id,
            &BillEdit {
                label: "Office".to_string(),
                cents: Cents::from_dollars(900),
                category: Category::Housing,
            },
        )
        .unwrap();

        let found = get(&db, id).unwrap();
        assert_eq!(found.label, "Office");
        assert_eq!(found.cents, Cents::from_dollars(900));
        assert_eq!(found.category, Category::Housing);
    }

    #[test]
    fn a_bill_edited_within_its_category_keeps_its_place() {
        let db = seeded();
        let phone = list(&db, Category::Other).unwrap()[1].id;
        let edit = BillEdit {
            label: "Mobile".to_string(),
            cents: Cents::from_dollars(70),
            category: Category::Other,
        };
        update(&db, phone, &edit).unwrap();
        assert_eq!(list(&db, Category::Other).unwrap()[1].id, phone);
    }

    #[test]
    fn a_bill_edited_into_the_other_category_goes_last_there() {
        let db = seeded();
        let mortgage = list(&db, Category::Housing).unwrap()[0].id;
        let edit = BillEdit {
            label: "Mortgage".to_string(),
            cents: Cents::from_dollars(1_200),
            category: Category::Other,
        };
        update(&db, mortgage, &edit).unwrap();
        let others = list(&db, Category::Other).unwrap();
        assert_eq!(others.len(), 5);
        assert_eq!(others[4].id, mortgage);
    }

    #[test]
    fn reorder_moves_a_bill_within_its_category_and_leaves_the_other_alone() {
        let db = seeded();
        let labels = |category| -> Vec<String> {
            let bills = list(&db, category).unwrap().into_iter();
            bills.map(|b| b.label).collect()
        };
        let newspaper = list(&db, Category::Other).unwrap()[2].id;

        reorder(&db, newspaper, 0).unwrap();

        assert_eq!(
            labels(Category::Other),
            ["Newspaper", "Plumber", "Phone", "Coworking"]
        );
        assert_eq!(labels(Category::Housing), ["Mortgage", "HOA"]);
    }

    /// Nothing in the schema keeps two bills of a category off one `sort`.
    #[test]
    fn reorder_moves_a_bill_past_one_with_the_same_sort() {
        let db = db::open_in_memory().unwrap();
        let first = insert(&db, &other("Plumber", 90, 0)).unwrap();
        let second = insert(&db, &other("Phone", 60, 0)).unwrap();

        reorder(&db, second, 0).unwrap();

        let ids: Vec<BillId> = list(&db, Category::Other)
            .unwrap()
            .into_iter()
            .map(|b| b.id)
            .collect();
        assert_eq!(ids, [second, first]);
    }

    #[test]
    fn deleting_a_bill_removes_only_that_row() {
        let db = seeded();
        let plumber = list(&db, Category::Other).unwrap()[0].id;

        delete(&db, plumber).unwrap();

        let labels: Vec<String> = list(&db, Category::Other)
            .unwrap()
            .into_iter()
            .map(|b| b.label)
            .collect();
        assert_eq!(labels, ["Phone", "Newspaper", "Coworking"]);
        assert_eq!(list(&db, Category::Housing).unwrap().len(), 2);
    }

    /// A bill is a cost whatever else is true of it, so the column is not
    /// asking whether this row is an expense -- it is asking whether this row
    /// is one of the ones the Planning screen's Biweekly Expenses figure adds
    /// up. Nothing has been added up until the owner says so.
    #[test]
    fn a_bill_counts_as_no_expense_until_it_is_marked() {
        let db = db::open_in_memory().unwrap();
        let id = insert(&db, &housing("Mortgage", 1_200, 0)).unwrap();
        assert!(!get(&db, id).unwrap().counts_as_expense);

        set_counts_as_expense(&db, id, true).unwrap();
        assert!(get(&db, id).unwrap().counts_as_expense);

        set_counts_as_expense(&db, id, false).unwrap();
        assert!(!get(&db, id).unwrap().counts_as_expense);
    }

    /// `f` writes this column and nothing else does -- it is not a field on
    /// [`BillEdit`], for the reason `favorite` is not one on a goal's: the
    /// bill form has no box for it, so an `e` that wrote the whole row would
    /// clear a mark the owner never touched.
    #[test]
    fn set_counts_as_expense_is_that_columns_one_writer() {
        let db = db::open_in_memory().unwrap();
        let id = insert(&db, &other("Coworking", 1_000, 3)).unwrap();
        set_counts_as_expense(&db, id, true).unwrap();

        update(
            &db,
            id,
            &BillEdit {
                label: "Office".to_string(),
                cents: Cents::from_dollars(900),
                category: Category::Housing,
            },
        )
        .unwrap();
        assert!(get(&db, id).unwrap().counts_as_expense);
    }

    /// A silent no-op here would let the screen report a delete that did not
    /// happen, and the row would come back on the next reload.
    #[test]
    fn updating_or_deleting_a_missing_bill_is_an_error() {
        let db = db::open_in_memory().unwrap();
        assert!(delete(&db, BillId(999)).is_err());
        assert!(reorder(&db, BillId(999), 0).is_err());
        assert!(set_counts_as_expense(&db, BillId(999), true).is_err());
        assert!(
            update(
                &db,
                BillId(999),
                &BillEdit {
                    label: "Ghost".to_string(),
                    cents: Cents::ZERO,
                    category: Category::Other,
                },
            )
            .is_err()
        );
        assert!(get(&db, BillId(999)).is_err());
    }
}
