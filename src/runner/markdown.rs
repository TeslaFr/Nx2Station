#![allow(dead_code)]
// The parser is public for later script-page tasks; silence warnings until
// the page step is wired into the runner.

use serde::{Deserialize, Serialize};

/// A parsed instruction-page document.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Doc {
    pub blocks: Vec<Block>,
    #[serde(skip)]
    first_heading: String,
}

impl Doc {
    fn from_blocks(blocks: Vec<Block>) -> Self {
        let first_heading = blocks
            .iter()
            .find_map(|block| match block {
                Block::Heading { spans, .. } => Some(concat_span_text(spans)),
                _ => None,
            })
            .unwrap_or_default();
        Doc {
            blocks,
            first_heading,
        }
    }
    /// Every link URL in document order, used for config validation.
    pub fn urls(&self) -> Vec<&str> {
        let mut out = Vec::new();
        for block in &self.blocks {
            let spans = match block {
                Block::Heading { spans, .. } | Block::Para { spans } | Block::Bullet { spans } => {
                    spans
                }
                Block::Code { .. } => continue,
            };
            for span in spans {
                if let Span::Link { url, .. } = span {
                    out.push(url.as_str());
                }
            }
        }
        out
    }

    /// The concatenated text of the first heading, if any.
    pub fn first_heading(&self) -> Option<&str> {
        if self.first_heading.is_empty() {
            None
        } else {
            Some(&self.first_heading)
        }
    }
}

impl<'de> Deserialize<'de> for Doc {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Wire {
            blocks: Vec<Block>,
        }
        let wire = Wire::deserialize(deserializer)?;
        Ok(Doc::from_blocks(wire.blocks))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Block {
    Heading { level: u8, spans: Vec<Span> },
    Para { spans: Vec<Span> },
    Bullet { spans: Vec<Span> },
    Code { text: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Span {
    Text(String),
    Bold(String),
    Code(String),
    Link { text: String, url: String },
}

/// Parse the markdown subset into a structured document.
pub fn parse(text: &str) -> Doc {
    let text = text.trim();
    if text.is_empty() {
        return Doc::from_blocks(Vec::new());
    }

    let mut blocks: Vec<Block> = Vec::new();
    let mut para_text = String::new();
    let mut code_text = String::new();
    let mut in_code = false;
    let mut first_para_line = true;
    let mut first_code_line = true;

    for raw_line in text.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);

        if in_code {
            if is_fence(line) {
                blocks.push(Block::Code {
                    text: std::mem::take(&mut code_text),
                });
                in_code = false;
                first_code_line = true;
            } else {
                if !first_code_line {
                    code_text.push('\n');
                }
                code_text.push_str(line);
                first_code_line = false;
            }
            continue;
        }

        if is_fence(line) {
            flush_para(&mut blocks, &mut para_text, &mut first_para_line);
            in_code = true;
            first_code_line = true;
            continue;
        }

        if line.trim().is_empty() {
            flush_para(&mut blocks, &mut para_text, &mut first_para_line);
            continue;
        }

        if let Some((level, rest)) = parse_heading_prefix(line) {
            flush_para(&mut blocks, &mut para_text, &mut first_para_line);
            let spans = parse_inline(rest);
            blocks.push(Block::Heading { level, spans });
            continue;
        }

        if let Some(rest) = parse_bullet_prefix(line) {
            flush_para(&mut blocks, &mut para_text, &mut first_para_line);
            let spans = parse_inline(rest);
            blocks.push(Block::Bullet { spans });
            continue;
        }

        let trimmed = line.trim();
        if !first_para_line {
            para_text.push(' ');
        }
        para_text.push_str(trimmed);
        first_para_line = false;
    }

    if in_code {
        blocks.push(Block::Code { text: code_text });
    } else {
        flush_para(&mut blocks, &mut para_text, &mut first_para_line);
    }

    Doc::from_blocks(blocks)
}

fn concat_span_text(spans: &[Span]) -> String {
    let mut out = String::new();
    for span in spans {
        match span {
            Span::Text(s) | Span::Bold(s) | Span::Code(s) => out.push_str(s),
            Span::Link { text, .. } => out.push_str(text),
        }
    }
    out
}

fn flush_para(blocks: &mut Vec<Block>, para_text: &mut String, first_para_line: &mut bool) {
    if !para_text.is_empty() {
        let spans = parse_inline(para_text);
        blocks.push(Block::Para { spans });
        para_text.clear();
        *first_para_line = true;
    }
}

fn is_fence(line: &str) -> bool {
    line.starts_with("```") && line.as_bytes().get(3).is_none_or(|&b| b != b'`')
}

fn parse_heading_prefix(line: &str) -> Option<(u8, &str)> {
    let bytes = line.as_bytes();
    let mut level: usize = 0;
    while level < bytes.len() && bytes[level] == b'#' {
        level += 1;
        if level > 3 {
            return None;
        }
    }
    if level == 0 || level >= bytes.len() || bytes[level] != b' ' {
        return None;
    }
    Some((level as u8, &line[level + 1..]))
}

fn parse_bullet_prefix(line: &str) -> Option<&str> {
    if line.starts_with("- ") || line.starts_with("* ") {
        Some(&line[2..])
    } else {
        None
    }
}

fn parse_inline(line: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut start: usize = 0;
    let bytes = line.as_bytes();
    let mut i: usize = 0;

    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'*' {
            let content_start = i + 2;
            let mut end = None;
            let mut j = content_start;
            while j + 1 < bytes.len() {
                if bytes[j] == b'*' && bytes[j + 1] == b'*' {
                    end = Some(j);
                    break;
                }
                j += 1;
            }
            if let Some(end) = end {
                if i > start {
                    spans.push(Span::Text(line[start..i].to_string()));
                }
                spans.push(Span::Bold(line[content_start..end].to_string()));
                i = end + 2;
                start = i;
            } else {
                i += 2;
            }
        } else if bytes[i] == b'`' {
            let content_start = i + 1;
            let mut end = None;
            let mut j = content_start;
            while j < bytes.len() {
                if bytes[j] == b'`' {
                    end = Some(j);
                    break;
                }
                j += 1;
            }
            if let Some(end) = end {
                if i > start {
                    spans.push(Span::Text(line[start..i].to_string()));
                }
                spans.push(Span::Code(line[content_start..end].to_string()));
                i = end + 1;
                start = i;
            } else {
                i += 1;
            }
        } else if bytes[i] == b'[' {
            let mut matched = false;
            let mut text_end = None;
            let mut j = i + 1;
            while j < bytes.len() {
                if bytes[j] == b']' {
                    text_end = Some(j);
                    break;
                }
                j += 1;
            }
            if let Some(text_end) = text_end
                && text_end + 1 < bytes.len()
                && bytes[text_end + 1] == b'('
            {
                let url_start = text_end + 2;
                let mut url_end = None;
                let mut k = url_start;
                while k < bytes.len() {
                    if bytes[k] == b')' {
                        url_end = Some(k);
                        break;
                    }
                    k += 1;
                }
                if let Some(url_end) = url_end {
                    if i > start {
                        spans.push(Span::Text(line[start..i].to_string()));
                    }
                    spans.push(Span::Link {
                        text: line[i + 1..text_end].to_string(),
                        url: line[url_start..url_end].to_string(),
                    });
                    i = url_end + 1;
                    start = i;
                    matched = true;
                }
            }
            if !matched {
                i += 1;
            }
        } else {
            i += 1;
        }
    }

