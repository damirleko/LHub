//! Draws the SVG drawings and icons from `izgled/` with the system's librsvg (already needed by
//! GTK), straight onto a cairo context, so they stay sharp at any size.

use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{cairo, glib};

#[repr(C)]
struct RsvgRectangle {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[link(name = "rsvg-2")]
extern "C" {
    fn rsvg_handle_new_from_data(data: *const u8, len: usize, error: *mut *mut glib::ffi::GError) -> *mut c_void;
    fn rsvg_handle_render_document(
        handle: *mut c_void,
        cr: *mut c_void,
        viewport: *const RsvgRectangle,
        error: *mut *mut glib::ffi::GError,
    ) -> glib::ffi::gboolean;
}

/// A parsed SVG document.
pub struct Svg(*mut c_void);

impl Svg {
    pub fn new(text: &str) -> Option<Svg> {
        let mut err: *mut glib::ffi::GError = std::ptr::null_mut();
        // SAFETY: valid buffer and length; librsvg copies what it needs.
        let h = unsafe { rsvg_handle_new_from_data(text.as_ptr(), text.len(), &mut err) };
        if !err.is_null() {
            // SAFETY: an error set by librsvg is ours to free.
            unsafe { glib::ffi::g_error_free(err) };
        }
        (!h.is_null()).then_some(Svg(h))
    }

    /// Draws the whole document into the box (x, y, w, h), keeping its proportions.
    pub fn render(&self, cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64) {
        let vp = RsvgRectangle { x, y, width: w, height: h };
        let mut err: *mut glib::ffi::GError = std::ptr::null_mut();
        // SAFETY: the handle lives as long as `self`; the cairo context is valid for this call.
        unsafe {
            rsvg_handle_render_document(self.0, cr.to_raw_none() as *mut c_void, &vp, &mut err);
            if !err.is_null() {
                glib::ffi::g_error_free(err);
            }
        }
    }
}

impl Drop for Svg {
    fn drop(&mut self) {
        // SAFETY: we own one reference.
        unsafe { glib::gobject_ffi::g_object_unref(self.0 as *mut _) };
    }
}

/// The icon files from izgled/ikone, built into the program.
pub fn icon_source(name: &str) -> &'static str {
    macro_rules! icons {
        ($($n:literal),*) => {
            match name {
                $($n => include_str!(concat!("../izgled/ikone/", $n, ".svg")),)*
                _ => include_str!("../izgled/ikone/x.svg"),
            }
        };
    }
    icons!(
        "aim",
        "bass",
        "bat",
        "bolt",
        "check",
        "crtice",
        "cyc",
        "down",
        "ear",
        "film",
        "flat",
        "gauge",
        "head",
        "hist",
        "lc",
        "left",
        "logo",
        "lokot",
        "mc",
        "mic",
        "micoff",
        "mouse",
        "next",
        "off",
        "plus",
        "rc",
        "right",
        "save",
        "star",
        "steps",
        "sun",
        "timer",
        "up",
        "upozorenje",
        "user",
        "wave",
        "x"
    )
}

/// An icon that takes the text colour of its widget (blue when selected, grey when disabled).
pub fn icon(name: &str, size: i32) -> gtk::DrawingArea {
    let d = gtk::DrawingArea::new();
    d.set_content_width(size);
    d.set_content_height(size);
    d.set_halign(gtk::Align::Center);
    d.set_valign(gtk::Align::Center);
    d.set_can_target(false);
    d.set_widget_name(&format!("icon-{name}"));
    set_icon(&d, name);
    d
}

/// Changes which icon a drawing area shows.
pub fn set_icon(d: &gtk::DrawingArea, name: &str) {
    let src = icon_source(name);
    let cache: Rc<RefCell<Option<(String, Svg)>>> = Rc::default();
    d.set_draw_func(move |w, cr, width, height| {
        let c = w.color();
        let col = format!("#{:02X}{:02X}{:02X}", (c.red() * 255.0) as u8, (c.green() * 255.0) as u8, (c.blue() * 255.0) as u8);
        let mut cache = cache.borrow_mut();
        if cache.as_ref().is_none_or(|(k, _)| k != &col) {
            *cache = Svg::new(&src.replace("currentColor", &col)).map(|s| (col.clone(), s));
        }
        if let Some((_, s)) = cache.as_ref() {
            cr.push_group();
            s.render(cr, 0.0, 0.0, width as f64, height as f64);
            let _ = cr.pop_group_to_source();
            let _ = cr.paint_with_alpha(c.alpha() as f64);
        }
    });
    d.queue_draw();
}

/// A drawing whose SVG text may change (new colours); parsed again only when it changes.
#[derive(Default)]
pub struct Drawing {
    text: RefCell<String>,
    svg: RefCell<Option<Svg>>,
}

impl Drawing {
    pub fn set(&self, text: String) -> bool {
        if *self.text.borrow() == text {
            return false;
        }
        *self.svg.borrow_mut() = Svg::new(&text);
        *self.text.borrow_mut() = text;
        true
    }

    pub fn render(&self, cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64) {
        if let Some(s) = self.svg.borrow().as_ref() {
            s.render(cr, x, y, w, h);
        }
    }
}

/// An icon button with a Croatian tooltip and accessible name.
pub fn icon_button(name: &str, size: i32, tip: &str) -> gtk::Button {
    let b = gtk::Button::new();
    b.set_child(Some(&icon(name, size)));
    b.add_css_class("ib");
    set_tip(&b, tip);
    b
}

/// Tooltip and accessible name together (screen readers read the same text).
pub fn set_tip(w: &impl IsA<gtk::Widget>, tip: &str) {
    w.set_tooltip_text(Some(tip));
    w.upcast_ref::<gtk::Widget>().update_property(&[gtk::accessible::Property::Label(tip)]);
}
