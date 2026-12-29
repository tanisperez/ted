//! What a plugin knows of ted, and what it may ask of it.

use std::rc::Rc;

use std::ops::Range;

use crate::{Folder, Notice, OpenFile, Request};

/// ted, as the plugin sees it while it handles a message.
#[derive(Debug, Default)]
pub struct Ted {
    folder: Rc<Folder>,
    file: Option<Rc<OpenFile>>,
    asked: Asked,
}

/// What the plugin asks of ted with a message.
#[derive(Debug, Default)]
pub(crate) struct Asked {
    pub requests: Vec<Request>,
    pub edits: Vec<(Range<usize>, String)>,
    pub notice: Option<Notice>,
    pub show: Option<String>,
}

impl Ted {
    /// One with `folder` open. For the tests of a plugin: ted gives it its own.
    pub fn new(folder: Folder) -> Self {
        Self {
            folder: Rc::new(folder),
            ..Self::default()
        }
    }

    /// The same with `file` open. Also for the tests.
    pub fn with_file(mut self, file: OpenFile) -> Self {
        self.file = Some(Rc::new(file));
        self
    }

    /// The open folder. Cheap: it is shared.
    pub fn folder(&self) -> Rc<Folder> {
        self.folder.clone()
    }

    /// Asks a server for something. [`Plugin::response`](crate::Plugin::response) gets the
    /// response. The same request again does nothing while it has no response, so a panel can ask
    /// for it until it has what it needs.
    pub fn request(&mut self, request: Request) {
        self.asked.requests.push(request);
    }

    /// What has been requested with this message.
    pub fn requests(&self) -> &[Request] {
        &self.asked.requests
    }

    /// The file the user had open when the last command was used. It needs `permissions.editor`.
    pub fn file(&self) -> Option<Rc<OpenFile>> {
        self.file.clone()
    }

    /// Writes `text` in the open file, in place of what is selected or at the cursor. Like every
    /// change, it needs `permissions.editor = "write"`, it can be undone at once with the others of
    /// this message, and nothing is written if the text has changed since the command was used.
    pub fn insert(&mut self, text: impl Into<String>) {
        let text = text.into();
        let Some(file) = self.file.clone() else {
            return;
        };
        for range in &file.selections {
            self.replace(range.clone(), text.clone());
        }
    }

    /// Writes `text` in place of a range of the open file, in bytes. The ranges of a message are of
    /// the text as it was, and cannot overlap.
    pub fn replace(&mut self, range: Range<usize>, text: impl Into<String>) {
        self.asked.edits.push((range, text.into()));
    }

    /// The changes of the file made with this message.
    pub fn edits(&self) -> &[(Range<usize>, String)] {
        &self.asked.edits
    }

    /// Tells the user something in the status bar, instead of the notice before.
    pub fn notice(&mut self, notice: Notice) {
        self.asked.notice = Some(notice);
    }

    /// Shows the panel with the id `panel` of the manifest, with its first field ready to write.
    pub fn show_panel(&mut self, panel: impl Into<String>) {
        self.asked.show = Some(panel.into());
    }

    pub(crate) fn take_asked(&mut self) -> Asked {
        let mut asked = std::mem::take(&mut self.asked);
        asked
            .edits
            .sort_by_key(|(range, _)| (range.start, range.end));
        asked
    }

    pub(crate) fn set_file(&mut self, file: Option<OpenFile>) {
        self.file = file.map(Rc::new);
    }

    pub(crate) fn set_folder(&mut self, folder: Folder) {
        self.folder = Rc::new(folder);
    }
}