    if start < bytes.len() {
        spans.push(Span::Text(line[start..].to_string()));
    }

    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Span {
        Span::Text(s.to_string())
    }

    fn bold(s: &str) -> Span {
        Span::Bold(s.to_string())
    }

    fn code(s: &str) -> Span {
        Span::Code(s.to_string())
    }

    fn link(text: &str, url: &str) -> Span {
        Span::Link {
            text: text.to_string(),
            url: url.to_string(),
        }
    }

    fn heading(level: u8, spans: Vec<Span>) -> Block {
        Block::Heading { level, spans }
    }

    fn para(spans: Vec<Span>) -> Block {
        Block::Para { spans }
    }

    fn bullet(spans: Vec<Span>) -> Block {
        Block::Bullet { spans }
    }

    fn code_block(text: &str) -> Block {
        Block::Code {
            text: text.to_string(),
        }
    }

    fn doc(blocks: Vec<Block>) -> Doc {
        Doc::from_blocks(blocks)
    }

    #[test]
    fn heading_line_is_parsed_by_level_and_inline_content() {
        let input = "# Hello\n## World\n### Deep\n#### Not a heading";
        let parsed = parse(input);
        assert_eq!(
            parsed.blocks,
            vec![
                heading(1, vec![text("Hello")]),
                heading(2, vec![text("World")]),
                heading(3, vec![text("Deep")]),
                para(vec![text("#### Not a heading")]),
            ]
        );
        assert_eq!(parsed.first_heading(), Some("Hello"));
    }

    #[test]
    fn bullet_line_starts_with_dash_or_star() {
        let input = "- first\n* second\nnot a bullet";
        let parsed = parse(input);
        assert_eq!(
            parsed.blocks,
            vec![
                bullet(vec![text("first")]),
                bullet(vec![text("second")]),
                para(vec![text("not a bullet")]),
            ]
        );
    }

