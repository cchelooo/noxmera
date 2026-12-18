//! Every message the core writes in Spanish must reach the English UI translated.
//!
//! This reads the core sources, collects the literals that sit in error positions
//! (`Err(..)`, `Err(helper(..))`, `map_err(|_| ..)`, `ok_or(..)`, `ok_or_else(|| ..)`
//! and `const NAME: &str = ..`), fills their `{}` slots with a sample value and runs
//! them through the real `catalog_error_for` / `message_for`. A new core error with
//! no es/en pair in `messages.rs` fails here; text that never reaches the UI goes
//! on [`NOT_SHOWN`] with the reason.
use super::{catalog_error_for, message_for};
use std::path::{Path, PathBuf};

/// Core literals in error positions with nothing to translate, each with the reason.
const NOT_SHOWN: &[(&str, &str)] = &[
    (
        "XboxLive.signin XboxLive.offline_access",
        "OAuth scope sent to Microsoft, not a message",
    ),
    ("Extras: {}", "a name before serde_json's own parse error"),
    ("Sodium: {}", "a name before serde_json's own parse error"),
    (
        "Sodium Extra: {}",
        "a name before serde_json's own parse error",
    ),
];

/// Value put in each `{}` slot: a name or number the translation keeps as written.
const SAMPLE: &str = "Sample";

struct Literal {
    file: PathBuf,
    line: usize,
    /// Runtime text, with `{}` slots of a `format!` filled with [`SAMPLE`].
    text: String,
    /// Source text as written, `{}` slots included; what [`NOT_SHOWN`] lists.
    source: String,
}

#[test]
fn core_errors_reach_the_english_ui_translated() {
    let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("../noxmera-core/src");
    let files = core_files(&core);
    assert!(
        files.len() > 50,
        "core sources not found in {}",
        core.display()
    );
    let mut literals = Vec::new();
    for file in files {
        let source = std::fs::read_to_string(&file).unwrap();
        literals.extend(error_literals(&file, &source));
    }
    assert!(
        literals.len() > 500,
        "only {} core errors found",
        literals.len()
    );

    let mut missing = Vec::new();
    let mut allowed_seen = vec![false; NOT_SHOWN.len()];
    for literal in &literals {
        if let Some(index) = NOT_SHOWN
            .iter()
            .position(|(text, _)| *text == literal.source)
        {
            allowed_seen[index] = true;
            continue;
        }
        if !translates(&literal.text) {
            missing.push(format!(
                "{}:{}: {:?}",
                literal
                    .file
                    .strip_prefix(&core)
                    .unwrap_or(&literal.file)
                    .display(),
                literal.line,
                literal.source
            ));
        }
    }
    missing.sort();
    missing.dedup();
    assert!(
        missing.is_empty(),
        "{} core messages have no English translation; add their pair to \
         crates/noxmera-native/src/i18n/messages.rs (or to NOT_SHOWN with a reason \
         if the UI never shows them):\n{}",
        missing.len(),
        missing.join("\n")
    );
    let stale: Vec<_> = NOT_SHOWN
        .iter()
        .zip(allowed_seen)
        .filter(|(_, seen)| !seen)
        .map(|((text, _), _)| *text)
        .collect();
    assert!(
        stale.is_empty(),
        "NOT_SHOWN lists text the core no longer has: {stale:?}"
    );
}

/// True when the message reaches both UIs in their language: a Spanish message
/// changes for the English UI with no Spanish left around the kept values, and an
/// English one has a Spanish translation.
fn translates(text: &str) -> bool {
    if !has_words(text) {
        return true;
    }
    let english = catalog_error_for(true, text);
    let to_english = english != text && !looks_spanish(&english);
    to_english || (!looks_spanish(text) && message_for(false, text) != text)
}

/// Text with no lowercase letters outside the slots (`{}: {}`, `HTTP {}`) needs no translation.
fn has_words(text: &str) -> bool {
    text.replace(SAMPLE, "").chars().any(char::is_lowercase)
}

fn looks_spanish(text: &str) -> bool {
    const WORDS: &[&str] = &[
        "de", "del", "el", "la", "las", "los", "se", "que", "para", "con", "por", "una", "un",
        "es", "en", "sin", "y", "o", "al", "su", "sus", "pudo", "pudieron",
    ];
    text.chars().any(|c| "áéíóúñÁÉÍÓÚÑ¿¡".contains(c))
        || text
            .split(|c: char| !c.is_alphabetic())
            .any(|word| WORDS.contains(&word))
}

