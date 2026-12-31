// The main window: one document, one grid.
//
// What is here is the window itself — the widget, the state it holds, the
// actions everything else is reached through, and what the window says about
// the document. The rest is next door: `cursor` for where the keyboard is,
// `files` for where the document comes from and goes, `recent` for the files
// that have been open here before, `showing` for which rows the grid is showing
// and in what order, `menus` for the menus, and `place` for handing the file to
// something outside the window.
//
// Author: David M. Anderson
// Built with AI assistance (Claude, Anthropic)

mod cursor;
mod files;
mod filters;
mod menus;
mod place;
mod recent;
mod selection;
mod showing;
mod watch;

use std::cell::{Cell, OnceCell, RefCell};

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::{gettext, ngettext};
use gtk::gio;
use gtk::glib;

use comma::document::{Dialect, Document, Extent};
use comma::filter::{Filters, Step};

use crate::application::CommaApplication;
use crate::config::APP_ID;
use crate::grid::{self, Edited, Gutter, RowModel};
use crate::shortcuts;
use crate::translatable;

use cursor::Cursor;
use files::{Format, Task};
use menus::{PRESETS, preset, reading_menu, save_menu};
use place::Tool;
use recent::Recent;
use selection::Columns;
use watch::{Adrift, Stamp};

pub use cursor::key_for;

/// Which way into the file an operation reaches. It is what the operation is
/// addressed by, and it is what decides which handle offers it: the row numbers
/// down the side offer the rows, the headings across the top offer the columns,
/// and a cell offers both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Axis {
    Row,
    Column,
}

/// One thing that can be done to the shape of the file.
///
/// Everything about an operation is here: the action it is reached through, the
/// words every menu offers it in, the axis it is addressed by, and what it does.
/// Four menus are built from this table, so a seventh operation is one line
/// rather than an errand around the source.
#[derive(Debug, Clone, Copy)]
struct Operation {
    name: &'static str,
    label: &'static str,
    axis: Axis,
    /// Takes the row or the column, whichever the axis says, and says how much
    /// of the file it moved so the grid can redraw that much and no more.
    change: fn(&mut Document, usize) -> Extent,
    /// Whether the row or column has to already exist for this to mean
    /// anything. Inserting a row is the one that does not: a file every row has
    /// been taken out of has none to point at, and would otherwise be a file no
    /// row could ever be put back into.
    needs_cell: bool,
    /// Whether it names a place next to another row rather than the row itself,
    /// which only means something while the grid is showing the file in the
    /// file's own order.
    ///
    /// Above and below are the two words a sort or a search takes the meaning
    /// out of. Sorted, the row a new one is put next to is somewhere else on
    /// screen, and a blank row sorts to whichever end blanks go to rather than
    /// to where it was asked for. Searched, it does not match and is not shown
    /// at all. Deleting a row survives both, because "this row" means the same
    /// thing in any order, and so do all the columns, which nothing here sorts
    /// or hides.
    needs_file_order: bool,
    on_selection: Option<OnSelection>,
}

#[derive(Debug, Clone, Copy)]
struct OnSelection {
    change: fn(&mut Document, &[usize]) -> Extent,
    label: fn(u32) -> String,
}

const STRUCTURE: [Operation; 6] = [
    Operation {
        name: "insert-row-above",
        label: translatable("Insert Row Above"),
        axis: Axis::Row,
        change: |document, row| document.insert_row(row),
        needs_cell: false,
        needs_file_order: true,
        on_selection: None,
    },
    Operation {
        name: "insert-row-below",
        label: translatable("Insert Row Below"),
        axis: Axis::Row,
        // Below the last row is the end of the file, and below the row of a
        // file with no rows is the same place.
        change: |document, row| document.insert_row((row + 1).min(document.row_count())),
        needs_cell: false,
        needs_file_order: true,
        on_selection: None,
    },
    Operation {
        name: "delete-row",
        label: translatable("Delete Row"),
        axis: Axis::Row,
        change: |document, row| document.delete_row(row),
        needs_cell: true,
        needs_file_order: false,
        on_selection: Some(OnSelection {
            change: |document, rows| document.delete_rows(rows),
            label: |rows| {
                ngettext("Delete %d Row", "Delete %d Rows", rows).replace("%d", &rows.to_string())
            },
        }),
    },
    Operation {
        name: "insert-column-before",
        label: translatable("Insert Column Before"),
        axis: Axis::Column,
        change: |document, column| document.insert_column(column),
        needs_cell: true,
        needs_file_order: false,
        on_selection: None,
    },
    Operation {
        name: "insert-column-after",
        label: translatable("Insert Column After"),
        axis: Axis::Column,
        change: |document, column| document.insert_column(column + 1),
        needs_cell: true,
        needs_file_order: false,
        on_selection: None,
    },
    Operation {
        name: "delete-column",
        label: translatable("Delete Column"),
        axis: Axis::Column,
        change: |document, column| document.delete_column(column),
        needs_cell: true,
        needs_file_order: false,
        on_selection: Some(OnSelection {
            change: |document, columns| document.delete_columns(columns),
            label: |columns| {
                ngettext("Delete %d Column", "Delete %d Columns", columns)
                    .replace("%d", &columns.to_string())
            },
        }),
    },
];

