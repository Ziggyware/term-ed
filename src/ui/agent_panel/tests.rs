use super::*;

#[test]
fn selection_text_slices_columns_across_rows() {
    let rows = vec![
        Row::text("abcdefghijkl", Style::default()),
        Row::blank(),
        Row::text("hijklm", Style::default()),
    ];
    let sel = AgentSelection {
        start: (0, 4),
        end: (2, 3),
    };
    assert_eq!(selection_text(&rows, sel, 10), "efghij\n\nhij");

    let sel = AgentSelection {
        start: (2, 2),
        end: (2, 4),
    };
    assert_eq!(selection_text(&rows, sel, 10), "jk");

    // Backwards drags select the same text.
    let sel = AgentSelection {
        start: (2, 1),
        end: (0, 2),
    };
    assert_eq!(selection_text(&rows, sel, 10), "cdefghij\n\nh");
}

#[test]
fn wrap_styled_preserves_indent_across_long_hard_broken_tokens() {
    let segs = vec![
        ("• ".to_string(), Style::default()),
        (
            "[https://example.invalid/v1/chat/completions](https://example.invalid/v1/chat/completions)".to_string(),
            Style::default(),
        ),
    ];
    let wrapped = wrap_styled(&segs, 20, "  ");
    assert!(wrapped.len() >= 3);
    for (idx, line) in wrapped.iter().enumerate() {
        let line_width: usize = line
            .iter()
            .map(|(s, _)| UnicodeWidthStr::width(s.as_str()))
            .sum();
        assert!(line_width <= 20, "line {idx} exceeded width: {line_width}");
        if idx > 0 {
            assert_eq!(line[0].0, "  ", "continuation line {idx} lost indent");
        }
    }
}

#[test]
fn inline_md_parses_code_bold_and_italic_and_normalizes_tabs() {
    let base = Style::default();
    let code = Style::default().fg(Color::Cyan);
    let spans = inline_md("use `foo\tbar`, **bold**, and *italic*", base, code);
    assert!(spans.iter().any(|(s, st)| s == "foo bar" && *st == code));
    assert!(
        spans
            .iter()
            .any(|(s, st)| s == "bold" && st.add_modifier == Modifier::BOLD)
    );
    assert!(
        spans
            .iter()
            .any(|(s, st)| s == "italic" && st.add_modifier == Modifier::ITALIC)
    );
}

#[test]
fn turn_totals_count_turns_tools_files_and_lines() {
    let entries = vec![
        Entry::User("hi".into()),
        Entry::Tool(ToolCard {
            id: "1".into(),
            title: "Edit".into(),
            kind: "edit".into(),
            status: ToolStatus::Done,
            locations: vec![],
            diffs: vec![crate::agent::DiffView {
                path: std::path::PathBuf::from("src/a.rs"),
                old: Some("one\ntwo".into()),
                new: "one\ntwo\nthree".into(),
            }],
            text: None,
        }),
        Entry::Tool(ToolCard {
            id: "2".into(),
            title: "Run".into(),
            kind: "execute".into(),
            status: ToolStatus::Failed,
            locations: vec![],
            diffs: vec![],
            text: Some("boom".into()),
        }),
        Entry::Tool(ToolCard {
            id: "3".into(),
            title: "Search".into(),
            kind: "search".into(),
            status: ToolStatus::Running,
            locations: vec![],
            diffs: vec![],
            text: None,
        }),
        Entry::User("again".into()),
    ];
    let t = turn_totals(&entries);
    assert_eq!(t.turns, 2);
    assert_eq!(t.tools, 3);
    assert_eq!(t.running, 1);
    assert_eq!(t.done, 1);
    assert_eq!(t.failed, 1);
    assert_eq!(t.files, 1);
    assert_eq!(t.added, 3);
    assert_eq!(t.removed, 2);
}