/// The core's `.rs` files that build without `cfg(test)`.
fn core_files(core: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    rust_files(core, &mut files);
    let modules: Vec<_> = files
        .iter()
        .map(|file| {
            (
                file.clone(),
                modules(file, &std::fs::read_to_string(file).unwrap()),
            )
        })
        .collect();
    let mut test_only: std::collections::HashSet<PathBuf> = files
        .iter()
        .filter(|file| {
            let name = file.file_name().unwrap().to_string_lossy();
            name == "tests.rs" || name.ends_with("_tests.rs")
        })
        .cloned()
        .collect();
    // Modules declared under `cfg(test)`, and every module of a test-only file.
    loop {
        let before = test_only.len();
        for (file, declared) in &modules {
            let parent_is_test = test_only.contains(file);
            for (child, test) in declared {
                if parent_is_test || *test {
                    test_only.insert(child.clone());
                }
            }
        }
        if test_only.len() == before {
            break;
        }
    }
    files.retain(|file| !test_only.contains(file));
    files
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
}

/// Files of the `mod name;` declarations in `file`, each with whether it only
/// builds with `cfg(test)`.
fn modules(file: &Path, source: &str) -> Vec<(PathBuf, bool)> {
    let lexed = lex(source);
    let code = &lexed.code;
    let test_code = test_items(code);
    let dir = file.parent().unwrap();
    let stem = file.file_stem().unwrap().to_string_lossy();
    let module_dir = if matches!(&*stem, "mod" | "lib" | "main") {
        dir.to_owned()
    } else {
        dir.join(&*stem)
    };
    let mut found = Vec::new();
    let mut search = 0;
    while let Some(position) = code[search..].find("mod ") {
        let start = search + position;
        search = start + 4;
        if start > 0 && code[..start].ends_with(|c: char| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let rest = &code[search..];
        let name_end = rest
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(rest.len());
        if name_end == 0 || !rest[name_end..].trim_start().starts_with(';') {
            continue;
        }
        let name = &rest[..name_end];
        let item_start = code[..start]
            .rfind([';', '{', '}'])
            .map_or(0, |index| index + 1);
        let attributes = &code[item_start..start];
        let path_attribute = lexed
            .literals
            .iter()
            .find(|literal| (item_start..start).contains(&literal.offset))
            .filter(|_| attributes.contains("#[path"));
        let child = match path_attribute {
            Some(path) => dir.join(&path.text),
            None if module_dir.join(format!("{name}.rs")).exists() => {
                module_dir.join(format!("{name}.rs"))
            }
            None => module_dir.join(name).join("mod.rs"),
        };
        let test = test_code.iter().any(|range| range.contains(&start)) || is_test_cfg(attributes);
        found.push((child, test));
    }
    found
}

/// True for `cfg(test)` and `cfg(any(test, ..))`, not for `cfg(not(test))`.
fn is_test_cfg(attributes: &str) -> bool {
    attributes.contains("#[cfg(")
        && attributes
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|word| word == "test")
        && !attributes.contains("not(test")
}

fn error_literals(file: &Path, source: &str) -> Vec<Literal> {
    let lexed = lex(source);
    let test_code = test_items(&lexed.code);
    let mut found = Vec::new();
    for raw in &lexed.literals {
        if test_code.iter().any(|range| range.contains(&raw.offset)) {
            continue;
        }
        let before = &lexed.code[..raw.offset];
        let format = match error_position(before) {
            Some(Position::Error { format }) => format,
            // A file name, key or URL is not a message.
            Some(Position::Text { format }) if raw.text.contains(' ') => format,
            _ => continue,
        };
        let text = if format {
            fill_slots(&raw.text)
        } else {
            raw.text.clone()
        };
        let source = if format {
            mark_slots(&raw.text)
        } else {
            raw.text.clone()
        };
        found.push(Literal {
            file: file.to_owned(),
            line: raw.line,
            text,
            source,
        });
    }
    found
}

enum Position {
    /// Text of an error; `format` when it is a `format!` string.
    Error { format: bool },
    /// A `const NAME: &str` or the body of a `fn .. -> String`: some are
    /// errors, others file names, keys or URLs.
    Text { format: bool },
}

