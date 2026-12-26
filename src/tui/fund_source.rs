//! Choosing the Fund source: the split whose line of the waterfall Funds
//! divides into purchases, or none of them. Backs `s` on Funds.
//!
//! A list for the reason [`super::destination`] is one: what is stored is the
//! id under the cursor, never a name. It has no search, being only as long as
//! the owner's own list of splits.

use super::cursor::{Cursor, Viewport};
use super::widget::centered;
use super::{Chrome, render_table};
use crate::db::SplitId;
use crate::db::split::Split;
use jluszcz_finance_utils::impl_scroll;
use ratatui::Frame;
use ratatui::layout::{Constraint, Margin};
use ratatui::widgets::{Block, Cell, Clear, Row};

/// The list, and where the cursor is in it.
pub struct Chooser {
    /// `None` leads: having no Fund source is a row to choose rather than an
    /// absence to back out into.
    choices: Vec<Option<Split>>,
    /// Which row of `choices` is the source now.
    current: usize,
    cursor: Cursor,
}

impl Chooser {
    /// `None`, then `splits` in the order given. It opens on the current
    /// source, so `Enter` straight away changes nothing.
    pub fn new(splits: &[Split]) -> Chooser {
        let choices: Vec<Option<Split>> = std::iter::once(None)
            .chain(splits.iter().cloned().map(Some))
            .collect();
        let current = choices
            .iter()
            .position(|choice| choice.as_ref().is_some_and(|split| split.fund_source))
            .unwrap_or(0);
        let mut cursor = Cursor::new();
        cursor.select(current);
        Chooser {
            choices,
            current,
            cursor,
        }
    }

    /// The split under the cursor, or `None` on the row that names none.
    pub fn selected(&self) -> Option<SplitId> {
        self.choices
            .get(self.cursor.index())?
            .as_ref()
            .map(|split| split.id)
    }
}

impl_scroll!(Chooser, choices);

const TITLE: &str = "Fund source — Enter choose · Esc cancel";

/// Returns the [`Viewport`] it drew.
pub(super) fn render(frame: &mut Frame, chooser: &Chooser) -> Viewport {
    let choices = &chooser.choices;
    let height = u16::try_from(choices.len() + 2).unwrap_or(u16::MAX);
    let area = centered(
        frame.area(),
        super::widget::FORM_WIDTH,
        height.min(frame.area().height.saturating_sub(4).max(3)),
    );
    frame.render_widget(Clear, area);
    frame.render_widget(Block::bordered().title(TITLE), area);

    let rows: Vec<Row> = choices
        .iter()
        .enumerate()
        .map(|(i, choice)| {
            Row::new(vec![
                Cell::from(match choice {
                    Some(split) => crate::demo::text(&split.name).into_owned(),
                    None => "None".to_string(),
                }),
                Cell::from(if i == chooser.current { "current" } else { "" }),
            ])
        })
        .collect();
    render_table(
        frame,
        area.inner(Margin::new(1, 1)),
        chooser,
        Chrome::bare(),
        &[Constraint::Min(20), Constraint::Length(10)],
        rows,
        choices.len(),
    )
}
