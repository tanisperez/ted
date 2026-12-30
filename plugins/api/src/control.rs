//! The controls of a panel. ted paints them and keeps what the user writes. A change is an
//! [`Event`](crate::Event) with the id of the control.

use serde::Serialize;

use crate::Icon;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
#[non_exhaustive]
pub enum Control {
    Text(Text),
    Choice(Choice),
    Check(Check),
    Button(Button),
}

/// A field to write in. Its event comes a moment after the last key, and not with each one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Text {
    pub id: String,
    /// Over the field.
    pub label: String,
    /// Inside, while it is empty.
    pub placeholder: String,
    /// Before what is written, as the name of a program. The field is of code then.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    /// What it has at first. Giving another one later replaces what the user wrote, so a plugin
    /// that wants to change it, or to empty it, keeps here the last one it got.
    pub value: String,
    /// How many lines it shows.
    pub lines: usize,
    /// What is wrong with it, under the field.
    pub error: String,
}

/// One value of a list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Choice {
    pub id: String,
    pub label: String,
    /// The value and the text of each one.
    pub options: Vec<(String, String)>,
    /// The first option if it is none of them.
    pub value: String,
}

/// A box to check, with its text beside it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Check {
    pub id: String,
    pub label: String,
    pub value: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Button {
    pub id: String,
    pub text: String,
    pub icon: Option<Icon>,
    /// The main one of the panel, which Enter in a field presses too.
    pub primary: bool,
    pub disabled: bool,
}

impl Text {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            lines: 1,
            ..Self::default()
        }
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub fn prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = prefix.into();
        self
    }

    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }

    pub fn lines(mut self, lines: usize) -> Self {
        self.lines = lines;
        self
    }

    pub fn error(mut self, error: impl Into<String>) -> Self {
        self.error = error.into();
        self
    }
}

impl Choice {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ..Self::default()
        }
    }

    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = label.into();
        self
    }

    /// Adds an option.
    pub fn option(mut self, value: impl Into<String>, text: impl Into<String>) -> Self {
        self.options.push((value.into(), text.into()));
        self
    }

    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }
}

impl Check {
    pub fn new(id: impl Into<String>, label: impl Into<String>, value: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            value,
        }
    }
}

impl Button {
    pub fn new(id: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            ..Self::default()
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl From<Text> for Control {
    fn from(text: Text) -> Self {
        Self::Text(text)
    }
}

impl From<Choice> for Control {
    fn from(choice: Choice) -> Self {
        Self::Choice(choice)
    }
}

impl From<Check> for Control {
    fn from(check: Check) -> Self {
        Self::Check(check)
    }
}

impl From<Button> for Control {
    fn from(button: Button) -> Self {
        Self::Button(button)
    }
}
