use gtk::glib;
use gtk::prelude::*;

/// A type-specific widget hosted inside the shared message bubble's body stack.
pub(crate) trait MessageBodyExt:
    glib::object::IsClass + IsA<glib::Object> + IsA<gtk::Widget>
{
    type Message: IsA<glib::Object>;

    fn new() -> Self
    where
        Self: Sized,
    {
        glib::Object::new()
    }

    fn set_message(&self, message: &Self::Message);

    /// Detaches the content from the current message while keeping the widget
    /// reusable.
    fn clear(&self);

    /// Returns a secondary widget that belongs in the bubble's suffix slot,
    /// if any. Called once when the body is created.
    fn take_suffix_widget(&self) -> Option<gtk::Widget> {
        None
    }
}
