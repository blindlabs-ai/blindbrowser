//! CSS Grid track, template area, and line placement parsers.

use std::sync::Arc;

use crate::css_cascade::{GridAreaDef, GridLine, GridTrack, GridTrackSpec};
use crate::css_selectors::MediaEnv;

use super::length::eval_length_px;
use super::stylesheet::split_top_level;

fn parse_minmax_bound_px(raw: &str, pw: u32, fs: u32, env: &MediaEnv) -> Option<u32> {
    let t = raw.trim();
    if t == "0" {
        return Some(0);
    }
    eval_length_px(t, pw, fs, env).map(|px| px.max(0) as u32)
}

fn parse_single_track(raw: &str, pw: u32, fs: u32, env: &MediaEnv) -> Option<GridTrack> {
    let t = raw.trim();
    if t.starts_with('[') && t.ends_with(']') {
        return None;
    }
    if let Some(inner) = t.strip_prefix("minmax(").and_then(|s| s.strip_suffix(')')) {
        let parts = split_top_level(inner, b',');
        let min_raw = parts.first().map_or("", |s| s.trim());
        let max_raw = parts.get(1).map_or(min_raw, |s| s.trim());
        let min_px = if matches!(min_raw, "auto" | "min-content") {
            Some(0)
        } else {
            parse_minmax_bound_px(min_raw, pw, fs, env)
        };
        if let Some(f) = max_raw
            .strip_suffix("fr")
            .and_then(|n| n.trim().parse::<f32>().ok())
        {
            let fr_val = if f <= 0.0 { 0 } else { ((f * 100.0).round() as u32).max(1) };
            return Some(GridTrack::MinMaxFr(min_px.unwrap_or(0), fr_val));
        }
        if let Some(max_px) = parse_minmax_bound_px(max_raw, pw, fs, env) {
            let lo = min_px.unwrap_or(0);
            return Some(GridTrack::MinMaxPx(lo, max_px.max(lo)));
        }
        if matches!(max_raw, "auto" | "max-content") {
            return Some(match min_px {
                Some(lo) if lo > 0 => GridTrack::MinMaxPx(lo, u32::MAX / 2),
                _ => GridTrack::Auto,
            });
        }
        return parse_single_track(max_raw, pw, fs, env)
            .or_else(|| parse_single_track(min_raw, pw, fs, env));
    }
    if let Some(inner) = t
        .strip_prefix("fit-content(")
        .and_then(|s| s.strip_suffix(')'))
    {
        if let Some(px) = parse_minmax_bound_px(inner, pw, fs, env) {
            return Some(GridTrack::MinMaxPx(0, px));
        }
        return parse_single_track(inner, pw, fs, env);
    }
    match t {
        "auto" => return Some(GridTrack::Auto),
        "min-content" => return Some(GridTrack::MinContent),
        "max-content" => return Some(GridTrack::MaxContent),
        _ => {}
    }
    if let Some(f) = t
        .strip_suffix("fr")
        .and_then(|n| n.trim().parse::<f32>().ok())
    {
        return Some(GridTrack::Fr(if f <= 0.0 { 0 } else { ((f * 100.0).round() as u32).max(1) }));
    }
    if let Some(p) = t
        .strip_suffix('%')
        .and_then(|n| n.trim().parse::<f32>().ok())
    {
        return Some(GridTrack::Pct(p.round().max(0.0) as u32));
    }
    eval_length_px(t, pw, fs, env).map(|px| GridTrack::Px(px.max(0) as u32))
}

fn track_min_extent(tr: &GridTrack, pw: u32) -> u32 {
    match *tr {
        GridTrack::Px(px) | GridTrack::MinMaxPx(px, _) | GridTrack::MinMaxFr(px, _) => px,
        GridTrack::Pct(p) => pw.saturating_mul(p) / 100,
        _ => 100,
    }
}

fn is_grid_line_ident(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty()
        || b[0].is_ascii_digit()
        || (b[0] == b'-' && b.get(1).is_some_and(|c| c.is_ascii_digit()))
        || !b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'-' || *c == b'_')
    {
        return false;
    }
    let low = s.to_ascii_lowercase();
    !matches!(low.as_str(), "auto" | "span" | "initial" | "inherit" | "unset")
}

fn push_bracket_line_names(tok: &str, line_no: u16, out: &mut Vec<(u16, String)>) {
    if !(tok.starts_with('[') && tok.ends_with(']') && tok.len() >= 2) {
        return;
    }
    for name in tok[1..tok.len() - 1].split_whitespace() {
        if is_grid_line_ident(name) {
            out.push((line_no, name.to_ascii_lowercase()));
        }
    }
}

