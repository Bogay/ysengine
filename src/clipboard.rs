//! The system clipboard, for the `copy` effect and `input.paste` (Ctrl+V or
//! Cmd+V). Opened on first use and kept open, because on X11 the copied text
//! lives only as long as the program that owns it. Without the `clipboard`
//! feature (or without a clipboard, as in a container), copying does nothing
//! and pasting gives no text.

#[derive(Default)]
pub struct Clipboard {
    #[cfg(feature = "clipboard")]
    inner: Option<arboard::Clipboard>,
    /// The clipboard could not be opened (said once).
    #[cfg(feature = "clipboard")]
    failed: bool,
}

impl Clipboard {
    #[cfg(feature = "clipboard")]
    fn open(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.inner.is_none() && !self.failed {
            match arboard::Clipboard::new() {
                Ok(c) => self.inner = Some(c),
                Err(e) => {
                    eprintln!("[clipboard] not available: {e}");
                    self.failed = true;
                }
            }
        }
        self.inner.as_mut()
    }

    /// Put text on the clipboard.
    pub fn copy(&mut self, text: &str) {
        #[cfg(feature = "clipboard")]
        if let Some(c) = self.open() {
            if let Err(e) = c.set_text(text) {
                eprintln!("[clipboard] copy: {e}");
            }
        }
        #[cfg(not(feature = "clipboard"))]
        let _ = text;
    }

    /// The clipboard's text, or "" when it holds none.
    pub fn paste(&mut self) -> String {
        #[cfg(feature = "clipboard")]
        if let Some(c) = self.open() {
            return c.get_text().unwrap_or_default();
        }
        String::new()
    }
}
