// Rows and columns coming and going.
//
// A structural change touches lines the user was not pointing at — that is what
// it is for — so what these tests measure is that it touches no more than it
// has to, and that undoing it puts the file back exactly.
//
// Author: David M. Anderson
// Built with AI assistance (Claude, Anthropic)

mod support;

use support::{dialect, load, read, visible};

use comma::document::{Dialect, Document, Extent};

/// The file a document would write, as text.
fn written(document: &Document) -> String {
    String::from_utf8(document.to_bytes()).expect("the corpus is UTF-8")
}

#[test]
fn a_row_inserted_above_is_blank_and_as_wide_as_the_table() {
    let mut document = load("plain.csv");

    document.insert_row(1);

    assert_eq!(document.row_count(), 4);
    assert_eq!(document.field_count(1), 3);
    assert_eq!(
        written(&document),
        "id,name,city\n,,\n1,Ada,London\n2,Grace,Arlington\n"
    );
}

#[test]
fn an_inserted_row_ends_the_way_the_file_ends_its_records() {
    let mut document = load("crlf.csv");

    document.insert_row(1);

    let text = written(&document);
    assert_eq!(
        text.lines().count(),
        4,
        "a file of carriage-return line endings must not gain a bare line feed"
    );
    assert!(text.starts_with("id,name,note\r\n,,\r\n1,Ada,"), "{text}");
}

#[test]
fn a_row_added_to_a_file_with_no_trailing_newline_takes_over_ending_it() {
    let name = "no-trailing-newline.csv";
    let mut document = load(name);

    document.insert_row(2);

    assert_eq!(
        visible(&document.to_bytes()),
        visible(b"id,name\n1,Ada\n,"),
        "the record that stopped being last needs the terminator it did without"
    );
    assert_eq!(
        visible(&document.to_bytes()),
        visible(&{
            document.undo();
            document.redo();
            document.to_bytes()
        }),
        "and doing it again has to arrive at the same file"
    );
}

#[test]
fn deleting_the_last_row_leaves_the_file_ending_as_it_did() {
    let mut document = load("no-trailing-newline.csv");

    document.delete_row(1);

    assert_eq!(
        visible(&document.to_bytes()),
        visible(b"id,name"),
        "the file ended without a terminator and still should"
    );
}

#[test]
fn deleting_a_row_takes_that_line_and_no_other() {
    let name = "odd-quoting.csv";
    let original = String::from_utf8(read(name)).unwrap();
    let mut document = load(name);

    document.delete_row(1);

    let text = written(&document);
    assert_eq!(text.lines().count(), 2);
    assert_eq!(
        text.lines().next().unwrap(),
        original.lines().next().unwrap()
    );
    assert_eq!(
        text.lines().nth(1).unwrap(),
        original.lines().nth(2).unwrap()
    );
}

#[test]
fn a_line_ending_goes_with_the_line_it_belonged_to() {
    let mut document = load("mixed-endings.csv");

    document.delete_row(0);

    assert_eq!(
        visible(&document.to_bytes()),
        visible(b"c,d\ne,f\r\n"),
        "deleting the carriage-return line must not give its ending to another"
    );
}

#[test]
fn deleting_several_rows_takes_those_lines_and_no_others() {
    let mut document = load("plain.csv");

    document.delete_rows(&[2, 0]);

    assert_eq!(written(&document), "1,Ada,London\n");
}

#[test]
fn deleting_several_rows_is_one_thing_to_undo() {
    let original = read("plain.csv");
    let mut document = load("plain.csv");

    document.delete_rows(&[0, 2]);
    document.undo();

    assert_eq!(visible(&document.to_bytes()), visible(&original));
    assert!(
        !document.can_undo(),
        "two rows went, but the user did one thing"
    );
}

#[test]
fn a_row_named_twice_is_deleted_once() {
    let mut document = load("plain.csv");

    document.delete_rows(&[1, 1]);

    assert_eq!(document.row_count(), 2);
    assert_eq!(written(&document), "id,name,city\n2,Grace,Arlington\n");
}