fn parse_tracks_inner(
    raw: &str,
    pw: u32,
    fs: u32,
    env: &MediaEnv,
    mut out_lines: Option<&mut Vec<(u16, String)>>,
) -> Vec<GridTrack> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    let mut out = Vec::new();
    for tok in tokenize_grid_template_row_side(trimmed) {
        if tok.starts_with('[') && tok.ends_with(']') {
            if let Some(lines) = out_lines.as_deref_mut() {
                let line_no = out.len().saturating_add(1).min(u16::MAX as usize) as u16;
                push_bracket_line_names(tok, line_no, lines);
            }
            continue;
        }
        if let Some(inner) = tok.strip_prefix("repeat(").and_then(|s| s.strip_suffix(')')) {
            let parts = split_top_level(inner, b',');
            if parts.len() >= 2 {
                let mut sub_lines = if out_lines.is_some() {
                    Some(Vec::new())
                } else {
                    None
                };
                let sub = parse_tracks_inner(parts[1], pw, fs, env, sub_lines.as_mut());
                let cnt = parts[0]
                    .trim()
                    .parse::<usize>()
                    .unwrap_or_else(|_| {
                        let unit = sub
                            .iter()
                            .map(|t| track_min_extent(t, pw).max(1))
                            .sum::<u32>()
                            .max(1);
                        let auto_c = (pw / unit) as usize;
                        auto_c.max(1).min(32)
                    })
                    .min(32);
                for _ in 0..cnt {
                    if let (Some(lines), Some(sl)) = (out_lines.as_deref_mut(), sub_lines.as_ref()) {
                        let base = out.len();
                        for (rel, name) in sl {
                            let abs = base
                                .saturating_add(*rel as usize)
                                .min(u16::MAX as usize) as u16;
                            lines.push((abs, name.clone()));
                        }
                    }
                    out.extend_from_slice(&sub);
                }
                continue;
            }
        }
        if let Some(tr) = parse_single_track(tok, pw, fs, env) {
            out.push(tr);
        }
    }
    out
}

pub(crate) fn parse_grid_tracks(raw: &str, pw: u32, fs: u32, env: &MediaEnv) -> Vec<GridTrack> {
    parse_tracks_inner(raw, pw, fs, env, None)
}

pub(crate) fn parse_grid_tracks_with_lines(
    raw: &str,
    pw: u32,
    fs: u32,
    env: &MediaEnv,
) -> (Vec<GridTrack>, Vec<(u16, String)>) {
    let mut lines = Vec::new();
    let tracks = parse_tracks_inner(raw, pw, fs, env, Some(&mut lines));
    (tracks, lines)
}

pub(crate) fn parse_grid_track_specs(
    raw: &str,
    pw: u32,
    fs: u32,
    env: &MediaEnv,
) -> Vec<GridTrackSpec> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    let mut out = Vec::new();
    for tok in split_top_level(trimmed, b' ') {
        if let Some(inner) = tok.strip_prefix("repeat(").and_then(|s| s.strip_suffix(')')) {
            let parts = split_top_level(inner, b',');
            if parts.len() >= 2 {
                let sub = parse_grid_tracks(parts[1], pw, fs, env);
                let cnt_str = parts[0].trim();
                if matches!(cnt_str, "auto-fit" | "auto-fill") {
                    out.push(GridTrackSpec::AutoRepeat {
                        is_fit: cnt_str == "auto-fit",
                        pattern: sub,
                    });
                    continue;
                }
                if let Ok(cnt) = cnt_str.parse::<usize>() {
                    for _ in 0..cnt.min(32) {
                        for &t in &sub {
                            out.push(GridTrackSpec::Track(t));
                        }
                    }
                    continue;
                }
            }
        }
        if let Some(tr) = parse_single_track(tok, pw, fs, env) {
            out.push(GridTrackSpec::Track(tr));
        }
    }
    out
}

fn unquote_grid_row_tok(tok: &str) -> Option<&str> {
    let t = tok.trim();
    if t.len() >= 2
        && ((t.starts_with('\'') && t.ends_with('\'')) || (t.starts_with('"') && t.ends_with('"')))
    {
        t.get(1..t.len().saturating_sub(1))
    } else {
        None
    }
}

