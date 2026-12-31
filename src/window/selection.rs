// Author: David M. Anderson
// Built with AI assistance (Claude, Anthropic)

use std::collections::BTreeSet;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::glib;

use crate::grid::{self, Row};

use super::cursor::Cursor;
use super::menus::{column_menu, primary_menu};
use super::{Axis, CommaWindow};

impl CommaWindow {
    pub(super) fn setup_selection(&self) {
        let rows = gtk::SignalListItemFactory::new();
        rows.connect_bind(|_, item| {
            if let Some(row) = item.downcast_ref::<gtk::ColumnViewRow>() {
                for on in [true, false] {
                    row.set_selectable(on);
                    row.set_activatable(on);
                }
            }
        });
        self.imp().column_view.set_row_factory(Some(&rows));

        self.imp().selection.connect_selection_changed(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |selection, _, _| {
                if selection.selection().is_empty() {
                    window.imp().anchor.set(None);
                } else {
                    window.clear_columns();
                }
                window.show_primary_menu();
                window.imp().gutter.queue_allocate();
            }
        ));
    }

    pub(super) fn select_row(&self, position: u32) {
        let imp = self.imp();
        if position >= imp.sorted.n_items() {
            return;
        }
        imp.selection.select_item(position, true);
        imp.anchor.set(Some(position));
        self.go_to(position, 0);
    }

    pub(super) fn select_to(&self, position: u32, column: usize) {
        let imp = self.imp();
        if position >= imp.sorted.n_items() {
            return;
        }
        let Some(anchor) = imp
            .anchor
            .get()
            .or_else(|| imp.current.get().map(|cursor| cursor.position))
        else {
            return self.select_row(position);
        };

        let (from, to) = (anchor.min(position), anchor.max(position));
        imp.selection.select_range(from, to - from + 1, true);
        imp.anchor.set(Some(anchor));
        self.go_to(position, column);
    }

    pub(super) fn toggle_row(&self, position: u32) {
        let imp = self.imp();
        if position >= imp.sorted.n_items() {
            return;
        }
        imp.anchor.set(Some(position));
        if imp.selection.is_selected(position) {
            imp.selection.unselect_item(position);
        } else {
            imp.selection.select_item(position, false);
        }
        self.go_to(position, 0);
    }

    pub(super) fn select_all(&self) -> bool {
        self.imp().selection.select_all()
    }

    pub(super) fn clear_selection(&self) -> bool {
        self.clear_rows() || self.clear_columns()
    }

    fn clear_rows(&self) -> bool {
        let selection = &self.imp().selection;
        !selection.selection().is_empty() && selection.unselect_all()
    }

    pub(super) fn clear_columns(&self) -> bool {
        let any = self.selected_column_count() > 0;
        if any {
            self.change_columns(|columns| *columns = Columns::default());
        }
        any
    }

    /// Selects every column from where the selection began to this one, and puts
    /// the keyboard in it at `position`.
    pub(super) fn select_columns_to(&self, position: u32, column: usize) {
        if grid::column_at(&self.imp().column_view, column).is_none() {
            return;
        }
        let from = self
            .imp()
            .current
            .get()
            .map_or(column, |cursor| cursor.column);
        self.change_columns(|columns| columns.extend_to(column, from));
        self.go_to(position, column);
    }

    pub(super) fn toggle_column(&self, position: u32, column: usize) {
        if grid::column_at(&self.imp().column_view, column).is_none() {
            return;
        }
        self.change_columns(|columns| columns.toggle(column));
        self.go_to(position, column);
    }

    /// The row the keyboard goes to when a heading is what was clicked. A heading
    /// is in sight wherever the table is scrolled to and the cursor's own row may
    /// not be, so this is the nearest row that is, and the table stays put.
    pub(super) fn row_in_sight(&self) -> u32 {
        let imp = self.imp();
        let position = imp.current.get().map_or(0, |cursor| cursor.position);
        grid::nearest_in_sight(&imp.column_view, position).unwrap_or(position)
    }

    /// Changes which columns are selected and shows it. Rows and columns are
    /// never selected at once, so that deleting the selection means one thing.
    fn change_columns(&self, change: impl FnOnce(&mut Columns)) {
        let imp = self.imp();
        let before = imp.columns.borrow().chosen.clone();
        change(&mut imp.columns.borrow_mut());

        let after = imp.columns.borrow().chosen.clone();
        if !after.is_empty() {
            self.clear_rows();
        }
        self.show_selected_columns();
        for &column in before.union(&after) {
            self.offer_column_menu(column);
        }
        self.show_primary_menu();
    }

    pub(super) fn show_selected_columns(&self) {
        let imp = self.imp();
        let columns = imp.columns.borrow();
        grid::show_selected_columns(&imp.column_view, |column| columns.contains(column));
    }

    /// Gives a heading its menu, which speaks for the selection when the heading
    /// is part of it and for its own column when it is not.
    pub(super) fn offer_column_menu(&self, column: usize) {
        let imp = self.imp();
        let selected = match imp.columns.borrow().contains(column) {
            true => self.selected_column_count(),
            false => 0,
        };
        if let Some(heading) = grid::column_at(&imp.column_view, column) {
            heading.set_header_menu(Some(&column_menu(column, selected)));
        }
    }

    pub(super) fn show_primary_menu(&self) {
        let menu = primary_menu(self.selected_row_count(), self.selected_column_count());
        self.imp().menu_button.set_menu_model(Some(&menu));
    }

    pub(super) fn selected_row_count(&self) -> u32 {
        self.imp().selection.selection().size() as u32
    }

    pub(super) fn selected_column_count(&self) -> u32 {
        self.imp().columns.borrow().chosen.len() as u32
    }

    /// What is selected along an axis, by its place in the file, and where the
    /// cursor belongs once that has gone: on whatever takes the first one's
    /// place. None when nothing is.
    pub(super) fn selected(&self, axis: Axis) -> Option<(Cursor, Vec<usize>)> {
        let cursor = self.imp().current.get().unwrap_or_default();
        match axis {
            Axis::Row => {
                let (position, rows) = self.selected_rows()?;
                Some((Cursor { position, ..cursor }, rows))
            }
            Axis::Column => {
                let columns = self.imp().columns.borrow();
                let column = *columns.chosen.first()?;
                let chosen = columns.chosen.iter().copied().collect();
                Some((Cursor { column, ..cursor }, chosen))
            }
        }
    }

    fn selected_rows(&self) -> Option<(u32, Vec<usize>)> {
        let imp = self.imp();
        let selected = imp.selection.selection();
        let (iter, first) = gtk::BitsetIter::init_first(&selected)?;
        let rows = std::iter::once(first)
            .chain(iter)
            .filter_map(|position| imp.sorted.item(position).and_downcast::<Row>())
            .map(|row| row.index())
            .collect();
        Some((first, rows))
    }
}