#[test]
fn deleting_the_last_rows_leaves_the_file_ending_as_it_did() {
    let mut document = load("no-trailing-newline.csv");
    document.insert_row(document.row_count());
    document.set_value(2, 0, "2");

    document.delete_rows(&[1, 2]);

    assert_eq!(
        visible(&document.to_bytes()),
        visible(b"id,name"),
        "the file ended without a terminator and still should"
    );
}

#[test]
fn the_row_left_last_ends_the_file_even_when_it_was_not_next_to_the_last() {
    let mut document = Document::from_bytes(b"a\nb\nc\nd", dialect("plain.csv")).unwrap();

    let extent = document.delete_rows(&[3, 2]);

    assert_eq!(visible(&document.to_bytes()), visible(b"a\nb"));
    assert_eq!(
        extent,
        Extent::Rows {
            at: 1,
            gone: 3,
            come: 1
        }
    );
    document.undo();
    assert_eq!(visible(&document.to_bytes()), visible(b"a\nb\nc\nd"));
}

#[test]
fn deleting_rows_apart_says_it_spliced_from_the_first_to_the_last() {
    let mut document = Document::from_bytes(b"a\nb\nc\nd\ne\n", dialect("plain.csv")).unwrap();

    assert_eq!(
        document.delete_rows(&[3, 1]),
        Extent::Rows {
            at: 1,
            gone: 3,
            come: 1
        }
    );
    assert_eq!(written(&document), "a\nc\ne\n");
}

#[test]
fn deleting_every_row_leaves_an_empty_file() {
    let original = read("no-trailing-newline.csv");
    let mut document = load("no-trailing-newline.csv");

    document.delete_rows(&[0, 1]);

    assert_eq!(document.row_count(), 0);
    assert!(document.to_bytes().is_empty());
    document.undo();
    assert_eq!(visible(&document.to_bytes()), visible(&original));
}

#[test]
fn rows_deleted_apart_come_back_and_go_again_with_undo_and_redo() {
    let original = b"a\nb\nc\nd\ne";
    let mut document = Document::from_bytes(original, dialect("plain.csv")).unwrap();

    document.delete_rows(&[0, 2, 4]);
    let deleted = document.to_bytes();
    assert_eq!(visible(&deleted), visible(b"b\nd"));

    assert_eq!(
        document.undo(),
        Some(Extent::Rows {
            at: 0,
            gone: 2,
            come: 5
        })
    );
    assert_eq!(visible(&document.to_bytes()), visible(original));

    assert_eq!(
        document.redo(),
        Some(Extent::Rows {
            at: 0,
            gone: 5,
            come: 2
        })
    );
    assert_eq!(visible(&document.to_bytes()), visible(&deleted));
}

#[test]
fn an_inserted_column_stops_at_the_records_that_do_not_reach_it() {
    let mut document = load("ragged.csv");

    document.insert_column(4);

    // Only the last record reaches column 4. The three-field record stops two
    // columns short of it, and is not padded out to reach.
    assert_eq!(written(&document), "a,b,c\nd\n\ne,f,g,h,,i\n");
}

#[test]
fn a_column_inserted_at_a_records_edge_reaches_it() {
    let mut document = load("ragged.csv");

    document.insert_column(1);

    // A record that ends exactly where the column goes gains a field, which is
    // the same rule that lets a column be added to the right of the last one.
    assert_eq!(written(&document), "a,,b,c\nd,\n,\ne,,f,g,h,i\n");
}

#[test]
fn a_column_can_be_added_at_the_end_of_a_table() {
    let mut document = load("plain.csv");

    document.insert_column(document.column_count());

    assert_eq!(document.column_count(), 4);
    assert_eq!(
        written(&document),
        "id,name,city,\n1,Ada,London,\n2,Grace,Arlington,\n"
    );
}

#[test]
fn a_deleted_column_leaves_the_records_that_never_had_it() {
    let mut document = load("ragged.csv");

    document.delete_column(1);

    assert_eq!(written(&document), "a,c\nd\n\ne,g,h,i\n");
}

