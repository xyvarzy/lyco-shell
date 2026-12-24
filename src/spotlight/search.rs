use crate::spotlight::indexer::{EntryKind, IndexEntry};

/// Ranked Spotlight search result ready for rendering and execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    pub entry: IndexEntry,
    pub subtitle: String,
    pub score: i32,
}

struct BuiltinCommand {
    keyword: &'static str,
    title: &'static str,
    subtitle: &'static str,
    action_id: &'static str,
}

const SYSTEM_COMMANDS: &[BuiltinCommand] = &[
    BuiltinCommand {
        keyword: "lock",
        title: "Lock Screen",
        subtitle: "System Command  •  Lock workstation",
        action_id: "cmd:lock",
    },
    BuiltinCommand {
        keyword: "sleep",
        title: "Sleep",
        subtitle: "System Command  •  Put PC to sleep",
        action_id: "cmd:sleep",
    },
    BuiltinCommand {
        keyword: "restart",
        title: "Restart",
        subtitle: "System Command  •  Restart Windows",
        action_id: "cmd:restart",
    },
    BuiltinCommand {
        keyword: "shutdown",
        title: "Shut Down",
        subtitle: "System Command  •  Power off Windows",
        action_id: "cmd:shutdown",
    },
];

/// Runs a ranked Spotlight query over the indexed entries, inline calculator,
/// system commands, and `? ` web search fallback.
pub fn query_entries(
    query: &str,
    entries: &[IndexEntry],
    max_results: usize,
) -> Vec<SearchResult> {
    let limit = max_results.max(1).min(50);
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }

    // Explicit web search prefix: `? <term>`
    if let Some(rest) = trimmed.strip_prefix("? ") {
        let term = rest.trim();
        if !term.is_empty() {
            return vec![make_web_search_result(term)];
        }
    }

    let mut ranked: Vec<SearchResult> = Vec::new();

    // 1. Inline calculator (always ranked at the very top when valid)
    if let Some(val) = eval_expression(trimmed) {
        let formatted = format_calc_result(val);
        ranked.push(SearchResult {
            entry: IndexEntry {
                title: formatted.clone(),
                path: formatted,
                kind: EntryKind::Calc,
                lower_title: trimmed.to_lowercase(),
                parent_dir: String::new(),
            },
            subtitle: format!("= {trimmed}  •  Press Enter to copy"),
            score: 100_000,
        });
    }

    let query_lower = trimmed.to_lowercase();

    // 2. Built-in system commands (`lock`, `sleep`, `restart`, `shutdown`)
    for cmd in SYSTEM_COMMANDS {
        let kw_score = score_match(&query_lower, cmd.keyword);
        let title_score = score_match(&query_lower, &cmd.title.to_lowercase());
        let best = match (kw_score, title_score) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        if let Some(s) = best {
            ranked.push(SearchResult {
                entry: IndexEntry {
                    title: cmd.title.to_owned(),
                    path: cmd.action_id.to_owned(),
                    kind: EntryKind::Command,
                    lower_title: cmd.keyword.to_owned(),
                    parent_dir: String::new(),
                },
                subtitle: cmd.subtitle.to_owned(),
                score: s + 30,
            });
        }
    }

    // 3. Indexed apps, files, and folders
    for entry in entries {
        if let Some(base_score) = score_match(&query_lower, &entry.lower_title) {
            let kind_bonus = match entry.kind {
                EntryKind::App => 40,
                EntryKind::Folder => 10,
                EntryKind::File => 0,
                EntryKind::Calc | EntryKind::Command => 0,
            };
            let subtitle = match entry.kind {
                EntryKind::App => "Application".to_owned(),
                EntryKind::Folder => {
                    if entry.parent_dir.is_empty() {
                        "Folder".to_owned()
                    } else {
                        entry.parent_dir.clone()
                    }
                }
                EntryKind::File => {
                    if entry.parent_dir.is_empty() {
                        entry.path.clone()
                    } else {
                        entry.parent_dir.clone()
                    }
                }
                EntryKind::Calc | EntryKind::Command => String::new(),
            };
            ranked.push(SearchResult {
                entry: entry.clone(),
                subtitle,
                score: base_score + kind_bonus,
            });
        }
    }

    ranked.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.entry.title.len().cmp(&b.entry.title.len()))
            .then_with(|| a.entry.lower_title.cmp(&b.entry.lower_title))
    });
    ranked.truncate(limit);

    // 4. Web search fallback when no local / calc / command results matched
    if ranked.is_empty() {
        ranked.push(make_web_search_result(trimmed));
    }

    ranked
}

