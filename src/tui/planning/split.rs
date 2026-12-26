//! The split modal: adding a split to the list, or editing one's name and what
//! the active profile gives it.

use crate::db::SplitId;
use crate::db::split::Split;
use crate::rate::BasisPoints;
use crate::tui::Label;
use crate::tui::form::{Field, Focused, FormFields, next_in, parse_percent};
use crate::tui::widget::{field_stack, render_fields};
use anyhow::Result;
use ratatui::Frame;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SplitField {
    Name,
    Share,
}

impl SplitField {
    pub const ORDER: [SplitField; 2] = [SplitField::Name, SplitField::Share];

    pub fn label(self) -> &'static str {
        match self {
            SplitField::Name => "Name",
            SplitField::Share => "Percent",
        }
    }
}

/// What the form holds once its text parses. Whether the name is free and the
/// share fits beside the others is the database's to say, so the caller asks.
#[derive(Debug, PartialEq, Eq)]
pub struct SplitEdit {
    pub name: String,
    pub share: BasisPoints,
}

/// Adding or editing one split. Backs `a` on a split or on Goals, and `e` on a
/// split.
#[derive(Debug)]
pub struct SplitForm {
    /// `Some` when editing an existing split, `None` when adding one.
    pub editing: Option<SplitId>,
    pub focus: SplitField,
    name: Field,
    share: Field,
}

impl SplitForm {
    pub fn add() -> SplitForm {
        SplitForm {
            editing: None,
            focus: SplitField::Name,
            name: Field::default(),
            share: Field::default(),
        }
    }

    /// Opens on the share, which is edited far more often than the name.
    pub fn edit(split: &Split, share: BasisPoints) -> SplitForm {
        SplitForm {
            editing: Some(split.id),
            focus: SplitField::Share,
            name: Field::given(split.name.clone()),
            share: Field::given(share.exact_percent()),
        }
    }

    pub fn title(&self) -> &'static str {
        match self.editing {
            Some(_) => "Edit split — Tab field · Enter save · Esc cancel",
            None => "Add split — Tab field · Enter save · Esc cancel",
        }
    }

    pub fn display(&self, field: SplitField) -> Label {
        Label::plain(match field {
            SplitField::Name => crate::demo::text(self.name.value()).into_owned(),
            SplitField::Share => self.share.value().to_string(),
        })
    }

    pub fn commit(&self) -> Result<SplitEdit> {
        Ok(SplitEdit {
            name: self.name.value().trim().to_string(),
            share: parse_percent(self.share.value())?,
        })
    }
}

impl FormFields for SplitForm {
    fn move_focus(&mut self, step: isize) {
        self.focus = next_in(&SplitField::ORDER, self.focus, step);
    }

    fn focused(&mut self) -> Focused<'_> {
        Focused::Text(match self.focus {
            SplitField::Name => &mut self.name,
            SplitField::Share => &mut self.share,
        })
    }
}

pub fn render_split(frame: &mut Frame, form: &mut SplitForm) {
    let caret = form.caret();
    let lines = field_stack(
        &SplitField::ORDER,
        form.focus,
        caret,
        SplitField::label,
        |f| form.display(f),
        &[],
    );
    render_fields(frame, form.title(), lines);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::split::Destination;
    use crate::tui::form::char_key;

    fn typed(form: &mut SplitForm, text: &str) {
        for c in text.chars() {
            form.edit(char_key(c));
        }
    }

    #[test]
    fn a_new_split_opens_on_its_name_and_commits_what_was_typed() {
        let mut form = SplitForm::add();
        assert_eq!(form.focus, SplitField::Name);
        typed(&mut form, " Boat ");
        form.next_field();
        typed(&mut form, "12.5%");
        assert_eq!(
            form.commit().unwrap(),
            SplitEdit {
                name: "Boat".to_string(),
                share: BasisPoints(1_250),
            }
        );
    }

    #[test]
    fn a_split_opens_on_its_share_with_both_fields_filled() {
        let split = Split {
            id: SplitId(4),
            name: "Boat".to_string(),
            destination: Destination::Withdrawal,
            fund_source: false,
        };
        let form = SplitForm::edit(&split, BasisPoints(1_050));
        assert_eq!(form.editing, Some(SplitId(4)));
        assert_eq!(form.focus, SplitField::Share);
        assert_eq!(form.display(SplitField::Name).plain_text(), "Boat");
        assert_eq!(form.display(SplitField::Share).plain_text(), "10.5");
    }

    #[test]
    fn a_share_that_is_not_a_percentage_is_refused() {
        for junk in ["", "fifteen", "-15", "101", "10.125"] {
            let mut form = SplitForm::add();
            typed(&mut form, "Boat");
            form.next_field();
            typed(&mut form, junk);
            assert!(form.commit().is_err(), "{junk:?} was accepted");
        }
    }
}