#[test]
fn undoing_a_column_puts_back_the_spelling_of_the_fields_it_took() {
    // Column 1 of this file holds `b`, then `"x"y`, then `unquoted`. The middle
    // one is written in a way Comma would never produce, so a column restored
    // from its values rather than from its fields would be plain to see.
    let name = "odd-quoting.csv";
    let original = read(name);
    let mut document = load(name);

    document.delete_column(1);
    assert_ne!(visible(&document.to_bytes()), visible(&original));

    assert_eq!(
        document.undo(),
        Some(Extent::Columns {
            at: vec![1],
            inserted: true
        })
    );
    assert_eq!(visible(&document.to_bytes()), visible(&original));
}

#[test]
fn deleting_columns_apart_takes_each_one_out_of_the_records_that_reach_it() {
    let mut document = load("ragged.csv");
    let original = written(&document);

    document.delete_columns(&[3, 0]);

    assert_eq!(written(&document), "b,c\n\n\nf,g,i\n");
    document.undo();
    assert_eq!(written(&document), original);
}

#[test]
fn deleting_several_columns_is_one_thing_to_undo() {
    let mut document = Document::from_bytes(b"a,b,c,d\n1,2,3,4", Dialect::comma()).unwrap();

    document.delete_columns(&[0, 1, 3]);
    assert_eq!(written(&document), "c\n3");

    document.undo();
    assert_eq!(written(&document), "a,b,c,d\n1,2,3,4");
    assert!(!document.can_undo());

    document.redo();
    assert_eq!(written(&document), "c\n3");
}

#[test]
fn undoing_several_columns_puts_back_the_spelling_of_every_field() {
    let name = "odd-quoting.csv";
    let original = read(name);
    let mut document = load(name);

    document.delete_columns(&[0, 1]);
    assert_ne!(visible(&document.to_bytes()), visible(&original));
    document.undo();

    assert_eq!(visible(&document.to_bytes()), visible(&original));
}

#[test]
fn deleting_columns_does_not_mind_the_order_or_a_column_named_twice() {
    let mut document = Document::from_bytes(b"a,b,c\n", Dialect::comma()).unwrap();

    document.delete_columns(&[0, 2, 0]);

    assert_eq!(written(&document), "b\n");
}

#[test]
fn deleting_several_columns_says_where_each_of_them_was() {
    let mut document = Document::from_bytes(b"a,b,c,d\n", Dialect::comma()).unwrap();
    let moved = |inserted| Extent::Columns {
        at: vec![1, 3],
        inserted,
    };

    assert_eq!(document.delete_columns(&[3, 1]), moved(false));
    assert_eq!(document.undo(), Some(moved(true)));
    assert_eq!(document.redo(), Some(moved(false)));
}

#[test]
fn reordering_moves_the_fields_and_leaves_the_line_endings_where_they_are() {
    // The first and third lines of this file end with a carriage return and the
    // second does not. Reordering must not carry an ending along with the row
    // it belonged to, or the file changes shape as well as order.
    let mut document = load("mixed-endings.csv");

    document.reorder_rows(vec![2, 1, 0]);

    assert_eq!(
        visible(&document.to_bytes()),
        visible(b"e,f\r\nc,d\na,b\r\n")
    );
}

#[test]
fn reordering_a_file_that_ends_without_a_newline_still_ends_without_one() {
    let mut document = load("no-trailing-newline.csv");

    document.reorder_rows(vec![1, 0]);

    assert_eq!(visible(&document.to_bytes()), visible(b"1,Ada\nid,name"));
}

#[test]
fn undoing_a_reordering_puts_every_row_back() {
    let name = "odd-quoting.csv";
    let original = read(name);
    let mut document = load(name);

    document.reorder_rows(vec![2, 0, 1]);
    assert_eq!(document.value(0, 1), "unquoted");

    assert_eq!(document.undo(), Some(Extent::Shape));
    assert_eq!(
        visible(&document.to_bytes()),
        visible(&original),
        "an order taken back has to restore each field's original spelling too"
    );
}

