//! Minimal parser for Valve's text KeyValues format (`.vdf`, `.acf`).

#[derive(Debug, Clone, PartialEq)]
pub enum Vdf {
    Str(String),
    Obj(Vec<(String, Vdf)>),
}

impl Vdf {
    /// Case-insensitive child lookup (Valve files are inconsistent about key case).
    pub fn get(&self, key: &str) -> Option<&Vdf> {
        match self {
            Vdf::Obj(entries) => entries.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v),
            Vdf::Str(_) => None,
        }
    }

    pub fn str(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Vdf::Str(s) => Some(s),
            Vdf::Obj(_) => None,
        }
    }

    pub fn entries(&self) -> &[(String, Vdf)] {
        match self {
            Vdf::Obj(e) => e,
            Vdf::Str(_) => &[],
        }
    }
}

/// Parse a document: a sequence of `key value` pairs at the top level, returned as an object.
pub fn parse(input: &str) -> Result<Vdf, String> {
    let mut p = Parser { chars: input.trim_start_matches('\u{feff}').chars().peekable(), line: 1 };
    let root = p.object(false)?;
    Ok(Vdf::Obj(root))
}

struct Parser<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
    line: usize,
}

enum Tok {
    Str(String),
    Open,
    Close,
}

impl Parser<'_> {
    fn object(&mut self, nested: bool) -> Result<Vec<(String, Vdf)>, String> {
        let mut entries = Vec::new();
        loop {
            let key = match self.token()? {
                None if nested => {
                    return Err(format!("unexpected end of input (line {})", self.line));
                }
                None => return Ok(entries),
                Some(Tok::Close) if nested => return Ok(entries),
                Some(Tok::Close) => return Err(format!("unbalanced '}}' on line {}", self.line)),
                Some(Tok::Open) => return Err(format!("'{{' without a key on line {}", self.line)),
                Some(Tok::Str(k)) => k,
            };
            let value = match self.token()? {
                Some(Tok::Str(v)) => Vdf::Str(v),
                Some(Tok::Open) => Vdf::Obj(self.object(true)?),
                _ => {
                    return Err(format!("missing value for key {key:?} on line {}", self.line));
                }
            };
            entries.push((key, value));
        }
    }

    fn token(&mut self) -> Result<Option<Tok>, String> {
        loop {
            match self.chars.peek().copied() {
                None => return Ok(None),
                Some('\n') => {
                    self.line += 1;
                    self.chars.next();
                }
                Some(c) if c.is_whitespace() => {
                    self.chars.next();
                }
                Some('/') => {
                    // `// comment` to end of line
                    self.chars.next();
                    if self.chars.peek() == Some(&'/') {
                        while self.chars.peek().is_some_and(|&c| c != '\n') {
                            self.chars.next();
                        }
                    } else {
                        return Ok(Some(Tok::Str(self.bare("/".into()))));
                    }
                }
                Some('{') => {
                    self.chars.next();
                    return Ok(Some(Tok::Open));
                }
                Some('}') => {
                    self.chars.next();
                    return Ok(Some(Tok::Close));
                }
                Some('"') => {
                    self.chars.next();
                    return self.quoted().map(|s| Some(Tok::Str(s)));
                }
                Some('[') => {
                    // Conditional like [$WIN32]: skip it.
                    while self.chars.next().is_some_and(|c| c != ']') {}
                }
                Some(_) => return Ok(Some(Tok::Str(self.bare(String::new())))),
            }
        }
    }

    fn quoted(&mut self) -> Result<String, String> {
        let mut s = String::new();
        while let Some(c) = self.chars.next() {
            match c {
                '"' => return Ok(s),
                '\\' => match self.chars.next() {
                    Some('n') => s.push('\n'),
                    Some('t') => s.push('\t'),
                    Some(other) => s.push(other),
                    None => break,
                },
                '\n' => {
                    self.line += 1;
                    s.push('\n');
                }
                c => s.push(c),
            }
        }
        Err(format!("unterminated string starting near line {}", self.line))
    }

    fn bare(&mut self, mut s: String) -> String {
        while let Some(&c) = self.chars.peek() {
            if c.is_whitespace() || matches!(c, '"' | '{' | '}') {
                break;
            }
            s.push(c);
            self.chars.next();
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_library_folders() {
        let doc = r#"
"libraryfolders"
{
	"0"
	{
		"path"		"D:\\Steam"
		"apps"
		{
			"550"		"14964355816"
		}
	}
	// comment
	"1" { "path" "E:\\Games\\SteamLibrary" }
}"#;
        let v = parse(doc).unwrap();
        let lf = v.get("LibraryFolders").unwrap();
        assert_eq!(lf.entries().len(), 2);
        assert_eq!(lf.get("0").unwrap().str("path"), Some(r"D:\Steam"));
        assert_eq!(lf.get("1").unwrap().str("path"), Some(r"E:\Games\SteamLibrary"));
    }

    #[test]
    fn rejects_unbalanced() {
        assert!(parse(r#""a" { "b" "c" "#).is_err());
    }
}