#[test]
fn inline_md_renders_links_as_underlined_labels() {
    let spans = inline_md(
        "see [the docs](https://example.invalid/x) now",
        Style::default(),
        Style::default(),
    );
    assert!(
        spans
            .iter()
            .any(|(s, st)| s == "the docs" && st.add_modifier == Modifier::UNDERLINED),
        "{spans:?}"
    );
    // The URL path stays hidden; only the dim host chip shows.
    assert!(spans.iter().all(|(s, _)| !s.contains("/x")), "{spans:?}");
    assert!(
        spans.iter().any(|(s, _)| s.contains("↗example.invalid")),
        "{spans:?}"
    );
    // Broken link syntax stays literal.
    let spans = inline_md("a [bracket] here", Style::default(), Style::default());
    assert!(spans.iter().any(|(s, _)| s.contains("[bracket]")));
}

#[test]
fn align_table_pads_columns_and_shrinks_to_fit() {
    let rows = vec![
        vec!["name".to_string(), "value".to_string()],
        vec!["a-very-long-name".to_string(), "1".to_string()],
    ];
    let wide = align_table(&rows, 60);
    assert_eq!(wide.len(), 2);
    assert!(wide[0].starts_with(" name"), "{:?}", wide[0]);
    assert!(wide[0].contains('│'), "{:?}", wide[0]);
    assert!(
        wide[1].starts_with(" a-very-long-name │     1"),
        "{:?}",
        wide[1]
    );
    assert_eq!(
        UnicodeWidthStr::width(wide[0].as_str()),
        UnicodeWidthStr::width(wide[1].as_str()),
        "padded rows share one width"
    );
    let narrow = align_table(&rows, 14);
    for l in &narrow {
        assert!(UnicodeWidthStr::width(l.as_str()) <= 14, "{l:?}");
    }
}

#[test]
fn table_cells_parses_rows_and_separators() {
    assert_eq!(
        table_cells("| a | b |").unwrap(),
        vec!["a".to_string(), "b".to_string()]
    );
    assert!(table_cells("no pipes here").is_none());
    assert!(is_table_separator("|---|---|"));
    assert!(!is_table_separator("| a | b |"));
}
#[test]
fn ordinals_and_notice_runs_are_stable() {
    let entries = vec![
        Entry::User("a".into()),
        Entry::Notice {
            text: "x".into(),
            error: false,
        },
        Entry::Notice {
            text: "x".into(),
            error: false,
        },
        Entry::Notice {
            text: "x".into(),
            error: false,
        },
        Entry::Notice {
            text: "y".into(),
            error: true,
        },
        Entry::User("b".into()),
    ];
    assert_eq!(user_turn_ordinal(&entries, 0), 1);
    assert_eq!(user_turn_ordinal(&entries, 4), 1);
    assert_eq!(user_turn_ordinal(&entries, 5), 2);
    assert_eq!(notice_run(&entries, 1), 1);
    assert_eq!(notice_run(&entries, 2), 2);
    assert_eq!(notice_run(&entries, 3), 3);
    assert_eq!(notice_run(&entries, 4), 1);
    assert_eq!(notice_run(&entries, 0), 1);
}