/// What an action that acts on a row or a column is given when it names none:
/// wherever the cursor is.
///
/// The headings are why such an action takes a target at all. A menu on a heading
/// is GTK's own, popped without asking us first, so it cannot move the cursor into
/// the column it belongs to on the way up — it has to say which column it means.
/// Everywhere else the cursor has already been moved and there is nothing to say.
///
/// A number with a spare value in it rather than the maybe type this wants,
/// because GTK puts a window's actions on the session bus and D-Bus has no
/// maybe: an action typed `mu` brings the window down as it is being exported.
const AT_CURSOR: i32 = -1;

type ActionEntry = gio::ActionEntry<CommaWindow>;

/// An action that is given nothing.
fn action(name: &str, run: impl Fn(&CommaWindow) + 'static) -> ActionEntry {
    ActionEntry::builder(name)
        .activate(move |window: &CommaWindow, _, _| run(window))
        .build()
}

/// An action that is given something to act on, whose type is the one it is
/// declared under.
fn action_on<T: StaticVariantType + FromVariant>(
    name: &str,
    run: impl Fn(&CommaWindow, T) + 'static,
) -> ActionEntry {
    ActionEntry::builder(name)
        .parameter_type(Some(&*T::static_variant_type()))
        .activate(move |window: &CommaWindow, _, target| {
            if let Some(target) = target.and_then(T::from_variant) {
                run(window, target);
            }
        })
        .build()
}

/// An action that is on or off, and starts off.
fn toggle(name: &str, change: impl Fn(&CommaWindow, bool) + 'static) -> ActionEntry {
    ActionEntry::builder(name)
        .state(false.to_variant())
        .change_state(move |window: &CommaWindow, action, state| {
            let Some(state) = state else { return };
            action.set_state(state);

            if let Some(on) = state.get::<bool>() {
                change(window, on);
            }
        })
        .build()
}

mod imp {
    use super::*;