    #[test]
    fn fence_delimits_verbatim_code_block() {
        let input = "```\nverbatim **not bold**\n```\nafter";
        let parsed = parse(input);
        assert_eq!(
            parsed.blocks,
            vec![
                code_block("verbatim **not bold**"),
                para(vec![text("after")]),
            ]
        );
    }

    #[test]
    fn consecutive_plain_lines_join_into_one_paragraph() {
        let input = "line one\nline two\n\nline three";
        let parsed = parse(input);
        assert_eq!(
            parsed.blocks,
            vec![
                para(vec![text("line one line two")]),
                para(vec![text("line three")]),
            ]
        );
    }

    #[test]
    fn inline_bold_code_and_link_are_parsed() {
        let input = "some **bold** and `code` and [text](http://example.com)";
        let parsed = parse(input);
        assert_eq!(
            parsed.blocks,
            vec![para(vec![
                text("some "),
                bold("bold"),
                text(" and "),
                code("code"),
                text(" and "),
                link("text", "http://example.com"),
            ])]
        );
        assert_eq!(parsed.urls(), vec!["http://example.com"]);
    }

    #[test]
    fn empty_or_whitespace_input_yields_empty_doc() {
        assert_eq!(parse(""), Doc::from_blocks(Vec::new()));
        assert_eq!(parse("   \n\t\n "), Doc::from_blocks(Vec::new()));
    }

    #[test]
    fn multi_line_paragraph_joins_with_single_spaces() {
        let input = "alpha\nbeta\ngamma";
        let parsed = parse(input);
        assert_eq!(parsed.blocks, vec![para(vec![text("alpha beta gamma")])]);
    }

    #[test]
    fn bullet_after_paragraph_starts_a_new_block() {
        let input = "paragraph\n- bullet";
        let parsed = parse(input);
        assert_eq!(
            parsed.blocks,
            vec![para(vec![text("paragraph")]), bullet(vec![text("bullet")]),]
        );
    }

    #[test]
    fn unclosed_fence_runs_to_end() {
        let input = "```\nline1\nline2";
        let parsed = parse(input);
        assert_eq!(parsed.blocks, vec![code_block("line1\nline2")]);
    }

    #[test]
    fn unterminated_bold_code_and_link_stay_literal() {
        let input = "**bold `code [text](url";
        let parsed = parse(input);
        assert_eq!(
            parsed.blocks,
            vec![para(vec![text("**bold `code [text](url")])]
        );
    }

    #[test]
    fn link_text_may_contain_special_characters() {
        let input = "[a *b* c](http://x.y)";
        let parsed = parse(input);
        assert_eq!(
            parsed.blocks,
            vec![para(vec![link("a *b* c", "http://x.y")])]
        );
    }

    #[test]
    fn crlf_line_endings_act_like_blank_line_separators() {
        let input = "one\r\n\r\ntwo";
        let parsed = parse(input);
        assert_eq!(
            parsed.blocks,
            vec![para(vec![text("one")]), para(vec![text("two")]),]
        );
    }

    #[test]
    fn first_heading_concatenates_inline_spans() {
        let input = "# **bold** `code` [x](u)";
        let parsed = parse(input);
        assert_eq!(parsed.first_heading(), Some("bold code x"));
    }

    #[test]
    fn urls_collects_all_link_urls_in_order() {
        let input = "[a](http://a) [b](http://b)\n- [c](http://c)";
        let parsed = parse(input);
        assert_eq!(parsed.urls(), vec!["http://a", "http://b", "http://c"]);
    }

    #[test]
    fn serde_round_trip_rebuilds_first_heading() {
        let original = parse("# Title\nbody [link](http://x.y)");
        let json = serde_json::to_string(&original).unwrap();
        assert!(!json.contains("first_heading"));
        let round_trip: Doc = serde_json::from_str(&json).unwrap();
        assert_eq!(round_trip.first_heading(), Some("Title"));
        assert_eq!(round_trip.urls(), vec!["http://x.y"]);
        assert_eq!(original, round_trip);
    }

    #[test]
    fn fence_with_info_string_closes_at_next_fence() {
        let input = "```yaml\nkey: value\n```\nafter";
        let parsed = parse(input);
        assert_eq!(
            parsed.blocks,
            vec![code_block("key: value"), para(vec![text("after")]),]
        );
    }

    #[test]
    fn empty_heading_yields_no_first_heading() {
        let input = "# \nparagraph";
        let parsed = parse(input);
        assert_eq!(
            parsed.blocks,
            vec![heading(1, vec![]), para(vec![text("paragraph")])]
        );
        assert_eq!(parsed.first_heading(), None);
    }
}
