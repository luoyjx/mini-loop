//! Who is asking, and whether a browser was made to ask.

use std::hint::black_box;
use std::net::SocketAddr;

use ml_protocol::text::strip;

use crate::http::Request;

/// Whoever sent a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Principal {
    /// The name under which sessions are kept.
    pub id: String,
}

/// The tokens that are accepted and who they belong to.
#[derive(Clone, Default)]
pub struct Auth {
    /// Each token with its owner. Without any, nobody has to present one.
    owners: Vec<(String, String)>,
}

impl Auth {
    /// Reads the settings of the Python server: `MINILOOP_API_TOKENS`, which is a list, and
    /// `MINILOOP_API_TOKEN`. Without either, everybody is `anonymous`.
    pub fn from_settings(tokens: Option<&str>, token: Option<&str>) -> Result<Auth, String> {
        let list = strip(tokens.unwrap_or_default());
        let single = strip(token.unwrap_or_default());
        if list.is_empty() && single.is_empty() {
            return Ok(Auth::default());
        }
        if list.is_empty() {
            return Auth::new(vec![(single.to_owned(), "default".to_owned())]);
        }
        let mut owners: Vec<(String, String)> = Vec::new();
        for entry in list.split(',').map(strip).filter(|entry| !entry.is_empty()) {
            let (owner, token) = entry
                .split_once(':')
                .filter(|(_, token)| !token.is_empty())
                .ok_or("MINILOOP_API_TOKENS entries must be 'principal:token'")?;
            match owners.iter().find(|(known, _)| known == token) {
                // Both would act as one of them, and nobody would be told.
                Some((_, other)) if other != owner => {
                    return Err(format!(
                        "MINILOOP_API_TOKENS assigns one token to both {} and {}; a shared \
                         credential lets one caller act as the other",
                        quoted(other),
                        quoted(owner)
                    ));
                }
                Some(_) => {}
                None => owners.push((token.to_owned(), owner.to_owned())),
            }
        }
        Auth::new(owners)
    }

    fn new(owners: Vec<(String, String)>) -> Result<Auth, String> {
        if owners.is_empty() {
            return Err("TokenAuth needs at least one token".to_owned());
        }
        let is_half = |(token, owner): &(String, String)| token.is_empty() || owner.is_empty();
        if owners.iter().any(is_half) {
            return Err("tokens and principal ids must be non-empty".to_owned());
        }
        // Clients do not agree on how to put any other character into a header.
        if !owners.iter().all(|(token, _)| token.is_ascii()) {
            return Err("tokens must consist of ASCII characters".to_owned());
        }
        Ok(Auth { owners })
    }

    /// Whether tokens are required.
    pub fn is_configured(&self) -> bool {
        !self.owners.is_empty()
    }

    /// Who presents this `Authorization` header; `None` if nobody that is known.
    pub fn authenticate(&self, credential: Option<&str>) -> Option<Principal> {
        if !self.is_configured() {
            let id = "anonymous".to_owned();
            return Some(Principal { id });
        }
        let (scheme, presented) = credential?.split_once(' ')?;
        if !scheme.eq_ignore_ascii_case("bearer") {
            return None;
        }
        // All of them, whichever fits: the time must not tell how far down the list it is.
        let mut found = None;
        for (token, owner) in &self.owners {
            if is_same(token, presented) {
                found = Some(owner);
            }
        }
        found.map(|owner| Principal { id: owner.clone() })
    }

    /// Why the server must not listen on `host`: beyond this machine it needs tokens.
    ///
    /// An empty `host` counts as this machine, so it must not be taken for all addresses.
    pub fn refuses_to_listen_on(&self, host: &str) -> Option<String> {
        if self.is_configured() || matches!(host, "127.0.0.1" | "localhost" | "::1" | "") {
            return None;
        }
        Some(format!(
            "refusing to bind {host} without authentication: this would expose session \
             creation, shell execution and every recorded transcript to any caller. Set \
             MINILOOP_API_TOKEN, or bind 127.0.0.1."
        ))
    }

    /// Why the server, which listens on `address`, must not answer `request`: some web page
    /// has made the browser of the user send it.
    ///
    /// Sessions run commands, and any page that is open on this machine can reach a server
    /// on it. What the page cannot do is lie about itself:
    ///
    /// - `Origin` names the site of the page. A site other than this server is refused.
    /// - `Host` is what the page calls this server. The owner of a site can let its name
    ///   point to this machine (DNS rebinding), and then the browser takes the server for a
    ///   part of the site. So a name that is not known to be of this machine is refused.
    ///   With tokens any name will do, because such a page does not have one.
    ///
    /// A page can cause a GET request that has no `Origin`, but it does not see the answer.
    /// Such a request must therefore not change anything.
    pub fn refuses_to_answer(&self, request: &Request, address: SocketAddr) -> Option<String> {
        // Only a browser is of interest here, and no browser leaves this header out.
        let host = request.header("host")?;
        if let Some(origin) = request.header("origin") {
            let site = origin.split_once("://").map(|(_, site)| site);
            if !site.is_some_and(|site| site.eq_ignore_ascii_case(host)) {
                return Some(format!(
                    "refusing a request that a page of {origin} sends to {host}"
                ));
            }
        }
        if self.is_configured() || is_this_machine(host, address) {
            return None;
        }
        Some(format!(
            "refusing a request to {host} without authentication: a web site may be behind \
             this name. Set MINILOOP_API_TOKEN, or use localhost."
        ))
    }
}

