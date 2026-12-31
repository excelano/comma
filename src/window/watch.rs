// The file as it is on disk, and what to do when that stops being what is on
// screen.
//
// Comma is not the only thing that writes these files. A command-line tool, a
// script, or another window can rewrite one while it is open here, and until
// this existed the grid went on showing what the file used to say and Save
// wrote that back over the top. Nothing said so, and nothing could be undone.
//
// What is shown depends on whether there is anything to lose. With no unsaved
// edits the file is simply read again and a toast says it happened; with edits
// there is a decision to make and only the user can make it, so the banner
// stays up until they do. Comma writes a file whole, so there is no third
// answer where both sets of changes survive.
//
// Author: David M. Anderson
// Built with AI assistance (Claude, Anthropic)

use std::time::Duration;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use gtk::gio;
use gtk::glib;

use comma::document::Document;

use super::CommaWindow;
use super::files::Task;

/// How long to wait for a file to stop being written before looking at it.
///
/// One save arrives as several events, and a program that writes to a temporary
/// file and renames it over the top arrives as a deletion followed by a
/// creation. Looking at any one of those says something that is about to stop
/// being true.
const SETTLE: Duration = Duration::from_millis(250);

/// What the filesystem last recorded about a file, and how big it is.
pub type Stamp = (glib::GString, u64);

/// What the file on disk is doing that the document is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Adrift {
    /// Somebody else has written to it since Comma read it.
    Changed,
    /// It is not there any more.
    Gone,
}

impl Adrift {
    fn banner(self) -> String {
        match self {
            Self::Changed => gettext("This file has changed on disk."),
            Self::Gone => gettext("This file is no longer on disk."),
        }
    }

    /// The button beside it, where there is something one press can do about
    /// it. A file that is gone cannot be read again.
    fn offer(self) -> Option<String> {
        match self {
            Self::Changed => Some(gettext("_Reload")),
            Self::Gone => None,
        }
    }
}

