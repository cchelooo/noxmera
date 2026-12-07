//! Normalized shape of a JVM options class: what a config codec relies on (serialized fields
//! and their types, enum constants, field annotations and string literals), without bytecode
//! or Minecraft mapping names. A rebuild of the same options for another Minecraft version
//! keeps its shape; a renamed field, changed type, new constant or new key literal does not.
//! Never executes or loads the class.

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let slice = self.bytes.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(slice)
    }
    fn u1(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u2(&mut self) -> Option<u16> {
        let b = self.take(2)?;
        Some(u16::from_be_bytes([b[0], b[1]]))
    }
    fn u4(&mut self) -> Option<u32> {
        let b = self.take(4)?;
        Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
}

enum Constant {
    Utf8(String),
    String(u16),
    Other,
}

const ACC_STATIC: u16 = 0x0008;
const ACC_TRANSIENT: u16 = 0x0080;
const ACC_SYNTHETIC: u16 = 0x1000;
const ACC_ENUM: u16 = 0x4000;

/// Minecraft and Mojang types differ between Yarn/intermediary and official mappings.
fn mapped(name: &str) -> bool {
    name.starts_with("net/minecraft/") || name.starts_with("com/mojang/")
}

fn descriptor(desc: &str) -> String {
    let mut out = String::new();
    let mut rest = desc;
    while let Some(c) = rest.chars().next() {
        if c == 'L' {
            let end = rest.find(';').map_or(rest.len(), |i| i + 1);
            let name = &rest[1..end.saturating_sub(1).max(1)];
            out.push_str(if mapped(name) { "L?;" } else { &rest[..end] });
            rest = &rest[end..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// Text of a documentation-only annotation may be reworded without changing the format.
fn documentation(annotation: &str) -> bool {
    let simple = annotation
        .trim_end_matches(';')
        .rsplit(['/', '$'])
        .next()
        .unwrap_or("");
    ["Comment", "Tooltip", "Description", "Desc"]
        .iter()
        .any(|w| simple.contains(w))
}

fn utf8(pool: &[Constant], index: u16) -> Option<&str> {
    match pool.get(index as usize)? {
        Constant::Utf8(s) => Some(s),
        _ => None,
    }
}

fn element(r: &mut Reader, pool: &[Constant], keep: bool, out: &mut Vec<String>) -> Option<()> {
    match r.u1()? {
        b's' => {
            let value = utf8(pool, r.u2()?)?;
            out.push(if keep { value.into() } else { "…".into() });
        }
        b'e' => {
            let kind = descriptor(utf8(pool, r.u2()?)?);
            out.push(format!("{kind}.{}", utf8(pool, r.u2()?)?));
        }
        b'c' => out.push(descriptor(utf8(pool, r.u2()?)?)),
        b'@' => {
            let mut nested = Vec::new();
            annotation(r, pool, &mut nested)?;
            out.push(format!("@{}", nested.join(",")));
        }
        b'[' => {
            let mut values = Vec::new();
            for _ in 0..r.u2()? {
                element(r, pool, keep, &mut values)?;
            }
            out.push(format!("[{}]", values.join(",")));
        }
        b'B' | b'C' | b'D' | b'F' | b'I' | b'J' | b'S' | b'Z' => {
            r.u2()?;
            out.push("#".into());
        }
        _ => return None,
    }
    Some(())
}

fn annotation(r: &mut Reader, pool: &[Constant], out: &mut Vec<String>) -> Option<()> {
    let kind = utf8(pool, r.u2()?)?;
    let keep = !documentation(kind);
    let mut parts = vec![descriptor(kind)];
    for _ in 0..r.u2()? {
        let name = utf8(pool, r.u2()?)?.to_owned();
        let mut value = Vec::new();
        element(r, pool, keep, &mut value)?;
        parts.push(format!("{name}={}", value.join(",")));
    }
    out.push(parts.join(" "));
    Some(())
}

/// Short hash of each shape line. A later build matches an audited one when it keeps every
/// line: added options, constants or keys are fine, a removed or retyped one is not.
pub(crate) fn line_hashes(bytes: &[u8]) -> Option<std::collections::BTreeSet<String>> {
    use sha2::{Digest, Sha256};
    Some(
        signature(bytes)?
            .lines()
            .map(|line| format!("{:x}", Sha256::digest(line))[..16].to_owned())
            .collect(),
    )
}

/// Sorted, newline-separated shape; `None` for anything that is not a well-formed class.
pub(crate) fn signature(bytes: &[u8]) -> Option<String> {
    let mut r = Reader { bytes, at: 0 };
    if r.u4()? != 0xCAFE_BABE {
        return None;
    }
    r.u4()?; // minor + major version: a newer Java target is not a format change.
    let count = r.u2()?;
    let mut pool = Vec::with_capacity(count as usize);
    pool.push(Constant::Other);
    let mut index = 1;
    while index < count {
        let tag = r.u1()?;
        let constant = match tag {
            1 => {
                let len = r.u2()? as usize;
                // Modified UTF-8; lossy is enough for comparing names and literals.
                Constant::Utf8(String::from_utf8_lossy(r.take(len)?).into_owned())
            }
            8 => Constant::String(r.u2()?),
            // Referenced classes follow the code (helpers, LWJGL GLFW/SDL), not the format.
            7 | 16 | 19 | 20 => {
                r.take(2)?;
                Constant::Other
            }
            3 | 4 | 9 | 10 | 11 | 12 | 17 | 18 => {
                r.take(4)?;
                Constant::Other
            }
            5 | 6 => {
                r.take(8)?;
                pool.push(Constant::Other);
                index += 1;
                Constant::Other
            }
            15 => {
                r.take(3)?;
                Constant::Other
            }
            _ => return None,
        };
        pool.push(constant);
        index += 1;
    }
    let mut lines = Vec::new();
    for constant in &pool {
        if let Constant::String(i) = constant {
            lines.push(format!("s {}", utf8(&pool, *i)?));
        }
    }
    r.u2()?; // access flags
    r.u2()?; // this class (the path is compared separately)
    r.u2()?; // super class
    let interfaces = r.u2()?;
    r.take(interfaces as usize * 2)?;
    for _ in 0..r.u2()? {
        let access = r.u2()?;
        let name = utf8(&pool, r.u2()?)?.to_owned();
        let desc = descriptor(utf8(&pool, r.u2()?)?);
        let serialized = access & (ACC_STATIC | ACC_TRANSIENT | ACC_SYNTHETIC) == 0;
        if access & ACC_ENUM != 0 {
            lines.push(format!("e {name}"));
        } else if serialized {
            lines.push(format!("f {name} {desc}"));
        }
        for _ in 0..r.u2()? {
            let attribute = utf8(&pool, r.u2()?)?.to_owned();
            let len = r.u4()? as usize;
            let body = r.take(len)?;
            if (serialized || access & ACC_ENUM != 0)
                && matches!(
                    attribute.as_str(),
                    "RuntimeVisibleAnnotations" | "RuntimeInvisibleAnnotations"
                )
            {
                let mut a = Reader { bytes: body, at: 0 };
                for _ in 0..a.u2()? {
                    let mut parts = Vec::new();
                    annotation(&mut a, &pool, &mut parts)?;
                    lines.push(format!("a {name} {}", parts.join(" ")));
                }
            }
        }
    }
    // Classes serialized by reflection (Gson, Jankson) define their format with fields; their
    // literals are UI or logging text (e.g. "Vulkan" only in builds with that renderer). Key
    // registries without instance fields (Xaero, Mezz) keep literals: those are the keys.
    if lines.iter().any(|l| l.starts_with("f ")) {
        lines.retain(|l| !l.starts_with("s "));
    }
    lines.sort();
    lines.dedup();
    Some(lines.join("\n"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Minimal class file: constant pool, one field per entry and optional annotation.
    pub(crate) fn class(
        fields: &[(u16, &str, &str)],
        strings: &[&str],
        annotation: Option<(&str, &str, &str)>,
    ) -> Vec<u8> {
        fn utf(pool: &mut Vec<Vec<u8>>, s: &str) -> u16 {
            let mut e = vec![1];
            e.extend((s.len() as u16).to_be_bytes());
            e.extend(s.as_bytes());
            pool.push(e);
            pool.len() as u16
        }
        let mut pool: Vec<Vec<u8>> = Vec::new();
        let this_name = utf(&mut pool, "example/Options");
        pool.push(vec![7, 0, this_name as u8]);
        let this = pool.len() as u16;
        let object = utf(&mut pool, "java/lang/Object");
        pool.push(vec![7, 0, object as u8]);
        let sup = pool.len() as u16;
        // A long occupies two slots and must not shift later indexes.
        pool.push(vec![5, 0, 0, 0, 0, 0, 0, 0, 1]);
        pool.push(Vec::new());
        for s in strings {
            let i = utf(&mut pool, s);
            pool.push(vec![8, 0, i as u8]);
        }
        let mut body = Vec::new();
        body.extend(0x0021_u16.to_be_bytes());
        body.extend(this.to_be_bytes());
        body.extend(sup.to_be_bytes());
        body.extend(0_u16.to_be_bytes());
        body.extend((fields.len() as u16).to_be_bytes());
        for (i, (access, name, desc)) in fields.iter().enumerate() {
            let n = utf(&mut pool, name);
            let d = utf(&mut pool, desc);
            body.extend(access.to_be_bytes());
            body.extend(n.to_be_bytes());
            body.extend(d.to_be_bytes());
            match annotation.filter(|_| i == 0) {
                Some((kind, element, value)) => {
                    let attr = utf(&mut pool, "RuntimeVisibleAnnotations");
                    let k = utf(&mut pool, kind);
                    let e = utf(&mut pool, element);
                    let v = utf(&mut pool, value);
                    let mut a = Vec::new();
                    a.extend(1_u16.to_be_bytes());
                    a.extend(k.to_be_bytes());
                    a.extend(1_u16.to_be_bytes());
                    a.extend(e.to_be_bytes());
                    a.push(b's');
                    a.extend(v.to_be_bytes());
                    body.extend(1_u16.to_be_bytes());
                    body.extend(attr.to_be_bytes());
                    body.extend((a.len() as u32).to_be_bytes());
                    body.extend(a);
                }
                None => body.extend(0_u16.to_be_bytes()),
            }
        }
        body.extend(0_u16.to_be_bytes()); // methods
        body.extend(0_u16.to_be_bytes()); // attributes
        let mut out = vec![0xCA, 0xFE, 0xBA, 0xBE, 0, 0, 0, 61];
        out.extend(((pool.len() + 1) as u16).to_be_bytes());
        for e in &pool {
            out.extend(e);
        }
        out.extend(body);
        out
    }

    #[test]
    fn shape_ignores_mappings_statics_and_comments_but_not_names_types_or_keys() {
        let base = signature(&class(
            &[
                (0x0001, "enabled", "Z"),
                (
                    0x0001,
                    "key",
                    "Lcom/mojang/blaze3d/platform/InputConstants$Key;",
                ),
                (0x0019, "LOGGER", "Lorg/slf4j/Logger;"),
                (0x4019, "FANCY", "Lexample/Options;"),
            ],
            &["general.enabled"],
            Some(("Lexample/Comment;", "value", "Old wording")),
        ))
        .unwrap();
        assert!(base.contains("f enabled Z") && base.contains("f key L?;"));
        assert!(base.contains("e FANCY"));
        // Reflection-serialized class: fields are the format, literals are UI text.
        assert!(!base.contains("general.enabled"));
        assert!(!base.contains("LOGGER") && !base.contains("Old wording"));
        // Same options under Yarn mappings, other UI text, a reworded comment, another static.
        let yarn = signature(&class(
            &[
                (0x0001, "enabled", "Z"),
                (0x0001, "key", "Lnet/minecraft/class_3675$class_306;"),
                (0x0019, "GSON", "Lcom/google/gson/Gson;"),
                (0x4019, "FANCY", "Lexample/Options;"),
            ],
            &["Vulkan"],
            Some(("Lexample/Comment;", "value", "New wording")),
        ))
        .unwrap();
        assert_eq!(base, yarn);
        for changed in [
            class(
                &[
                    (0x0001, "enabled", "I"),
                    (0x4019, "FANCY", "Lexample/Options;"),
                ],
                &["general.enabled"],
                None,
            ),
            class(&[(0x0001, "isEnabled", "Z")], &["general.enabled"], None),
            class(
                &[(0x0001, "enabled", "Z")],
                &["general.enabled"],
                Some(("Lexample/SerializedName;", "value", "on")),
            ),
        ] {
            assert_ne!(signature(&changed).unwrap(), base);
        }
        // Key registry without instance fields (Xaero, Mezz): the literals are the keys.
        let registry = |keys: &[&str]| {
            signature(&class(
                &[(0x0019, "OPTIONS", "Ljava/util/List;")],
                keys,
                None,
            ))
            .unwrap()
        };
        assert!(registry(&["display_minimap"]).contains("s display_minimap"));
        assert_ne!(registry(&["display_minimap"]), registry(&["show_minimap"]));
        assert!(signature(b"not a class").is_none());
        let mut truncated = class(&[(0x0001, "enabled", "Z")], &[], None);
        // Cut inside the field table (methods and attributes counts are 4 bytes).
        truncated.truncate(truncated.len() - 6);
        assert!(signature(&truncated).is_none());
    }
}
