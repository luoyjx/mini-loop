//! The plan that an agent keeps.

use ml_protocol::{Json, Object, Style, object, text};

/// The most steps that a list may have.
const MAX_ITEMS: usize = 20;
/// The most characters of one text. The list is sent again with every change, so a long
/// text would fill the context over and over.
const MAX_TEXT: usize = 2_000;

/// A list of steps, at most one of them in progress.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Todos {
    items: Vec<Object>,
}

impl Todos {
    /// Takes over a stored list without checking it.
    pub fn restore(items: &Json) -> Todos {
        let items = items.as_array().unwrap_or(&[]).iter();
        Todos {
            items: items.filter_map(Json::as_object).cloned().collect(),
        }
    }

    /// Replaces the list by what the model sent, or says what is wrong with that.
    pub fn update(&mut self, items: &Json) -> Result<(), String> {
        let items = items.as_array().ok_or("items must be a list")?;
        let mut checked = Vec::new();
        for (at, item) in items.iter().enumerate() {
            let item = item
                .as_object()
                .ok_or_else(|| format!("Item {at}: must be an object"))?;
            let content = phrase(item, "content");
            let status = field(item, "status").unwrap_or_else(|| "pending".to_owned());
            let status = status.to_lowercase();
            let active = phrase(item, "activeForm");
            if content.is_empty() {
                return Err(format!("Item {at}: content required"));
            }
            if !["pending", "in_progress", "completed"].contains(&status.as_str()) {
                return Err(format!("Item {at}: invalid status '{status}'"));
            }
            if active.is_empty() {
                return Err(format!("Item {at}: activeForm required"));
            }
            checked.push(object! {
                "content" => content,
                "status" => status,
                "activeForm" => active,
            });
        }
        if checked.len() > MAX_ITEMS {
            return Err(format!("Max {MAX_ITEMS} todos"));
        }
        let in_progress = |item: &&Object| item.str("status") == Some("in_progress");
        if checked.iter().filter(in_progress).count() > 1 {
            return Err("Only one in_progress allowed".to_owned());
        }
        self.items = checked;
        Ok(())
    }

    /// The list as the model sees it.
    pub fn render(&self) -> String {
        if self.items.is_empty() {
            return "No todos.".to_owned();
        }
        let line = |item: &Object| {
            let field = |key| item.str(key).unwrap_or("");
            let content = field("content");
            match field("status") {
                "completed" => format!("[x] {content}\n"),
                "in_progress" => format!("[>] {content} <- {}\n", field("activeForm")),
                "pending" => format!("[ ] {content}\n"),
                _ => format!("[?] {content}\n"),
            }
        };
        let lines: String = self.items.iter().map(line).collect();
        let (completed, all) = (self.completed(), self.items.len());
        format!("{lines}\n({completed}/{all} completed)")
    }

    /// Whether there are no steps.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Whether a step is not completed.
    pub fn has_open_items(&self) -> bool {
        self.completed() < self.items.len()
    }

    /// The list as it is stored and shown to clients.
    pub fn to_json(&self) -> Json {
        self.items.iter().cloned().collect()
    }

    fn completed(&self) -> usize {
        let completed = |item: &&Object| item.str("status") == Some("completed");
        self.items.iter().filter(completed).count()
    }
}

/// A field as text. A model may leave out the quotes around a number.
fn field(item: &Object, key: &str) -> Option<String> {
    item.get(key).map(|value| match value {
        Json::Str(text) => text.clone(),
        other => other.write(Style::UNICODE),
    })
}

