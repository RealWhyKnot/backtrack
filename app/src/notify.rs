use std::collections::VecDeque;
use std::fmt::Write as _;

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{
    ToastActivatedEventArgs, ToastNotification, ToastNotificationManager,
};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT, SND_SYSTEM};
use windows::core::{HSTRING, IInspectable, Interface, w};

use crate::shell::Note;
use crate::text;

const KEEP_TOASTS: usize = 4;

#[must_use]
pub fn escape_xml(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            ch if ch.is_control() && ch != '\n' && ch != '\t' => {}
            ch => out.push(ch),
        }
    }
    out
}

#[must_use]
pub fn toast_xml(note: &Note) -> String {
    let mut xml = String::from("<toast");
    if note.open.is_some() {
        xml.push_str(" launch=\"open\"");
    }
    xml.push_str("><visual><binding template=\"ToastGeneric\">");
    let _ = write!(xml, "<text>{}</text>", escape_xml(&note.title));
    for line in note.body.lines() {
        let _ = write!(xml, "<text>{}</text>", escape_xml(line));
    }
    xml.push_str("</binding></visual>");
    if note.open.is_some() {
        let _ = write!(
            xml,
            "<actions><action content=\"{}\" arguments=\"open\" activationType=\"foreground\"/></actions>",
            escape_xml(text::NOTE_OPEN_BUTTON)
        );
    }
    xml.push_str("<audio silent=\"true\"/></toast>");
    xml
}

pub type OpenClip = std::sync::Arc<dyn Fn(String) + Send + Sync>;

pub struct Toasts {
    app_id: HSTRING,
    shown: VecDeque<ToastNotification>,
}

impl Toasts {
    #[must_use]
    pub fn new(app_id: &str) -> Toasts {
        Toasts {
            app_id: HSTRING::from(app_id),
            shown: VecDeque::new(),
        }
    }

    pub fn show(&mut self, note: &Note, on_open: OpenClip) -> Result<(), String> {
        let document = XmlDocument::new().map_err(|err| err.message())?;
        document
            .LoadXml(&HSTRING::from(toast_xml(note)))
            .map_err(|err| err.message())?;
        let toast =
            ToastNotification::CreateToastNotification(&document).map_err(|err| err.message())?;
        if let Some(path) = note.open.clone() {
            toast
                .Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
                    move |_, args| {
                        let wanted = args
                            .as_ref()
                            .and_then(|arg| arg.cast::<ToastActivatedEventArgs>().ok())
                            .and_then(|arg| arg.Arguments().ok())
                            .is_some_and(|arg| arg == "open" || arg.is_empty());
                        if wanted {
                            bt_core::win::guard_callback("toast click", (), || {
                                on_open(path.clone());
                            });
                        }
                        Ok(())
                    },
                ))
                .map_err(|err| err.message())?;
        }
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(&self.app_id)
            .map_err(|err| err.message())?;
        notifier.Show(&toast).map_err(|err| err.message())?;
        self.shown.push_back(toast);
        while self.shown.len() > KEEP_TOASTS {
            self.shown.pop_front();
        }
        Ok(())
    }
}

pub fn play_save_sound() {
    // SAFETY: the alias is a static wide literal, and SND_ASYNC copies it before returning.
    unsafe {
        let _ = PlaySoundW(
            w!("Notification.Default"),
            None,
            SND_ALIAS | SND_ASYNC | SND_NODEFAULT | SND_SYSTEM,
        );
    }
}
