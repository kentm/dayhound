use std::rc::Rc;

use gtk::{gdk, glib, pango, prelude::*};

use crate::{
    calendar::Account,
    ui::{Ui, label},
};

#[derive(Clone, glib::Boxed)]
#[boxed_type(name = "DayhoundDraggedAccount")]
struct DraggedAccount(String);

pub fn heading(
    ui: &Rc<Ui>,
    group: &gtk::Box,
    account: &Account,
    previous: Option<&Account>,
    next: Option<&Account>,
) -> gtk::Box {
    let heading = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    heading.add_css_class("account-heading");
    let name = label(&account.label, "");
    name.set_ellipsize(pango::EllipsizeMode::End);
    name.set_hexpand(true);
    heading.append(&name);
    heading.set_tooltip_text(Some(&account.label));
    if previous.is_none() && next.is_none() {
        return heading;
    }

    let grip = gtk::Image::from_icon_name("list-drag-handle-symbolic");
    grip.set_pixel_size(14);
    heading.append(&grip);
    heading.set_focusable(true);
    heading.set_cursor_from_name(Some("grab"));
    let hint = "Drag to reorder, or use Alt+Up and Alt+Down.";
    heading.set_tooltip_text(Some(&format!("{}\n{hint}", account.label)));
    heading.update_property(&[
        gtk::accessible::Property::Label(&account.label),
        gtk::accessible::Property::Description(hint),
    ]);

    let click = gtk::GestureClick::new();
    click.connect_pressed(|click, _, _, _| {
        if let Some(heading) = click.widget() {
            heading.grab_focus();
        }
    });
    heading.add_controller(click);

    let drag = gtk::DragSource::new();
    drag.set_actions(gdk::DragAction::MOVE);
    drag.set_content(Some(&gdk::ContentProvider::for_value(
        &DraggedAccount(account.id.clone()).to_value(),
    )));
    drag.connect_drag_begin(|drag, _| {
        if let Some(widget) = drag.widget() {
            drag.set_icon(Some(&gtk::WidgetPaintable::new(Some(&widget))), 8, 8);
        }
    });
    heading.add_controller(drag);

    let drop = gtk::DropTarget::new(DraggedAccount::static_type(), gdk::DragAction::MOVE);
    drop.connect_motion(|drop, _, y| {
        let Some(group) = drop.widget() else {
            return gdk::DragAction::empty();
        };
        let after = y >= f64::from(group.height()) / 2.0;
        group.remove_css_class("account-drop-before");
        group.remove_css_class("account-drop-after");
        group.add_css_class(if after {
            "account-drop-after"
        } else {
            "account-drop-before"
        });
        gdk::DragAction::MOVE
    });
    drop.connect_leave(|drop| {
        if let Some(group) = drop.widget() {
            group.remove_css_class("account-drop-before");
            group.remove_css_class("account-drop-after");
        }
    });
    let weak = Rc::downgrade(ui);
    let target = account.id.clone();
    drop.connect_drop(move |drop, value, _, y| {
        let (Some(ui), Some(group), Ok(source)) =
            (weak.upgrade(), drop.widget(), value.get::<DraggedAccount>())
        else {
            return false;
        };
        ui.move_account(&source.0, &target, y >= f64::from(group.height()) / 2.0)
    });
    group.add_controller(drop);

    let shortcuts = gtk::ShortcutController::new();
    for (key, neighbor, after) in [
        (gdk::Key::Up, previous, false),
        (gdk::Key::Down, next, true),
    ] {
        let Some(neighbor) = neighbor else { continue };
        let (source, target) = (account.id.clone(), neighbor.id.clone());
        let weak = Rc::downgrade(ui);
        shortcuts.add_shortcut(gtk::Shortcut::new(
            Some(gtk::KeyvalTrigger::new(key, gdk::ModifierType::ALT_MASK)),
            Some(gtk::CallbackAction::new(move |_, _| {
                weak.upgrade()
                    .is_some_and(|ui| ui.move_account(&source, &target, after))
                    .into()
            })),
        ));
    }
    heading.add_controller(shortcuts);
    heading
}
