//! Android's history scroller for the desktop: a thin track with a mark
//! where each day starts and a thumb. Pointing at it previews a day,
//! dragging or clicking goes there, and the arrow keys move day by day.

use gtk4::prelude::*;
use gtk4::subclass::prelude::ObjectSubclassIsExt;
use gtk4::{gdk, glib, graphene, gsk};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

const THUMB: f64 = 48.0;
/// Where the track is drawn, from the left edge.
const TRACK_X: f64 = 21.0;
pub const WIDTH: i32 = 78;
/// Without month names.
pub const WIDTH_COMPACT: i32 = 36;

/// Where a day starts on the track (0 to 1) and, for the newest day of a
/// month, the name of that month.
pub struct Mark {
    pub at: f64,
    pub month: Option<String>,
}

/// What the scroller asks from the list it moves.
pub trait Target {
    /// Go to a point of the track, 0 to 1.
    fn seek(&self, at: f64);
    /// Go this many days further back (negative: newer).
    fn step(&self, days: i32);
    /// The day at a point of the track, and how much was dictated then.
    fn describe(&self, at: f64) -> Option<(String, String)>;
}

pub struct Scroller {
    pub area: Track,
    /// The day under the pointer. The page places it over the list.
    pub bubble: gtk4::Box,
    day: gtk4::Label,
    count: gtk4::Label,
    marks: RefCell<Vec<Mark>>,
    at: Cell<f64>,
    dragging: Cell<bool>,
}

/// The center of the thumb for a point of the track.
fn y_of(at: f64, height: f64) -> f64 {
    THUMB / 2.0 + (height - THUMB).max(0.0) * at
}

fn at_of(y: f64, height: f64) -> f64 {
    ((y - THUMB / 2.0) / (height - THUMB).max(1.0)).clamp(0.0, 1.0)
}

impl Scroller {
    pub fn new() -> Rc<Self> {
        let area: Track = glib::Object::builder()
            .property("accessible-role", gtk4::AccessibleRole::Slider)
            .property("width-request", WIDTH)
            .property("vexpand", true)
            .property("focusable", true)
            .build();
        area.add_css_class("history-scroller");
        area.set_widget_name("history-scroller");
        area.set_cursor_from_name(Some("pointer"));
        area.update_property(&[
            gtk4::accessible::Property::Label(crate::i18n::tr("home.scroller")),
            gtk4::accessible::Property::Orientation(gtk4::Orientation::Vertical),
            gtk4::accessible::Property::ValueMin(0.0),
            gtk4::accessible::Property::ValueMax(100.0),
        ]);
        let bubble = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        bubble.add_css_class("scroller-bubble");
        bubble.set_halign(gtk4::Align::End);
        bubble.set_valign(gtk4::Align::Start);
        bubble.set_can_target(false);
        bubble.set_visible(false);
        let day = gtk4::Label::new(None);
        let count = gtk4::Label::new(None);
        count.add_css_class("count");
        bubble.append(&day);
        bubble.append(&count);

        let this = Rc::new(Self {
            area,
            bubble,
            day,
            count,
            marks: Default::default(),
            at: Default::default(),
            dragging: Default::default(),
        });
        this.area.imp().owner.replace(Rc::downgrade(&this));
        this
    }