impl CommaWindow {
    /// Watches the file the document was read from, so that a change made
    /// somewhere else does not go unnoticed.
    ///
    /// One monitor at a time, replaced whenever the window changes which file
    /// it is about. Dropping the old one is what cancels it.
    pub(super) fn watch_file(&self) {
        let imp = self.imp();
        imp.monitor.replace(None);
        self.show_adrift(None);

        let Some(file) = imp.file.borrow().clone() else {
            return;
        };
        // Moves as well as writes: a file replaced by a rename is the ordinary
        // way for a careful program to write one.
        let Ok(monitor) =
            file.monitor_file(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        else {
            // Watching is what this does for the user, not what it does for the
            // document. A file that cannot be watched is still editable, and the
            // guard on Save asks the same question again at the moment it counts.
            return;
        };

        monitor.connect_changed(glib::clone!(
            #[weak(rename_to = window)]
            self,
            move |_, _, _, _| window.file_stirred()
        ));
        imp.monitor.replace(Some(monitor));

        // A write that landed after the file was read and before the watch began
        // raised no event, so the first look is asked for here. With no stamp
        // there is nothing to compare the file with, and a look would take it
        // for one that has gone.
        if imp.stamp.borrow().is_some() {
            self.file_stirred();
        }
    }

    /// Something happened to the file. Waits for whatever it is to finish
    /// before asking what it was, and asks once however many events arrive.
    fn file_stirred(&self) {
        if self.imp().settling.replace(true) {
            return;
        }

        glib::timeout_add_local_once(
            SETTLE,
            glib::clone!(
                #[weak(rename_to = window)]
                self,
                move || window.look_at_the_file()
            ),
        );
    }

    /// Whether what is on disk is still what Comma read, and what to do if it
    /// is not.
    fn look_at_the_file(&self) {
        let imp = self.imp();
        imp.settling.set(false);

        let Some(file) = imp.file.borrow().clone() else {
            return;
        };

        // Reading it again under someone's hands would take the cell they are
        // typing in out from under them. The banner waits, and they can ask for
        // it when they have finished.
        let busy = self.is_modified() || self.typing();
        let response = response(stamp(&file).as_ref(), imp.stamp.borrow().as_ref(), busy);
        match response {
            Response::Nothing => self.show_adrift(None),
            Response::Reload => self.show_what_changed(),
            Response::Warn(adrift) => {
                if adrift == Adrift::Gone
                    && let Some(document) = imp.rows.document()
                {
                    // Modified means differing from the file, and a document
                    // whose file has gone differs from it as far as anything
                    // can. Saying so is also what puts Save back within reach,
                    // which is how the file gets written again.
                    document.borrow_mut().mark_modified();
                    self.show_state();
                }
                self.show_adrift(Some(adrift));
            }
        }
    }

    /// Shows what the file says now, and says that it did.
    fn show_what_changed(&self) {
        let Some(spoken_for) = self.read_the_file_again() else {
            return;
        };
        self.show_adrift(None);
        if !spoken_for {
            self.say(&gettext("Reloaded. The file had changed on disk."));
        }
    }

    /// Reads the file again and puts it in front of the user, keeping what they
    /// had asked to see of it.
    ///
    /// Nothing if it could not be read. Otherwise whether showing it had
    /// something to say for itself, which is how one write avoids being
    /// announced twice.
    ///
    /// Under the delimiter in force rather than by guessing again: the guess
    /// was made once and may since have been corrected, and a file does not
    /// change what it is separated by between one write and the next.
    pub(super) fn read_the_file_again(&self) -> Option<bool> {
        let imp = self.imp();
        let file = imp.file.borrow().clone()?;
        let dialect = imp
            .rows
            .document()
            .map(|document| document.borrow().dialect())?;

        let (bytes, noted) = match load(&file) {
            Ok(loaded) => loaded,
            Err(error) => {
                self.report(Task::Open, &error.to_string());
                return None;
            }
        };
        let document = match Document::from_bytes(&bytes, dialect) {
            Ok(document) => document,
            Err(error) => {
                self.report(Task::Open, &error.to_string());
                return None;
            }
        };

        imp.stamp.replace(noted);
        Some(self.show_again(document))
    }

    /// What the file on disk is doing, said once and left up until it stops
    /// being true. Nothing said at all is the ordinary case.
    pub(super) fn show_adrift(&self, adrift: Option<Adrift>) {
        let imp = self.imp();
        if imp.adrift.replace(adrift) == adrift {
            return;
        }

        let Some(adrift) = adrift else {
            imp.banner.set_revealed(false);
            return;
        };

        imp.banner.set_title(&adrift.banner());
        imp.banner.set_button_label(adrift.offer().as_deref());
        imp.banner.set_revealed(true);
    }

    /// Says something that has already happened, which is a different kind of
    /// thing from the banner: it wants no answer and goes away on its own.
    pub(super) fn say(&self, message: &str) {
        self.imp().toasts.add_toast(adw::Toast::new(message));
    }

    /// Whether the file has been written to since Comma last read or wrote it,
    /// which is the question Save has to ask before it writes over the answer.
    pub(super) fn changed_underneath(&self, file: &gio::File) -> bool {
        let imp = self.imp();
        // Only about the file this document came from. Saving somewhere else is
        // a different question, and the file dialog has already asked it.
        if imp.file.borrow().as_ref() != Some(file) {
            return false;
        }

        would_overwrite(stamp(file).as_ref(), imp.stamp.borrow().as_ref())
    }
}

/// What to do about a file that has stirred.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Response {
    /// It is as Comma left it.
    Nothing,
    /// It says something else and nothing would be lost by showing it.
    Reload,
    /// The user has to be told, and what happens next is theirs to decide.
    Warn(Adrift),
}

/// Weighs the file as it is `now` against the one Comma `noted`. `busy` is
/// whether reading it again would take something away from the user.
fn response(now: Option<&Stamp>, noted: Option<&Stamp>, busy: bool) -> Response {
    match now {
        // Gone, or no longer readable, which from here is the same thing: what
        // is on screen is the only copy left.
        None => Response::Warn(Adrift::Gone),
        // Comma's own last write, or a touch that changed nothing.
        Some(_) if now == noted => Response::Nothing,
        Some(_) if busy => Response::Warn(Adrift::Changed),
        Some(_) => Response::Reload,
    }
}

