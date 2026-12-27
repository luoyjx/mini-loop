//! Reading what a client sent, and saying what is wrong with it.
//!
//! Everything that is wrong is reported at once, in the form in which the Python server
//! reports it.

use ml_protocol::{Json, Object, object};

use crate::http::{Request, Response};

/// The fields of a JSON body.
pub(crate) struct Body {
    pub(crate) fields: Object,
    problems: Vec<Json>,
}

impl Body {
    pub fn read(request: &Request) -> Result<Body, Response> {
        let invalid = |problem: Json| refuse(vec![problem]);
        let is_json = request.header("content-type").is_some_and(is_json);
        // A page of another site can have a browser send anything but JSON without asking.
        let fields = if request.body.is_empty() {
            Json::Null
        } else if is_json {
            Json::parse_bytes(&request.body).map_err(|error| {
                invalid(
                    object! {
                        "type" => "json_invalid",
                        "loc" => location(&["body"]),
                        "msg" => "JSON decode error",
                        "input" => Object::new(),
                        "ctx" => object! {"error" => error.to_string()},
                    }
                    .into(),
                )
            })?
        } else {
            String::from_utf8_lossy(&request.body).into_owned().into()
        };
        match fields {
            Json::Object(fields) => Ok(Body {
                fields,
                problems: Vec::new(),
            }),
            Json::Null => Err(invalid(problem(
                "missing",
                &["body"],
                "Field required",
                Json::Null,
            ))),
            other => {
                let text = "Input should be a valid dictionary or object to extract fields from";
                Err(invalid(problem(
                    "model_attributes_type",
                    &["body"],
                    text,
                    other,
                )))
            }
        }
    }

    fn wrong(&mut self, kind: &str, name: &str, text: &str) {
        let input = self.fields.get(name).cloned();
        self.problems
            .push(problem(kind, &["body", name], text, input.into()));
    }

    fn missing(&mut self, name: &str) {
        let input = Json::Object(self.fields.clone());
        self.problems
            .push(problem("missing", &["body", name], "Field required", input));
    }

    /// Text that may be left out.
    pub fn text(&mut self, name: &str) -> Option<String> {
        match self.fields.get(name) {
            None | Some(Json::Null) => None,
            Some(Json::Str(text)) => Some(text.clone()),
            Some(_) => {
                self.wrong("string_type", name, "Input should be a valid string");
                None
            }
        }
    }

    /// Text that has to be there. Empty if it is not, which [`Body::check`] reports.
    pub fn required_text(&mut self, name: &str) -> String {
        match self.fields.get(name) {
            None => self.missing(name),
            Some(Json::Null) => self.wrong("string_type", name, "Input should be a valid string"),
            Some(_) => return self.text(name).unwrap_or_default(),
        }
        String::new()
    }

    /// One of a few words, translated by `read`.
    pub fn word<T>(
        &mut self,
        name: &str,
        words: &str,
        read: impl Fn(&str) -> Option<T>,
    ) -> Option<T> {
        let found = self.fields.str(name).and_then(read);
        if found.is_none() && !self.fields.contains_key(name) {
            self.missing(name);
        } else if found.is_none() {
            let input = self.fields.get(name).cloned();
            self.problems.push(
                object! {
                    "type" => "literal_error",
                    "loc" => location(&["body", name]),
                    "msg" => format!("Input should be {words}"),
                    "input" => input,
                    "ctx" => object! {"expected" => words},
                }
                .into(),
            );
        }
        found
    }

    /// The same, for a word that may be left out.
    pub fn optional_word<T>(
        &mut self,
        name: &str,
        words: &str,
        read: impl Fn(&str) -> Option<T>,
    ) -> Option<T> {
        match self.fields.get(name) {
            None | Some(Json::Null) => None,
            Some(_) => self.word(name, words, read),
        }
    }

    /// Yes or no; no if it is left out.
    pub fn flag(&mut self, name: &str) -> bool {
        match self.fields.get(name) {
            None => false,
            Some(Json::Bool(flag)) => *flag,
            Some(_) => {
                self.wrong("bool_type", name, "Input should be a valid boolean");
                false
            }
        }
    }

