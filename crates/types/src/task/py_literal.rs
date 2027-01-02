//! Reads Python literals without evaluating anything. `parse`: text to `PyValue`, refusing deep nesting; `PyError`:
//! where reading failed; `Reader`: the recursive parser.

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum PyValue {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<PyValue>),
    Dict(Vec<(PyValue, PyValue)>),
}

impl PyValue {
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }

    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Dict(pairs) => pairs.iter().find(|(k, _)| k.as_str() == Some(key)).map(|(_, v)| v),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PyError(pub usize);

impl fmt::Display for PyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not a Python literal at character {}", self.0)
    }
}

impl std::error::Error for PyError {}

const DEPTH: usize = 64;

pub fn parse(text: &str) -> Result<PyValue, PyError> {
    let mut reader = Reader { chars: text.chars().collect(), at: 0 };
    let value = reader.value(0)?;
    reader.blank();
    if reader.at == reader.chars.len() { Ok(value) } else { Err(PyError(reader.at)) }
}

struct Reader {
    chars: Vec<char>,
    at: usize,
}

impl Reader {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn blank(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.at += 1;
        }
    }

    fn fail<T>(&self) -> Result<T, PyError> {
        Err(PyError(self.at))
    }

    fn eat(&mut self, c: char) -> bool {
        self.blank();
        let found = self.peek() == Some(c);
        if found {
            self.at += 1;
        }
        found
    }

    fn value(&mut self, depth: usize) -> Result<PyValue, PyError> {
        if depth > DEPTH {
            return self.fail();
        }
        self.blank();
        match self.peek() {
            Some(quote @ ('"' | '\'')) => {
                let mut text = self.string(quote)?;
                loop {
                    self.blank();
                    let Some(quote @ ('"' | '\'')) = self.peek() else { break };
                    text.push_str(&self.string(quote)?);
                }
                Ok(PyValue::Str(text))
            }
            Some('[') => self.items(']', depth).map(PyValue::List),
            Some('(') => self.items(')', depth).map(PyValue::List),
            Some('{') => self.dict(depth),
            Some(c) if c == '-' || c == '+' || c == '.' || c.is_ascii_digit() => self.number(),
            Some(c) if c.is_ascii_alphabetic() => {
                let start = self.at;
                while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
                    self.at += 1;
                }
                match self.chars[start..self.at].iter().collect::<String>().as_str() {
                    "True" => Ok(PyValue::Bool(true)),
                    "False" => Ok(PyValue::Bool(false)),
                    "None" => Ok(PyValue::None),
                    _ => Err(PyError(start)),
                }
            }
            _ => self.fail(),
        }
    }

    fn string(&mut self, quote: char) -> Result<String, PyError> {
        self.at += 1;
        let mut text = String::new();
        loop {
            let Some(c) = self.peek() else { return self.fail() };
            self.at += 1;
            match c {
                c if c == quote => return Ok(text),
                '\\' => {
                    let Some(escaped) = self.peek() else { return self.fail() };
                    self.at += 1;
                    text.push(match escaped {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        '0' => '\0',
                        '\\' | '\'' | '"' => escaped,
                        _ => return Err(PyError(self.at - 1)),
                    });
                }
                '\n' => return Err(PyError(self.at - 1)),
                c => text.push(c),
            }
        }
    }

    fn number(&mut self) -> Result<PyValue, PyError> {
        let start = self.at;
        if matches!(self.peek(), Some('-' | '+')) {
            self.at += 1;
        }
        while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_')) {
            let exponent = matches!(self.peek(), Some('e' | 'E'));
            self.at += 1;
            if exponent && matches!(self.peek(), Some('-' | '+')) {
                self.at += 1;
            }
        }
        let text: String = self.chars[start..self.at].iter().filter(|&&c| c != '_').collect();
        if let Ok(n) = text.parse::<i64>() {
            return Ok(PyValue::Int(n));
        }
        match text.parse::<f64>() {
            Ok(n) if n.is_finite() && text.chars().any(|c| c.is_ascii_digit()) => Ok(PyValue::Float(n)),
            _ => Err(PyError(start)),
        }
    }

    fn items(&mut self, close: char, depth: usize) -> Result<Vec<PyValue>, PyError> {
        self.at += 1;
        let mut items = Vec::new();
        loop {
            if self.eat(close) {
                return Ok(items);
            }
            items.push(self.value(depth + 1)?);
            if !self.eat(',') {
                return if self.eat(close) { Ok(items) } else { self.fail() };
            }
        }
    }

    fn dict(&mut self, depth: usize) -> Result<PyValue, PyError> {
        self.at += 1;
        if self.eat('}') {
            return Ok(PyValue::Dict(Vec::new()));
        }
        let first = self.value(depth + 1)?;
        if !self.eat(':') {
            let mut items = vec![first];
            loop {
                if !self.eat(',') {
                    return if self.eat('}') { Ok(PyValue::List(items)) } else { self.fail() };
                }
                if self.eat('}') {
                    return Ok(PyValue::List(items));
                }
                items.push(self.value(depth + 1)?);
            }
        }
        let mut pairs = vec![(first, self.value(depth + 1)?)];
        loop {
            if !self.eat(',') {
                return if self.eat('}') { Ok(PyValue::Dict(pairs)) } else { self.fail() };
            }
            if self.eat('}') {
                return Ok(PyValue::Dict(pairs));
            }
            let key = self.value(depth + 1)?;
            if !self.eat(':') {
                return self.fail();
            }
            pairs.push((key, self.value(depth + 1)?));
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::{PyValue, parse};

    #[test]
    fn a_ytdlp_option_dict_reads_and_code_does_not() {
        let opt = parse(r#"{"format": "bv*+ba", "playlist_items": "1:3", 'n': -2, 'r': 1.5, "x": [True, None], }"#);
        let opt = opt.unwrap();
        assert_eq!(opt.get("format"), Some(&PyValue::Str("bv*+ba".into())));
        assert_eq!(opt.get("n"), Some(&PyValue::Int(-2)));
        assert_eq!(opt.get("r"), Some(&PyValue::Float(1.5)));
        assert_eq!(opt.get("x"), Some(&PyValue::List(vec![PyValue::Bool(true), PyValue::None])));
        assert_eq!(parse("{'a', 'b'}"), Ok(PyValue::List(vec![PyValue::Str("a".into()), PyValue::Str("b".into())])));
        assert_eq!(parse(r#"'it\'s' "x""#), Ok(PyValue::Str("it'sx".into())));
        for code in ["__import__('os')", "{'a': open('x')}", "1 + 1", "[1, 2", "{'a' 1}", "'"] {
            assert!(parse(code).is_err(), "{code}");
        }
    }

    proptest! {
        #[test]
        fn no_text_panics(text in "\\PC{0,64}") {
            let _ = parse(&text);
        }

        #[test]
        fn deep_nesting_is_refused_not_overflowed(depth in 65usize..2000) {
            prop_assert!(parse(&"[".repeat(depth)).is_err());
        }
    }
}