/// Which columns are selected, and the one a stretch of them is measured from.
#[derive(Debug, Default)]
pub struct Columns {
    chosen: BTreeSet<usize>,
    anchor: Option<usize>,
}

impl Columns {
    pub(super) fn contains(&self, column: usize) -> bool {
        self.chosen.contains(&column)
    }

    /// Selects every column from the anchor to this one and no others. `from`
    /// becomes the anchor when there is none yet.
    fn extend_to(&mut self, column: usize, from: usize) {
        let anchor = *self.anchor.get_or_insert(from);
        self.chosen = (anchor.min(column)..=anchor.max(column)).collect();
    }

    fn toggle(&mut self, column: usize) {
        if !self.chosen.remove(&column) {
            self.chosen.insert(column);
        }
        self.anchor = (!self.chosen.is_empty()).then_some(column);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chosen(columns: &Columns) -> Vec<usize> {
        columns.chosen.iter().copied().collect()
    }

    #[test]
    fn the_first_stretch_is_measured_from_where_the_cursor_was() {
        let mut columns = Columns::default();
        columns.extend_to(4, 2);
        assert_eq!(chosen(&columns), [2, 3, 4]);
    }

    #[test]
    fn a_stretch_keeps_its_starting_column_however_often_it_is_moved() {
        let mut columns = Columns::default();
        columns.extend_to(4, 2);
        columns.extend_to(3, 4);
        assert_eq!(chosen(&columns), [2, 3]);
        columns.extend_to(0, 3);
        assert_eq!(chosen(&columns), [0, 1, 2]);
    }

    #[test]
    fn toggling_adds_a_column_and_takes_it_away_again() {
        let mut columns = Columns::default();
        columns.toggle(3);
        columns.toggle(1);
        assert_eq!(chosen(&columns), [1, 3]);
        columns.toggle(3);
        assert_eq!(chosen(&columns), [1]);
    }

    #[test]
    fn a_stretch_after_toggling_is_measured_from_the_column_toggled() {
        let mut columns = Columns::default();
        columns.toggle(3);
        columns.extend_to(5, 0);
        assert_eq!(chosen(&columns), [3, 4, 5]);
    }

    #[test]
    fn toggling_the_last_one_away_forgets_where_a_stretch_began() {
        let mut columns = Columns::default();
        columns.toggle(3);
        columns.toggle(3);
        columns.extend_to(1, 0);
        assert_eq!(chosen(&columns), [0, 1]);
    }
}