#[test]
fn delegate_lane_counts_only_delegate_cards() {
    let card = |id: &str, title: &str| {
        Entry::Tool(ToolCard {
            id: id.into(),
            title: title.into(),
            kind: "execute".into(),
            status: ToolStatus::Running,
            locations: vec![],
            diffs: vec![],
            text: None,
        })
    };
    let entries = vec![
        card("1", "delegate_task"),
        card("2", "Run tests"),
        card("3", "Delegate a review"),
    ];
    assert_eq!(delegate_lane(&entries, 0), 1);
    assert_eq!(delegate_lane(&entries, 2), 2);
}
#[test]
fn inline_md_renders_icon_syntax() {
    let base = Style::default();
    // Documented wrapped form: $\rightarrow$ -> arrow glyph.
    let spans = inline_md("go $\\rightarrow$ now", base, Style::default());
    assert!(spans.iter().any(|(s, _)| s == "→"), "{spans:?}");
    assert!(
        spans.iter().all(|(s, _)| !s.contains("rightarrow")),
        "{spans:?}"
    );
    // Bare form renders too.
    let spans = inline_md("up \\uparrow!", base, Style::default());
    assert!(spans.iter().any(|(s, _)| s == "↑"), "{spans:?}");
    // Icons keep the surrounding text style (bold carries over).
    let spans = inline_md("**$\\star$**", base, Style::default());
    assert!(
        spans
            .iter()
            .any(|(s, st)| s == "★" && st.add_modifier == Modifier::BOLD),
        "{spans:?}"
    );
    // Currency and unknown names stay literal.
    let joined: String = inline_md("costs $5 and $\\foobar$ here", base, Style::default())
        .iter()
        .map(|(s, _)| s.as_str())
        .collect();
    assert!(joined.contains("$5"), "{joined}");
    assert!(joined.contains("\\foobar"), "{joined}");
    // Inside code spans, icons stay literal text.
    let code = Style::default().fg(Color::Cyan);
    let spans = inline_md("`$\\rightarrow$`", base, code);
    assert!(
        spans
            .iter()
            .any(|(s, st)| s == "$\\rightarrow$" && *st == code),
        "{spans:?}"
    );
    // Unclosed wrapped form: the $ stays literal and the bare
    // \name still renders (bare form is supported syntax).
    let joined: String = inline_md("a $\\rightarrow b", base, Style::default())
        .iter()
        .map(|(s, _)| s.as_str())
        .collect();
    assert!(joined.starts_with("a $"), "{joined}");
    assert!(joined.contains('→'), "{joined}");
}

#[test]
fn expand_icons_str_handles_plain_chat_text() {
    assert_eq!(expand_icons_str("a $\\geq$ b \\star"), "a ≥ b ★");
    assert_eq!(expand_icons_str("C:\\users\\test"), "C:\\users\\test");
    assert_eq!(expand_icons_str("no icons here"), "no icons here");
    assert_eq!(expand_icons_str("$\\alpha$"), "α");
}
#[test]
fn highlight_code_line_colors_keywords_strings_comments() {
    let pal = crate::theme::load("vs").expect("builtin theme").palette;
    let mut bc = false;
    let kw = highlight_code_line("fn main() {}", &pal, "rust", &mut bc);
    assert!(
        kw.iter()
            .any(|(t, s)| t == "fn" && s.fg == Some(pal.accent))
    );
    let st = highlight_code_line("let x = \"hi\";", &pal, "rust", &mut bc);
    assert!(
        st.iter()
            .any(|(t, s)| t == "\"hi\"" && s.fg == Some(pal.success))
    );
    let cm = highlight_code_line("// note", &pal, "rust", &mut bc);
    assert!(cm.iter().all(|(_, s)| s.fg == Some(pal.popup_dim)));
    // Block-comment state carries across fence lines.
    let mut bc2 = false;
    let _ = highlight_code_line("/* open", &pal, "rust", &mut bc2);
    assert!(bc2);
    let rest = highlight_code_line("still */ code", &pal, "rust", &mut bc2);
    assert!(!bc2);
    assert!(rest[0].0.contains("still"));
}

#[test]
fn guess_fence_lang_from_first_line() {
    assert_eq!(guess_fence_lang("#!/usr/bin/env python3"), Some("python"));
    assert_eq!(guess_fence_lang("{\"a\": 1}"), Some("json"));
    assert_eq!(guess_fence_lang("def f():"), Some("python"));
    assert_eq!(guess_fence_lang("pub fn main() {}"), Some("rust"));
    assert_eq!(guess_fence_lang("just some prose"), None);
}

