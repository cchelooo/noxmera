//! Reads the INI-like and CSS-like files of the recipe viewers as byte ranges, so a value
//! can be replaced without touching comments, order or spacing. Anything it does not
//! understand is an error, and then the file is left as it was.
use std::{collections::BTreeMap, ops::Range};
#[derive(Clone)]
/// Where a setting is in the source: its value alone, and the whole declaration.
pub(super) struct Entry {
    pub value: Range<usize>,
    pub declaration: Range<usize>,
}
pub(super) struct Document {
    pub source: String,
    pub entries: BTreeMap<String, Vec<Entry>>,
    /// Where a new setting goes in each group.
    blocks: BTreeMap<String, usize>,
    css: bool,
    options: bool,
}
fn invalid() -> String {
    "Invalid recipe-viewer configuration; original kept".into()
}
/// Skips spaces and comments.
fn trivia(bytes: &[u8], cursor: &mut usize) -> Result<(), String> {
    loop {
        while *cursor < bytes.len() && bytes[*cursor].is_ascii_whitespace() {
            *cursor += 1;
        }
        if bytes.get(*cursor..*cursor + 2) == Some(b"/*") {
            let Some(end) = bytes[*cursor + 2..].windows(2).position(|w| w == b"*/") else {
                return Err(invalid());
            };
            *cursor += end + 4;
        } else if bytes.get(*cursor..*cursor + 2) == Some(b"//") {
            while *cursor < bytes.len() && bytes[*cursor] != b'\n' {
                *cursor += 1;
            }
        } else {
            return Ok(());
        }
    }
}
/// Skips a quoted string; `cursor` is on its first quote.
fn quoted(bytes: &[u8], cursor: &mut usize) -> Result<(), String> {
    let quote = bytes[*cursor];
    *cursor += 1;
    while *cursor < bytes.len() {
        match bytes[*cursor] {
            b'\\' => *cursor += 2,
            c if c == quote => {
                *cursor += 1;
                return Ok(());
            }
            _ => *cursor += 1,
        }
    }
    Err(invalid())
}
/// Rejects unbalanced or absurdly nested JSON5 before handing it to a recursive parser.
pub(super) fn bounded_json(source: &str) -> Result<(), String> {
    let b = source.as_bytes();
    let (mut p, mut depth) = (0, 0_u32);
    while p < b.len() {
        trivia(b, &mut p)?;
        if p >= b.len() {
            break;
        }
        match b[p] {
            b'\'' | b'"' => quoted(b, &mut p)?,
            b'{' | b'[' => {
                depth += 1;
                if depth > 64 {
                    return Err(invalid());
                }
                p += 1;
            }
            b'}' | b']' => {
                depth = depth.checked_sub(1).ok_or_else(invalid)?;
                p += 1;
            }
            _ => p += 1,
        }
    }
    if depth != 0 {
        return Err(invalid());
    }
    Ok(())
}
impl Document {
    pub fn ini(source: String, separator: char) -> Result<Self, String> {
        let mut doc = Self {
            source,
            entries: BTreeMap::new(),
            blocks: BTreeMap::new(),
            css: false,
            options: separator == ':',
        };
        let (mut group, mut offset) = (String::new(), 0);
        for line in doc.source.split_inclusive('\n') {
            let content = line.trim();
            if content.starts_with('[') {
                let end = content.find(']').ok_or_else(invalid)?;
                doc.blocks.insert(group.clone(), offset);
                group = content[1..end].to_owned();
            } else if !content.is_empty() && !content.starts_with(['#', ';']) {
                let Some(split) = line.find(separator) else {
                    return Err(invalid());
                };
                let name = line[..split].trim();
                if name.is_empty() {
                    return Err(invalid());
                }
                let rest = &line[split + 1..];
                let start = offset + split + 1 + rest.len() - rest.trim_start().len();
                let mut end = offset + line.trim_end().len();
                if separator == '=' {
                    let b = doc.source.as_bytes();
                    let mut cursor = start;
                    while cursor < end {
                        if matches!(b[cursor], b'\'' | b'"') {
                            quoted(b, &mut cursor)?;
                        } else if matches!(b[cursor], b'#' | b';') {
                            end = cursor;
                            break;
                        } else {
                            cursor += 1;
                        }
                    }
                    while end > start && b[end - 1].is_ascii_whitespace() {
                        end -= 1;
                    }
                }
                let key = if group.is_empty() {
                    name.into()
                } else {
                    format!("{group}.{name}")
                };
                doc.entries.entry(key).or_default().push(Entry {
                    value: start..end,
                    declaration: offset..offset + line.len(),
                });
            }
            offset += line.len();
        }
        doc.blocks.insert(group, doc.source.len());
        Ok(doc)
    }
    pub fn css(source: String) -> Result<Self, String> {
        let mut doc = Self {
            source,
            entries: BTreeMap::new(),
            blocks: BTreeMap::new(),
            css: true,
            options: false,
        };
        let b = doc.source.as_bytes();
        let mut p = 0;
        while p < b.len() {
            trivia(b, &mut p)?;
            if p == b.len() {
                break;
            }
            if b[p] != b'#' {
                return Err(invalid());
            }
            p += 1;
            let start = p;
            while p < b.len() && (b[p].is_ascii_alphanumeric() || matches!(b[p], b'_' | b'-')) {
                p += 1;
            }
            if start == p {
                return Err(invalid());
            }
            let group = doc.source[start..p].to_owned();
            trivia(b, &mut p)?;
            if b.get(p) != Some(&b'{') {
                return Err(invalid());
            }
            p += 1;
            loop {
                trivia(b, &mut p)?;
                if p >= b.len() {
                    return Err(invalid());
                }
                if b[p] == b'}' {
                    doc.blocks.entry(group.clone()).or_insert(p);
                    p += 1;
                    break;
                }
                let declaration = p;
                let name_start = p;
                while p < b.len()
                    && (b[p].is_ascii_alphanumeric() || matches!(b[p], b'_' | b'-' | b'.'))
                {
                    p += 1;
                }
                if name_start == p {
                    return Err(invalid());
                }
                let name = doc.source[name_start..p].to_owned();
                trivia(b, &mut p)?;
                if b.get(p) != Some(&b':') {
                    return Err(invalid());
                }
                p += 1;
                trivia(b, &mut p)?;
                let start = p;
                while p < b.len() && b[p] != b';' {
                    match b[p] {
                        b'\'' | b'"' => quoted(b, &mut p)?,
                        b'{' | b'}' => return Err(invalid()),
                        _ => p += 1,
                    }
                }
                if p == b.len() {
                    return Err(invalid());
                }
                let mut end = p;
                while end > start && b[end - 1].is_ascii_whitespace() {
                    end -= 1;
                }
                p += 1;
                doc.entries
                    .entry(format!("{group}.{name}"))
                    .or_default()
                    .push(Entry {
                        value: start..end,
                        declaration: declaration..p,
                    });
            }
        }
        Ok(doc)
    }
    pub fn values(&self, key: &str) -> Vec<&str> {
        self.entries
            .get(key)
            .into_iter()
            .flatten()
            .map(|e| &self.source[e.value.clone()])
            .collect()
    }
    pub fn patch(self, changes: BTreeMap<String, Vec<String>>) -> Result<Vec<u8>, String> {
        let mut edits = Vec::<(Range<usize>, String)>::new();
        let mut additions = BTreeMap::<String, String>::new();
        for (key, values) in changes {
            let (group, name) = if !self.options && (self.css || key.contains('.')) {
                key.split_once('.').ok_or_else(invalid)?
            } else {
                ("", key.as_str())
            };
            let old = self
                .entries
                .get(&key)
                .map(Vec::as_slice)
                .unwrap_or_default();
            for (index, entry) in old.iter().enumerate() {
                if let Some(value) = values.get(index) {
                    edits.push((entry.value.clone(), value.clone()));
                } else {
                    edits.push((entry.declaration.clone(), String::new()));
                }
            }
            for value in values.iter().skip(old.len()) {
                additions
                    .entry(group.into())
                    .or_default()
                    .push_str(&if self.css {
                        format!("\t{name}: {value};\n")
                    } else if group.is_empty() {
                        format!("{name}:{value}\n")
                    } else {
                        format!("\t{name} = {value}\n")
                    });
            }
        }
        let mut appended = String::new();
        let mut at = BTreeMap::<usize, String>::new();
        for (group, text) in additions {
            if let Some(&position) = self.blocks.get(&group) {
                let prefix = if position > 0 && self.source.as_bytes()[position - 1] != b'\n' {
                    "\n"
                } else {
                    ""
                };
                at.entry(position)
                    .or_default()
                    .push_str(&format!("{prefix}{text}"));
            } else if self.css {
                appended.push_str(&format!("\n#{group} {{\n{text}}}\n"));
            } else {
                appended.push_str(&format!("\n[{group}]\n{text}"));
            }
        }
        if !appended.is_empty() {
            at.entry(self.source.len()).or_default().push_str(&appended);
        }
        for (position, text) in at {
            edits.push((position..position, text));
        }
        edits.sort_by(|a, b| {
            b.0.start
                .cmp(&a.0.start)
                .then_with(|| b.0.end.cmp(&a.0.end))
        });
        let mut previous = self.source.len();
        let mut source = self.source;
        for (range, value) in edits {
            if range.end > previous {
                return Err(invalid());
            }
            previous = range.start;
            source.replace_range(range, &value);
        }
        Ok(source.into_bytes())
    }
}
