//! Finding files by pattern, with the rules of Python's `glob.iglob(…, recursive=True)`.

use std::fs;
use std::path::Path;

use ml_protocol::{CancelToken, Cancelled};

/// The paths below a directory that fit a pattern, in the order in which the file system
/// lists them. A path can come up more than once. Names that are not UTF-8 are passed over,
/// because no tool call could ask for them.
#[derive(Debug)]
pub(crate) struct Matches<'a> {
    root: &'a Path,
    parts: Vec<Part>,
    /// What is left to do, the next thing last. Kept here and not in recursive calls, so
    /// that neither a deep tree nor a long pattern can use up the stack.
    left: Vec<Step>,
}

/// What a pattern says between two slashes.
#[derive(Debug)]
enum Part {
    /// A name without wildcards. After a slash at the end of the pattern it is empty and
    /// fits every directory.
    Name(String),
    Pattern(Pattern),
    /// `**`: the directory itself and everything below it that is not hidden.
    Anywhere,
}

#[derive(Debug)]
enum Step {
    /// The path fits this many parts.
    Fits(String, usize),
    /// Everything below the path fits the part with this number, which is [`Part::Anywhere`].
    Below(String, usize),
}

impl<'a> Matches<'a> {
    /// The paths that fit `pattern`. Relative ones start at `root`.
    pub(crate) fn new(root: &'a Path, pattern: &str) -> Result<Matches<'a>, String> {
        let mut parts = Vec::new();
        let mut directory = pattern;
        while has_wildcard(directory) {
            let (before, name) = split(directory);
            parts.push(match name {
                "**" => Part::Anywhere,
                name if has_wildcard(name) => Part::Pattern(Pattern::new(name)),
                name => Part::Name(name.to_owned()),
            });
            directory = before;
        }
        parts.reverse();
        let start = if !parts.is_empty() {
            if directory.contains('\0') {
                return Err("embedded null byte".into());
            }
            true
        } else if pattern.ends_with('/') {
            root.join(pattern).is_dir()
        } else {
            fs::symlink_metadata(root.join(pattern)).is_ok()
        };
        let left = start.then(|| Step::Fits(directory.to_owned(), 0));
        Ok(Matches {
            root,
            parts,
            left: left.into_iter().collect(),
        })
    }

    /// The next path.
    pub(crate) fn next(&mut self, cancel: &CancelToken) -> Result<Option<String>, Cancelled> {
        while let Some(step) = self.left.pop() {
            cancel.check()?;
            let (path, number) = match &step {
                Step::Fits(path, number) | Step::Below(path, number) => (path, *number),
            };
            let Some(part) = self.parts.get(number) else {
                // The directory in which the search starts is not among the matches.
                if path.is_empty() {
                    continue;
                }
                return Ok(Some(path.clone()));
            };
            let is_last = number + 1 == self.parts.len();
            match (part, &step) {
                (Part::Name(name), _) => {
                    let found = join(path, name);
                    let place = self.root.join(&found);
                    let exists = if name.is_empty() {
                        place.is_dir()
                    } else {
                        fs::symlink_metadata(place).is_ok()
                    };
                    if exists {
                        self.left.push(Step::Fits(found, number + 1));
                    }
                }
                (Part::Pattern(pattern), _) => {
                    let entries = list(&self.root.join(path), !is_last, cancel)?;
                    let fitting = entries
                        .iter()
                        .rev()
                        .filter(|entry| pattern.fits(&entry.name));
                    let found =
                        fitting.map(|entry| Step::Fits(join(path, &entry.name), number + 1));
                    self.left.extend(found);
                }
                (Part::Anywhere, Step::Fits(..)) => {
                    let itself = Step::Fits(join(path, ""), number + 1);
                    self.left
                        .extend([Step::Below(path.clone(), number), itself]);
                }
                (Part::Anywhere, Step::Below(..)) => {
                    for entry in list(&self.root.join(path), !is_last, cancel)?.iter().rev() {
                        if entry.name.starts_with('.') {
                            continue;
                        }
                        let found = join(path, &entry.name);
                        if entry.may_hold_more {
                            self.left.push(Step::Below(found.clone(), number));
                        }
                        self.left.push(Step::Fits(found, number + 1));
                    }
                }
            }
        }
        Ok(None)
    }
}

struct Entry {
    name: String,
    /// Whether it is a directory or a symbolic link, which can point to one.
    may_hold_more: bool,
}

/// What is in the directory `path`, as far as it can be read.
fn list(
    path: &Path,
    only_directories: bool,
    cancel: &CancelToken,
) -> Result<Vec<Entry>, Cancelled> {
    let mut found = Vec::new();
    for entry in fs::read_dir(path)
        .into_iter()
        .flatten()
        .map_while(Result::ok)
    {
        cancel.check()?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let kind = entry.file_type();
        let is_link = kind.as_ref().is_ok_and(fs::FileType::is_symlink);
        let is_directory = kind.is_ok_and(|kind| kind.is_dir());
        if !only_directories || is_directory || (is_link && entry.path().is_dir()) {
            found.push(Entry {
                name,
                may_hold_more: is_directory || is_link,
            });
        }
    }
    Ok(found)
}

fn has_wildcard(pattern: &str) -> bool {
    pattern.contains(['*', '?', '['])
}

/// `os.path.split`: what comes before the last slash, and what comes after it.
fn split(path: &str) -> (&str, &str) {
    let (directory, name) = path.split_at(path.rfind('/').map_or(0, |slash| slash + 1));
    match directory.trim_end_matches('/') {
        "" => (directory, name),
        trimmed => (trimmed, name),
    }
}

/// `os.path.join` for a name without a slash.
fn join(directory: &str, name: &str) -> String {
    let slash = if directory.is_empty() || directory.ends_with('/') {
        ""
    } else {
        "/"
    };
    format!("{directory}{slash}{name}")
}

/// A pattern for one name: `*`, `?` and `[…]`.
#[derive(Debug)]
struct Pattern {
    tokens: Vec<Token>,
    /// Whether it begins with a dot. Otherwise it does not fit names that do.
    is_hidden: bool,
}

#[derive(Debug)]
enum Token {
    One(char),
    AnyOne,
    Any,
    OneOf(Set),
}

impl Pattern {
    fn new(pattern: &str) -> Pattern {
        let characters: Vec<char> = pattern.chars().collect();
        let mut tokens = Vec::new();
        let mut at = 0;
        let mut can_close = true;
        while let Some(&character) = characters.get(at) {
            at += 1;
            tokens.push(match character {
                '*' => Token::Any,
                '?' => Token::AnyOne,
                '[' if can_close => {
                    if let Some(length) = length_of_set(&characters[at..]) {
                        let set = Set::new(&characters[at..at + length]);
                        at += length + 1;
                        Token::OneOf(set)
                    } else {
                        // Nor can one that opens later. Looking again for each would take
                        // quadratic time.
                        can_close = false;
                        Token::One('[')
                    }
                }
                other => Token::One(other),
            });
        }
        Pattern {
            tokens,
            is_hidden: pattern.starts_with('.'),
        }
    }