    #[derive(Debug, gtk::CompositeTemplate)]
    #[template(resource = "/com/excelano/Comma/gtk/window.ui")]
    pub struct CommaWindow {
        #[template_child]
        pub window_title: TemplateChild<adw::WindowTitle>,
        #[template_child]
        pub stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub column_view: TemplateChild<gtk::ColumnView>,
        /// The table's scrolled window, which holds the adjustment the grid is
        /// moved by.
        #[template_child]
        pub table: TemplateChild<gtk::ScrolledWindow>,
        /// The row numbers, which hold the table rather than sit beside it: they
        /// are drawn against the rows it has laid out, so they have to be laid
        /// out after it.
        #[template_child]
        pub gutter: TemplateChild<Gutter>,
        /// The table's horizontal scrollbar, which is under both halves because
        /// that is where a spreadsheet puts it.
        #[template_child]
        pub across: TemplateChild<gtk::Scrollbar>,
        #[template_child]
        pub open_button: TemplateChild<adw::SplitButton>,
        /// The popover under the arrow beside Open, and what is in it.
        #[template_child]
        pub recents: TemplateChild<gtk::Popover>,
        #[template_child]
        pub recent_search: TemplateChild<gtk::SearchEntry>,
        #[template_child]
        pub recent_list: TemplateChild<gtk::ListBox>,
        /// What the list says when it has nothing to show, which is one of two
        /// things depending on why.
        #[template_child]
        pub recents_message: TemplateChild<gtk::Label>,
        /// The file each row of that list stands for, in the order the rows
        /// were put there. Searching hides rows rather than moving them, so a
        /// row's place in the box is its place here.
        pub recents_shown: RefCell<Vec<Recent>>,
        #[template_child]
        pub save_button: TemplateChild<adw::SplitButton>,
        #[template_child]
        pub menu_button: TemplateChild<gtk::MenuButton>,
        #[template_child]
        pub dialect_button: TemplateChild<gtk::MenuButton>,
        #[template_child]
        pub search_bar: TemplateChild<gtk::SearchBar>,
        #[template_child]
        pub search_entry: TemplateChild<gtk::SearchEntry>,
        #[template_child]
        pub replacement: TemplateChild<gtk::Entry>,
        /// Where something that has just happened is said, over the grid.
        #[template_child]
        pub toasts: TemplateChild<adw::ToastOverlay>,
        /// Where something the file is doing is said, until it stops.
        #[template_child]
        pub banner: TemplateChild<adw::Banner>,
        /// The bar that says which conditions the columns are being held to,
        /// and the box the chips saying so are put in.
        #[template_child]
        pub filter_bar: TemplateChild<gtk::Box>,
        #[template_child]
        pub chips: TemplateChild<gtk::Box>,
        pub rows: RowModel,
        /// The rows as the view has them, which is the document's rows put
        /// through whatever the user has asked to see. Hiding rows and putting
        /// them in another order are views of the file and change nothing about
        /// it until they are asked to.
        pub shown: gtk::FilterListModel,
        pub sorted: gtk::SortListModel,
        pub selection: gtk::MultiSelection,
        pub anchor: Cell<Option<u32>>,
        /// The columns selected, which the view has no notion of: it selects
        /// rows and nothing else.
        pub columns: RefCell<Columns>,
        /// What is being searched for. Empty means nothing is.
        pub needle: RefCell<String>,
        /// What each column is being held to, at most one condition apiece.
        /// Empty means every row the search leaves is shown.
        pub filters: RefCell<Filters>,
        /// The file the document was read from, and the one Save writes back
        /// to.
        pub file: RefCell<Option<gio::File>>,
        /// What that file looked like when Comma last read or wrote it. What
        /// it looks like now is compared against this to tell somebody else's
        /// write from our own.
        pub stamp: RefCell<Option<Stamp>>,
        /// Watches the file for writes made anywhere else. None when there is
        /// no file, or when the filesystem will not be watched.
        pub monitor: RefCell<Option<gio::FileMonitor>>,
        /// Whether a look at the file is already coming. One write arrives as
        /// several events and is worth one look.
        pub settling: Cell<bool>,
        /// What the banner is saying, so that it is not set to what it already
        /// says.
        pub adrift: Cell<Option<Adrift>>,
        /// The cell the user last put the keyboard on, as a row and a column of
        /// the document. Rows and columns are added and removed here. It
        /// outlives the focus that set it, so that reaching for a menu does not
        /// count as pointing somewhere else.
        pub current: Cell<Option<Cursor>>,
        /// The widget the keyboard was on before anything took it away without
        /// being asked to. Taking hold of a column does that: GTK hands the
        /// focus to the view to drag one, and where it was is the only thing
        /// that says where to put it back.
        pub was_focused: RefCell<glib::WeakRef<gtk::Widget>>,
        /// Which column the grid was sorted by before the sorter last changed,
        /// which is the only way to tell a heading clicked a third time from
        /// one clicked for the first.
        pub previous_sort: Cell<Option<(usize, gtk::SortType)>>,
        /// The menus the right button opens, each made the first time it is
        /// asked for and then moved to wherever it is asked for next. A cell
        /// offers both halves; a row number offers only the rows.
        pub cell_menu: OnceCell<gtk::PopoverMenu>,
        pub row_menu: OnceCell<gtk::PopoverMenu>,
        /// Whether the first record being read as titles is still Comma's guess
        /// rather than the user's answer. A guess is made again when the
        /// delimiter changes, since it was a guess about other columns; an
        /// answer stands, since it was about this file.
        pub header_is_a_guess: Cell<bool>,
        pub settings: gio::Settings,
    }