/// Scores how well `query_lower` matches `target_lower`:
/// exact match > exact prefix > word boundary > substring > subsequence.
pub fn score_match(query_lower: &str, target_lower: &str) -> Option<i32> {
    if query_lower.is_empty() || target_lower.is_empty() {
        return None;
    }

    let len_penalty = (target_lower.chars().count().min(120)) as i32;

    if target_lower == query_lower {
        return Some(10_000 - len_penalty);
    }
    if target_lower.starts_with(query_lower) {
        return Some(8_000 - len_penalty);
    }

    if let Some(pos) = find_word_boundary_match(query_lower, target_lower) {
        return Some(6_000 - (pos as i32).min(200) * 5 - len_penalty);
    }

    if let Some(pos) = target_lower.find(query_lower) {
        return Some(4_000 - (pos as i32).min(200) * 5 - len_penalty);
    }

    // Subsequence match (every character of query appears in order)
    let mut q_iter = query_lower.chars();
    let mut current_q = q_iter.next()?;
    let mut gaps: i32 = 0;
    let mut matched_first = false;
    for ch in target_lower.chars() {
        if ch == current_q {
            matched_first = true;
            match q_iter.next() {
                Some(next_q) => current_q = next_q,
                None => {
                    return Some(2_000 - gaps.min(1_000) * 4 - len_penalty);
                }
            }
        } else if matched_first {
            gaps = gaps.saturating_add(1);
        }
    }

    None
}

fn find_word_boundary_match(query_lower: &str, target_lower: &str) -> Option<usize> {
    let mut prev_is_sep = true;
    for (byte_idx, ch) in target_lower.char_indices() {
        if prev_is_sep && target_lower[byte_idx..].starts_with(query_lower) {
            return Some(byte_idx);
        }
        prev_is_sep = is_word_separator(ch);
    }
    None
}

fn is_word_separator(ch: char) -> bool {
    matches!(ch, ' ' | '-' | '_' | '.' | '/' | '\\' | '(' | ')')
}

fn make_web_search_result(term: &str) -> SearchResult {
    let encoded = url_encode_utf8(term);
    let url = format!("https://www.google.com/search?q={encoded}");
    SearchResult {
        entry: IndexEntry {
            title: format!("Search Web: {term}"),
            path: format!("web:{url}"),
            kind: EntryKind::Command,
            lower_title: term.to_lowercase(),
            parent_dir: String::new(),
        },
        subtitle: "Web Search  •  Open in default browser".to_owned(),
        score: 50_000,
    }
}

/// Percent-encodes UTF-8 query text for safe URLs without external crates.
pub fn url_encode_utf8(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    for &b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            other => {
                use std::fmt::Write as _;
                let _ = write!(&mut out, "%{other:02X}");
            }
        }
    }
    out
}

/// Evaluates a basic arithmetic expression (`+`, `-`, `*`, `/`, `( )`).
/// Returns `None` for invalid syntax, division by zero, non-finite results,
/// or bare numbers without any operator/parentheses.
pub fn eval_expression(input: &str) -> Option<f64> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return None;
    }

    let mut has_operator = false;
    for ch in trimmed.chars() {
        match ch {
            '0'..='9' | '.' | ' ' => {}
            '+' | '-' | '*' | '/' | '(' | ')' => has_operator = true,
            _ => return None,
        }
    }
    if !has_operator {
        return None;
    }

    let mut parser = ExprParser {
        bytes: trimmed.as_bytes(),
        pos: 0,
    };
    let value = parser.parse_expr()?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() || !value.is_finite() {
        return None;
    }
    Some(value)
}

pub fn format_calc_result(val: f64) -> String {
    if !val.is_finite() {
        return String::new();
    }
    let rounded = val.round();
    if (val - rounded).abs() < 1e-9 && rounded.abs() < 1e15 {
        let int_val = rounded as i64;
        return int_val.to_string();
    }
    let s = format!("{val:.6}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "-0" {
        "0".to_owned()
    } else {
        trimmed.to_owned()
    }
}

struct ExprParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> ExprParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos] == b' ' {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn parse_expr(&mut self) -> Option<f64> {
        let mut lhs = self.parse_term()?;
        loop {
            match self.peek() {
                Some(b'+') => {
                    self.pos += 1;
                    lhs += self.parse_term()?;
                }
                Some(b'-') => {
                    self.pos += 1;
                    lhs -= self.parse_term()?;
                }
                _ => break,
            }
        }
        Some(lhs)
    }

