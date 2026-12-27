use thiserror::Error;

/// Every message is written to be shown to the person as it is.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum Error {
    #[error("I heard no words. Hold the key and talk.")]
    NothingHeard,
    #[error("Add your PlotWeaver key in Settings.")]
    NoPlotweaverKey,
    #[error("{provider}: {message}")]
    Service {
        provider: String,
        message: String,
        /// The service is busy or having trouble, so the same request may work in a moment.
        temporary: bool,
    },
    #[error("Could not reach {0}. Check your internet.")]
    Network(String),
}

impl Error {
    pub(crate) fn service(provider: impl Into<String>, message: impl Into<String>) -> Self {
        Error::Service { provider: provider.into(), message: message.into(), temporary: false }
    }

    /// Whether trying again later, with nothing changed, is likely to work.
    pub fn is_temporary(&self) -> bool {
        matches!(self, Error::Network(_) | Error::Service { temporary: true, .. })
    }

    pub fn is_offline(&self) -> bool {
        matches!(self, Error::Network(_))
    }

    /// Says what went wrong and what to do next, from a service's reply.
    pub(crate) fn from_status(provider: &str, status: u16, body: &str) -> Self {
        let value = serde_json::from_str::<serde_json::Value>(body).ok();
        let text = |path: &str| value.as_ref().and_then(|v| v.pointer(path)).and_then(|m| m.as_str()).map(str::to_owned);
        let code = text("/detail/code").unwrap_or_default();
        let detail = ["/error/message", "/error", "/message", "/detail/message", "/detail"].iter().find_map(|p| text(p));

        let (message, temporary) = match (status, code.as_str()) {
            (_, "billing_setup_required") => {
                ("your trial or balance has finished. Add credit in your PlotWeaver account.".into(), false)
            }
            (_, "payment_overdue") => ("a payment is overdue. Settle it in your PlotWeaver account.".into(), false),
            (_, "usage_limit_reached") => {
                ("you have used all your minutes for now. Raise the limit in your PlotWeaver account.".into(), false)
            }
            (_, "access_expired") => ("your access has expired. Renew it in your PlotWeaver account.".into(), false),
            (_, "account_suspended") => ("this account is suspended. Contact PlotWeaver support.".into(), false),
            (_, "service_not_enabled") => ("this service is not turned on for your account.".into(), false),
            (_, "password_change_required") => ("sign in to your PlotWeaver account and change your password first.".into(), false),
            (401 | 403, _) => ("your key was not accepted. Check it in Settings.".into(), false),
            (402, _) => (detail.unwrap_or_else(|| "your account needs credit.".into()), false),
            (413, _) => ("that recording is too big to send.".into(), false),
            (429, _) => ("too many requests right now.".into(), true),
            (500..=599, _) => ("the service is having trouble right now.".into(), true),
            (_, _) => (detail.unwrap_or_else(|| format!("request failed ({status}).")), false),
        };
        Error::Service { provider: provider.to_owned(), message, temporary }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plotweaver(status: u16, body: &str) -> Error {
        Error::from_status("PlotWeaver", status, body)
    }

    #[test]
    fn each_failure_has_its_own_message() {
        let finished = plotweaver(402, r#"{"detail":{"code":"billing_setup_required"}}"#);
        let overdue = plotweaver(402, r#"{"detail":{"code":"payment_overdue"}}"#);
        let limit = plotweaver(429, r#"{"detail":{"code":"usage_limit_reached"}}"#);
        let busy = plotweaver(429, r#"{"detail":{"code":"rate_limit_exceeded"}}"#);
        let key = plotweaver(401, r#"{"detail":"Invalid API key"}"#);
        let all = [&finished, &overdue, &limit, &busy, &key].map(|e| e.to_string());
        for (i, message) in all.iter().enumerate() {
            assert!(all.iter().skip(i + 1).all(|other| other != message), "{message}");
        }
        assert!(all[0].contains("Add credit"));
        assert!(all[4].contains("key was not accepted"));
    }

    #[test]
    fn only_passing_trouble_is_tried_again() {
        assert!(Error::Network("PlotWeaver".into()).is_temporary());
        assert!(plotweaver(503, "").is_temporary());
        assert!(plotweaver(429, r#"{"detail":{"code":"rate_limit_exceeded"}}"#).is_temporary());
        assert!(!plotweaver(429, r#"{"detail":{"code":"usage_limit_reached"}}"#).is_temporary());
        assert!(!plotweaver(402, "").is_temporary());
        assert!(!plotweaver(401, "").is_temporary());
        assert!(!Error::NothingHeard.is_temporary());
    }
}
