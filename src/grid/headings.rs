// Selecting columns by their headings.
//
// A plain click on a heading is GTK's, and sorts. With Shift or Ctrl held it is
// a selection instead, which has to be settled before the heading hears of it:
// the press is caught on its way down through the view and claimed, so the
// heading is told it was not for it and the order is left alone.
//
// Author: David M. Anderson
// Built with AI assistance (Claude, Anthropic)

use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::prelude::*;

use super::{children, part};

pub fn setup(view: &gtk::ColumnView) {
    let clicks = gtk::GestureClick::new();
    clicks.set_propagation_phase(gtk::PropagationPhase::Capture);
    clicks.connect_pressed(glib::clone!(
        #[weak]
        view,
        move |gesture, _, x, y| {
            let held = gesture.current_event_state();
            let how = if held.contains(gdk::ModifierType::SHIFT_MASK) {
                "win.select-columns-to"
            } else if held.contains(gdk::ModifierType::CONTROL_MASK) {
                "win.toggle-column"
            } else {
                return;
            };
            let Some(column) = heading_at(&view, x, y) else {
                return;
            };

            gesture.set_state(gtk::EventSequenceState::Claimed);
            view.activate_action(how, Some(&(column as u32).to_variant()))
                .unwrap_or_default();
        }
    ));
    view.add_controller(clicks);
}

/// Which column's heading is at a point in the view, if one is.
fn heading_at(view: &gtk::ColumnView, x: f64, y: f64) -> Option<usize> {
    let at = graphene::Point::new(x as f32, y as f32);
    children(&part(view, "header")?).position(|heading| {
        heading
            .compute_bounds(view)
            .is_some_and(|bounds| bounds.contains_point(&at))
    })
}