#[test]
fn file_ref_span_finds_path_line_and_bare_paths() {
    let root = std::env::temp_dir().join(format!("termed_linktest_{}", std::process::id()));
    let dir = root.join("src");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("x.rs"), "fn main() {}").unwrap();
    let (lo, hi, p, line) = file_ref_span("see src/x.rs:42 ok", &root).expect("path:line");
    assert_eq!(&"see src/x.rs:42 ok"[lo..hi], "src/x.rs:42");
    assert_eq!(line, Some(42));
    assert!(p.ends_with("x.rs"));
    let (lo2, hi2, _, line2) = file_ref_span("open src/x.rs please", &root).expect("bare path");
    assert_eq!(&"open src/x.rs please"[lo2..hi2], "src/x.rs");
    assert_eq!(line2, None);
    assert!(file_ref_span("no file here", &root).is_none());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn color_tokens_parse_hex_tokens() {
    assert_eq!(color_tokens("fill #ff8000 now"), vec![(5, 12, 255, 128, 0)]);
    assert_eq!(color_tokens("#f80"), vec![(0, 4, 255, 136, 0)]);
    assert!(color_tokens("issue#42 open").is_empty());
    assert!(color_tokens("#1234567").is_empty());
}

#[test]
fn swatch_spans_paint_hex_tokens() {
    let spans = vec![("paint #00ff00 lad".to_string(), Style::default())];
    let out = swatch_spans(&spans);
    assert!(
        out.iter()
            .any(|(t, s)| t == "#00ff00" && s.bg == Some(Color::Rgb(0, 255, 0)))
    );
}

#[test]
fn decl_name_extracts_declarations() {
    assert_eq!(decl_name("fn render_it() {").as_deref(), Some("render_it"));
    assert_eq!(decl_name("pub struct Row {").as_deref(), Some("Row"));
    assert_eq!(
        decl_name("    def handler(self):").as_deref(),
        Some("handler")
    );
    assert_eq!(decl_name("let x = 1;"), None);
    assert_eq!(decl_name("// fn fake()"), None);
}

#[test]
fn thought_span_and_repeat_positions() {
    let es = vec![
        Entry::User("u".to_string()),
        Entry::Thought("a".to_string()),
        Entry::Thought("b".to_string()),
        Entry::Thought("c".to_string()),
        Entry::Agent("same".to_string()),
        Entry::Agent("same".to_string()),
        Entry::Agent("diff".to_string()),
    ];
    assert_eq!(thought_span(&es, 1), (1, 3));
    assert_eq!(thought_span(&es, 2), (2, 3));
    assert_eq!(thought_span(&es, 3), (3, 3));
    assert_eq!(agent_repeat_pos(&es, 4), 1);
    assert_eq!(agent_repeat_pos(&es, 5), 2);
    assert_eq!(agent_repeat_pos(&es, 6), 1);
}

#[test]
fn turn_sparkline_needs_four_turns() {
    let few = vec![
        Entry::User("a".to_string()),
        Entry::User("bb".to_string()),
        Entry::User("ccc".to_string()),
    ];
    assert!(turn_sparkline(&few).is_none());
    let many: Vec<Entry> = (1..=6).map(|n| Entry::User("x".repeat(n * 10))).collect();
    let spark = turn_sparkline(&many).expect("sparkline");
    assert_eq!(spark.chars().count(), 6);
}

#[test]
fn diff_lines_marks_changed_words() {
    let (lines, total) = diff_lines(
        Some("fn old_name() {}\nkeep\n"),
        "fn new_name() {}\nkeep\n",
        12,
    );
    assert_eq!(total, 2);
    assert_eq!(lines.len(), 2);
    let (s0, t0, m0) = &lines[0];
    assert_eq!(*s0, '-');
    assert!(!m0.is_empty());
    let marked: String = m0.iter().map(|&(lo, hi)| &t0[lo..hi]).collect();
    assert!(marked.contains("old_name"), "marked: {marked}");
    let (s1, t1, m1) = &lines[1];
    assert_eq!(*s1, '+');
    assert!(!m1.is_empty());
    let marked1: String = m1.iter().map(|&(lo, hi)| &t1[lo..hi]).collect();
    assert!(marked1.contains("new_name"), "marked: {marked1}");
}