    impl Default for CommaWindow {
        fn default() -> Self {
            Self {
                window_title: TemplateChild::default(),
                stack: TemplateChild::default(),
                column_view: TemplateChild::default(),
                table: TemplateChild::default(),
                gutter: TemplateChild::default(),
                across: TemplateChild::default(),
                open_button: TemplateChild::default(),
                recents: TemplateChild::default(),
                recent_search: TemplateChild::default(),
                recent_list: TemplateChild::default(),
                recents_message: TemplateChild::default(),
                recents_shown: RefCell::default(),
                save_button: TemplateChild::default(),
                menu_button: TemplateChild::default(),
                dialect_button: TemplateChild::default(),
                search_bar: TemplateChild::default(),
                search_entry: TemplateChild::default(),
                replacement: TemplateChild::default(),
                toasts: TemplateChild::default(),
                banner: TemplateChild::default(),
                filter_bar: TemplateChild::default(),
                chips: TemplateChild::default(),
                rows: RowModel::default(),
                shown: gtk::FilterListModel::default(),
                sorted: gtk::SortListModel::default(),
                selection: gtk::MultiSelection::new(None::<gio::ListModel>),
                anchor: Cell::default(),
                columns: RefCell::default(),
                needle: RefCell::default(),
                filters: RefCell::default(),
                file: RefCell::default(),
                stamp: RefCell::default(),
                monitor: RefCell::default(),
                settling: Cell::default(),
                adrift: Cell::default(),
                current: Cell::default(),
                was_focused: RefCell::default(),
                previous_sort: Cell::default(),
                cell_menu: OnceCell::default(),
                row_menu: OnceCell::default(),
                header_is_a_guess: Cell::default(),
                settings: gio::Settings::new(APP_ID),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CommaWindow {
        const NAME: &'static str = "CommaWindow";
        type Type = super::CommaWindow;
        type ParentType = adw::ApplicationWindow;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for CommaWindow {
        fn constructed(&self) {
            self.parent_constructed();

            let window = self.obj();
            window.bind_window_state();
            window.setup_actions();

            self.shown.set_model(Some(&self.rows));
            // A search runs over every cell of the file, so it is spread across
            // frames rather than done between one keystroke and the next.
            self.shown.set_incremental(true);
            self.sorted.set_model(Some(&self.shown));
            self.sorted.set_sorter(self.column_view.sorter().as_ref());
            self.selection.set_model(Some(&self.sorted));
            self.column_view.set_model(Some(&self.selection));
            window.setup_selection();
            window.share_scrolling();

            // Which column the grid is sorted by decides whether there is an
            // order worth writing to the file, and whether a row can be put
            // above another one at all.
            if let Some(sorter) = self.column_view.sorter() {
                sorter.connect_changed(glib::clone!(
                    #[weak]
                    window,
                    move |_, _| window.sorting_changed()
                ));
            }

            window.show_primary_menu();
            self.save_button.set_menu_model(Some(&save_menu()));
            self.dialect_button.set_menu_model(Some(&reading_menu()));
            // The banner offers one thing, and only when there is something to
            // offer: reading the file again.
            self.banner.connect_button_clicked(glib::clone!(
                #[weak]
                window,
                move |_| {
                    ActionGroupExt::activate_action(&window, "reload", None);
                }
            ));

            // The one thing about resizing a column that GTK leaves to
            // whoever is using it: the last column's right edge.
            grid::setup_resize(&self.column_view);
            grid::setup_headings(&self.column_view);

            window.setup_recents();
            window.setup_search();
            window.setup_filters();
            window.setup_navigation();
            window.watch_focus();
        }

        /// A popover is parented to the widget it opens over rather than held
        /// as its child, so nothing takes these two down with the window. Left
        /// alone they outlive the view they point at, which GTK says so on the
        /// way out.
        fn dispose(&self) {
            for menu in [self.cell_menu.get(), self.row_menu.get()]
                .into_iter()
                .flatten()
            {
                menu.unparent();
            }
        }
    }

    impl WidgetImpl for CommaWindow {}

    impl WindowImpl for CommaWindow {
        /// Nothing unsaved leaves without being asked about first.
        fn close_request(&self) -> glib::Propagation {
            if !self.obj().is_modified() {
                return self.parent_close_request();
            }

            self.obj().confirm_discard(|window| window.destroy());
            glib::Propagation::Stop
        }
    }

    impl ApplicationWindowImpl for CommaWindow {}
    impl AdwApplicationWindowImpl for CommaWindow {}
}

glib::wrapper! {
    pub struct CommaWindow(ObjectSubclass<imp::CommaWindow>)
        @extends gtk::Widget, gtk::Window, gtk::ApplicationWindow, adw::ApplicationWindow,
        @implements gio::ActionGroup, gio::ActionMap, gtk::Accessible, gtk::Buildable,
                    gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
}

impl CommaWindow {
    pub fn new(application: &CommaApplication) -> Self {
        glib::Object::builder()
            .property("application", application)
            .build()
    }

    /// Window geometry survives a restart, as GNOME apps are expected to do.
    fn bind_window_state(&self) {
        let settings = &self.imp().settings;
        settings.bind("window-width", self, "default-width").build();
        settings
            .bind("window-height", self, "default-height")
            .build();
        settings.bind("window-maximized", self, "maximized").build();
    }

    fn setup_actions(&self) {
        let mut entries = vec![
            action("open", Self::choose_file),
            // The arrow beside Open, as something that can be asked for rather
            // than only clicked. Same reason as `edit` below: anything driving
            // Comma from outside the window reaches it by name or not at all.
            action("recent-files", |window| window.imp().recents.popup()),
            action("save", |window| {
                window.save();
            }),
            action("save-as", Self::save_as),
            action("reload", |window| {
                // The same question Open asks, for the same reason: reading the
                // file again is how edits that were never saved stop existing.
                window.confirm_discard(|window| {
                    if window.read_the_file_again().is_some() {
                        window.show_adrift(None);
                    }
                })
            }),
            // Opening the cell the cursor is on, as something that can be asked
            // for rather than only pressed. The keys that do it are the grid's
            // own and are bound to the table; this is the same act named, which
            // is what anything driving Comma from outside has to have.
            action("edit", |window| {
                window.edit_cell();
            }),
            action("undo", |window| window.step_history(Step::Undo)),
            action("redo", |window| window.step_history(Step::Redo)),
            toggle("find", |window, searching| {
                window.imp().search_bar.set_search_mode(searching);
                if searching {
                    window.imp().search_entry.grab_focus();
                }
            }),
            action("replace-all", Self::replace_all),
            action_on("filter-column", Self::filter_column),
            action("filter-to-value", Self::filter_to_value),
            action_on("clear-filter", Self::clear_filter),
            action("clear-filters", Self::clear_filters),
            action_on("move-cursor", |window, how: String| {
                window.move_cursor(&how)
            }),
            action_on("go-to", |window, (position, column): (u32, u32)| {
                window.go_to(position, column as usize);
            }),
            action_on("select-row", Self::select_row),
            action_on("select-to", |window, position| {
                window.select_to(position, 0)
            }),
            action_on("toggle-row", Self::toggle_row),
            action_on("select-columns-to", |window, column: u32| {
                window.select_columns_to(window.row_in_sight(), column as usize)
            }),
            action_on("toggle-column", |window, column: u32| {
                window.toggle_column(window.row_in_sight(), column as usize)
            }),
            action("select-all", |window| {
                window.select_all();
            }),
            action("clear-selection", |window| {
                window.clear_selection();
            }),
            action_on("cell-menu", |window, (x, y)| window.show_cell_menu(x, y)),
            action_on("row-menu", |window, (x, y)| window.show_row_menu(x, y)),
            action("open-containing-folder", Self::open_containing_folder),
            action("open-terminal", Self::open_terminal),
            action("shortcuts", shortcuts::present),
            action("commit-order", Self::commit_order),
            ActionEntry::builder("delimiter")
                .parameter_type(Some(glib::VariantTy::STRING))
                .state(PRESETS[0].0.to_variant())
                .change_state(|window: &Self, action, state| {
                    let Some(state) = state else { return };
                    action.set_state(state);

                    if let Some(dialect) = state.str().and_then(preset) {
                        window.read_again_as(dialect);
                    }
                })
                .build(),
            toggle("header", |window, header| {
                // Only the user reaches this. Setting the state directly, which
                // is how a guess is shown, does not come through here, so
                // arriving means the question has been answered.
                window.imp().header_is_a_guess.set(false);
                let was = window.cursor_to_restore();
                window.staying_put(|| {
                    window.imp().rows.set_header(header);
                    window.rebuild_columns();
                });
                if let Some(was) = was {
                    window.return_to_row(was);
                }
            }),
        ];
        entries.extend(
            Format::ALL.map(|format| action(format.action(), move |window| window.export(format))),
        );
        entries.extend(
            Tool::ALL.map(|tool| action(tool.action(), move |window| window.open_with(tool))),
        );
        entries.extend(STRUCTURE.map(|operation| {
            action_on(operation.name, move |window, at| {
                window.change_shape(&operation, at);
            })
        }));
        self.add_action_entries(entries);

        // Nearly everything needs a document to work on, and there is none yet.
        self.show_actions();
    }

    fn set_action_state(&self, name: &str, state: &glib::Variant) {
        if let Some(action) = self.lookup_action(name).and_downcast::<gio::SimpleAction>() {
            action.set_state(state);
        }
    }

    fn set_action_enabled(&self, name: &str, enabled: bool) {
        if let Some(action) = self.lookup_action(name).and_downcast::<gio::SimpleAction>() {
            action.set_enabled(enabled);
        }
    }

    /// Reads the document again under a different delimiter.
    ///
    /// It is read from itself rather than from the file. An untouched document
    /// writes back the bytes it was opened with, so for one that has not been
    /// edited this is the same as reading the file again; for one that has, the
    /// edits come across into whatever shape the new delimiter gives them.
    fn read_again_as(&self, dialect: Dialect) {
        let Some(current) = self.imp().rows.document() else {
            return;
        };
        let (bytes, modified) = {
            let current = current.borrow();
            if current.dialect() == dialect {
                return;
            }
            (current.to_bytes(), current.is_modified())
        };

        let mut document = Document::from_bytes(&bytes, dialect)
            .expect("these bytes came from a document that was read once already");
        if modified {
            // The edits came across; the history did not. What was undoable was
            // undoable in a shape the file no longer has.
            document.mark_modified();
        }

        // These are other columns than the ones the first record was judged
        // against, so it is judged again — unless the user has answered for
        // themselves since, in which case there is nothing left to guess.
        if self.imp().header_is_a_guess.get() {
            self.guess_header(&bytes, dialect);
        }

        self.show(document);
    }

    fn show(&self, document: Document) {
        let imp = self.imp();

        // The conditions were about the columns of another file, or of this one
        // read under a delimiter that gave it different ones. Either way there
        // is nothing left for them to be about.
        self.forget_filters();

        // A file starts at its beginning. The cursor is where an operation
        // lands, so leaving it undecided until the keyboard arrives would mean
        // a menu full of things greyed out on a file that is plainly there.
        imp.current.set(Cursor::default().held_by(&document));

        self.put_up(document);

        imp.dialect_button.set_visible(true);
        imp.stack.set_visible_child_name("grid");
    }

    fn put_up(&self, document: Document) {
        self.clear_columns();
        self.imp().rows.set_document(document);
        self.rebuild_columns();
        self.show_filters();
        self.show_dialect();
        self.show_state();
    }

    /// Puts the same file, read again, in front of the user — keeping what
    /// they had asked to see of it.
    ///
    /// The difference from `show` is what is kept rather than what is done. A
    /// different file arrives knowing nothing about the last one, but this is
    /// the file already on screen and the conditions, the sorting and the place
    /// the keyboard is were asked for about *these* columns. Throwing them away
    /// on every write would make watching a file somebody else is editing
    /// useless, which is what this is for.
    /// Says whether it had anything to tell the user, so that a reload which
    /// has already spoken for itself is not announced twice.
    fn show_again(&self, document: Document) -> bool {
        let imp = self.imp();

        // Unless the file came back narrower, in which case some of them are
        // about columns that are not there any more.
        let dropped = imp.filters.borrow_mut().clamp(document.column_count());
        if dropped {
            self.say(&gettext(
                "Reloaded. Some filters were on columns the file no longer has.",
            ));
        }

        // The row is what is held. Where that row now sits in the view is looked
        // up afterwards by `find_cursor_again`, once there is a view to look it
        // up in.
        let held = imp
            .current
            .get()
            .and_then(|cursor| cursor.held_by(&document));
        imp.current.set(held);

        self.staying_put(|| {
            self.put_up(document);
            self.find_cursor_again();
        });

        dropped
    }

    /// Rebuilds the columns by way of `rebuild` and leaves the table scrolled
    /// across to where it was.
    ///
    /// Rebuilding throws every column away and puts new ones up in its place,
    /// which drops the table to its left edge for the moment there are none, and
    /// a view rebuilt while the keyboard is inside it scrolls to wherever the
    /// keyboard is. On a wide file either one moves what the user was reading.
    fn staying_put(&self, rebuild: impl FnOnce()) {
        let across = self.imp().table.hadjustment().value();
        rebuild();

        // Once the columns have been measured. Before that the view is as wide
        // as it is going to be told to be, and putting the number back means
        // nothing.
        glib::idle_add_local_once(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move || window.imp().table.hadjustment().set_value(across)
        ));
    }

    /// Puts the horizontal scrollbar under both halves of the grid.
    ///
    /// It used to be out here because it had to be: while the numbers were a
    /// view of their own beside the table, a scrollbar inside the table took a
    /// strip off the bottom of one and not the other, and the two then disagreed
    /// about how much of the file a screen holds. There is one viewport now and
    /// that reason has gone, but a bar spanning the numbers as well is where a
    /// spreadsheet puts it, so it stays. A scrollbar of our own does not hide
    /// itself when there is nothing to scroll, which is the one thing it costs.
    fn share_scrolling(&self) {
        let imp = self.imp();
        let across = imp.table.hadjustment();
        imp.across.set_adjustment(Some(&across));
        across.connect_changed(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |_| window.show_across()
        ));
        self.show_across();
    }

    /// Shows the horizontal scrollbar while the table is wider than the window.
    fn show_across(&self) {
        let across = self.imp().table.hadjustment();
        self.imp()
            .across
            .set_visible(across.upper() > across.page_size());
    }

    /// Draws as much of the grid again as a change moved, and no more.
    fn apply(&self, extent: Extent, step: Step) {
        match extent {
            Extent::Record(row) => {
                let imp = self.imp();
                imp.rows.row_changed(row);
                if imp.rows.header() && row == 0 {
                    // That record is a set of column titles at the moment.
                    self.rebuild_columns();
                }
                self.show_state();
            }
            Extent::Columns { at, inserted } => {
                // The conditions are held by column number and columns have
                // just moved, so they follow it before anything reads them
                // again. Redrawing the grid is what reads them again.
                self.columns_moved(&at, inserted, step);
                self.clear_columns();
                self.reload();
            }
            Extent::Rows { at, gone, come } => self.reload_rows(at, gone, come),
            Extent::Shape => self.reload(),
        }
    }

    /// Redraws a splice of rows where it is, which keeps every row above it
    /// drawn and the grid where it was scrolled to.
    ///
    /// Two things a row change can do reach further than the splice and fall back
    /// to drawing the grid again. While the header is on, the first record is the
    /// column titles; and a row put into a file with no columns gives it one, as
    /// taking that row out again takes the column with it.
    fn reload_rows(&self, at: usize, gone: usize, come: usize) {
        let imp = self.imp();
        let Some(document) = imp.rows.document() else {
            return;
        };

        let had_columns = imp.column_view.columns().n_items() > 0;
        if imp.rows.header() && at == 0 || had_columns != document.borrow().has_columns() {
            return self.reload();
        }

        imp.gutter
            .set_digits(grid::gutter_digits(document.borrow().row_count()));
        imp.rows.rows_changed(at, gone, come);

        self.show_state();
    }

    /// Draws the whole grid again from the document, for changes that moved
    /// columns or that moved rows too far to describe.
    fn reload(&self) {
        self.imp().rows.reload();
        self.staying_put(|| self.rebuild_columns());

        // A chip names its column, and a reload is the one moment that name can
        // have changed underneath it.
        self.show_filters();
        self.show_state();
    }

    /// Puts up one column for each title, sorted as they were.
    fn rebuild_columns(&self) {
        let imp = self.imp();
        let Some(document) = imp.rows.document() else {
            return;
        };
        let document = document.borrow();
        let titles = self.column_titles(&document);
        imp.gutter
            .set_digits(grid::gutter_digits(document.row_count()));

        // Rebuilding the columns throws away the sorters with them, and with
        // those the arrow saying which column the grid is sorted by.
        let sorted_by = self.sorted_by();

        // The view holds the model both it and the gutter read, which is what a
        // cell asks which record it is showing.
        let Some(model) = imp.column_view.model() else {
            return;
        };
        grid::set_columns(
            &imp.column_view,
            &titles,
            &grid::Records::new(&model),
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                #[upgrade_or]
                false,
                move |column| window.imp().columns.borrow().contains(column)
            ),
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                move |edit| window.cell_edited(edit)
            ),
        );