#[test]
fn a_structural_change_is_one_thing_to_undo() {
    let mut document = load("plain.csv");

    document.insert_column(1);
    assert_eq!(document.column_count(), 4);

    assert_eq!(
        document.undo(),
        Some(Extent::Columns {
            at: vec![1],
            inserted: false
        })
    );
    assert_eq!(document.column_count(), 3);
    assert!(
        !document.can_undo(),
        "three records changed, but the user did one thing"
    );
}

#[test]
fn a_row_change_says_which_rows_it_spliced() {
    // What the grid redraws from. A row change that reported the whole file had
    // moved would take the view back to the top of it, which is what opening a
    // file does and not what inserting a row does.
    let mut document = load("plain.csv");

    assert_eq!(
        document.insert_row(1),
        Extent::Rows {
            at: 1,
            gone: 0,
            come: 1
        }
    );
    assert_eq!(
        document.undo(),
        Some(Extent::Rows {
            at: 1,
            gone: 1,
            come: 0
        }),
        "taking an insertion back is the same splice read the other way"
    );
    assert_eq!(
        document.delete_row(1),
        Extent::Rows {
            at: 1,
            gone: 1,
            come: 0
        }
    );
}

#[test]
fn appending_to_a_file_with_no_final_newline_says_the_last_row_moved_too() {
    // The record that was last gains a terminator, so two records read
    // differently and a splice that named only the new one would leave the old
    // last row drawn the way it was.
    let mut document = load("no-trailing-newline.csv");

    assert_eq!(
        document.insert_row(document.row_count()),
        Extent::Rows {
            at: 1,
            gone: 1,
            come: 2
        }
    );
}

#[test]
fn undo_says_a_cell_edit_moved_only_its_own_row() {
    let mut document = load("plain.csv");
    document.set_value(1, 1, "Lovelace");

    assert_eq!(document.undo(), Some(Extent::Record(1)));
}

#[test]
fn every_corpus_file_survives_each_structural_change_and_its_undo() {
    for name in [
        "plain.csv",
        "quoted.csv",
        "crlf.csv",
        "mixed-endings.csv",
        "no-trailing-newline.csv",
        "ragged.csv",
        "bom.csv",
        "text-preservation.csv",
        "odd-quoting.csv",
        "semicolon.csv",
        "european.csv",
        "tabs.tsv",
        "pipe.csv",
        "ascii-separated.dsv",
        "whitespace.csv",
        "german.csv",
    ] {
        let original = read(name);

        for (what, change) in changes() {
            let mut document = load(name);
            change(&mut document);

            let written = document.to_bytes();
            Document::from_bytes(&written, dialect(name))
                .unwrap_or_else(|error| panic!("{name} would not reload after {what}: {error}"));

            document.undo();
            assert_eq!(
                visible(&document.to_bytes()),
                visible(&original),
                "{name} did not come back from {what}"
            );
        }
    }
}

/// Something done to a document, named so a failure says which one it was. The
/// extent each one reports is what the window redraws from, and is checked on
/// its own; these tests are about what the change did to the file.
type Change = (&'static str, fn(&mut Document) -> Extent);

/// One of each kind of structural change, aimed at a position every corpus file
/// has.
fn changes() -> Vec<Change> {
    vec![
        ("an inserted first row", |document| document.insert_row(0)),
        ("an appended row", |document| {
            document.insert_row(document.row_count())
        }),
        ("a deleted first row", |document| document.delete_row(0)),
        ("a deleted last row", |document| {
            document.delete_row(document.row_count() - 1)
        }),
        ("every other row deleted", |document| {
            let rows: Vec<usize> = (0..document.row_count()).step_by(2).collect();
            document.delete_rows(&rows)
        }),
        ("the last two rows deleted", |document| {
            let rows = document.row_count();
            document.delete_rows(&[rows - 1, rows.saturating_sub(2)])
        }),
        ("an inserted first column", |document| {
            document.insert_column(0)
        }),
        ("an appended column", |document| {
            document.insert_column(document.column_count())
        }),
        ("a deleted first column", |document| {
            document.delete_column(0)
        }),
        ("every other column deleted", |document| {
            let columns: Vec<usize> = (0..document.column_count()).step_by(2).collect();
            document.delete_columns(&columns)
        }),
    ]
}
