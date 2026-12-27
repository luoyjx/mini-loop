//! The Web UI of the Python runtime, unchanged, as one page.

/// The page that `/ui` serves.
pub fn ui() -> String {
    let page = include_str!("../../../../python/mini_loop/webui/index.html");
    let style = include_str!("../../../../python/mini_loop/webui/app.css");
    let script = include_str!("../../../../python/mini_loop/webui/app.js");
    page.replacen("/*CSS*/", style, 1)
        .replacen("/*JS*/", script, 1)
}

/// The headers of every response: what the page may load, and that nobody may frame it.
///
/// The page shows what a model and its tools have written. If any of that ever ran as a
/// script, it could still not send the token of the user to another server.
pub const SECURITY_HEADERS: [(&str, &str); 4] = [
    (
        "content-security-policy",
        "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; \
         connect-src 'self'; img-src 'self' data:; base-uri 'none'; form-action 'none'; \
         frame-ancestors 'none'",
    ),
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    ("referrer-policy", "no-referrer"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use ml_contracts::{Expect, fixture};
    use ml_protocol::sha256;

    #[test]
    fn the_page_and_its_headers_are_those_of_python() {
        let contract = fixture("webui");
        assert_eq!(sha256::hex(ui()), contract.text("ui_sha256"));
        for case in contract.list("cases") {
            let headers = case.map("headers").iter();
            let mut headers: Vec<_> = headers
                .map(|(name, value)| (name.to_lowercase(), value.as_str().unwrap()))
                .collect();
            headers.sort();
            let mut ours = SECURITY_HEADERS.map(|(name, value)| (name.to_owned(), value));
            ours.sort();
            assert_eq!(headers, ours);
        }
        assert_eq!(contract.list("cases").len(), 16);
    }
}