        // Each heading offers what can be done to its own column. Left button
        // sorts, as it did; the other one asks.
        for column in 0..titles.len() {
            self.offer_column_menu(column);
        }
        self.show_selected_columns();

        if let Some((column, direction)) = sorted_by
            && column < titles.len()
        {
            self.sort_by(column, direction);
        }
    }

    /// What to head each column with: the header record if the grid is showing
    /// one, otherwise the spreadsheet letters. A header cell that is blank names
    /// nothing, so its column keeps its letter.
    fn column_titles(&self, document: &Document) -> Vec<String> {
        let header = self.imp().rows.header() && document.row_count() > 0;

        (0..document.column_count())
            .map(|column| {
                let title = if header {
                    document.value(0, column)
                } else {
                    ""
                };
                match title.is_empty() {
                    true => xaddr::col_to_letter(column),
                    false => title.to_owned(),
                }
            })
            .collect()
    }

    /// Takes what was typed into a cell. The document decides whether that is a
    /// change at all: retyping a value leaves the file exactly as it was.
    fn cell_edited(&self, edit: Edited) {
        let Some(document) = self.imp().rows.document() else {
            return;
        };
        document
            .borrow_mut()
            .set_value(edit.row, edit.column, edit.value);
        self.imp().rows.row_edited(edit.row);
        self.show_state();

        if edit.moving_on {
            // Enter finished the edit, so it also asks for the row below:
            // filling a column downwards is then one key per cell.
            self.move_cursor("down");
        }
    }