/// Whether writing the file would replace something Comma has not read.
fn would_overwrite(now: Option<&Stamp>, noted: Option<&Stamp>) -> bool {
    match (now, noted) {
        (Some(now), Some(noted)) => now != noted,
        // Never read from a file, so there is nothing of anyone else's here to
        // write over.
        (_, None) => false,
        // It is gone. Writing it puts it back rather than replacing somebody's
        // work.
        (None, Some(_)) => false,
    }
}

/// The contents of a file, and what to note about it for having read them.
pub(super) fn load(file: &gio::File) -> Result<(glib::Slice<u8>, Option<Stamp>), glib::Error> {
    let (contents, noted) = read_with(file, || file.load_contents(gio::Cancellable::NONE));
    contents.map(|(bytes, _etag)| (bytes, noted))
}

/// Reads a file, and says what it looked like beforehand.
///
/// Beforehand, because a write that lands during the reading then shows up as
/// a change. A stamp taken afterwards would pass that write off as the one
/// that was read, and Save would replace it without asking.
fn read_with<T>(file: &gio::File, read: impl FnOnce() -> T) -> (T, Option<Stamp>) {
    let noted = stamp(file);
    (read(), noted)
}

/// What to note about a file Comma has just written `bytes` to, given the
/// `etag` the write came back with.
///
/// The etag alone does not settle it, because a filesystem may give none or
/// round the time it is made from once the file is closed. Where it disagrees
/// with the file, the contents say whose write is there.
pub(super) fn stamp_written(
    file: &gio::File,
    bytes: &[u8],
    etag: Option<glib::GString>,
) -> Option<Stamp> {
    let ours = (etag.unwrap_or_default(), bytes.len() as u64);
    if stamp(file).as_ref() == Some(&ours) {
        return Some(ours);
    }
    match load(file) {
        Ok((contents, noted)) if *contents == *bytes => noted,
        _ => Some(ours),
    }
}