    /// CronReq accepts the same boolean spellings as a query field and the
    /// numeric values 0 and 1. Other request types keep their own validators.
    fn cron_flag(&mut self, name: &str) -> bool {
        let value = match self.fields.get(name) {
            None => return true,
            Some(Json::Bool(value)) => return *value,
            Some(Json::Str(text)) => boolean(text),
            Some(number @ (Json::Int(_) | Json::Float(_))) => match number.as_f64() {
                Some(1.0) => Some(true),
                Some(0.0) => Some(false),
                _ => None,
            },
            _ => {
                self.wrong("bool_type", name, "Input should be a valid boolean");
                return false;
            }
        };
        value.unwrap_or_else(|| {
            self.wrong(
                "bool_parsing",
                name,
                "Input should be a valid boolean, unable to interpret input",
            );
            false
        })
    }

    pub fn cron(mut self) -> Result<Object, Response> {
        for key in ["cron", "prompt"] {
            let value = self.required_text(key);
            if self.fields.str(key).is_none() {
                continue;
            }
            let (kind, message, context) = if value.is_empty() {
                (
                    "string_too_short",
                    "String should have at least 1 character",
                    object! {"min_length"=>1},
                )
            } else if key == "cron" && value.chars().count() > 100 {
                (
                    "string_too_long",
                    "String should have at most 100 characters",
                    object! {"max_length"=>100},
                )
            } else {
                continue;
            };
            self.problems.push(
                object! {
                    "type"=>kind, "loc"=>location(&["body",key]), "msg"=>message,
                    "input"=>value, "ctx"=>context
                }
                .into(),
            );
        }
        let recurring = self.cron_flag("recurring");
        let durable = self.cron_flag("durable");
        if !self.problems.is_empty() {
            return Err(refuse(self.problems));
        }
        self.fields.insert("recurring", recurring);
        self.fields.insert("durable", durable);
        Ok(self.fields)
    }

    /// Reports what was wrong, if anything was. Nothing may be done before.
    pub fn check(self) -> Result<(), Response> {
        if self.problems.is_empty() {
            Ok(())
        } else {
            Err(refuse(self.problems))
        }
    }
}

/// A whole number in the query, or `default` if it is not there.
pub(crate) fn number(request: &Request, name: &str, default: i64) -> Result<i64, Response> {
    let Some(text) = request.query(name) else {
        return Ok(default);
    };
    text.trim().parse().map_err(|_| {
        let expected = "Input should be a valid integer, unable to parse string as an integer";
        refuse(vec![problem(
            "int_parsing",
            &["query", name],
            expected,
            text.into(),
        )])
    })
}

/// Yes or no in the query; no if it is not there.
pub(crate) fn flag(request: &Request, name: &str) -> Result<bool, Response> {
    let Some(text) = request.query(name) else {
        return Ok(false);
    };
    match boolean(text) {
        Some(value) => Ok(value),
        None => {
            let expected = "Input should be a valid boolean, unable to interpret input";
            Err(refuse(vec![problem(
                "bool_parsing",
                &["query", name],
                expected,
                text.into(),
            )]))
        }
    }
}

fn boolean(text: &str) -> Option<bool> {
    match text.to_ascii_lowercase().as_str() {
        "1" | "on" | "t" | "true" | "y" | "yes" => Some(true),
        "0" | "off" | "f" | "false" | "n" | "no" => Some(false),
        _ => None,
    }
}

fn is_json(content_type: &str) -> bool {
    let kind = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    kind.strip_prefix("application/")
        .is_some_and(|kind| kind == "json" || kind.ends_with("+json"))
}

fn location(path: &[&str]) -> Json {
    path.iter().copied().collect()
}

fn problem(kind: &str, path: &[&str], text: &str, input: Json) -> Json {
    object! {"type" => kind, "loc" => location(path), "msg" => text, "input" => input}.into()
}

fn refuse(problems: Vec<Json>) -> Response {
    Response::error(422, problems)
}
