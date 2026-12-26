//! [`Indent`]: takes the indentation of a comment out of its text.

/// The white space at the start of the line being read.
#[derive(Clone, Copy, Default)]
pub(crate) struct Indent {
    width: usize,
}

impl Indent {
    /// Text comes between two tags or comments.
    pub(crate) fn pass(&mut self, text: &str) {
        if let Some(last) = text.rfind(['\n', '\r']) {
            let line = &text[last + 1..];
            self.width = line.len() - line.trim_start_matches([' ', '\t']).len();
        }
    }

    /// The text of a comment on this line. A line loses the indentation that
    /// the comment has, and gets that of its new place when it is written.
    pub(crate) fn outdent(self, text: &str) -> String {
        // An XML parser reads every line break as this one.
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut lines = text.split('\n');
        let mut result = lines.next().unwrap_or_default().to_owned();
        for line in lines {
            let spaces = line.len() - line.trim_start_matches([' ', '\t']).len();
            result.push('\n');
            result.push_str(&line[spaces.min(self.width)..]);
        }
        result
    }
}
