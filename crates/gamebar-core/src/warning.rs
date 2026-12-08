//! A warning in the form the warning line under the bar takes. The same cause in the same place
//! must give the same key on every render: the key is what the warning store remembers.

#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    pub key: String,
    pub cause: String,
    pub skin: Option<String>,
    pub element: Option<String>,
    pub subject: Option<String>,
    pub message: String,
}

impl Warning {
    pub fn new(
        key: impl Into<String>,
        cause: impl Into<String>,
        message: impl Into<String>,
    ) -> Warning {
        Warning {
            key: key.into(),
            cause: cause.into(),
            skin: None,
            element: None,
            subject: None,
            message: message.into(),
        }
    }
}