pub(crate) fn tokenize_grid_template_row_side(s: &str) -> Vec<&str> {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut out = Vec::new();
    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i = i.saturating_add(1);
        }
        if i >= len {
            break;
        }
        let start = i;
        if matches!(bytes[i], b'"' | b'\'') {
            let quote = bytes[i];
            i = i.saturating_add(1);
            let mut esc = false;
            while i < len {
                let b = bytes[i];
                i = i.saturating_add(1);
                if esc {
                    esc = false;
                    continue;
                }
                if b == b'\\' {
                    esc = true;
                } else if b == quote {
                    break;
                }
            }
        } else {
            let (mut p_depth, mut b_depth, mut esc) = (0usize, 0usize, false);
            while i < len {
                let b = bytes[i];
                if esc {
                    esc = false;
                    i = i.saturating_add(1);
                    continue;
                }
                if b == b'\\' {
                    esc = true;
                    i = i.saturating_add(1);
                    continue;
                }
                match b {
                    b'(' => p_depth = p_depth.saturating_add(1),
                    b')' => p_depth = p_depth.saturating_sub(1),
                    b'[' if p_depth == 0 && b_depth == 0 && i > start => break,
                    b'[' => b_depth = b_depth.saturating_add(1),
                    b']' if p_depth == 0 && b_depth == 1 => {
                        i = i.saturating_add(1);
                        break;
                    }
                    b']' => b_depth = b_depth.saturating_sub(1),
                    b'"' | b'\'' if p_depth == 0 && b_depth == 0 => break,
                    _ if p_depth == 0 && b_depth == 0 && b.is_ascii_whitespace() => break,
                    _ => {}
                }
                i = i.saturating_add(1);
            }
        }
        if let Some(tok) = s.get(start..i).filter(|t| !t.is_empty()) {
            out.push(tok);
        }
    }
    out
}

pub(crate) fn parse_grid_template_areas(raw: &str) -> Option<Arc<[GridAreaDef]>> {
    let mut rows: Vec<&str> = Vec::new();
    for tok in tokenize_grid_template_row_side(raw.trim()) {
        if let Some(inner) = unquote_grid_row_tok(tok) {
            rows.push(inner);
        }
    }
    build_grid_areas_from_rows(&rows)
}

fn build_grid_areas_from_rows(rows: &[&str]) -> Option<Arc<[GridAreaDef]>> {
    let mut areas: Vec<GridAreaDef> = Vec::new();
    for (r, row_str) in rows.iter().enumerate() {
        for (c, cell) in row_str.split_whitespace().enumerate() {
            if cell.chars().all(|ch| ch == '.') {
                continue;
            }
            if let Some(def) = areas.iter_mut().find(|a| a.name == cell) {
                def.row_start = def.row_start.min(r);
                def.row_end = def.row_end.max(r.saturating_add(1));
                def.col_start = def.col_start.min(c);
                def.col_end = def.col_end.max(c.saturating_add(1));
            } else {
                areas.push(GridAreaDef {
                    name: cell.to_string(),
                    row_start: r,
                    row_end: r.saturating_add(1),
                    col_start: c,
                    col_end: c.saturating_add(1),
                });
            }
        }
    }
    if areas.is_empty() {
        None
    } else {
        Some(Arc::from(areas))
    }
}

pub(crate) fn parse_grid_template_parts(
    raw: &str,
    pw: u32,
    fs: u32,
    env: &MediaEnv,
) -> (Vec<GridTrack>, Vec<GridTrack>, Option<Arc<[GridAreaDef]>>) {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("none") {
        return (Vec::new(), Vec::new(), None);
    }
    let slash_parts = split_top_level(trimmed, b'/');
    let cols = slash_parts
        .get(1)
        .map(|s| parse_grid_tracks(&s.to_ascii_lowercase(), pw, fs, env))
        .unwrap_or_default();
    let left = slash_parts.first().copied().unwrap_or("");
    let toks = tokenize_grid_template_row_side(left);
    let has_quoted = toks.iter().any(|t| unquote_grid_row_tok(t).is_some());
    if !has_quoted {
        let rows = parse_grid_tracks(&left.to_ascii_lowercase(), pw, fs, env);
        return (rows, cols, None);
    }
    let mut row_strs: Vec<&str> = Vec::new();
    let mut rows: Vec<GridTrack> = Vec::new();
    let mut saw_row_track = false;
    for tok in toks {
        if let Some(inner) = unquote_grid_row_tok(tok) {
            if rows.len() < row_strs.len() {
                rows.push(GridTrack::Auto);
            }
            row_strs.push(inner);
        } else {
            let low_tok = tok.to_ascii_lowercase();
            if let Some(tr) = parse_single_track(&low_tok, pw, fs, env) {
                saw_row_track = true;
                rows.push(tr);
            }
        }
    }
    if saw_row_track && rows.len() < row_strs.len() {
        rows.resize(row_strs.len(), GridTrack::Auto);
    } else if !saw_row_track {
        rows.clear();
    }
    (rows, cols, build_grid_areas_from_rows(&row_strs))
}

