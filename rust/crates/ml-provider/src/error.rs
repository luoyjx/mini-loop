//! What can go wrong with one request.

use std::fmt;
use std::time::Duration;

use ml_protocol::{Cancelled, Json, text};

/// Which kind of failure it is, since each is handled differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// The work was told to stop.
    Cancelled,
    /// The provider has no capacity (529).
    Overloaded,
    /// Too many requests (429).
    RateLimited,
    /// The connection failed or broke off, or the server had an error of its own (408, 409
    /// and 5xx except 529). A model call has no side effects, so it can be repeated.
    Unavailable,
    /// The conversation does not fit into the context window.
    PromptTooLong,
    /// The provider objects to `max_tokens`, for example because it is more than the model
    /// can write.
    OutputLimit,
    /// Anything else, which repeating will not help.
    Other,
}

impl ErrorKind {
    /// The kind of a failure that the provider reported.
    ///
    /// The status and the type that it gives come first. Its words decide where those say
    /// nothing: an endpoint that is only compatible may report a limit as prose.
    fn reported(status: Option<u16>, kind: &str, words: &str) -> ErrorKind {
        let words = words.to_lowercase();
        let any = |phrases: &[&str]| phrases.iter().any(|phrase| words.contains(phrase));
        // A number has to stand alone. A count of 214290 tokens is not a status of 429.
        let number = |number: &str| {
            words
                .split(|character: char| !character.is_alphanumeric())
                .any(|word| word == number)
        };
        match (status, kind) {
            (Some(529), _) | (_, "overloaded_error") => ErrorKind::Overloaded,
            (Some(429), _) | (_, "rate_limit_error") => ErrorKind::RateLimited,
            _ if any(&["overloaded"]) || number("529") => ErrorKind::Overloaded,
            _ if any(&["rate limit", "ratelimit"]) || number("429") => ErrorKind::RateLimited,
            _ if any(&[
                "prompt is too long",
                "prompt_too_long",
                "prompt_is_too_long",
                "context_length_exceeded",
                "max_context",
                "too many tokens",
            ]) =>
            {
                ErrorKind::PromptTooLong
            }
            (Some(408 | 409 | 500..=599), _) | (_, "api_error" | "timeout_error") => {
                ErrorKind::Unavailable
            }
            _ if any(&["max_tokens"]) => ErrorKind::OutputLimit,
            _ => ErrorKind::Other,
        }
    }
}

/// Why a request got no reply.
#[derive(Clone, Debug, PartialEq)]
pub struct ProviderError {
    /// Which kind of failure it is.
    pub kind: ErrorKind,
    /// The HTTP status, if there was a response.
    pub status: Option<u16>,
    /// What the provider or the system said. Without credentials.
    pub message: String,
    /// How long the provider asks to wait.
    pub retry_after: Option<Duration>,
}

impl ProviderError {
    /// A failure without a response that explains it.
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> ProviderError {
        ProviderError {
            kind,
            status: None,
            message: message.into(),
            retry_after: None,
        }
    }

    /// What an error response, or an `error` event in a stream, says in its `body`.
    pub(crate) fn reported(
        status: Option<u16>,
        body: &[u8],
        retry_after: Option<Duration>,
    ) -> ProviderError {
        let body = String::from_utf8_lossy(body);
        let json = Json::parse(&body).ok();
        let error = json.as_ref().and_then(|body| body.get("error"));
        let field = |name| error.and_then(|error| error.get(name)?.as_str());
        let kind = field("type").unwrap_or("");
        let said = match field("message") {
            Some(message) if kind.is_empty() => message.to_owned(),
            Some(message) => format!("{kind}: {message}"),
            None => text::strip(&body).to_owned(),
        };
        let message = match status {
            Some(status) if said.is_empty() => format!("HTTP {status}"),
            Some(status) => format!("HTTP {status}: {said}"),
            None => said,
        };
        ProviderError {
            kind: ErrorKind::reported(status, kind, &body),
            status,
            message,
            retry_after,
        }
    }
}

impl From<Cancelled> for ProviderError {
    fn from(cancelled: Cancelled) -> ProviderError {
        ProviderError::new(ErrorKind::Cancelled, cancelled.to_string())
    }
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ProviderError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(status: Option<u16>, body: &str) -> ErrorKind {
        ProviderError::reported(status, body.as_bytes(), None).kind
    }

