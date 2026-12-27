//! [`Indent`]: takes the indentation of a comment out of its text.

/// The white space at the start of the line being read.
#[derive(Clone, Copy, Default)]
pub(crate) struct Indent {
    width: usize,
}

impl Indent {
    /// White space comes before a tag or a comment.
    pub(crate) fn pass(&mut self, space: &[u8]) {
        let mut line = space.rsplit(|byte| matches!(byte, b'\n' | b'\r'));
        // Without a line break, this is not the start of a line.
        if let (Some(last), Some(_)) = (line.next(), line.next()) {
            self.width = last.len();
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