pub(crate) fn parse_grid_template_lines(
    raw: &str,
    pw: u32,
    fs: u32,
    env: &MediaEnv,
) -> (Vec<(u16, String)>, Vec<(u16, String)>) {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("none") {
        return (Vec::new(), Vec::new());
    }
    let slash_parts = split_top_level(trimmed, b'/');
    let col_lines = slash_parts
        .get(1)
        .map(|s| parse_grid_tracks_with_lines(&s.to_ascii_lowercase(), pw, fs, env).1)
        .unwrap_or_default();
    let left = slash_parts.first().copied().unwrap_or("");
    let toks = tokenize_grid_template_row_side(left);
    if !toks.iter().any(|t| unquote_grid_row_tok(t).is_some()) {
        let row_lines = parse_grid_tracks_with_lines(&left.to_ascii_lowercase(), pw, fs, env).1;
        return (row_lines, col_lines);
    }
    let mut row_lines = Vec::new();
    let mut row_idx = 0usize;
    let mut pending_row = false;
    for tok in toks {
        if tok.starts_with('[') && tok.ends_with(']') {
            if pending_row {
                row_idx = row_idx.saturating_add(1);
                pending_row = false;
            }
            let line_no = row_idx.saturating_add(1).min(u16::MAX as usize) as u16;
            push_bracket_line_names(tok, line_no, &mut row_lines);
        } else if unquote_grid_row_tok(tok).is_some() {
            if pending_row {
                row_idx = row_idx.saturating_add(1);
            }
            pending_row = true;
        } else if parse_single_track(&tok.to_ascii_lowercase(), pw, fs, env).is_some() {
            row_idx = row_idx.saturating_add(1);
            pending_row = false;
        }
    }
    (row_lines, col_lines)
}

pub(crate) fn is_valid_grid_line_tok(raw: &str) -> bool {
    let t = raw.trim();
    if t.is_empty() {
        return false;
    }
    if t.eq_ignore_ascii_case("auto") {
        return true;
    }
    !matches!(parse_grid_line(t), GridLine::Auto)
}

