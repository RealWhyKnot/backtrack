#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Vdf {
    Text(String),
    Map(Vec<(String, Vdf)>),
}

impl Vdf {
    pub(crate) fn get(&self, key: &str) -> Option<&Vdf> {
        match self {
            Vdf::Map(entries) => entries
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(key))
                .map(|(_, value)| value),
            Vdf::Text(_) => None,
        }
    }

    pub(crate) fn text(&self) -> Option<&str> {
        match self {
            Vdf::Text(text) => Some(text),
            Vdf::Map(_) => None,
        }
    }

    pub(crate) fn entries(&self) -> &[(String, Vdf)] {
        match self {
            Vdf::Map(entries) => entries,
            Vdf::Text(_) => &[],
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Open,
    Close,
    Word(String),
    Condition,
}

struct Lexer<'text> {
    chars: std::iter::Peekable<std::str::Chars<'text>>,
}

impl Iterator for Lexer<'_> {
    type Item = Token;

    fn next(&mut self) -> Option<Token> {
        loop {
            let ch = *self.chars.peek()?;
            if ch.is_whitespace() {
                self.chars.next();
                continue;
            }
            if ch == '/' {
                self.chars.next();
                if self.chars.peek() == Some(&'/') {
                    for skipped in self.chars.by_ref() {
                        if skipped == '\n' {
                            break;
                        }
                    }
                    continue;
                }
                let mut word = String::from('/');
                self.bare(&mut word);
                return Some(Token::Word(word));
            }
            return Some(match ch {
                '{' => {
                    self.chars.next();
                    Token::Open
                }
                '}' => {
                    self.chars.next();
                    Token::Close
                }
                '[' => {
                    for inner in self.chars.by_ref() {
                        if inner == ']' {
                            break;
                        }
                    }
                    Token::Condition
                }
                '"' => {
                    self.chars.next();
                    Token::Word(self.quoted())
                }
                _ => {
                    let mut word = String::new();
                    self.bare(&mut word);
                    Token::Word(word)
                }
            });
        }
    }
}

impl Lexer<'_> {
    fn quoted(&mut self) -> String {
        let mut out = String::new();
        while let Some(ch) = self.chars.next() {
            match ch {
                '"' => break,
                '\\' => match self.chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    None => break,
                },
                ch => out.push(ch),
            }
        }
        out
    }

    fn bare(&mut self, out: &mut String) {
        while let Some(&ch) = self.chars.peek() {
            if ch.is_whitespace() || matches!(ch, '{' | '}' | '"') {
                break;
            }
            out.push(ch);
            self.chars.next();
        }
    }
}

pub(crate) fn parse(text: &str) -> Vdf {
    let mut lexer = Lexer {
        chars: text.trim_start_matches('\u{feff}').chars().peekable(),
    };
    Vdf::Map(map(&mut lexer))
}

fn map(lexer: &mut Lexer) -> Vec<(String, Vdf)> {
    let mut entries = Vec::new();
    let mut pending: Option<String> = None;
    while let Some(token) = lexer.next() {
        match (token, pending.take()) {
            (Token::Close, _) => break,
            (Token::Condition, key) => pending = key,
            (Token::Open, Some(key)) => entries.push((key, Vdf::Map(map(lexer)))),
            (Token::Open, None) => {
                map(lexer);
            }
            (Token::Word(value), Some(key)) => entries.push((key, Vdf::Text(value))),
            (Token::Word(key), None) => pending = Some(key),
        }
    }
    entries
}