    fn step_history(&self, step: Step) {
        let Some(document) = self.imp().rows.document() else {
            return;
        };
        let was = self.cursor_to_restore();
        let moved = match step {
            Step::Redo => document.borrow_mut().redo(),
            _ => document.borrow_mut().undo(),
        };
        let Some(extent) = moved else {
            return;
        };

        self.apply(extent, step);
        self.follow_change(was);
    }

    /// Adds or removes a row or a column, at the one the menu named or at the
    /// cursor when it named none.
    fn change_shape(&self, operation: &Operation, at: i32) {
        let Some(document) = self.imp().rows.document() else {
            return;
        };

        // The action stays reachable from the session bus whatever the menus
        // are showing, so what the menus refuse is refused here too.
        if operation.needs_file_order && !self.showing_file_order() {
            return;
        }

        if let Some(on_selection) = operation.on_selection
            && at == AT_CURSOR
            && let Some((was, selected)) = self.selected(operation.axis)
        {
            self.clear_selection();
            let extent = (on_selection.change)(&mut document.borrow_mut(), &selected);
            self.apply(extent, Step::Change);
            self.follow_change(Some(was));
            return;
        }

        let index = match (usize::try_from(at), self.current_cell()) {
            (Ok(index), _) => index,
            (Err(_), Some((row, column))) => match operation.axis {
                Axis::Row => row,
                Axis::Column => column,
            },
            // Nothing to point at, so the operation happens where the file
            // begins.
            (Err(_), None) if !operation.needs_cell => 0,
            (Err(_), None) => return,
        };

        // A menu names something that was there when it opened, and the session
        // bus names whatever it likes. Taking away what is not there is nothing
        // at all, and neither is putting something past the end of the file.
        let reach = match operation.axis {
            Axis::Row => document.borrow().row_count(),
            Axis::Column => document.borrow().column_count(),
        };
        if index > reach || operation.needs_cell && index == reach {
            return;
        }

        // Read before the change, because redrawing the grid can move the focus
        // and the cursor follows the focus.
        let was = self.imp().current.get();
        let extent = (operation.change)(&mut document.borrow_mut(), index);
        self.apply(extent, Step::Change);
        self.follow_change(was);
    }