pub(crate) fn parse_grid_line(raw: &str) -> GridLine {
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("auto") {
        return GridLine::Auto;
    }
    let parts: Vec<&str> = t.split_whitespace().collect();
    match parts.as_slice() {
        [only] => {
            if let Ok(n) = only.parse::<i32>() {
                return if n != 0 { GridLine::Line(n) } else { GridLine::Auto };
            }
            if is_grid_line_ident(only) {
                GridLine::Named(only.to_ascii_lowercase())
            } else {
                GridLine::Auto
            }
        }
        [a, b] => {
            if a.eq_ignore_ascii_case("span") {
                if let Ok(n) = b.parse::<u32>() {
                    return if n > 0 { GridLine::Span(n) } else { GridLine::Auto };
                }
                return if is_grid_line_ident(b) {
                    GridLine::SpanNamed(1, b.to_ascii_lowercase())
                } else {
                    GridLine::Auto
                };
            }
            if b.eq_ignore_ascii_case("span") {
                if let Ok(n) = a.parse::<u32>() {
                    return if n > 0 { GridLine::Span(n) } else { GridLine::Auto };
                }
                return if is_grid_line_ident(a) {
                    GridLine::SpanNamed(1, a.to_ascii_lowercase())
                } else {
                    GridLine::Auto
                };
            }
            if let Ok(n) = a.parse::<i32>() {
                if n != 0 && is_grid_line_ident(b) {
                    return GridLine::NamedNth(b.to_ascii_lowercase(), n);
                }
            }
            if let Ok(n) = b.parse::<i32>() {
                if n != 0 && is_grid_line_ident(a) {
                    return GridLine::NamedNth(a.to_ascii_lowercase(), n);
                }
            }
            GridLine::Auto
        }
        [a, b, c] => {
            let (x, y) = if a.eq_ignore_ascii_case("span") {
                (*b, *c)
            } else if c.eq_ignore_ascii_case("span") {
                (*a, *b)
            } else {
                return GridLine::Auto;
            };
            if let Ok(n) = x.parse::<u32>() {
                if n > 0 && is_grid_line_ident(y) {
                    return GridLine::SpanNamed(n, y.to_ascii_lowercase());
                }
            }
            if let Ok(n) = y.parse::<u32>() {
                if n > 0 && is_grid_line_ident(x) {
                    return GridLine::SpanNamed(n, x.to_ascii_lowercase());
                }
            }
            GridLine::Auto
        }
        _ => GridLine::Auto,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenize_adjacent_quotes_tracks_and_whitespace() {
        assert_eq!(
            tokenize_grid_template_row_side("\"intro toc\"\"content toc\"1fr"),
            vec!["\"intro toc\"", "\"content toc\"", "1fr"]
        );
        assert_eq!(
            tokenize_grid_template_row_side("'a b'\"c b\"minmax(0, 1fr)[end]\"d e\"2fr"),
            vec!["'a b'", "\"c b\"", "minmax(0, 1fr)", "[end]", "\"d e\"", "2fr"]
        );
        assert_eq!(
            tokenize_grid_template_row_side("\"a\tb\"\n'c\rd'\x0C1fr"),
            vec!["\"a\tb\"", "'c\rd'", "1fr"]
        );
        assert_eq!(
            tokenize_grid_template_row_side("[start]1fr[mid]\"a b\"[end]"),
            vec!["[start]", "1fr", "[mid]", "\"a b\"", "[end]"]
        );
        assert_eq!(
            tokenize_grid_template_row_side("\"a\\\"b\"1fr"),
            vec!["\"a\\\"b\"", "1fr"]
        );
        assert_eq!(tokenize_grid_template_row_side("   \t\n  "), Vec::<&str>::new());
    }

    #[test]
    fn tokenize_unclosed_and_utf8_totality() {
        for sample in [
            "\"unclosed",
            "'unclosed",
            "\"",
            "'",
            "\"abc\\",
            "\\",
            "]1fr",
            "\"\"\"\"1fr",
            "\"h\u{00e9}llo w\u{00f6}rld\"1fr",
            "[nested [a]]1fr",
        ] {
            let toks = tokenize_grid_template_row_side(sample);
            assert!(!toks.is_empty());
            let _ = parse_grid_template_areas(sample);
            let env = MediaEnv::new(1280, 720);
            let _ = parse_grid_template_parts(sample, 1280, 16, &env);
        }
    }

    #[test]
    fn grid_template_compact_equals_spaced_xorshift64() {
        let env = MediaEnv::new(1280, 720);
        let mut rng = 0x2026_1220_0018_0001u64;
        let mut next_u64 = || -> u64 {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        let area_names = ["hd", "nav", "toc", "main", "ft", "aside", "hero"];
        let track_pool = ["auto", "1fr", "2fr", "minmax(0, 1fr)", "max-content", "80px"];
        for _ in 0..32 {
            let rows_n = ((next_u64() % 3) + 2) as usize;
            let cols_n = ((next_u64() % 3) + 1) as usize;
            let mut compact = String::new();
            let mut spaced = String::new();
            for r in 0..rows_n {
                let q = if next_u64() & 1 == 0 { '"' } else { '\'' };
                let mut row_cells = Vec::with_capacity(cols_n);
                for _ in 0..cols_n {
                    row_cells.push(area_names[(next_u64() as usize) % area_names.len()]);
                }
                let row_str = row_cells.join(" ");
                compact.push(q);
                compact.push_str(&row_str);
                compact.push(q);
                if r > 0 {
                    spaced.push(' ');
                }
                spaced.push(q);
                spaced.push_str(&row_str);
                spaced.push(q);
                if next_u64() & 1 == 0 {
                    let tr = track_pool[(next_u64() as usize) % track_pool.len()];
                    compact.push_str(tr);
                    spaced.push(' ');
                    spaced.push_str(tr);
                }
            }
            compact.push('/');
            spaced.push_str(" / ");
            for c in 0..cols_n {
                let tr = track_pool[(next_u64() as usize) % track_pool.len()];
                if c > 0 {
                    compact.push(' ');
                    spaced.push(' ');
                }
                compact.push_str(tr);
                spaced.push_str(tr);
            }
            assert_eq!(
                parse_grid_template_parts(&compact, 1280, 16, &env),
                parse_grid_template_parts(&spaced, 1280, 16, &env),
                "compact={compact} spaced={spaced}"
            );
        }
        assert_eq!(
            parse_grid_template_areas("\"a b\"\"c d\""),
            parse_grid_template_areas("\"a b\" \"c d\"")
        );
    }
}
