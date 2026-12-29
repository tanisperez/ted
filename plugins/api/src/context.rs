//! What a plugin knows of ted, and what it may ask of it.

use std::rc::Rc;

use crate::{Folder, Request};

/// ted, as the plugin sees it while it handles a message.
#[derive(Debug, Default)]
pub struct Ted {
    folder: Rc<Folder>,
    requests: Vec<Request>,
}

impl Ted {
    /// One with `folder` open. For the tests of a plugin: ted gives it its own.
    pub fn new(folder: Folder) -> Self {
        Self {
            folder: Rc::new(folder),
            requests: Vec::new(),
        }
    }

    /// The open folder. Cheap: it is shared.
    pub fn folder(&self) -> Rc<Folder> {
        self.folder.clone()
    }

    /// Asks a server for something. [`Plugin::response`](crate::Plugin::response) gets the
    /// response. The same request again does nothing while it has no response, so a panel can ask
    /// for it until it has what it needs.
    pub fn request(&mut self, request: Request) {
        self.requests.push(request);
    }

    /// What has been requested with this message.
    pub fn requests(&self) -> &[Request] {
        &self.requests
    }

    pub(crate) fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    pub(crate) fn set_folder(&mut self, folder: Folder) {
        self.folder = Rc::new(folder);
    }
}