    /// What the window says about the document rather than shows of it: whether
    /// it has unsaved changes, and which actions have anything to do.
    fn show_state(&self) {
        self.show_title();
        self.show_actions();
    }

    fn show_actions(&self) {
        let imp = self.imp();
        let document = imp.rows.document();
        let open = document.is_some();
        let (undo, redo) = document.map_or((false, false), |document| {
            let document = document.borrow();
            (document.can_undo(), document.can_redo())
        });

        self.set_action_enabled("save", self.is_modified());
        self.set_action_enabled("save-as", open);
        // Reading it again needs a file to read, which a document typed into a
        // window that never opened one does not have.
        self.set_action_enabled("reload", imp.file.borrow().is_some());
        for format in Format::ALL {
            self.set_action_enabled(format.action(), open);
        }
        self.set_action_enabled("undo", undo);
        self.set_action_enabled("redo", redo);
        self.set_action_enabled("replace-all", !imp.needle.borrow().is_empty());
        // An order cannot be written down from a view that is not showing every
        // row it would put in order, and either a search or a filter can be why
        // it is not.
        self.set_action_enabled(
            "commit-order",
            self.sorted_by().is_some() && !self.hiding_rows(),
        );
        self.set_action_enabled("filter-column", open);
        self.set_action_enabled("clear-filter", open);
        self.set_action_enabled("clear-filters", !imp.filters.borrow().is_empty());

        self.show_the_way_out();
        self.show_reach();
    }