/// Where a literal right after `before` sits, when that may be an error message.
fn error_position(before: &str) -> Option<Position> {
    let mut code = before.trim_end();
    let format = match code.strip_suffix("format!(") {
        Some(rest) => {
            code = rest.trim_end();
            true
        }
        None => false,
    };
    if let Some(rest) = code.strip_suffix('(') {
        let callee_start = rest
            .trim_end_matches(|c: char| c.is_alphanumeric() || c == '_' || c == ':')
            .len();
        let callee = &rest[callee_start..];
        let outer = rest[..callee_start].trim_end();
        let direct = matches!(callee, "Err" | "ok_or") || callee.ends_with("::Err");
        // A helper or variant inside `Err`: `Err(stop(..))`, `Err(InstanceError::Invalid(..))`.
        let wrapped = !callee.is_empty() && outer.ends_with("Err(");
        return (direct || wrapped).then_some(Position::Error { format });
    }
    if !format
        && let Some(rest) = code.strip_suffix('=').map(str::trim_end)
        && (rest.ends_with(": &str") || rest.ends_with(": &'static str"))
        && rest
            .rsplit(['\n', ';', '{', '}'])
            .next()?
            .contains("const ")
    {
        return Some(Position::Text { format: false });
    }
    let code = code.strip_suffix('{').map_or(code, str::trim_end);
    // Body of a helper that builds an error: `fn expired() -> String { "..".into() }`.
    if code.ends_with("-> String") {
        return Some(Position::Text { format });
    }
    // Closure body: `map_err(|_| "..")`, `ok_or_else(|| { ".." })`.
    let rest = code.strip_suffix('|')?;
    let head = rest[..rest.rfind('|')?].trim_end();
    let head = head.strip_suffix("move").map_or(head, str::trim_end);
    (head.ends_with("map_err(") || head.ends_with("ok_or_else("))
        .then_some(Position::Error { format })
}

/// `format!` text with each `{..}` slot replaced by [`SAMPLE`].
fn fill_slots(text: &str) -> String {
    replace_slots(text, SAMPLE)
}
/// `format!` text with each `{..}` slot written `{}`, as `messages.rs` writes them.
fn mark_slots(text: &str) -> String {
    replace_slots(text, "{}")
}
fn replace_slots(text: &str, value: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                out.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                out.push('}');
            }
            '{' => {
                for c in chars.by_ref() {
                    if c == '}' {
                        break;
                    }
                }
                out.push_str(value);
            }
            c => out.push(c),
        }
    }
    out
}

struct RawLiteral {
    /// Offset of the literal's `""` stand-in in [`Lexed::code`].
    offset: usize,
    line: usize,
    text: String,
}
struct Lexed {
    /// The source without comments, each string literal written `""` and each
    /// char literal `'_'`, so braces and parentheses can be counted.
    code: String,
    literals: Vec<RawLiteral>,
}

