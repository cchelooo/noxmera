//! Mod descriptions from the catalogs, which mix Markdown and HTML, as plain blocks of text
//! and pictures. Nothing in them runs, and only pictures and links that
//! `network::media_url` accepts are kept.
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use regex::Regex;
use std::sync::LazyLock;

pub const MAX_IMAGES: usize = 24;
const MAX_BLOCKS: usize = 256;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Alignment {
    #[default]
    Start,
    Center,
    End,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub url: String,
    pub link: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub row: u32,
    pub alignment: Alignment,
}
#[derive(Clone, Debug)]
pub struct Block {
    pub text: String,
    pub heading: bool,
    pub code: bool,
    pub image: Option<Picture>,
}
#[derive(Default)]
struct Document {
    blocks: Vec<Block>,
    text: String,
    heading: bool,
    code: bool,
    /// Inside a `<script>` or similar, whose text is skipped until it closes.
    hidden: Option<String>,
    links: Vec<Option<String>>,
    images: usize,
    /// Pictures with the same row are drawn side by side, as badges usually are.
    row: u32,
    containers: Vec<(String, Alignment)>,
}
impl Document {
    fn flush(&mut self) {
        if !self.text.trim().is_empty() && self.blocks.len() < MAX_BLOCKS {
            self.blocks.push(Block {
                text: self.text.trim().to_owned(),
                heading: self.heading,
                code: self.code,
                image: None,
            });
            self.row += 1;
        }
        self.text.clear();
    }
    fn boundary(&mut self) {
        self.flush();
        self.row += 1;
    }
    fn alignment(&self) -> Alignment {
        self.containers
            .last()
            .map_or(Alignment::Start, |(_, align)| *align)
    }
    fn image(&mut self, url: &str, alt: String, width: Option<u32>, height: Option<u32>) {
        self.flush();
        if self.blocks.len() >= MAX_BLOCKS {
            return;
        }
        let alignment = self.alignment();
        let image = noxmera_core::network::media_url(url)
            .filter(|_| self.images < MAX_IMAGES)
            .map(|url| {
                self.images += 1;
                Picture {
                    url,
                    link: self.links.last().cloned().flatten(),
                    width,
                    height,
                    row: self.row,
                    alignment,
                }
            });
        if image.is_some() || !alt.is_empty() {
            self.blocks.push(Block {
                text: alt,
                heading: false,
                code: false,
                image,
            });
        }
    }
    fn html(&mut self, source: &str) {
        static TAGS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
            r#"(?s)<!--.*?-->|<\s*(/?)\s*([a-zA-Z][a-zA-Z0-9:-]*)\b((?:"[^"]*"|'[^']*'|[^'">])*)>"#
        ).unwrap()
        });
        let mut end = 0;
        for tag in TAGS.captures_iter(source) {
            let range = tag.get(0).unwrap();
            if self.hidden.is_none() {
                self.text.push_str(&entities(&source[end..range.start()]));
            }
            end = range.end();
            let Some(name) = tag.get(2) else {
                continue;
            };
            let name = name.as_str().to_ascii_lowercase();
            let closing = &tag[1] == "/";
            if let Some(hidden) = &self.hidden {
                if closing && &name == hidden {
                    self.hidden = None;
                }
                continue;
            }
            if !closing && matches!(name.as_str(), "script" | "style" | "iframe" | "object") {
                self.hidden = Some(name);
                continue;
            }
            match name.as_str() {
                "a" if closing => {
                    self.links.pop();
                }
                "a" => self.links.push(
                    attribute(&tag[3], "href")
                        .and_then(|url| noxmera_core::network::media_url(&url)),
                ),
                "img" if !closing => {
                    if let Some(url) = attribute(&tag[3], "src") {
                        let dimension = |name| {
                            attribute(&tag[3], name)
                                .and_then(|v| v.parse::<u32>().ok())
                                .filter(|v| *v > 0)
                        };
                        self.image(
                            &url,
                            attribute(&tag[3], "alt").unwrap_or_default(),
                            dimension("width"),
                            dimension("height"),
                        );
                    }
                }
                "br" => {
                    self.text.push('\n');
                    self.row += 1;
                }
                "p" | "div" | "center" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "pre" => {
                    self.boundary();
                    if closing {
                        // Closes anything left open inside too: authors forget tags.
                        if let Some(index) =
                            self.containers.iter().rposition(|(tag, _)| tag == &name)
                        {
                            self.containers.truncate(index);
                        }
                    } else {
                        let align = html_alignment(&tag[3]).unwrap_or_else(|| {
                            if name == "center" {
                                Alignment::Center
                            } else {
                                self.alignment()
                            }
                        });
                        self.containers.push((name.clone(), align));
                    }
                    if name.starts_with('h') {
                        self.heading = !closing;
                    }
                    if name == "pre" {
                        self.code = !closing;
                    }
                    if name == "li" && !closing {
                        self.text.push_str("• ");
                    }
                }
                _ => {}
            }
            if self.blocks.len() >= MAX_BLOCKS {
                return;
            }
        }
        if self.hidden.is_none() {
            self.text.push_str(&entities(&source[end..]));
        }
    }
}
fn html_alignment(attrs: &str) -> Option<Alignment> {
    let style = attribute(attrs, "style").unwrap_or_default();
    let value = style
        .split(';')
        .filter_map(|declaration| declaration.split_once(':'))
        .filter(|(name, _)| name.trim().eq_ignore_ascii_case("text-align"))
        .map(|(_, value)| value.trim().to_ascii_lowercase())
        .next_back()
        .or_else(|| attribute(attrs, "align").map(|value| value.to_ascii_lowercase()))?;
    match value.as_str() {
        "center" => Some(Alignment::Center),
        "right" | "end" => Some(Alignment::End),
        "left" | "start" => Some(Alignment::Start),
        _ => None,
    }
}
fn attribute(source: &str, name: &str) -> Option<String> {
    static ATTRS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"([a-zA-Z_:][\w:.-]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))"#).unwrap()
    });
    ATTRS.captures_iter(source).find_map(|value| {
        value[1].eq_ignore_ascii_case(name).then(|| {
            entities(
                value
                    .get(2)
                    .or_else(|| value.get(3))
                    .or_else(|| value.get(4))
                    .unwrap()
                    .as_str(),
            )
        })
    })
}
fn entities(source: &str) -> String {
    static ENTITIES: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"&(#x[0-9a-fA-F]+|#[0-9]+|[a-zA-Z]+);").unwrap());
    ENTITIES
        .replace_all(source, |value: &regex::Captures<'_>| {
            let value = &value[1];
            match value {
                "nbsp" | "ensp" | "emsp" | "thinsp" => " ".into(),
                "lt" => "<".into(),
                "gt" => ">".into(),
                "quot" => "\"".into(),
                "apos" => "'".into(),
                "amp" => "&".into(),
                _ => value
                    .strip_prefix("#x")
                    .and_then(|v| u32::from_str_radix(v, 16).ok())
                    .or_else(|| value.strip_prefix('#').and_then(|v| v.parse().ok()))
                    .and_then(char::from_u32)
                    .map_or_else(|| format!("&{value};"), |v| v.to_string()),
            }
        })
        .into_owned()
}
pub fn parse(source: &str, html: bool) -> Vec<Block> {
    let mut document = Document::default();
    if html {
        document.html(source);
    } else {
        let mut picture: Option<(String, String)> = None;
        for event in Parser::new(source) {
            match event {
                Event::Html(value) | Event::InlineHtml(value) => document.html(&value),
                _ if document.hidden.is_some() => {}
                Event::Start(Tag::Heading { .. }) => document.heading = true,
                Event::Start(Tag::CodeBlock(_)) => document.code = true,
                Event::Start(Tag::Link { dest_url, .. }) => document
                    .links
                    .push(noxmera_core::network::media_url(&dest_url)),
                Event::End(TagEnd::Link) => {
                    document.links.pop();
                }
                Event::Start(Tag::Image { dest_url, .. }) => {
                    picture = Some((dest_url.into_string(), String::new()))
                }
                Event::End(TagEnd::Image) => {
                    if let Some((url, alt)) = picture.take() {
                        document.image(&url, alt, None, None);
                    }
                }
                Event::Text(value) | Event::Code(value) => {
                    if let Some((_, alt)) = &mut picture {
                        alt.push_str(&value);
                    } else {
                        document.text.push_str(&value);
                    }
                }
                Event::Start(Tag::Item) => document.text.push_str("• "),
                Event::SoftBreak | Event::HardBreak => {
                    if picture.is_none() {
                        document.text.push('\n');
                        if matches!(event, Event::HardBreak) {
                            document.row += 1;
                        }
                    }
                }
                Event::End(
                    TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::CodeBlock,
                ) => {
                    document.boundary();
                    document.heading = false;
                    document.code = false;
                }
                _ => {}
            }
            if document.blocks.len() >= MAX_BLOCKS {
                break;
            }
        }
    }
    document.flush();
    document.blocks
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn entity_culling_buttons_keep_their_centered_html_row() {
        let source = "![Banner](https://example.com/banner.png)\n\n<p align='center' style='text-align: center;'>\n<a href='https://discord.com/example'><img src='https://example.com/discord.png' alt='Discord'></a>\n<a href='https://github.com/example'><img src='https://example.com/github.png' alt='GitHub'></a>\n<a href='https://modrinth.com/mod/example'><img src='https://example.com/modrinth.png' alt='Modrinth'></a>\n<a href='https://curseforge.com/example'><img src='https://example.com/curseforge.png' alt='CurseForge'></a>\n</p>\n\n<br>![Divider](https://example.com/divider.png)\n\n<img src='https://example.com/about.png' alt='About'>";
        for html in [false, true] {
            let blocks = parse(source, html);
            let pictures: Vec<_> = blocks.iter().filter_map(|b| b.image.as_ref()).collect();
            let offset = usize::from(!html); // Markdown banner is only an image in Markdown mode.
            let buttons = &pictures[offset..offset + 4];
            for button in buttons {
                assert_eq!(button.row, buttons[0].row);
                assert_eq!(button.alignment, Alignment::Center);
                assert!(button.link.is_some());
            }
            if !html {
                assert_ne!(pictures[0].row, buttons[0].row);
            }
            let about = pictures.last().unwrap();
            assert_eq!(about.alignment, Alignment::Start);
            assert_ne!(about.row, buttons[0].row);
        }
    }
    #[test]
    fn inline_markdown_images_share_rows_but_paragraphs_and_hard_breaks_split_them() {
        let source = "![a](https://example.com/a.png) ![b](https://example.com/b.png)\n![c](https://example.com/c.png)\n\n![d](https://example.com/d.png)  \n![e](https://example.com/e.png)<br>![f](https://example.com/f.png)";
        let blocks = parse(source, false);
        let pictures: Vec<_> = blocks.iter().filter_map(|b| b.image.as_ref()).collect();
        assert_eq!(pictures.len(), 6);
        assert_eq!(pictures[0].row, pictures[1].row);
        assert_eq!(pictures[1].row, pictures[2].row);
        assert_ne!(pictures[2].row, pictures[3].row);
        assert_ne!(pictures[3].row, pictures[4].row);
        assert_ne!(pictures[4].row, pictures[5].row);
        let centered = parse(
            "<div align='center'><p><img src='https://example.com/a.png'></p></div><p style='text-align:right'><img src='https://example.com/b.png'></p>",
            true,
        );
        assert_eq!(
            centered[0].image.as_ref().unwrap().alignment,
            Alignment::Center
        );
        assert_eq!(
            centered[1].image.as_ref().unwrap().alignment,
            Alignment::End
        );
    }
    #[test]
    fn markdown_and_embedded_html_keep_images_in_order_and_their_links() {
        let blocks = parse(
            "# Sodium\n\nBefore\n\n[![Support](https://cdn.modrinth.com/badge.png)](https://caffeinemc.net/donate)\n\n<center><img src='https://cdn.modrinth.com/comparison.png?x=1&amp;y=2' alt='Comparison' width='640'></img></center>\n\nAfter\n\n```html\n<img src='https://example.com/code.png'>\n```",
            false,
        );
        assert!(blocks[0].heading);
        assert_eq!(blocks[1].text, "Before");
        assert_eq!(blocks[2].text, "Support");
        assert_eq!(
            blocks[2].image.as_ref().unwrap().link.as_deref(),
            Some("https://caffeinemc.net/donate")
        );
        assert_eq!(blocks[3].image.as_ref().unwrap().width, Some(640));
        assert!(blocks[3].image.as_ref().unwrap().url.ends_with("?x=1&y=2"));
        assert_eq!(blocks[4].text, "After");
        assert!(blocks[5].code && blocks[5].image.is_none());
    }
    #[test]
    fn html_keeps_images_but_never_interprets_scripts_or_escaped_tags() {
        let blocks = parse(
            "<h2>Example</h2><script><img src='https://example.com/secret'>alert('bad')</script><p>A &amp; B<br>&lt;img src=&#39;inert&#39;&gt;</p><a href='https://example.com/help'><IMG SRC=https://example.com/badge.png height=42 alt='Help'></a>",
            true,
        );
        assert!(blocks[0].heading);
        assert!(blocks[1].text.contains("A & B\n<img src='inert'>"));
        assert_eq!(blocks.len(), 3);
        let image = blocks[2].image.as_ref().unwrap();
        assert_eq!(image.height, Some(42));
        assert_eq!(image.link.as_deref(), Some("https://example.com/help"));
        assert_eq!(parse(&"<p>line</p>".repeat(1000), true).len(), MAX_BLOCKS);
    }
    #[test]
    fn image_sources_and_counts_are_bounded_in_both_formats() {
        for html in [true, false] {
            let source = if html {
                "<img src='https://example.com/image.png'><img src='file:///secret' alt='Fallback'>"
            } else {
                "![Photo](https://example.com/image.png)\n\n![Fallback](file:///secret)\n\n"
            };
            let blocks = parse(&source.repeat(100), html);
            assert_eq!(
                blocks.iter().filter(|b| b.image.is_some()).count(),
                MAX_IMAGES
            );
            assert!(
                blocks
                    .iter()
                    .any(|b| b.text == "Fallback" && b.image.is_none())
            );
        }
    }
}