#[test]
fn hard_wrap_spans_splits_styled_text() {
    let spans = vec![
        ("hello".to_string(), Style::default()),
        (" world".to_string(), Style::default().fg(Color::Red)),
    ];
    let wrapped = hard_wrap_spans(&spans, 5);
    let joined: Vec<String> = wrapped
        .iter()
        .map(|l| l.iter().map(|(t, _)| t.as_str()).collect())
        .collect();
    assert_eq!(
        joined,
        vec!["hello".to_string(), " worl".to_string(), "d".to_string()]
    );
    assert_eq!(hard_wrap_spans(&[], 5).len(), 1);
}

#[test]
fn linkify_spans_underlines_file_refs() {
    let pal = crate::theme::load("vs").expect("builtin theme").palette;
    let root = std::env::temp_dir().join(format!("termed_linktest2_{}", std::process::id()));
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/y.rs"), "").unwrap();
    let spans = vec![("see src/y.rs:9 ok".to_string(), Style::default())];
    let (out, buttons) = linkify_spans(&spans, &root, &pal);
    assert_eq!(buttons.len(), 1);
    assert_eq!(buttons[0].0, 4);
    assert!(
        out.iter()
            .any(|(t, s)| t == "src/y.rs:9" && s.add_modifier.contains(Modifier::UNDERLINED))
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn align_table_right_aligns_numeric_columns() {
    let rows = vec![
        vec!["name".to_string(), "count".to_string()],
        vec!["a".to_string(), "7".to_string()],
        vec!["bb".to_string(), "123".to_string()],
    ];
    let out = align_table(&rows, 40);
    assert!(out[1].contains("│     7"), "{out:?}");
    assert!(out[2].trim_end().ends_with("123"), "{out:?}");
    assert!(out[0].contains("count"), "{out:?}");
}

#[test]
fn markdown_fence_highlights_guesses_and_copies() {
    let pal = crate::theme::load("vs").expect("builtin theme").palette;
    let root = std::env::temp_dir();
    let mut rows = Vec::new();
    markdown(
        "```\nfn main() {}\n```",
        40,
        &pal,
        Color::Black,
        &root,
        &mut rows,
    );
    let texts: Vec<String> = rows
        .iter()
        .map(|r| r.spans.iter().map(|(t, _)| t.as_str()).collect())
        .collect();
    assert!(
        texts.iter().any(|t| t.contains("▣ rust ·auto")),
        "{texts:?}"
    );
    assert!(texts.iter().any(|t| t.contains("└ 1 lines")), "{texts:?}");
    assert!(
        rows.iter()
            .any(|r| r.buttons.iter().any(|(_, _, t)| matches!(
                t,
                AgentTarget::CopyFence(c) if c.as_str() == "fn main() {}"
            )))
    );
    assert!(rows.iter().any(|r| {
        r.spans
            .iter()
            .any(|(t, s)| t == "fn" && s.fg == Some(pal.accent))
    }));
}

#[test]
fn markdown_h1_uses_gradient_letters() {
    let pal = crate::theme::load("vs").expect("builtin theme").palette;
    let mut rows = Vec::new();
    markdown(
        "# Title",
        40,
        &pal,
        Color::Black,
        &std::env::temp_dir(),
        &mut rows,
    );
    let title_row = rows
        .iter()
        .find(|r| r.spans.iter().any(|(t, _)| t.contains('T')))
        .expect("heading row");
    let fgs: Vec<_> = title_row.spans.iter().filter_map(|(_, s)| s.fg).collect();
    assert!(fgs.len() >= 2, "{fgs:?}");
    assert_ne!(
        fgs[0],
        *fgs.last().unwrap(),
        "gradient should vary: {fgs:?}"
    );
}

#[test]
fn url_span_and_host_parse() {
    let (lo, hi, url) = url_span("see https://example.com/a?b=1, end").unwrap();
    assert_eq!(
        &"see https://example.com/a?b=1, end"[lo..hi],
        "https://example.com/a?b=1"
    );
    assert_eq!(url, "https://example.com/a?b=1");
    assert_eq!(
        url_host("https://www.example.com:8080/x"),
        Some("example.com".to_string())
    );
    assert_eq!(
        url_host("https://example.com"),
        Some("example.com".to_string())
    );
    assert_eq!(url_host("/relative/path"), None);
    assert_eq!(url_host("#anchor"), None);
    assert!(url_span("no links here").is_none());
}

#[test]
fn linkify_spans_copies_urls() {
    let pal = crate::theme::load("vs").expect("builtin theme").palette;
    let spans = vec![("go https://example.com/x now".to_string(), Style::default())];
    let (_out, buttons) =
        linkify_spans(&spans, std::path::Path::new("/nonexistent-root-xyz"), &pal);
    assert_eq!(buttons.len(), 1);
    assert!(matches!(&buttons[0].2, AgentTarget::CopyText(u) if u == "https://example.com/x"));
}

#[test]
fn ext_color_distinguishes_kinds() {
    let pal = crate::theme::load("vs").expect("builtin theme").palette;
    assert_ne!(ext_color(std::path::Path::new("a.rs"), &pal), pal.accent);
    assert_ne!(ext_color(std::path::Path::new("a.md"), &pal), pal.accent);
    assert_eq!(ext_color(std::path::Path::new("a.zzz"), &pal), pal.accent);
}

#[test]
fn percent_bar_spans_scale_by_value() {
    let pal = crate::theme::load("vs").expect("builtin theme").palette;
    let spans = percent_bar_spans(" 62% ", Style::default(), &pal);
    assert_eq!(spans.len(), 2);
    assert_eq!(spans[1].0.matches('█').count(), 5);
    assert_eq!(spans[1].0.matches('░').count(), 3);
    let none = percent_bar_spans(" plain ", Style::default(), &pal);
    assert_eq!(none.len(), 1);
}

#[test]
fn indent_guide_spans_overlay_leading_whitespace() {
    let pal = crate::theme::load("vs").expect("builtin theme").palette;
    let spans = vec![("    code".to_string(), Style::default())];
    let out = indent_guide_spans(&spans, &pal);
    let joined: String = out.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(joined, "┆ ┆ code");
    let flat = indent_guide_spans(&[("code".to_string(), Style::default())], &pal);
    assert_eq!(flat, vec![("code".to_string(), Style::default())]);
}

#[test]
fn markdown_long_fence_folds_but_copy_keeps_all() {
    let pal = crate::theme::load("vs").expect("builtin theme").palette;
    let mut text = String::from("```rust\n");
    for i in 0..20 {
        text.push_str(&format!("    let v{i} = {i};\n"));
    }
    text.push_str("```");
    let mut rows = Vec::new();
    markdown(
        &text,
        40,
        &pal,
        Color::Black,
        &std::env::temp_dir(),
        &mut rows,
    );
    let texts: Vec<String> = rows
        .iter()
        .map(|r| r.spans.iter().map(|(t, _)| t.as_str()).collect())
        .collect();
    assert!(
        texts.iter().any(|t| t.contains("┆ ⋯ 8 more lines")),
        "{texts:?}"
    );
    assert!(texts.iter().any(|t| t.contains("└ 20 lines")), "{texts:?}");
    assert!(
        texts.iter().any(|t| t.contains('┆')),
        "indent guides: {texts:?}"
    );
    assert!(
        rows.iter()
            .any(|r| r.buttons.iter().any(|(_, _, t)| matches!(
                t,
                AgentTarget::CopyFence(c) if c.lines().count() == 20
            )))
    );
}

#[test]
fn markdown_heading_shows_checklist_chip() {
    let pal = crate::theme::load("vs").expect("builtin theme").palette;
    let mut rows = Vec::new();
    markdown(
        "## Tasks\n- [x] done one\n- [ ] open one\n- [ ] open two",
        40,
        &pal,
        Color::Black,
        &std::env::temp_dir(),
        &mut rows,
    );
    let texts: Vec<String> = rows
        .iter()
        .map(|r| r.spans.iter().map(|(t, _)| t.as_str()).collect())
        .collect();
    assert!(texts.iter().any(|t| t.contains("☑1/3")), "{texts:?}");
}