    /// Which of the ways out of the window have somewhere to go.
    ///
    /// Each asks for what it actually needs rather than for a file in general.
    /// Showing the folder goes through the portal and works wherever the file
    /// came from; a shell has to stand somewhere on this computer; and a tool
    /// has to be able to read the file it is handed, which is not true of every
    /// tool for every way of writing one.
    fn show_the_way_out(&self) {
        let file = self.imp().file.borrow().clone();
        self.set_action_enabled("open-containing-folder", file.is_some());
        self.set_action_enabled("open-terminal", self.folder_path().is_some());

        let readable = file.as_ref().and_then(gio::File::path).is_some();
        let dialect = self
            .imp()
            .rows
            .document()
            .map(|document| document.borrow().dialect());
        for tool in Tool::ALL {
            let reads = dialect.is_some_and(|dialect| tool.reads(dialect));
            self.set_action_enabled(tool.action(), readable && reads);
        }
    }

    /// Which row and column operations have somewhere to happen.
    ///
    /// Read again every time the cursor moves rather than only when the file
    /// changes, because what is reachable follows where you are.
    fn show_reach(&self) {
        let cell = self.current_cell().is_some();
        // Holding a column to the value in front of you needs a value in front
        // of you, and so does opening one to type in.
        self.set_action_enabled("filter-to-value", cell);
        self.set_action_enabled("edit", cell);
        let document = self.imp().rows.document().is_some();
        let file_order = self.showing_file_order();
        for operation in STRUCTURE {
            let somewhere = if operation.needs_cell { cell } else { document };
            let meaningful = file_order || !operation.needs_file_order;
            self.set_action_enabled(operation.name, somewhere && meaningful);
        }
    }

    /// The bullet in front of the name is what Apostrophe does, and what Comma
    /// does for the same reason: it is the one part of the window that is
    /// always on screen.
    fn show_title(&self) {
        let name = self.document_name();
        let title = if self.is_modified() {
            format!("• {name}")
        } else {
            name
        };

        self.imp().window_title.set_title(&title);
        self.set_title(Some(&title));
    }

    /// Says that something did not work, in a dialog titled by what Comma was
    /// trying to do at the time.
    fn report(&self, task: Task, message: &str) {
        let dialog = adw::AlertDialog::new(Some(&task.failed()), Some(message));
        dialog.add_response("close", &gettext("_Close"));
        dialog.present(Some(self));
    }
}