/// A field as text without the space around it, cut if it is too long.
fn phrase(item: &Object, key: &str) -> String {
    let text = field(item, key).unwrap_or_default();
    let text = text::strip(&text);
    match text::len(text) > MAX_TEXT {
        true => format!("{} [truncated]", text::head(text, MAX_TEXT)),
        false => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(content: &str, status: &str, active: &str) -> Json {
        Json::from(object! {"content" => content, "status" => status, "activeForm" => active})
    }

    fn list(text: &str) -> Json {
        Json::parse(text).unwrap()
    }

    #[test]
    fn a_plan_is_shown_with_its_progress() {
        let mut todos = Todos::default();
        assert!(todos.is_empty() && !todos.has_open_items());
        assert_eq!(todos.render(), "No todos.");
        let steps = Json::from(vec![
            step("读", "completed", "reading"),
            step(" write\n", "IN_PROGRESS", " writing "),
            list(r#"{"content": "check", "activeForm": "checking"}"#),
        ]);
        todos.update(&steps).unwrap();
        assert_eq!(
            todos.render(),
            "[x] 读\n[>] write <- writing\n[ ] check\n\n(1/3 completed)"
        );
        assert!(todos.has_open_items() && !todos.is_empty());
        todos
            .update(&Json::from(vec![step("a", "completed", "b")]))
            .unwrap();
        assert!(!todos.has_open_items() && !todos.is_empty());
        assert_eq!(todos.render(), "[x] a\n\n(1/1 completed)");
    }

    #[test]
    fn a_wrong_list_changes_nothing() {
        let mut todos = Todos::default();
        todos
            .update(&Json::from(vec![step("a", "pending", "b")]))
            .unwrap();
        let before = todos.clone();
        for (items, problem) in [
            (r#"{"content": "a"}"#, "items must be a list"),
            (
                r#"[{"content": "a", "activeForm": "b"}, "c"]"#,
                "Item 1: must be an object",
            ),
            (
                r#"[{"activeForm": "b", "status": "x"}]"#,
                "Item 0: content required",
            ),
            (
                r#"[{"content": " ", "activeForm": "b"}]"#,
                "Item 0: content required",
            ),
            (
                r#"[{"content": "a", "status": " Done"}]"#,
                "Item 0: invalid status ' done'",
            ),
            (
                r#"[{"content": "a", "status": 3}]"#,
                "Item 0: invalid status '3'",
            ),
            (
                r#"[{"content": "a", "activeForm": "\u001f"}]"#,
                "Item 0: activeForm required",
            ),
        ] {
            assert_eq!(todos.update(&list(items)), Err(problem.to_owned()));
            assert_eq!(todos, before);
        }
    }

    #[test]
    fn a_plan_has_at_most_twenty_steps_and_one_in_progress() {
        let steps =
            |count: usize, status| -> Json { (0..count).map(|_| step("a", status, "b")).collect() };
        let mut todos = Todos::default();
        assert_eq!(todos.update(&steps(20, "pending")), Ok(()));
        assert_eq!(
            todos.update(&steps(21, "pending")),
            Err("Max 20 todos".to_owned())
        );
        assert_eq!(todos.update(&steps(1, "in_progress")), Ok(()));
        let two = Err("Only one in_progress allowed".to_owned());
        assert_eq!(todos.update(&steps(2, "in_progress")), two);
        assert_eq!(todos.update(&steps(0, "")), Ok(()));
        assert!(todos.is_empty());
    }

    #[test]
    fn long_texts_are_cut_and_numbers_are_read_as_text() {
        let mut todos = Todos::default();
        let exact = "界".repeat(MAX_TEXT);
        let steps = Json::from(vec![
            step(&format!(" {exact} "), "pending", &format!("{exact}x")),
            list(r#"{"content": 5, "activeForm": 1.50}"#),
        ]);
        todos.update(&steps).unwrap();
        let stored = todos.to_json();
        let stored = stored.as_array().unwrap();
        let cut = format!("{exact} [truncated]");
        assert_eq!(stored[0], step(&exact, "pending", &cut));
        assert_eq!(stored[1], step("5", "pending", "1.5"));
    }

    #[test]
    fn a_stored_list_is_taken_over_as_it_is() {
        let mut todos = Todos::default();
        todos
            .update(&Json::from(vec![step("a", "in_progress", "b")]))
            .unwrap();
        assert_eq!(Todos::restore(&todos.to_json()), todos);
        for damaged in ["null", "{}", "[1, null]"] {
            assert!(Todos::restore(&list(damaged)).is_empty(), "{damaged}");
        }
        let odd = Todos::restore(&list(r#"[{"content": "a", "status": "later"}, {}]"#));
        assert_eq!(odd.render(), "[?] a\n[?] \n\n(0/2 completed)");
        assert!(odd.has_open_items());
    }
}