/// What a file looks like from outside, closely enough to tell one write from
/// another: what the filesystem last recorded about it, and how big it is.
///
/// The etag is the first of those and the one that matters, because it is what
/// changes when contents do. Size comes along because a file rewritten within
/// the same clock tick can carry the etag it had.
fn stamp(file: &gio::File) -> Option<Stamp> {
    let info = file
        .query_info(
            "etag::value,standard::size",
            gio::FileQueryInfoFlags::NONE,
            gio::Cancellable::NONE,
        )
        .ok()?;
    Some((info.etag()?, info.size() as u64))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::time::SystemTime;

    use super::super::files::write_whole;
    use super::*;

    fn stamped(etag: &str, size: u64) -> Stamp {
        (etag.into(), size)
    }

    /// A file on disk for one test, gone again when the test is over.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str, contents: &str) -> Self {
            let name = format!("comma-watch-{}-{name}.csv", std::process::id());
            let path = std::env::temp_dir().join(name);
            fs::write(&path, contents).unwrap();
            Self(path)
        }

        fn stamp(&self) -> Option<Stamp> {
            stamp(&gio::File::for_path(&self.0))
        }

        fn set_modified(&self, seconds: u64) {
            let time = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
            let file = fs::File::options().write(true).open(&self.0).unwrap();
            file.set_modified(time).unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    #[test]
    fn a_file_as_comma_left_it_needs_nothing_done() {
        let ours = stamped("1", 10);
        for busy in [false, true] {
            assert_eq!(response(Some(&ours), Some(&ours), busy), Response::Nothing);
        }
    }

    #[test]
    fn a_changed_file_is_reloaded_when_nothing_would_be_lost() {
        let (now, ours) = (stamped("2", 10), stamped("1", 10));
        assert_eq!(response(Some(&now), Some(&ours), false), Response::Reload);
    }

    #[test]
    fn a_changed_file_is_never_reloaded_over_unsaved_work() {
        let (now, ours) = (stamped("2", 10), stamped("1", 10));
        assert_eq!(
            response(Some(&now), Some(&ours), true),
            Response::Warn(Adrift::Changed)
        );
    }

    #[test]
    fn a_file_that_has_gone_is_said_to_have_gone() {
        let ours = stamped("1", 10);
        for busy in [false, true] {
            assert_eq!(
                response(None, Some(&ours), busy),
                Response::Warn(Adrift::Gone)
            );
        }
    }

    #[test]
    fn a_file_that_comes_back_after_none_was_noted_is_a_changed_one() {
        let now = stamped("1", 10);
        assert_eq!(response(Some(&now), None, false), Response::Reload);
        assert_eq!(
            response(Some(&now), None, true),
            Response::Warn(Adrift::Changed)
        );
    }

    #[test]
    fn saving_over_somebody_elses_write_has_to_be_asked_about() {
        let ours = stamped("1", 10);
        assert!(would_overwrite(Some(&stamped("2", 10)), Some(&ours)));
        assert!(would_overwrite(Some(&stamped("1", 11)), Some(&ours)));
    }

    #[test]
    fn saving_over_what_comma_read_is_not_asked_about() {
        let ours = stamped("1", 10);
        assert!(!would_overwrite(Some(&ours), Some(&ours)));
    }

    #[test]
    fn saving_a_file_that_has_gone_puts_it_back_without_asking() {
        assert!(!would_overwrite(None, Some(&stamped("1", 10))));
    }

    #[test]
    fn saving_with_nothing_noted_is_not_asked_about() {
        assert!(!would_overwrite(Some(&stamped("1", 10)), None));
        assert!(!would_overwrite(None, None));
    }

    /// Writes a file the way Save does, and gives back the etag it came with.
    fn write(file: &Scratch, contents: &str) -> Option<glib::GString> {
        write_whole(&gio::File::for_path(&file.0), contents.as_bytes()).unwrap()
    }

    #[test]
    fn a_write_that_lands_while_comma_is_reading_is_not_taken_for_what_it_read() {
        let file = Scratch::new("during-read", "ours\n");
        let (contents, noted) = read_with(&gio::File::for_path(&file.0), || {
            let contents = fs::read(&file.0).unwrap();
            fs::write(&file.0, "somebody else's\n").unwrap();
            contents
        });
        assert_eq!(contents, b"ours\n");
        assert!(would_overwrite(file.stamp().as_ref(), noted.as_ref()));
    }

    #[test]
    fn a_write_that_lands_after_comma_saves_is_not_taken_for_its_own() {
        let file = Scratch::new("after-save", "before\n");
        let etag = write(&file, "ours\n");
        fs::write(&file.0, "somebody else's\n").unwrap();
        let noted = stamp_written(&gio::File::for_path(&file.0), b"ours\n", etag);
        assert!(would_overwrite(file.stamp().as_ref(), noted.as_ref()));
    }

    #[test]
    fn a_save_nobody_interrupts_is_known_for_commas_own() {
        let file = Scratch::new("own-save", "before\n");
        let etag = write(&file, "ours\n");
        let noted = stamp_written(&gio::File::for_path(&file.0), b"ours\n", etag);
        assert!(noted.is_some());
        assert_eq!(noted, file.stamp());
    }

    #[test]
    fn a_save_is_known_by_its_contents_when_the_etag_does_not_settle_it() {
        let file = Scratch::new("odd-etag", "ours\n");
        for etag in [None, Some("not the one the file has".into())] {
            let noted = stamp_written(&gio::File::for_path(&file.0), b"ours\n", etag);
            assert_eq!(noted, file.stamp());
        }
    }

    #[test]
    fn a_file_left_alone_keeps_its_stamp() {
        let file = Scratch::new("alone", "a,b\n");
        let before = file.stamp();
        assert!(before.is_some());
        fs::read(&file.0).unwrap();
        assert_eq!(file.stamp(), before);
    }

    #[test]
    fn a_rewrite_of_the_same_size_changes_the_stamp() {
        let file = Scratch::new("same-size", "a,b\n");
        file.set_modified(1_000);
        let before = file.stamp();
        fs::write(&file.0, "c,d\n").unwrap();
        file.set_modified(2_000);
        assert_ne!(file.stamp(), before);
    }

    #[test]
    fn a_rewrite_within_the_same_tick_changes_the_stamp() {
        let file = Scratch::new("same-tick", "a,b\n");
        file.set_modified(1_000);
        let before = file.stamp();
        fs::write(&file.0, "a,b,c\n").unwrap();
        file.set_modified(1_000);
        assert_ne!(file.stamp(), before);
    }

    #[test]
    fn a_file_that_is_not_there_has_no_stamp() {
        let file = Scratch::new("gone", "a,b\n");
        fs::remove_file(&file.0).unwrap();
        assert_eq!(file.stamp(), None);
    }
}