fn lex(source: &str) -> Lexed {
    let chars: Vec<char> = source.chars().collect();
    let mut code = String::with_capacity(source.len());
    let mut literals = Vec::new();
    let mut line = 1;
    let mut i = 0;
    let at = |i: usize| chars.get(i).copied().unwrap_or('\0');
    while i < chars.len() {
        let c = chars[i];
        if c == '/' && at(i + 1) == '/' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && at(i + 1) == '*' {
            let mut depth = 0;
            while i < chars.len() {
                if chars[i] == '/' && at(i + 1) == '*' {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '*' && at(i + 1) == '/' {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    if chars[i] == '\n' {
                        line += 1;
                        code.push('\n');
                    }
                    i += 1;
                }
            }
            continue;
        }
        let ident_before = i > 0 && (chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
        // Raw strings: r"..", r#".."#, br"..".
        let raw_start = if !ident_before && c == 'r' {
            Some(i + 1)
        } else if !ident_before && c == 'b' && at(i + 1) == 'r' {
            Some(i + 2)
        } else {
            None
        };
        if let Some(mut j) = raw_start {
            let mut hashes = 0;
            while at(j) == '#' {
                hashes += 1;
                j += 1;
            }
            if at(j) == '"' {
                let start_line = line;
                let mut text = String::new();
                j += 1;
                loop {
                    if j >= chars.len() {
                        break;
                    }
                    if chars[j] == '"' && (1..=hashes).all(|k| at(j + k) == '#') {
                        j += 1 + hashes;
                        break;
                    }
                    if chars[j] == '\n' {
                        line += 1;
                    }
                    text.push(chars[j]);
                    j += 1;
                }
                literals.push(RawLiteral {
                    offset: code.len(),
                    line: start_line,
                    text,
                });
                code.push_str("\"\"");
                i = j;
                continue;
            }
        }
        let byte_string = !ident_before && c == 'b' && at(i + 1) == '"';
        if c == '"' || byte_string {
            let start_line = line;
            let mut j = if byte_string { i + 2 } else { i + 1 };
            let mut text = String::new();
            while j < chars.len() && chars[j] != '"' {
                if chars[j] == '\n' {
                    line += 1;
                }
                if chars[j] == '\\' {
                    j = unescape(&chars, j, &mut text, &mut line);
                } else {
                    text.push(chars[j]);
                    j += 1;
                }
            }
            literals.push(RawLiteral {
                offset: code.len(),
                line: start_line,
                text,
            });
            code.push_str("\"\"");
            i = j + 1;
            continue;
        }
        // Char literals ('x', '\n', '{'), not lifetimes ('a).
        if c == '\'' {
            let end = if at(i + 1) == '\\' {
                (i + 3..chars.len()).find(|&k| chars[k] == '\'')
            } else if at(i + 2) == '\'' {
                Some(i + 2)
            } else {
                None
            };
            if let Some(end) = end {
                code.push_str("'_'");
                i = end + 1;
                continue;
            }
        }
        if c == '\n' {
            line += 1;
        }
        code.push(c);
        i += 1;
    }
    Lexed { code, literals }
}

/// Reads the escape at `chars[at]` (a backslash) into `out`; returns the next index.
fn unescape(chars: &[char], at: usize, out: &mut String, line: &mut usize) -> usize {
    let next = chars.get(at + 1).copied().unwrap_or('\0');
    match next {
        'n' => out.push('\n'),
        't' => out.push('\t'),
        'r' => out.push('\r'),
        '0' => out.push('\0'),
        '\\' | '"' | '\'' => out.push(next),
        'x' => {
            let hex: String = chars[at + 2..at + 4].iter().collect();
            out.push(char::from(u8::from_str_radix(&hex, 16).unwrap()));
            return at + 4;
        }
        'u' => {
            let close = (at..chars.len()).find(|&k| chars[k] == '}').unwrap();
            let hex: String = chars[at + 3..close].iter().collect();
            out.push(char::from_u32(u32::from_str_radix(&hex, 16).unwrap()).unwrap());
            return close + 1;
        }
        '\n' | '\r' => {
            // Line continuation: the newline and the next line's indent are dropped.
            *line += 1;
            let mut j = at + 2;
            while chars.get(j).is_some_and(|c| c.is_whitespace()) {
                if chars[j] == '\n' {
                    *line += 1;
                }
                j += 1;
            }
            return j;
        }
        _ => out.push(next),
    }
    at + 2
}

/// Byte ranges of `code` that only build with `cfg(test)`: the item after each
/// `#[cfg(test)]` (or `#[cfg(any(test, ..))]`) attribute.
fn test_items(code: &str) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut search = 0;
    while let Some(found) = code[search..].find("#[cfg(") {
        let start = search + found;
        let attribute_end = start + code[start..].find(']').unwrap_or(0);
        let attribute = &code[start..attribute_end];
        search = attribute_end + 1;
        if !is_test_cfg(&format!("{attribute}]")) {
            continue;
        }
        let mut depth = 0usize;
        let mut end = code.len();
        for (offset, c) in code[search..].char_indices() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = search + offset + 1;
                        break;
                    }
                }
                ';' if depth == 0 => {
                    end = search + offset + 1;
                    break;
                }
                _ => {}
            }
        }
        ranges.push(start..end);
        search = end;
    }
    ranges
}

#[test]
fn error_positions_are_recognized() {
    let source = r#"
        fn a() -> Result<(), String> {
            let _ = x.map_err(|_| "uno")?;
            let _ = x.ok_or_else(|| format!("dos {name} {{}}"))?;
            let _ = x.map_err(|error| {
                "tres"
            })?;
            let _ = x.ok_or("cuatro")?;
            let _ = log("no es error");
            if c == '{' { return Err(stop(format!("cinco {}", 1))); }
            Err(Error::Invalid(
                "seis".into(),
            ))
        }
        fn ocho(step: &str) -> String {
            format!("ocho {step}")
        }
        fn file(name: &str) -> String {
            format!("{name}.json")
        }
        const MESSAGE: &str = "siete y ocho";
        const FILE: &str = "config.json";
        #[cfg(test)]
        mod tests { fn b() { Err("nueve") } }
    "#;
    let found: Vec<_> = error_literals(Path::new("a.rs"), source)
        .into_iter()
        .map(|literal| literal.source)
        .collect();
    assert_eq!(
        found,
        [
            "uno",
            "dos {} {}",
            "tres",
            "cuatro",
            "cinco {}",
            "seis",
            "ocho {}",
            "siete y ocho"
        ]
    );
}

#[test]
fn new_pairs_keep_their_values() {
    assert_eq!(
        message_for(true, "El servidor dejó de enviar datos durante 30 s"),
        "The server stopped sending data for 30 s"
    );
    assert_eq!(
        message_for(true, "Error en perfil Minecraft: HTTP 401 Unauthorized"),
        "Minecraft profile failed: HTTP 401 Unauthorized"
    );
    assert_eq!(
        catalog_error_for(true, "El atajo necesita Ctrl, Alt o una tecla F"),
        "The shortcut needs Ctrl, Alt or an F key"
    );
    assert_eq!(
        message_for(
            false,
            "Could not back up worlds before updating: Disco lleno"
        ),
        "No se pudo hacer una copia de los mundos antes de actualizar: Disco lleno"
    );
}