    pub fn connect(self: &Rc<Self>, target: Rc<dyn Target>) {
        // Only this widget owns the target, which must not own the widget.
        let pointer = gtk4::EventControllerMotion::new();
        pointer.connect_motion({
            let this = Rc::downgrade(self);
            let target = target.clone();
            move |_, _, y| {
                if let Some(this) = this.upgrade()
                    && !this.dragging.get()
                {
                    this.show_bubble(&*target, at_of(y, this.area.height() as f64));
                }
            }
        });
        pointer.connect_leave({
            let this = Rc::downgrade(self);
            move |_| {
                if let Some(this) = this.upgrade()
                    && !this.dragging.get()
                {
                    this.bubble.set_visible(false);
                }
            }
        });
        self.area.add_controller(pointer);

        let drag = gtk4::GestureDrag::new();
        let go = {
            let this = Rc::downgrade(self);
            let target = target.clone();
            move |y: f64| {
                if let Some(this) = this.upgrade() {
                    let at = at_of(y, this.area.height() as f64);
                    target.seek(at);
                    // The thumb stays under the pointer.
                    this.at.set(at);
                    this.area.queue_draw();
                    this.show_bubble(&*target, at);
                }
            }
        };
        drag.connect_drag_begin({
            let this = Rc::downgrade(self);
            let go = go.clone();
            move |_, _, y| {
                if let Some(this) = this.upgrade() {
                    this.dragging.set(true);
                    this.bubble.add_css_class("dragging");
                }
                go(y);
            }
        });
        drag.connect_drag_update(move |drag, _, dy| {
            if let Some((_, y)) = drag.start_point() {
                go(y + dy);
            }
        });
        drag.connect_drag_end({
            let this = Rc::downgrade(self);
            move |_, _, _| {
                if let Some(this) = this.upgrade() {
                    this.dragging.set(false);
                    this.bubble.remove_css_class("dragging");
                    this.bubble.set_visible(false);
                    this.area.queue_draw();
                }
            }
        });
        self.area.add_controller(drag);

        let keys = gtk4::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            match key {
                gdk::Key::Up | gdk::Key::Left => target.step(-1),
                gdk::Key::Down | gdk::Key::Right => target.step(1),
                gdk::Key::Page_Up => target.step(-7),
                gdk::Key::Page_Down => target.step(7),
                gdk::Key::Home => target.seek(0.0),
                gdk::Key::End => target.seek(1.0),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.area.add_controller(keys);
    }

    fn show_bubble(&self, target: &dyn Target, at: f64) {
        let Some((day, count)) = target.describe(at) else {
            return;
        };
        self.day.set_text(&day);
        self.count.set_text(&count);
        self.bubble.set_visible(true);
        // Level with the thumb, and inside the page.
        let (_, height, _, _) = self.bubble.measure(gtk4::Orientation::Vertical, -1);
        let top = self
            .area
            .parent()
            .and_then(|parent| self.area.compute_bounds(&parent))
            .map_or(0.0, |bounds| bounds.y() as f64);
        let y = top + y_of(at, self.area.height() as f64) - height as f64 / 2.0;
        self.bubble.set_margin_top(y.max(0.0) as i32);
        self.bubble.set_margin_end(self.area.width() - 10);
    }

    pub fn set_marks(&self, marks: Vec<Mark>) {
        self.marks.replace(marks);
        self.area.queue_draw();
    }

    /// `text` is the day at the top of the list, for screen readers.
    pub fn set_position(&self, at: f64, text: &str) {
        if self.dragging.get() {
            return;
        }
        self.at.set(at);
        self.area.update_property(&[
            gtk4::accessible::Property::ValueNow(at * 100.0),
            gtk4::accessible::Property::ValueText(text),
        ]);
        self.area.queue_draw();
    }

    fn draw(&self, snapshot: &gtk4::Snapshot) {
        let area = &self.area;
        let (width, height) = (area.width() as f64, area.height() as f64);
        let ink = area.color();
        let paint = |alpha: f32| ink.with_alpha(ink.alpha() * alpha);
        let fill = |x: f64, y: f64, w: f64, h: f64, color: &gdk::RGBA| {
            let rect = graphene::Rect::new(x as f32, y as f32, w as f32, h as f32);
            snapshot.append_color(color, &rect);
        };
        fill(TRACK_X - 1.0, 0.0, 2.0, height, &paint(0.16));

        let current = self.at.get();
        let marks = self.marks.borrow();
        let here = marks
            .iter()
            .rposition(|mark| mark.month.is_some() && mark.at <= current + 1e-6);
        let (mut last_mark, mut last_name) = (f64::MIN, f64::MIN);
        for (n, mark) in marks.iter().enumerate() {
            let y = y_of(mark.at, height).round();
            // Marks on top of each other say nothing.
            if mark.month.is_none() && y - last_mark < 6.0 {
                continue;
            }
            last_mark = y;
            let (half, alpha) = if mark.month.is_some() {
                (7.0, 0.6)
            } else {
                (4.0, 0.36)
            };
            fill(TRACK_X - half, y - 1.0, half * 2.0, 2.0, &paint(alpha));
            let Some(month) = &mark.month else { continue };
            if width < WIDTH as f64 || y - last_name < 18.0 {
                continue;
            }
            last_name = y;
            let current_month = here == Some(n);
            let layout = area.create_pango_layout(Some(month));
            if current_month {
                let mut font = layout.context().font_description().unwrap_or_default();
                font.set_weight(gtk4::pango::Weight::Semibold);
                layout.set_font_description(Some(&font));
            }
            let (_, text_height) = layout.pixel_size();
            snapshot.save();
            snapshot.translate(&graphene::Point::new(
                (TRACK_X + 15.0) as f32,
                (y - text_height as f64 / 2.0) as f32,
            ));
            snapshot.append_layout(&layout, &paint(if current_month { 1.0 } else { 0.66 }));
            snapshot.restore();
        }

        let (thumb, color) = if self.dragging.get() {
            (12.0, accent(area))
        } else {
            (7.0, paint(1.0))
        };
        let y = y_of(current, height) - THUMB / 2.0;
        let rect = graphene::Rect::new(
            (TRACK_X - thumb / 2.0) as f32,
            y as f32,
            thumb as f32,
            THUMB as f32,
        );
        snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(rect, thumb as f32 / 2.0));
        snapshot.append_color(&color, &rect);
        snapshot.pop();
    }
}

glib::wrapper! {
    /// The track itself: a widget that lets its [`Scroller`] draw it.
    pub struct Track(ObjectSubclass<imp::Track>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

mod imp {
    use super::*;
    use gtk4::subclass::prelude::*;

    #[derive(Default)]
    pub struct Track {
        pub owner: RefCell<Weak<Scroller>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Track {
        const NAME: &'static str = "MyWhisperHistoryTrack";
        type Type = super::Track;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for Track {}

    impl WidgetImpl for Track {
        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let owner = self.owner.borrow().upgrade();
            if let Some(owner) = owner {
                owner.draw(snapshot);
            }
        }
    }
}

/// The bubble is painted in the accent color while dragging: the thumb
/// takes the same one from the palette.
#[allow(deprecated)]
fn accent(area: &Track) -> gdk::RGBA {
    area.style_context()
        .lookup_color("app_accent")
        .unwrap_or_else(|| area.color())
}

#[cfg(test)]
mod tests {
    use super::{at_of, y_of};

    #[test]
    fn the_thumb_follows_the_pointer_and_stays_on_the_track() {
        for at in [0.0, 0.3, 1.0] {
            assert!((at_of(y_of(at, 700.0), 700.0) - at).abs() < 1e-9);
        }
        assert_eq!(at_of(-50.0, 700.0), 0.0);
        assert_eq!(at_of(900.0, 700.0), 1.0);
        assert_eq!(at_of(10.0, 20.0), 0.0);
    }
}