/// Whether a `Host` header names this machine, or the address on which it listens. The port
/// does not matter: it is another one if the connection was forwarded.
fn is_this_machine(host: &str, address: SocketAddr) -> bool {
    let name = host.split(':').next().unwrap_or_default();
    if name.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let with_port = host.parse().or_else(|_| format!("{host}:80").parse());
    with_port.is_ok_and(|named: SocketAddr| named.ip().is_loopback() || named.ip() == address.ip())
}

/// Compares without stopping at the first difference: the time that would take tells how
/// much of a guess is right.
fn is_same(token: &str, presented: &str) -> bool {
    let pairs = token.bytes().zip(presented.bytes());
    let difference = pairs.fold(0, |seen, (one, other)| seen | (one ^ other));
    black_box(difference) == 0 && token.len() == presented.len()
}

/// `text` in quotation marks, as Python writes it.
fn quoted(text: &str) -> String {
    let mark = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut quoted = String::from(mark);
    for character in text.chars() {
        match character {
            '\'' | '"' if character != mark => quoted.push(character),
            _ => quoted.extend(character.escape_debug()),
        }
    }
    quoted.push(mark);
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;
    use ml_contracts::{Expect, fixture};
    use ml_protocol::Json;

    /// Checks who the recorded headers belong to.
    fn check(auth: &Auth, case: &Json) {
        let name = case.map("recipe").text("name");
        let before = case.at("before");
        assert_eq!(auth.is_configured(), before.flag("configured"), "{name}");
        for seen in before.list("observations") {
            let header = seen.at("header").as_str();
            let known = seen.at("principal").get("id").and_then(Json::as_str);
            // Here Python fails, which the client sees as a 500. To this server such a token
            // is as wrong as any other.
            let fails = !seen.at("error").is_null();
            assert!(!fails || header == Some("Bearer 中"), "{name}: {header:?}");
            let found = auth.authenticate(header);
            let found = found.as_ref().map(|principal| principal.id.as_str());
            assert_eq!(found, known, "{name}: {header:?}");
        }
    }

    /// Python accepts tokens with other characters than ASCII, but then it answers every
    /// request that presents a token with a 500. Here the settings are refused.
    fn is_unusable(auth: &Result<Auth, String>) -> bool {
        auth.as_ref()
            .is_err_and(|error| error == "tokens must consist of ASCII characters")
    }

    #[test]
    fn tokens_belong_to_who_python_says() {
        let contract = fixture("public-auth");
        let mut unusable = Vec::new();
        for case in contract.list("constructors") {
            let recipe = case.at("recipe");
            let owners = recipe.list("bindings").iter();
            let owners = owners.map(|it| (it.text("token").into(), it.text("principal").into()));
            let auth = Auth::new(owners.collect());
            if is_unusable(&auth) {
                unusable.push(recipe.text("name"));
                continue;
            }
            match auth {
                Ok(auth) => check(&auth, case),
                Err(error) => assert_eq!(error, case.map("construction_error").text("message")),
            }
        }
        let names = ["unicode-token-first", "unicode-token-last", "unicode-only"];
        assert_eq!(unusable, names);
        assert_eq!(contract.list("constructors").len(), 12);
    }

    #[test]
    fn settings_mean_what_they_mean_to_python() {
        let contract = fixture("public-auth");
        let mut unusable = Vec::new();
        for case in contract.list("environments") {
            let recipe = case.at("recipe");
            let own = recipe.at("environ");
            let settings = if own.is_null() {
                recipe.at("ambient")
            } else {
                own
            };
            let setting = |name| settings.get(name).and_then(Json::as_str);
            let (tokens, token) = ("MINILOOP_API_TOKENS", "MINILOOP_API_TOKEN");
            let auth = Auth::from_settings(setting(tokens), setting(token));
            if is_unusable(&auth) {
                unusable.push(recipe.text("name"));
                continue;
            }
            match auth {
                Ok(auth) => check(&auth, case),
                Err(error) => assert_eq!(error, case.map("construction_error").text("message")),
            }
        }
        assert_eq!(unusable, ["unicode-token-comparison"]);
        assert_eq!(contract.list("environments").len(), 24);
    }

    #[test]
    fn a_token_is_right_only_as_a_whole() {
        let auth = Auth::from_settings(Some("a:first,b:second,c:secondary"), None).unwrap();
        let owner = |token: &str| {
            let principal = auth.authenticate(Some(&format!("Bearer {token}")));
            principal.map(|principal| principal.id)
        };
        assert_eq!(owner("first").as_deref(), Some("a"));
        assert_eq!(owner("second").as_deref(), Some("b"));
        assert_eq!(owner("secondary").as_deref(), Some("c"));
        for wrong in [
            "",
            "f",
            "firs",
            "first ",
            "firsT",
            "secon",
            "seconda",
            "first,b:second",
        ] {
            assert_eq!(owner(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn without_tokens_only_this_machine_may_ask() {
        let contract = fixture("http");
        let (open, closed) = (
            Auth::default(),
            Auth::from_settings(Some("alice:token-a,bob:token-b"), None).unwrap(),
        );
        for case in contract.list("bind") {
            let host = case.text("host");
            let refusal = open.refuses_to_listen_on(host);
            assert_eq!(refusal.is_some(), case.flag("refused"), "{host}");
            assert_eq!(closed.refuses_to_listen_on(host), None);
        }
        assert_eq!(contract.list("bind").len(), 6);
        assert_eq!(
            open.refuses_to_listen_on("0.0.0.0").unwrap(),
            "refusing to bind 0.0.0.0 without authentication: this would expose session \
             creation, shell execution and every recorded transcript to any caller. Set \
             MINILOOP_API_TOKEN, or bind 127.0.0.1."
        );
        for case in contract.list("auth") {
            let header = case.at("authorization").as_str();
            let principal = closed.authenticate(header).map(|principal| principal.id);
            assert_eq!(principal.as_deref(), case.at("principal").as_str());
        }
        assert_eq!(contract.list("auth").len(), 8);
    }

    #[test]
    fn a_page_of_another_site_is_not_answered() {
        let open = Auth::default();
        let closed = Auth::from_settings(None, Some("x")).unwrap();
        let address = "192.168.1.5:8000".parse().unwrap();
        let answers = |auth: &Auth, host: Option<&str>, origin: Option<&str>| {
            let headers = [("host", host), ("origin", origin)];
            let headers = headers.iter().filter_map(|(name, value)| {
                value.map(|value| ((*name).to_owned(), value.to_owned()))
            });
            let request = Request {
                target: "/sessions".to_owned(),
                method: "POST".to_owned(),
                path: "/sessions".to_owned(),
                query: Vec::new(),
                headers: headers.collect(),
                body: Vec::new(),
            };
            auth.refuses_to_answer(&request, address).is_none()
        };
        // The names of this machine, whatever the port, and the address that was bound.
        for host in [
            "localhost",
            "localhost:8000",
            "LocalHost:9000",
            "127.0.0.1",
            "127.0.0.1:8000",
            "127.8.8.8:1",
            "[::1]",
            "[::1]:8000",
            "192.168.1.5",
            "192.168.1.5:8000",
        ] {
            let same = format!("http://{host}");
            assert!(answers(&open, Some(host), None), "{host}");
            assert!(answers(&open, Some(host), Some(&same)), "{host}");
        }
        // Names that somebody else can let point to this machine. A token makes up for it.
        for host in [
            "evil.example",
            "evil.example:8000",
            "localhost.evil.example",
            "127.0.0.1.evil.example:8000",
            "evil-localhost",
            "192.168.1.6:8000",
            "0.0.0.0:8000",
            "[::2]:8000",
            "::1",
            "[::1",
            "localhost.",
            "",
            ":8000",
            "@localhost",
        ] {
            let same = format!("https://{host}");
            assert!(!answers(&open, Some(host), None), "{host:?}");
            assert!(!answers(&open, Some(host), Some(&same)), "{host:?}");
            assert!(answers(&closed, Some(host), None), "{host:?}");
            assert!(answers(&closed, Some(host), Some(&same)), "{host:?}");
        }
        // Another site, also if it is on this machine or does not want to be named.
        for origin in [
            "https://evil.example",
            "http://localhost",
            "http://localhost:3000",
            "http://localhost:80000",
            "http://127.0.0.1:8000",
            "http://localhost:8000.evil.example",
            "http://evil.example/localhost:8000",
            "http://localhost:8000/",
            "null",
            "",
            "localhost:8000",
            "file://",
        ] {
            for auth in [&open, &closed] {
                assert!(
                    !answers(auth, Some("localhost:8000"), Some(origin)),
                    "{origin:?}"
                );
            }
        }
        assert!(answers(
            &closed,
            Some("localhost:8000"),
            Some("HTTP://LOCALHOST:8000")
        ));
        // Not a browser.
        assert!(answers(&open, None, None));
    }
}
