// One row of the grid, as an object the view can hold on to.
//
// A Row is a position and a share in the document, not a copy of anything. Two
// Rows for the same position are interchangeable, which is what lets the model
// build them on demand and throw them away when the view scrolls past.
//
// Author: David M. Anderson
// Built with AI assistance (Claude, Anthropic)

use std::cell::{Cell, Ref, RefCell};
use std::cmp::Ordering;
use std::rc::Rc;

use gtk::glib;
use gtk::subclass::prelude::*;

use comma::document::Document;
use comma::value::SortKey;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Row {
        pub document: RefCell<Option<Rc<RefCell<Document>>>>,
        pub index: Cell<usize>,
        /// Where this row goes in a sort, and the column that was worked out
        /// for. Kept because a sort asks it of every row many times over.
        pub sort_key: RefCell<Option<(usize, SortKey)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Row {
        const NAME: &'static str = "CommaRow";
        type Type = super::Row;
    }

    impl ObjectImpl for Row {}
}

glib::wrapper! {
    pub struct Row(ObjectSubclass<imp::Row>);
}

impl Row {
    pub(super) fn new(document: Rc<RefCell<Document>>, index: usize) -> Self {
        let row: Self = glib::Object::new();
        row.imp().document.replace(Some(document));
        row.imp().index.set(index);
        row
    }

    pub(super) fn move_to(&self, index: usize) {
        self.imp().index.set(index);
    }

    /// For a row whose record is no longer in the file.
    pub(super) fn let_go(&self) {
        self.imp().document.replace(None);
    }

    /// Which record of the file this is, counting from zero, which is how the
    /// document is addressed.
    pub fn index(&self) -> usize {
        self.imp().index.get()
    }

    /// What the gutter shows. Files are counted from one everywhere a person
    /// will read the number, including in every other tool that opens them.
    pub fn number(&self) -> usize {
        self.imp().index.get() + 1
    }

    /// How this row and another are ordered by one of their columns.
    pub(super) fn compare(&self, other: &Self, column: usize) -> Ordering {
        self.sort_key(column).compare(&other.sort_key(column))
    }

    pub(super) fn forget_sort_key(&self) {
        self.imp().sort_key.replace(None);
    }

    fn sort_key(&self, column: usize) -> Ref<'_, SortKey> {
        let kept = &self.imp().sort_key;
        if !matches!(*kept.borrow(), Some((of, _)) if of == column) {
            let key = SortKey::new(&self.value(column));
            kept.replace(Some((column, key)));
        }
        Ref::map(kept.borrow(), |kept| {
            &kept.as_ref().expect("it was filled in just now").1
        })
    }

    pub fn value(&self, column: usize) -> String {
        let imp = self.imp();
        match imp.document.borrow().as_ref() {
            Some(document) => document.borrow().value(imp.index.get(), column).to_owned(),
            None => String::new(),
        }
    }
}