    fn parse_term(&mut self) -> Option<f64> {
        let mut lhs = self.parse_unary()?;
        loop {
            match self.peek() {
                Some(b'*') => {
                    self.pos += 1;
                    lhs *= self.parse_unary()?;
                }
                Some(b'/') => {
                    self.pos += 1;
                    let rhs = self.parse_unary()?;
                    if rhs.abs() < f64::EPSILON {
                        return None;
                    }
                    lhs /= rhs;
                }
                _ => break,
            }
        }
        Some(lhs)
    }

    fn parse_unary(&mut self) -> Option<f64> {
        match self.peek() {
            Some(b'+') => {
                self.pos += 1;
                self.parse_unary()
            }
            Some(b'-') => {
                self.pos += 1;
                Some(-self.parse_unary()?)
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Option<f64> {
        match self.peek()? {
            b'(' => {
                self.pos += 1;
                let inner = self.parse_expr()?;
                if self.peek() != Some(b')') {
                    return None;
                }
                self.pos += 1;
                Some(inner)
            }
            b'0'..=b'9' | b'.' => self.parse_number(),
            _ => None,
        }
    }

    fn parse_number(&mut self) -> Option<f64> {
        self.skip_ws();
        let start = self.pos;
        let mut seen_dot = false;
        let mut seen_digit = false;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_digit() {
                seen_digit = true;
                self.pos += 1;
            } else if b == b'.' && !seen_dot {
                seen_dot = true;
                self.pos += 1;
            } else {
                break;
            }
        }
        if !seen_digit {
            return None;
        }
        let slice = std::str::from_utf8(&self.bytes[start..self.pos]).ok()?;
        slice.parse::<f64>().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_entry(title: &str, kind: EntryKind) -> IndexEntry {
        IndexEntry {
            title: title.to_owned(),
            path: format!(r"C:\Sample\{title}"),
            kind,
            lower_title: title.to_lowercase(),
            parent_dir: r"C:\Sample".to_owned(),
        }
    }

    #[test]
    fn prefix_ranks_higher_than_word_boundary_and_substring() {
        let entries = vec![
            sample_entry("MySuperNote.txt", EntryKind::File),
            sample_entry("Quick Note.txt", EntryKind::File),
            sample_entry("Notepad.txt", EntryKind::File),
        ];

        let results = query_entries("note", &entries, 8);
        assert_eq!(results.len(), 3);
        assert_eq!(results[0].entry.title, "Notepad.txt");
        assert_eq!(results[1].entry.title, "Quick Note.txt");
        assert_eq!(results[2].entry.title, "MySuperNote.txt");
        assert!(results[0].score > results[1].score);
        assert!(results[1].score > results[2].score);
    }

    #[test]
    fn calculator_evaluates_basic_arithmetic_and_rejects_invalid() {
        assert_eq!(eval_expression("12 * (3 + 4)"), Some(84.0));
        assert_eq!(format_calc_result(84.0), "84");
        assert_eq!(eval_expression("-10 + 25 / 5"), Some(-5.0));
        assert_eq!(eval_expression("10 / 0"), None);
        assert_eq!(eval_expression("2026"), None);

        let results = query_entries("12 * (3 + 4)", &[], 8);
        assert!(!results.is_empty());
        assert_eq!(results[0].entry.kind, EntryKind::Calc);
        assert_eq!(results[0].entry.title, "84");
    }

    #[test]
    fn web_search_prefix_and_empty_local_fallback() {
        let entries = vec![sample_entry("Chrome", EntryKind::App)];

        let explicit = query_entries("? rust win32", &entries, 8);
        assert_eq!(explicit.len(), 1);
        assert_eq!(explicit[0].entry.kind, EntryKind::Command);
        assert_eq!(explicit[0].entry.title, "Search Web: rust win32");
        assert!(explicit[0].entry.path.starts_with("web:https://www.google.com/search?q=rust+win32"));

        let fallback = query_entries("zzznomatch123", &entries, 8);
        assert_eq!(fallback.len(), 1);
        assert_eq!(fallback[0].entry.kind, EntryKind::Command);
        assert_eq!(fallback[0].entry.title, "Search Web: zzznomatch123");
    }
}