    /// The body that the provider sends with an error.
    fn error(kind: &str, message: &str) -> String {
        format!(r#"{{"type":"error","error":{{"type":"{kind}","message":"{message}"}}}}"#)
    }

    #[test]
    fn the_status_says_what_failed() {
        for (status, expected) in [
            (400, ErrorKind::Other),
            (401, ErrorKind::Other),
            (403, ErrorKind::Other),
            (404, ErrorKind::Other),
            (407, ErrorKind::Other),
            (408, ErrorKind::Unavailable),
            (409, ErrorKind::Unavailable),
            (410, ErrorKind::Other),
            (422, ErrorKind::Other),
            (428, ErrorKind::Other),
            (429, ErrorKind::RateLimited),
            (499, ErrorKind::Other),
            (500, ErrorKind::Unavailable),
            (528, ErrorKind::Unavailable),
            (529, ErrorKind::Overloaded),
            (530, ErrorKind::Unavailable),
            (599, ErrorKind::Unavailable),
            (302, ErrorKind::Other),
        ] {
            assert_eq!(kind(Some(status), "failure"), expected, "{status}");
            assert_eq!(kind(Some(status), ""), expected, "{status} without a body");
        }
    }

    #[test]
    fn an_event_has_only_a_type() {
        for (kind_name, expected) in [
            ("overloaded_error", ErrorKind::Overloaded),
            ("rate_limit_error", ErrorKind::RateLimited),
            ("api_error", ErrorKind::Unavailable),
            ("timeout_error", ErrorKind::Unavailable),
            ("invalid_request_error", ErrorKind::Other),
            ("authentication_error", ErrorKind::Other),
        ] {
            assert_eq!(kind(None, &error(kind_name, "no")), expected, "{kind_name}");
        }
    }

    #[test]
    fn words_decide_where_the_status_says_nothing() {
        for (words, expected) in [
            ("The engine is OVERLOADED", ErrorKind::Overloaded),
            ("upstream answered 529", ErrorKind::Overloaded),
            ("Rate limit exceeded", ErrorKind::RateLimited),
            ("RateLimitReached", ErrorKind::RateLimited),
            ("upstream answered (429)", ErrorKind::RateLimited),
            ("prompt is too long: 9 tokens > 8", ErrorKind::PromptTooLong),
            ("too many tokens in the request", ErrorKind::PromptTooLong),
            (
                "max_tokens: 64000 > 8192, which is the maximum",
                ErrorKind::OutputLimit,
            ),
            ("credit balance is too low", ErrorKind::Other),
        ] {
            assert_eq!(kind(Some(400), words), expected, "{words}");
            assert_eq!(
                kind(Some(400), &error("invalid_request_error", words)),
                expected
            );
        }
        let code = r#"{"error":{"message":"no","code":"context_length_exceeded"}}"#;
        assert_eq!(kind(Some(400), code), ErrorKind::PromptTooLong);
        assert_eq!(
            kind(Some(500), "prompt is too long"),
            ErrorKind::PromptTooLong,
            "sending the same again would fail again"
        );
    }

    #[test]
    fn digits_inside_a_count_or_an_id_are_no_status() {
        for words in [
            "prompt is too long: 214290 tokens > 200000 maximum",
            "prompt is too long: 152900 tokens > 150000 maximum",
            "prompt is too long (request req_a429b529c)",
        ] {
            assert_eq!(kind(Some(400), words), ErrorKind::PromptTooLong, "{words}");
        }
    }

    #[test]
    fn a_message_says_what_the_provider_said() {
        let message =
            |status, body: &str| ProviderError::reported(status, body.as_bytes(), None).message;
        let body = error("invalid_request_error", "bad");
        assert_eq!(
            message(Some(400), &body),
            "HTTP 400: invalid_request_error: bad"
        );
        assert_eq!(message(None, &body), "invalid_request_error: bad");
        assert_eq!(
            message(Some(502), " <html>bad gateway</html>\n"),
            "HTTP 502: <html>bad gateway</html>"
        );
        assert_eq!(
            message(Some(404), r#"{"detail":"no"}"#),
            r#"HTTP 404: {"detail":"no"}"#
        );
        assert_eq!(message(Some(503), ""), "HTTP 503");
        let broken = ProviderError::reported(Some(500), b"\xff\xfe", None).message;
        assert_eq!(broken, "HTTP 500: \u{fffd}\u{fffd}");
    }
}