    fn fits(&self, name: &str) -> bool {
        if name.starts_with('.') && !self.is_hidden {
            return false;
        }
        let name: Vec<char> = name.chars().collect();
        let (mut token, mut at) = (0, 0);
        // Where to go on when something does not fit: after the last `*`, which then takes
        // one character more. An earlier `*` never has to take more.
        let mut retry = None;
        while let Some(&character) = name.get(at) {
            let fits = match self.tokens.get(token) {
                Some(Token::Any) => {
                    token += 1;
                    retry = Some((token, at));
                    continue;
                }
                Some(Token::AnyOne) => true,
                Some(Token::One(one)) => *one == character,
                Some(Token::OneOf(set)) => set.contains(character),
                None => false,
            };
            if fits {
                token += 1;
                at += 1;
            } else if let Some((after, from)) = &mut retry {
                *from += 1;
                (token, at) = (*after, *from);
            } else {
                return false;
            }
        }
        let rest = &self.tokens[token..];
        rest.iter().all(|token| matches!(token, Token::Any))
    }
}

/// The number of characters before the `]` that ends a set, if there is one. Right at the
/// beginning a `]` is one of the characters of the set.
fn length_of_set(rest: &[char]) -> Option<usize> {
    let negation = usize::from(rest.first() == Some(&'!'));
    let first = negation + usize::from(rest.get(negation) == Some(&']'));
    let end = rest.iter().skip(first).position(|it| *it == ']')?;
    Some(first + end)
}

/// The characters between `[` and `]`.
#[derive(Debug, PartialEq)]
struct Set {
    is_negated: bool,
    single: Vec<char>,
    ranges: Vec<(char, char)>,
}

impl Set {
    /// Reads what `fnmatch.translate` would turn into a regular expression, its accidents
    /// included.
    fn new(text: &[char]) -> Set {
        // The text is cut at each hyphen that makes a range, which is then between the last
        // character of one piece and the first one of the next.
        let mut pieces: Vec<Vec<char>> = Vec::new();
        let mut start = 0;
        // A range needs a character before the hyphen, and that cannot be the end of
        // another range.
        let mut from = 1 + usize::from(text.first() == Some(&'!'));
        while let Some(found) = text.iter().skip(from).position(|it| *it == '-') {
            pieces.push(text[start..from + found].to_vec());
            start = from + found + 1;
            from = start + 2;
        }
        match (&text[start..], pieces.last_mut()) {
            // A hyphen at the end stands for itself.
            ([], Some(last)) => last.push('-'),
            (rest, _) => pieces.push(rest.to_vec()),
        }
        // A range that runs backwards is empty, and its ends disappear with it.
        for at in (1..pieces.len()).rev() {
            if pieces[at - 1].last() > pieces[at].first() {
                let piece = pieces.remove(at);
                pieces[at - 1].pop();
                pieces[at - 1].extend(piece.iter().skip(1));
            }
        }
        // This may also be a `!` that has come to the front only now.
        let is_negated = pieces[0].first() == Some(&'!');
        if is_negated {
            pieces[0].remove(0);
            if pieces[0].is_empty() && pieces.len() > 1 {
                // It was the beginning of a range, whose hyphen now has nothing before it.
                pieces.remove(0);
                pieces[0].insert(0, '-');
            }
        }
        let ends = |pair: &[Vec<char>]| Some((*pair[0].last()?, *pair[1].first()?));
        Set {
            is_negated,
            ranges: pieces.windows(2).filter_map(ends).collect(),
            single: pieces.concat(),
        }
    }

    fn contains(&self, character: char) -> bool {
        let is_between = |(first, last): &(char, char)| (*first..=*last).contains(&character);
        let is_listed = self.single.contains(&character) || self.ranges.iter().any(is_between);
        is_listed != self.is_negated
    }
}
