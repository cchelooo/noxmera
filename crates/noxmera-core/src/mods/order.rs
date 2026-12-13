//! Order of the editor's file lists (column titles of Edit → Mods and the packs).
use super::ModEntry;
use crate::launcher_settings::{ContentColumn, ContentOrder};
use std::cmp::Ordering;

pub fn sort_entries(entries: &mut [ModEntry], order: ContentOrder) {
    entries.sort_by(|a, b| compare_entries(a, b, order));
}

/// Compares by `order`, then by name and file name so equal values keep a
/// stable, readable order. Empty versions and authors stay last both ways.
pub fn compare_entries(a: &ModEntry, b: &ModEntry, order: ContentOrder) -> Ordering {
    let directed = |ordering: Ordering| {
        if order.descending {
            ordering.reverse()
        } else {
            ordering
        }
    };
    let text = |a: &str, b: &str| {
        let (a, b) = (a.trim(), b.trim());
        a.is_empty()
            .cmp(&b.is_empty())
            .then_with(|| directed(natural_cmp(a, b)))
    };
    match order.column {
        ContentColumn::Name => directed(natural_cmp(&a.name, &b.name)),
        // Enabled first.
        ContentColumn::Status => directed(b.enabled.cmp(&a.enabled)),
        ContentColumn::Version => text(&a.version, &b.version),
        ContentColumn::Date => directed(a.modified.cmp(&b.modified)),
        ContentColumn::Author => text(&a.authors, &b.authors),
    }
    .then_with(|| natural_cmp(&a.name, &b.name))
    .then_with(|| natural_cmp(&a.file_name, &b.file_name))
    .then_with(|| a.file_name.cmp(&b.file_name))
}

/// Case-insensitive comparison where digit runs compare as numbers:
/// "Mod 2" < "Mod 10" and "1.9.2" < "1.10".
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (x, y) = (digits(&mut a), digits(&mut b));
                let (short_x, short_y) = (x.trim_start_matches('0'), y.trim_start_matches('0'));
                let ordering = short_x
                    .len()
                    .cmp(&short_y.len())
                    .then_with(|| short_x.cmp(short_y))
                    .then_with(|| x.len().cmp(&y.len()));
                if ordering != Ordering::Equal {
                    return ordering;
                }
            }
            (Some(x), Some(y)) => {
                let ordering = x.to_lowercase().cmp(y.to_lowercase());
                if ordering != Ordering::Equal {
                    return ordering;
                }
                a.next();
                b.next();
            }
        }
    }
}

fn digits(chars: &mut std::iter::Peekable<std::str::Chars>) -> String {
    let mut run = String::new();
    while let Some(digit) = chars.next_if(char::is_ascii_digit) {
        run.push(digit);
    }
    run
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(file: &str, name: &str, version: &str, author: &str, modified: u64) -> ModEntry {
        ModEntry {
            file_name: file.into(),
            name: name.into(),
            version: version.into(),
            authors: author.into(),
            description: String::new(),
            homepage: None,
            modified,
            file_stamp: (0, None),
            enabled: super::super::is_enabled(file),
            icon_path: None,
            warning: None,
            pack_formats: None,
            pack_issue: None,
        }
    }

    fn names(entries: &[ModEntry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.name.as_str()).collect()
    }

    #[test]
    fn natural_order_ignores_case_and_compares_numbers() {
        let mut values = vec!["mod 10", "Mod 2", "1.10.0", "1.9.2", "b", "A", "v007", "v7"];
        values.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            values,
            ["1.9.2", "1.10.0", "A", "b", "Mod 2", "mod 10", "v7", "v007"]
        );
    }

    #[test]
    fn every_column_sorts_both_ways_and_ties_fall_back_to_the_name() {
        let mut entries = vec![
            entry("zeta.jar", "Zeta", "1.10", "Ann", 30),
            entry("alpha.jar.disabled", "alpha", "", "", 10),
            entry("beta.jar", "Beta", "1.9", "Cid", 20),
            entry("gamma.jar.disabled", "Gamma", "2.0", "ann", 20),
        ];
        let order = |column, descending| ContentOrder { column, descending };
        let cases = [
            (
                ContentColumn::Name,
                false,
                ["alpha", "Beta", "Gamma", "Zeta"],
            ),
            (
                ContentColumn::Name,
                true,
                ["Zeta", "Gamma", "Beta", "alpha"],
            ),
            (
                ContentColumn::Status,
                false,
                ["Beta", "Zeta", "alpha", "Gamma"],
            ),
            (
                ContentColumn::Status,
                true,
                ["alpha", "Gamma", "Beta", "Zeta"],
            ),
            (
                ContentColumn::Version,
                false,
                ["Beta", "Zeta", "Gamma", "alpha"],
            ),
            (
                ContentColumn::Version,
                true,
                ["Gamma", "Zeta", "Beta", "alpha"],
            ),
            (
                ContentColumn::Date,
                false,
                ["alpha", "Beta", "Gamma", "Zeta"],
            ),
            (
                ContentColumn::Date,
                true,
                ["Zeta", "Beta", "Gamma", "alpha"],
            ),
            (
                ContentColumn::Author,
                false,
                ["Gamma", "Zeta", "Beta", "alpha"],
            ),
            (
                ContentColumn::Author,
                true,
                ["Beta", "Gamma", "Zeta", "alpha"],
            ),
        ];
        for (column, descending, expected) in cases {
            sort_entries(&mut entries, order(column, descending));
            assert_eq!(
                names(&entries),
                expected,
                "{column:?} descending={descending}"
            );
        }
    }

    #[test]
    fn a_click_reverses_the_same_column_and_starts_dates_newest_first() {
        let order = ContentOrder::default();
        assert_eq!(order.column, ContentColumn::Name);
        assert!(!order.descending);
        let order = order.clicked(ContentColumn::Name);
        assert!(order.descending);
        let order = order.clicked(ContentColumn::Author);
        assert_eq!(
            (order.column, order.descending),
            (ContentColumn::Author, false)
        );
        let order = order.clicked(ContentColumn::Date);
        assert_eq!(
            (order.column, order.descending),
            (ContentColumn::Date, true)
        );
        let order = order.clicked(ContentColumn::Date);
        assert!(!order.descending);
    }
}
