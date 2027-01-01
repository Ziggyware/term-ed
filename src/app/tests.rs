#[cfg(test)]
mod ue_tests {
    use super::*;

    fn app_with(text: &str) -> App {
        let root = std::env::temp_dir().join("termed-ue-tests");
        let _ = std::fs::create_dir_all(&root);
        let mut app = App::new(root, Vec::new(), "Visual Studio Dark", false);
        app.editors
            .push(Editor::new(Document::from_text(text, None)));
        app.active = app.editors.len() - 1;
        app
    }

    fn text(app: &App) -> String {
        app.editor().unwrap().doc.rope.to_string()
    }

    #[test]
    fn zen_toggles_and_restores_panels() {
        let mut app = app_with("x");
        app.show_sidebar = true;
        app.run(Command::ToggleZenMode);
        assert!(!app.show_sidebar);
        app.run(Command::ToggleZenMode);
        assert!(app.show_sidebar);
    }

    #[test]
    fn close_saved_keeps_dirty_and_pinned() {
        let mut app = app_with("clean");
        app.run(Command::TogglePinTab);
        app.editors
            .push(Editor::new(Document::from_text("dirty", None)));
        app.editors[1].doc.mark_modified();
        app.active = 1;
        app.run(Command::CloseSavedEditors);
        // Pinned clean tab and dirty tab both survive.
        assert_eq!(app.editors.len(), 2);
    }

    #[test]
    fn ue2_number_transpose_and_case() {
        let mut app = app_with("count = 009\nab");
        app.editors[0].sel = Selection::caret(9);
        app.run(Command::IncrementNumber);
        assert!(app.editor().unwrap().doc.rope.to_string().contains("010"));
        app.run(Command::DecrementNumber);
        assert!(app.editor().unwrap().doc.rope.to_string().contains("009"));
        app.editors[0].sel = Selection::caret(13);
        app.run(Command::TransposeCharacters);
        assert!(app.editor().unwrap().doc.rope.to_string().ends_with("ba"));
        app.editors[0].sel = Selection::new(0, 5);
        app.run(Command::TitleCaseSelection);
        assert!(
            app.editor()
                .unwrap()
                .doc
                .rope
                .to_string()
                .starts_with("Count")
        );
    }

    #[test]
    fn ue2_shrink_and_clear_bookmarks() {
        let mut app = app_with("one two\nthree");
        app.editors[0].sel = Selection::caret(1);
        app.run(Command::ExpandSelection);
        assert_eq!(app.editor().unwrap().selected_text(), "one");
        app.run(Command::ShrinkSelection);
        assert!(app.editor().unwrap().sel.is_empty());
        app.bookmarks.push((PathBuf::from("x.rs"), 0));
        app.run(Command::ClearAllBookmarks);
        assert!(app.bookmarks.is_empty());
    }

    #[test]
    fn ue3_delete_to_edges_and_transpose_lines() {
        let mut app = app_with("hello world\nsecond\nthird");
        app.editors[0].sel = Selection::caret(5);
        app.run(Command::DeleteToLineEnd);
        assert_eq!(text(&app), "hello\nsecond\nthird");
        app.editors[0].sel = Selection::caret(3);
        app.run(Command::DeleteToLineStart);
        assert_eq!(text(&app), "lo\nsecond\nthird");
        app.editors[0].sel = Selection::caret(1);
        app.run(Command::TransposeLines);
        assert_eq!(text(&app), "second\nlo\nthird");
    }

    #[test]
    fn ue3_paragraph_navigation() {
        let mut app = app_with("one\ntwo\n\nthree\n\nfour");
        app.editors[0].sel = Selection::caret(0);
        app.run(Command::NextParagraph);
        assert_eq!(app.editor().unwrap().cursor().0, 3);
        app.run(Command::NextParagraph);
        assert_eq!(app.editor().unwrap().cursor().0, 5);
        app.run(Command::PrevParagraph);
        assert_eq!(app.editor().unwrap().cursor().0, 3);
    }

    #[test]
    fn ue3_json_and_base64_and_quotes() {
        let mut app = app_with("{\"a\":1}");
        app.run(Command::FormatJsonSelection);
        assert!(text(&app).contains("\"a\": 1"));
        app.editors[0].sel = Selection::new(0, text(&app).chars().count());
        app.run(Command::MinifyJsonSelection);
        assert_eq!(text(&app), "{\"a\":1}");
        let mut app = app_with("hello");
        app.editors[0].sel = Selection::new(0, 5);
        assert_eq!(text(&app), "aGVsbG8=");
        app.editors[0].sel = Selection::new(0, 8);
        assert_eq!(text(&app), "hello");
        app.editors[0].sel = Selection::new(0, 5);
        assert_eq!(text(&app), "\"hello\"");
        app.editors[0].sel = Selection::new(0, 7);
        assert_eq!(text(&app), "hello");
    }

    #[test]
    fn ue3_move_tab_and_close_all_keeps_pinned() {
        let mut app = app_with("one");
        app.editors
            .push(Editor::new(Document::from_text("two", None)));
        app.active = 0;
        app.run(Command::MoveTabRight);
        assert_eq!(app.active, 1);
        assert_eq!(text(&app), "one");
        app.run(Command::TogglePinTab);
        app.run(Command::CloseAllEditors);
        // The unpinned clean tab closes; the pinned one survives.
        assert_eq!(app.editors.len(), 1);
        assert_eq!(text(&app), "one");
    }

    #[test]
    fn ue3_send_selection_to_agent_input() {
        let mut app = app_with("let x = 1;\nlet y = 2;");
        app.editors[0].sel = Selection::new(0, 10);
        app.run(Command::SendSelectionToAgent);
        assert!(app.agent.input.contains("let x = 1;"));
        assert!(app.show_agent);
    }

    #[test]
    fn ue4_url_wrap_and_insert() {
        let mut app = app_with("a b&c");
        app.editors[0].sel = Selection::new(0, 5);
        assert_eq!(text(&app), "a%20b%26c");
        app.editors[0].sel = Selection::new(0, 9);
        assert_eq!(text(&app), "a b&c");
        // Invalid percent escape leaves the buffer untouched.
        app.editors[0].sel = Selection::new(0, 5);
        assert_eq!(text(&app), "(a b&c)");
        app.editors[0].sel = Selection::new(0, 7);
        assert_eq!(text(&app), "a b&c");
        app.editors[0].sel = Selection::new(0, 5);
        assert_eq!(text(&app), "[a b&c]");
        assert_eq!(url_decode("%zz"), None);
        assert_eq!(url_decode("a+b").as_deref(), Some("a b"));
    }

    #[test]
    fn ue4_select_paragraph_and_inside_brackets() {
        let mut app = app_with("one\ntwo\n\nfn f(x) { g(y) }");
        app.editors[0].sel = Selection::caret(1);
        app.run(Command::SelectParagraph);
        assert_eq!(app.editor().unwrap().selected_text(), "one\ntwo");
        let pos = text(&app).find('y').unwrap();
        app.editors[0].sel = Selection::caret(pos);
        app.run(Command::SelectInsideBrackets);
        assert_eq!(app.editor().unwrap().selected_text(), "y");
        let pos = text(&app).find('x').unwrap();
        app.editors[0].sel = Selection::caret(pos);
        app.run(Command::SelectInsideBrackets);
        assert_eq!(app.editor().unwrap().selected_text(), "x");
    }

    #[test]
    fn ue4_timestamp_uuid_and_clear_recents() {
        assert_eq!(format_unix_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_unix_utc(1_767_225_600), "2026-01-01T00:00:00Z");
        let uuid = new_uuid_v4();
        assert_eq!(uuid.len(), 36);
        assert_eq!(uuid.as_bytes()[14], b'4');
        assert!(matches!(uuid.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
        let mut app = app_with("x");
        app.editors[0].sel = Selection::caret(1);
        app.run(Command::InsertUuid);
        assert_eq!(text(&app).chars().count(), 37);
        app.recent_files = vec!["a.rs".into(), "b.rs".into()];
        app.run(Command::ClearRecentFiles);
        assert!(app.recent_files.is_empty());
    }

    #[test]
    fn ue4_git_remote_parses_config() {
        let root = std::env::temp_dir().join("termed-ue4-git-remote");
        let git = root.join(".git");
        let _ = std::fs::create_dir_all(&git);
        std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(
            git.join("config"),
            "[remote \"upstream\"]\n\turl = https://example.com/up.git\n[remote \"origin\"]\n\turl = https://example.com/origin.git\n",
        )
        .unwrap();
        assert_eq!(
            git_remote_url(&root).as_deref(),
            Some("https://example.com/origin.git")
        );
        assert_eq!(git_branch(&root).as_deref(), Some("main"));
    }

    #[test]
    fn ue4_goto_change_wraps() {
        let mut app = app_with("a\nb\nc");
        app.editors[0].doc.saved_text = "a\nB\nc".to_owned();
        app.editors[0].sel = Selection::caret(0);
        app.run(Command::NextChange);
        assert_eq!(app.editor().unwrap().cursor().0, 1);
        app.run(Command::PrevChange);
        assert_eq!(app.editor().unwrap().cursor().0, 1);
    }

    #[test]
    fn ue5_wrap_variants_and_reverse() {
        let mut app = app_with("hello");
        app.editors[0].sel = Selection::new(0, 5);
        assert_eq!(text(&app), "`hello`");
        app.editors[0].sel = Selection::new(0, 7);
        assert_eq!(text(&app), "hello");
        app.editors[0].sel = Selection::new(0, 5);
        assert_eq!(text(&app), "{hello}");
        app.editors[0].sel = Selection::new(0, 7);
        assert_eq!(text(&app), "'{hello}'");
        app.editors[0].sel = Selection::new(0, 9);
        assert_eq!(text(&app), "}'olleh{'");
    }

    #[test]
    fn ue5_natural_sort_align_and_hex() {
        assert_eq!(natural_cmp("file2", "file10"), std::cmp::Ordering::Less);
        assert_eq!(natural_cmp("a01b", "a1c"), std::cmp::Ordering::Less);
        let aligned = align_on_equals(vec![
            "x = 1".to_owned(),
            "longer_name = 2".to_owned(),
            "if a == b".to_owned(),
        ]);
        assert_eq!(aligned[0], "x           = 1");
        assert_eq!(aligned[1], "longer_name = 2");
        assert_eq!(aligned[2], "if a == b");
        let mut app = app_with("hi");
        app.editors[0].sel = Selection::new(0, 2);
        assert_eq!(text(&app), "6869");
        app.editors[0].sel = Selection::new(0, 4);
        assert_eq!(text(&app), "hi");
        assert_eq!(hex_decode("zz"), None);
        assert_eq!(hex_decode("686"), None);
        assert_eq!(hex_decode("68 69").as_deref(), Some("hi"));
    }

    #[test]
    fn ue5_copy_cut_line_select_word_shuffle() {
        let mut app = app_with("one\ntwo\nthree");
        app.editors[0].sel = Selection::caret(5);
        app.run(Command::CopyCurrentLine);
        assert_eq!(app.clipboard.get(), "two\n");
        assert!(app.clipboard.whole_line);
        app.run(Command::CutCurrentLine);
        assert_eq!(text(&app), "one\nthree");
        app.editors[0].sel = Selection::caret(1);
        app.run(Command::SelectWord);
        assert_eq!(app.editor().unwrap().selected_text(), "one");
        let mut lines: Vec<String> = (0..20).map(|i| i.to_string()).collect();
        let shuffled = shuffle_lines(lines.clone());
        lines.sort();
        let mut sorted = shuffled;
        sorted.sort();
        assert_eq!(lines, sorted);
    }

    #[test]
    fn ue6_align_colon_comma_and_line_ops() {
        let aligned = align_on_colon(vec![
            "a: 1".to_owned(),
            "longer: 2".to_owned(),
            "std::io::Read".to_owned(),
            "url: https://example.com".to_owned(),
        ]);
        assert_eq!(aligned[0], "a     : 1");
        assert_eq!(aligned[1], "longer: 2");
        assert_eq!(aligned[2], "std::io::Read");
        assert_eq!(aligned[3], "url   : https://example.com");
        let aligned = align_on_comma(vec!["a, 1".to_owned(), "longer, 2".to_owned()]);
        assert_eq!(aligned[0], "a     , 1");
        assert_eq!(aligned[1], "longer, 2");
        assert_eq!(
            sort_lines_unique(vec![
                "b".to_owned(),
                "A".to_owned(),
                "b ".to_owned(),
                "".to_owned(),
                "".to_owned(),
            ]),
            vec!["".to_owned(), "".to_owned(), "A".to_owned(), "b".to_owned()]
        );
        assert_eq!(
            collapse_whitespace_lines(vec!["  a   b\tc  ".to_owned(), "   ".to_owned(),]),
            vec!["  a b c".to_owned(), String::new()]
        );
        let mut app = app_with("a\nccc\nbb");
        assert_eq!(text(&app), "ccc\nbb\na");
    }

    #[test]
    fn ue6_rot13_sentence_constant_and_binary() {
        assert_eq!(rot13("Hello, World!"), "Uryyb, Jbeyq!");
        assert_eq!(rot13(&rot13("Hello")), "Hello");
        assert_eq!(
            sentence_case("HELLO WORLD. HOW ARE YOU? PI IS 3.14 OK"),
            "Hello world. How are you? Pi is 3.14 ok"
        );
        assert_eq!(constant_case("helloWorld-x y"), "HELLO_WORLD_X_Y");
        assert_eq!(binary_decode("01101000 01101001").as_deref(), Some("hi"));
        assert_eq!(binary_decode("0110100001101001").as_deref(), Some("hi"));
        assert_eq!(binary_decode("0110100"), None);
        assert_eq!(binary_decode("01101002"), None);
        let mut app = app_with("hi");
        app.editors[0].sel = Selection::new(0, 2);
        assert_eq!(text(&app), "01101000 01101001");
        app.editors[0].sel = Selection::new(0, text(&app).chars().count());
        assert_eq!(text(&app), "hi");
        // Invalid binary leaves the buffer untouched.
        let mut app = app_with("102");
        app.editors[0].sel = Selection::new(0, 3);
        assert_eq!(text(&app), "102");
        let mut app = app_with("hello");
        app.editors[0].sel = Selection::caret(1);
        assert_eq!(text(&app), "uryyb");
    }

    #[test]
    fn ue6_copy_reference_dir_stem_count_and_quotes() {
        let mut app = app_with("one two\nthree");
        let path = std::env::temp_dir()
            .join("termed-ue-tests")
            .join("src")
            .join("main.rs");
        app.editors[0].doc.path = Some(path.clone());
        app.editors[0].sel = Selection::caret(5);
        assert_eq!(app.clipboard.get(), "src/main.rs:1:6");
        assert_eq!(
            app.clipboard.get(),
            path.parent().unwrap().to_string_lossy()
        );
        assert_eq!(app.clipboard.get(), "main");
        app.editors[0].sel = Selection::new(0, 13);
        assert_eq!(
            app.toasts.last().unwrap().text,
            "Selection: 2 line(s) \u{b7} 3 word(s) \u{b7} 13 char(s)"
        );
        app.editors[0].sel = Selection::caret(0);
        assert!(app.toasts.last().unwrap().text.starts_with("Document:"));
        let mut app = app_with("let s = \"hi there\";");
        let pos = text(&app).find("there").unwrap();
        app.editors[0].sel = Selection::caret(pos);
        app.run(Command::SelectInsideQuotes);
        assert_eq!(app.editor().unwrap().selected_text(), "hi there");
        assert_eq!(inside_quotes("a 'b' c", 0), None);
        let mut app = app_with("x");
        app.editors[0].sel = Selection::caret(1);
        let inserted = &text(&app)[1..];
        assert_eq!(inserted.len(), 8);
        assert_eq!(&inserted[2..3], ":");
        assert_eq!(&inserted[5..6], ":");
    }

    #[test]
    fn ue6_intellisense_and_ghost_toggles_flip() {
        let mut app = app_with("x");
        let before = (
            app.preferences.intellisense.completion_auto_trigger,
            app.preferences.intellisense.diagnostics,
            app.preferences.intellisense.completion_snippets,
            app.preferences.ludicrous.ghost_completions,
        );
        app.run(Command::ToggleCompletionAutoTrigger);
        app.run(Command::ToggleDiagnostics);
        app.run(Command::ToggleCompletionSnippets);
        app.run(Command::ToggleGhostCompletions);
        assert_eq!(
            app.preferences.intellisense.completion_auto_trigger,
            !before.0
        );
        assert_eq!(app.preferences.intellisense.diagnostics, !before.1);
        assert_eq!(app.preferences.intellisense.completion_snippets, !before.2);
        assert_eq!(app.preferences.ludicrous.ghost_completions, !before.3);
    }

    #[test]
    fn ue7_align_pipe_slug_html_and_cases() {
        let aligned = align_on_pipe(vec![
            "a | 1".to_owned(),
            "longer | 2".to_owned(),
            "| cell | x |".to_owned(),
            "a || b".to_owned(),
        ]);
        assert_eq!(aligned[0], "a      | 1");
        assert_eq!(aligned[1], "longer | 2");
        assert_eq!(aligned[2], "| cell | x |");
        assert_eq!(aligned[3], "a || b");
        assert_eq!(slugify("Hello, World! 2026"), "hello-world-2026");
        assert_eq!(slugify("--Already--Slugged--"), "already-slugged");
        assert_eq!(
            html_escape("<a href=\"x\">&'</a>"),
            "&lt;a href=&quot;x&quot;&gt;&amp;&#39;&lt;/a&gt;"
        );
        assert_eq!(
            html_unescape("&lt;b&gt; &amp; &#65;&#x42; &copy;").as_deref(),
            Some("<b> & AB \u{a9}")
        );
        assert_eq!(html_unescape("&bogus;"), None);
        assert_eq!(html_unescape("a & b"), None);
        assert_eq!(html_unescape("&#0;"), None);
        assert_eq!(train_case("helloWorld-x y"), "Hello-World-X-Y");
        assert_eq!(dot_case("helloWorld-x"), "hello.world.x");
        assert_eq!(path_case("HTTPServer config"), "http/server/config");
        assert_eq!(alternating_case("hello world"), "hElLo WoRlD");
        // Invalid entities leave the buffer untouched.
        let mut app = app_with("&bogus;");
        app.editors[0].sel = Selection::new(0, 7);
        assert_eq!(text(&app), "&bogus;");
        let mut app = app_with("Hello World");
        app.editors[0].sel = Selection::new(0, 11);
        assert_eq!(text(&app), "hello-world");
    }

    #[test]
    fn ue7_line_ops_sort_trim_split_number_quote_toggle() {
        let mut app = app_with("banana\nApple\napple\nBanana");
        assert_eq!(text(&app), "Apple\nBanana\napple\nbanana");
        let mut app = app_with("  a  \n\tb\t");
        assert_eq!(text(&app), "a\nb");
        assert_eq!(
            split_lines_on_comma(vec!["a, b ,c".to_owned(), "plain".to_owned()]),
            vec![
                "a".to_owned(),
                "b".to_owned(),
                "c".to_owned(),
                "plain".to_owned()
            ]
        );
        assert_eq!(
            number_lines(vec!["x".to_owned(), String::new(), "y".to_owned()]),
            vec!["1. x".to_owned(), "2. ".to_owned(), "3. y".to_owned()]
        );
        let quoted = quote_lines_markdown(vec!["a".to_owned(), String::new(), "b".to_owned()]);
        assert_eq!(
            quoted,
            vec!["> a".to_owned(), ">".to_owned(), "> b".to_owned()]
        );
        assert_eq!(
            quote_lines_markdown(quoted),
            vec!["a".to_owned(), String::new(), "b".to_owned()]
        );
        assert_eq!(toggle_boolean("true"), "false");
        assert_eq!(toggle_boolean("False"), "True");
        assert_eq!(toggle_boolean("ON"), "OFF");
        assert_eq!(toggle_boolean("maybe"), "maybe");
        let mut app = app_with("let ok = true;");
        app.editors[0].sel = Selection::caret(10);
        app.run(Command::ToggleBoolean);
        assert_eq!(text(&app), "let ok = false;");
    }

    #[test]
    fn ue7_copy_markdown_quoted_insert_and_toggles() {
        let mut app = app_with("let s = \"hi\";\nsecond");
        let path = std::env::temp_dir()
            .join("termed-ue-tests")
            .join("src")
            .join("main.rs");
        app.editors[0].doc.path = Some(path);
        app.editors[0].sel = Selection::new(0, 13);
        assert_eq!(app.clipboard.get(), "```rust\nlet s = \"hi\";\n```\n");
        assert_eq!(app.clipboard.get(), "\"let s = \\\"hi\\\";\"");
        app.editors[0].sel = Selection::caret(0);
        assert!(text(&app).starts_with("main.rslet s"));
        app.editors[0].sel = Selection::caret(0);
        assert!(text(&app).starts_with("src/main.rsmain.rslet s"));
        let before = (
            app.preferences.intellisense.enabled,
            app.preferences.intellisense.cargo_completion,
        );
        app.run(Command::ToggleIntellisense);
        app.run(Command::ToggleCargoCompletion);
        assert_eq!(app.preferences.intellisense.enabled, !before.0);
        assert_eq!(app.preferences.intellisense.cargo_completion, !before.1);
    }

    #[test]
    fn ue_round_8_transforms() {
        // UE-141/154/155/156/159 line transforms.
        let mut app = app_with("color: red; x\nbackground: blue; y");
        assert_eq!(text(&app), "color: red      ; x\nbackground: blue ; y");
        let mut app = app_with("one\n\ntwo");
        assert_eq!(text(&app), "- one\n\n- two");
        assert_eq!(text(&app), "one\n\ntwo");
        let mut app = app_with("Ada Lovelace\nAlan Turing\nGrace Hopper");
        assert_eq!(text(&app), "Grace Hopper\nAda Lovelace\nAlan Turing");
        let mut app = app_with("a; b;; c");
        assert_eq!(text(&app), "a\nb\nc");
        let mut app = app_with("1. one\n2) two\n  3. three\nplain");
        assert_eq!(text(&app), "one\ntwo\n  three\nplain");

        // UE-146..149/153/157/158 selection transforms.
        let mut app = app_with("<p>Hello <b>wide</b> world</p><!-- note -->");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "Hello wide world");
        let mut app = app_with("pear apple Pear banana apple");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "apple apple banana pear Pear");
        assert_eq!(text(&app), "Pear pear banana apple apple");
        assert_eq!(text(&app), "Pear pear banana apple");
        let mut app = app_with("div");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "<div>");
        assert_eq!(text(&app), "div");
        let mut app = app_with("caf\u{e9} \u{1f600}");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), r"caf\u00e9 \ud83d\ude00");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "caf\u{e9} \u{1f600}");

        // UE-142/143 copy-as, UE-144/145/160 insert, UE-150..152 toggles.
        let root = std::env::temp_dir().join("termed-ue-tests");
        let mut app = app_with("say \"hi\"\n<bye>");
        app.editors[0].doc.path = Some(root.join("src").join("main.rs"));
        app.run(Command::SelectAll);
        assert_eq!(app.clipboard.get(), r#""say \"hi\"\n<bye>""#);
        assert_eq!(
            app.clipboard.get(),
            "<blockquote>\nsay &quot;hi&quot;<br>\n&lt;bye&gt;\n</blockquote>\n"
        );
        app.editors[0].sel = Selection::caret(0);
        assert!(text(&app).starts_with("mainsay"));
        app.editors[0].sel = Selection::caret(0);
        assert!(text(&app).contains("main.rsmainsay"));
        app.editors[0].sel = Selection::caret(0);
        assert!(text(&app).starts_with("src/main.rs:1:1"));
        let before = (
            app.preferences.intellisense.rust_proc_macro,
            app.preferences.intellisense.rust_autoimport,
            app.preferences.intellisense.rust_postfix,
        );
        app.run(Command::ToggleRustProcMacro);
        app.run(Command::ToggleRustAutoImport);
        app.run(Command::ToggleRustPostfix);
        assert_eq!(app.preferences.intellisense.rust_proc_macro, !before.0);
        assert_eq!(app.preferences.intellisense.rust_autoimport, !before.1);
        assert_eq!(app.preferences.intellisense.rust_postfix, !before.2);
    }

    #[test]
    fn ue_round_9_transforms() {
        // UE-161/168/173/175/176/177/178 line transforms.
        let mut app = app_with("three word line\none\ntwo words");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "one\ntwo words\nthree word line");
        let mut app = app_with("- milk\n- eggs");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "- [ ] milk\n- [ ] eggs");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "milk\neggs");
        let mut app = app_with("wrapped line one\ncontinues here\n\nnext para");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "wrapped line one continues here\n\nnext para");
        let mut app = app_with("item 10\nitem 2\nnone");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "item 2\nitem 10\nnone");
        let mut app = app_with("hello\n- world");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "Hello\n- World");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "Hello;\n- World;");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "Hello\n- World");
        let mut app = app_with("a\nlonger line");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "     a\nlonger line");

        // UE-167/179/180 multi-char wraps toggle.
        let mut app = app_with("note");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "/* note */");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "note");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "**note**");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "~~**note**~~");

        // UE-162/163/172 copy-as, UE-169/170 extract, UE-164/165/166.
        let mut app = app_with("it's");
        app.run(Command::SelectAll);
        assert_eq!(app.clipboard.get(), "'it''s'");
        assert_eq!(app.clipboard.get(), r"'it'\''s'");
        let mut app = app_with("a,b\nplain");
        app.run(Command::SelectAll);
        assert_eq!(app.clipboard.get(), "\"a,b\",plain");
        let mut app = app_with("see https://example.com/x, or www.test.org and a@b.co!");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "https://example.com/x\nwww.test.org");
        let mut app = app_with("mail a@b.co or mailto:c@d.org, not x@y");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "a@b.co\nc@d.org");
        let root = std::env::temp_dir().join("termed-ue-tests");
        let mut app = app_with("x");
        app.editors[0].doc.path = Some(root.join("src").join("main.rs"));
        assert!(text(&app).contains("srcx") || text(&app).contains("src\\x"));
        let before = app.preferences.intellisense.rust_all_features;
        app.run(Command::ToggleRustAllFeatures);
        assert_eq!(app.preferences.intellisense.rust_all_features, !before);
        app.preferences.intellisense.rust_check = "clippy".into();
        app.run(Command::CycleRustCheck);
        assert_eq!(app.preferences.intellisense.rust_check, "check");
        app.run(Command::CycleRustCheck);
        assert_eq!(app.preferences.intellisense.rust_check, "none");
    }

    #[test]
    fn ue_round_10_transforms() {
        // UE-185/186/192/193/197 line transforms.
        let mut app = app_with("3. a\n7. b\n  9) sub\nplain");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "1. a\n2. b\n  1) sub\nplain");
        let mut app = app_with("    deep\ntop\n  mid");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "top\n  mid\n    deep");
        let mut app = app_with("a\nb,");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "a,\nb,");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "a\nb");
        let mut app = app_with("title\n###### deep");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "# title\ndeep");
        let mut app = app_with("b.rs\na.md\nREADME\nc.RS");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "README\na.md\nb.rs\nc.RS");
        let mut app = app_with("AbC\nDeF");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "abc\ndef");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "ABC\nDEF");

        // UE-184/189/190 wraps toggle.
        let mut app = app_with("note");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "<!-- note -->");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "note");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "*note*");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "<u>*note*</u>");

        // UE-181/182 copy-as, UE-187/188/194 extract, UE-195/196.
        let mut app = app_with("it's \"x\"");
        app.run(Command::SelectAll);
        assert_eq!(app.clipboard.get(), r#""it's \"x\"""#);
        assert_eq!(app.clipboard.get(), "'it''s \"x\"'");
        let mut app =
            app_with("bg #fff fg #12ab34 bad #12345 ip 10.0.0.1 no 999.1.1.1 n -3.5 and 42");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "#fff\n#12ab34");
        let mut app = app_with("a 10.0.0.1 b 999.1.1.1 c 192.168.1.254.");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "10.0.0.1\n192.168.1.254");
        let mut app = app_with("x -3.5 y 42 z 1.2.3");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "-3.5\n42\n1.2\n3");
        let mut app = app_with("a.b (c)");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), r"a\.b \(c\)");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "a.b (c)");

        // UE-183/191 extension, UE-198 timestamp shape.
        let root = std::env::temp_dir().join("termed-ue-tests");
        let mut app = app_with("x");
        app.editors[0].doc.path = Some(root.join("main.rs"));
        assert_eq!(app.clipboard.get(), ".rs");
        assert!(text(&app).contains(".rs"));
        let mut app = app_with("x");
        assert!(
            text(&app)
                .trim_end_matches('x')
                .chars()
                .all(|c| c.is_ascii_digit())
        );
        assert!(text(&app).len() > 10);
    }

    #[test]
    fn ue_round_11_invented_ai_menus() {
        // UE-202/203/212: context-shaped entries from live editor state.
        let mut app = app_with("fn parse_header() { value.unwrap() }");
        app.editor_mut().unwrap().sel = Selection::caret(4);
        let entries = app.invented_ai_entries(crate::core::ai_menu::MenuOrigin::Editor);
        assert!(!entries.is_empty());
        assert!(entries.iter().all(|e| e.title.starts_with("✦ AI: ")));
        assert!(
            entries.iter().any(|e| e.title.contains("`parse_header`")),
            "{entries:?}"
        );

        // UE-218: dedicated AI menu palette.
        app.run(Command::OpenAiMenu);
        let palette = app.palette.as_ref().expect("ai menu open");
        assert_eq!(palette.mode, PaletteMode::AiMenu);
        assert_eq!(palette.items.len(), palette.ai_entries.len());
        app.palette = None;

        // UE-204: command palette leads with invented entries.
        app.open_palette(PaletteMode::Commands);
        let palette = app.palette.as_ref().expect("palette open");
        assert!(palette.items[0].starts_with("✦ AI: "));
        assert_eq!(palette.ai_rows[0], Some(0));
        app.palette = None;

        // UE-205: editor context menu carries an invented section.
        app.open_context_menu();
        let palette = app.palette.as_ref().expect("context menu open");
        assert!(palette.items.iter().any(|item| item.starts_with("✦ AI: ")));
        app.palette = None;

        // UE-207: disabling invented menus empties every surface.
        app.preferences.editor.ai_menus = false;
        assert!(
            app.invented_ai_entries(crate::core::ai_menu::MenuOrigin::Editor)
                .is_empty()
        );
        app.preferences.editor.ai_menus = true;

        // UE-219: secret-bearing files get no invented entries.
        let root = std::env::temp_dir().join("termed-ue-tests");
        assert!(
            app.ai_entries_for_file(
                &root.join(".env"),
                crate::core::ai_menu::MenuOrigin::Explorer,
            )
            .is_empty()
        );
        assert!(
            !app.ai_entries_for_file(
                &root.join("main.rs"),
                crate::core::ai_menu::MenuOrigin::Explorer,
            )
            .is_empty()
        );
    }

    #[test]
    fn ue_round_12_menus_explorer_folding() {
        use crate::core::ai_menu::MenuOrigin;
        let mut app = app_with("fn outer() {\n    let x = 1;\n    let y = 2;\n}\n");
        // UE-221..224: every new origin invents entries.
        for origin in [
            MenuOrigin::Terminal,
            MenuOrigin::Problems,
            MenuOrigin::Git,
            MenuOrigin::Agent,
        ] {
            let entries = app.invented_ai_entries(origin);
            assert!(!entries.is_empty(), "{origin:?}");
            assert!(entries.iter().all(|e| e.title.starts_with("✦ AI: ")));
        }
        // UE-221 palette opens; UE-226 pick history records + clears.
        app.run(Command::OpenAiTerminalMenu);
        assert_eq!(app.palette.as_ref().unwrap().mode, PaletteMode::AiMenu);
        app.palette = None;
        let entry = app.invented_ai_entries(MenuOrigin::Editor)[0].clone();
        app.ai_pick_history.record(&entry.title);
        assert!(app.ai_pick_history.boost(&entry.title) > 0);
        app.run(Command::ClearAiPickHistory);
        assert!(app.ai_pick_history.is_empty());

        // UE-238: fold all hides inner lines; unfold restores.
        let root = std::env::temp_dir().join("termed-ue-tests");
        app.editors[app.active].doc.path = Some(root.join("fold.rs"));
        app.run(Command::FoldAll);
        assert!(app.folded_hidden_lines().contains(&1));
        app.run(Command::UnfoldAll);
        assert!(app.folded_hidden_lines().is_empty());

        // UE-239: sticky scroll toggle flips the persisted preference.
        let before = app.preferences.editor.sticky_scroll;
        app.run(Command::ToggleStickyScroll);
        assert_ne!(app.preferences.editor.sticky_scroll, before);
        app.run(Command::ToggleStickyScroll);

        // UE-234..237: explorer create/rename/delete through App paths.
        let dir = std::env::temp_dir().join(format!("termed-ue12-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = App::new(dir.clone(), Vec::new(), "Visual Studio Dark", false);
        app.explorer_create(&dir, "made.txt", false);
        assert!(dir.join("made.txt").exists());
        app.explorer_create(&dir, "sub", true);
        assert!(dir.join("sub").is_dir());
        app.explorer_rename(&dir.join("made.txt"), "renamed.txt");
        assert!(dir.join("renamed.txt").exists());
        app.explorer_delete_confirmed(&dir.join("renamed.txt"));
        assert!(!dir.join("renamed.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ue_round_13_transforms() {
        // UE-241/242/251/252 copy-as string literals.
        let mut app = app_with("say \"hi\"\\path\nnext");
        app.run(Command::SelectAll);
        assert_eq!(app.clipboard.get(), "\"say \\\"hi\\\"\\\\path\\nnext\"");
        assert_eq!(app.clipboard.get(), "\"say \\\"hi\\\"\\\\path\\nnext\"");
        assert_eq!(python_string("a\u{1}b"), "\"a\\x01b\"");
        assert_eq!(c_string("\u{0}"), "\"\\000\"");
        let mut app = app_with("a \"## b");
        app.run(Command::SelectAll);
        assert_eq!(app.clipboard.get(), r####"r###"a "## b"###"####);
        let mut app = app_with("a\nb");
        app.run(Command::SelectAll);
        assert_eq!(app.clipboard.get(), "`a\nb`");
        // Backtick present: interpreted-string fallback (partial).
        assert_eq!(go_raw_string("a`b"), "\"a`b\"");
        assert_eq!(go_raw_string("a\rb"), "\"a\\rb\"");

        // UE-243/249/253/259/260 wraps toggle.
        let mut app = app_with("note");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "[[note]]");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "note");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "{{note}}");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "=={{note}}==");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "<sup>=={{note}}==</sup>");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "<sub><sup>=={{note}}==</sup></sub>");

        // UE-244/245/250/255/256 extracts.
        let mut app =
            app_with("id 550e8400-e29b-41d4-a716-446655440000 bad 550e8400-e29b-41d4-a716");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "550e8400-e29b-41d4-a716-446655440000");
        let mut app = app_with("rel v1.2.3-alpha.1+build ip 10.0.0.1 old 01.2.3 plain 2.0.0.");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "v1.2.3-alpha.1+build\n2.0.0");
        let mut app = app_with("see src/main.rs and /etc/hosts and and/or or ./run.sh end");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "src/main.rs\n/etc/hosts\n./run.sh");
        let mut app = app_with("hi #rust and #_dev not a#b or #123");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "#rust\n#_dev");
        let mut app = app_with("hi @bob and @alice-1 mail me@example.com");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "@bob\n@alice-1");

        // UE-246/258 stable word-length sorts, UE-248/254 toggles.
        let mut app = app_with("bb 1\naa 2\nc 3");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "c 3\nbb 1\naa 2");
        let mut app = app_with("x ccc\ny a\nz bb");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "y a\nz bb\nx ccc");
        let mut app = app_with("a\nb:");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "a:\nb:");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "a\nb");
        let mut app = app_with("a\nb.");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "a.\nb.");
        app.run(Command::SelectAll);
        assert_eq!(text(&app), "a\nb");

        // UE-247/257 parent directory name.
        let root = std::env::temp_dir().join("termed-ue-tests");
        let mut app = app_with("x");
        app.editors[0].doc.path = Some(root.join("src").join("main.rs"));
        assert_eq!(app.clipboard.get(), "src");
        assert!(text(&app).contains("src"));
    }

    #[test]
    fn zoom_clamps_and_resets() {
        let mut app = app_with("x");
        for _ in 0..30 {
            app.run(Command::ZoomIn);
        }
        assert!(app.zoom <= 2.5);
        app.run(Command::ZoomReset);
        assert_eq!(app.zoom, 1.0);
    }
}

// UE-280: explorer copy/cut/paste/duplicate filesystem helpers.
fn unique_dest(dir: &Path, name: &std::ffi::OsStr) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let stem = Path::new(name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_string_lossy().into_owned());
    let ext = Path::new(name)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    for n in 1..1000 {
        let cand = if n == 1 {
            dir.join(format!("{stem} copy{ext}"))
        } else {
            dir.join(format!("{stem} copy {n}{ext}"))
        };
        if !cand.exists() {
            return cand;
        }
    }
    first
}

fn copy_recursive(src: &Path, dest: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        // Copy the target's contents, never follow into a link loop.
        let target = std::fs::read_link(src)?;
        let resolved = if target.is_absolute() {
            target
        } else {
            src.parent().unwrap_or(Path::new(".")).join(target)
        };
        return copy_recursive(&resolved, dest);
    }
    if meta.is_dir() {
        std::fs::create_dir_all(dest)?;
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &dest.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(src, dest).map(|_| ())
    }
}

fn remove_recursive(path: &Path) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

// ---------------------------------------------------------------------------
// UE round 15 (UE-281..UE-300) helpers. Shared core does the work; these
// are the thin App adapters both surfaces reach through the registry.
// ---------------------------------------------------------------------------

impl App {
    // ---- UE-281/282: live DAP session ----

    fn launch_configs(&self) -> Result<Vec<crate::core::debug::LaunchConfig>, String> {
        let root = &self.explorer.root;
        for rel in [".termed/launch.json", ".vscode/launch.json"] {
            let path = root.join(rel);
            if path.exists() {
                let text = std::fs::read_to_string(&path)
                    .map_err(|e| format!("Cannot read {rel}: {e}"))?;
                return crate::core::debug::parse_launch(&text);
            }
        }
        Err("No launch.json — create .termed/launch.json (VS Code format)".into())
    }

    fn debug_launch_live(&mut self) {
        if self.workspace_restricted() {
            self.toast(
                "Workspace is restricted — trust it before debug launch",
                ToastKind::Error,
            );
            return;
        }
        let configs = match self.launch_configs() {
            Ok(c) if !c.is_empty() => c,
            Ok(_) => {
                self.toast("launch.json has no configurations", ToastKind::Error);
                return;
            }
            Err(e) => {
                self.toast(e, ToastKind::Error);
                return;
            }
        };
        let rows = configs
            .iter()
            .enumerate()
            .map(|(i, c)| {
                (
                    format!("▶ {} (live DAP)", c.name),
                    format!("{} {}", c.program, c.args.join(" ")),
                    i.to_string(),
                )
            })
            .collect();
        self.launch_cache = configs;
        self.open_list(ListKind::LaunchLive, rows);
    }

    fn debug_start_config(&mut self, index: usize) {
        let Some(config) = self.launch_cache.get(index).cloned() else {
            return;
        };
        let Some(adapter) = crate::core::dap_session::adapter_for_program(&config.program) else {
            self.toast(
                format!(
                    "No known debug adapter for {} — running in terminal instead",
                    config.program
                ),
                ToastKind::Info,
            );
            let mut argv = vec![config.program.clone()];
            argv.extend(config.args.iter().cloned());
            self.run_argv_in_terminal(&argv);
            return;
        };
        let root = self.explorer.root.clone();
        match crate::core::dap_session::DapSession::launch(
            &adapter,
            &config,
            &self.breakpoints,
            &root,
        ) {
            Ok(session) => {
                self.dap_session = Some(session);
                self.dap_stopped = None;
                self.toast(
                    format!("Debug session starting: {} via {}", config.name, adapter[0]),
                    ToastKind::Success,
                );
            }
            Err(e) => self.toast(format!("Debug launch failed: {e}"), ToastKind::Error),
        }
    }

    /// Poll the live session from tick(); surface state changes and jump
    /// to the stopped line. Returns true when a redraw is worthwhile.
    pub fn dap_poll(&mut self) -> bool {
        let Some(session) = &mut self.dap_session else {
            return false;
        };
        let events = session.poll();
        if events.is_empty() {
            return false;
        }
        let state = session.state().clone();
        for ev in &events {
            if ev.kind == "stopped" {
                if let Some(s) = &mut self.dap_session {
                    let _ = s.request_stack();
                }
                // UE-338: auto-evaluate watch expressions on stop,
                // sequentially (DAP evaluate has one result slot).
                self.watch_eval_queue = self
                    .debug_console
                    .watches
                    .pending_evaluations()
                    .into_iter()
                    .collect();
                self.watch_eval_inflight = None;
            }
            if (ev.kind == "evaluate" || ev.kind == "error")
                && let Some(id) = self.watch_eval_inflight.take()
            {
                let value = self
                    .dap_session
                    .as_ref()
                    .and_then(|s| s.last_evaluation().map(str::to_string))
                    .unwrap_or_else(|| ev.summary.clone());
                if let Some(err) = value.strip_prefix("error: ") {
                    self.debug_console.watches.record_error(id, err.to_string());
                } else {
                    self.debug_console
                        .watches
                        .record_value(id, value, None, Some(now_ms()));
                }
            }
        }
        // UE-338: send the next queued watch evaluation, one at a time.
        if self.watch_eval_inflight.is_none()
            && let Some((id, expr)) = self.watch_eval_queue.pop_front()
        {
            match self.dap_session.as_mut().map(|s| s.evaluate(&expr)) {
                Some(Ok(())) => self.watch_eval_inflight = Some(id),
                Some(Err(e)) => {
                    self.debug_console.watches.record_error(id, e);
                }
                None => self.watch_eval_queue.clear(),
            }
        }
        match state {
            crate::core::dap_session::SessionState::Stopped { reason, .. } => {
                self.toast(format!("⏸ Debug stopped: {reason}"), ToastKind::Info);
                // Jump once stack frames arrive (next poll sees them).
                if let Some(frame) = self
                    .dap_session
                    .as_ref()
                    .and_then(|s| s.stack().first().cloned())
                    && let Some(path) = &frame.path
                {
                    let target = (path.clone(), frame.line);
                    if self.dap_stopped.as_ref() != Some(&target) {
                        self.dap_stopped = Some(target);
                        let full = if Path::new(path).is_absolute() {
                            PathBuf::from(path)
                        } else {
                            self.explorer.root.join(path)
                        };
                        self.open_file(&full);
                        if let Some(e) = self.editor_mut() {
                            e.goto_line(frame.line);
                            e.scroll_into_view();
                        }
                        self.focus = Focus::Editor;
                    }
                }
            }
            crate::core::dap_session::SessionState::Terminated => {
                self.toast("Debug session terminated", ToastKind::Info);
                self.dap_stopped = None;
            }
            crate::core::dap_session::SessionState::Failed(e) => {
                self.toast(format!("Debug session failed: {e}"), ToastKind::Error);
            }
            _ => {}
        }
        true
    }

    fn debug_control(&mut self, action: &str) {
        let Some(session) = &mut self.dap_session else {
            self.toast(
                "No live debug session — Debug: Launch Live Session",
                ToastKind::Info,
            );
            return;
        };
        let result = match action {
            "continue" => session.continue_exec(),
            "next" => session.next(),
            "step-in" => session.step_in(),
            "step-out" => session.step_out(),
            "pause" => session.pause(),
            _ => Ok(()),
        };
        match result {
            Ok(()) => self.toast(format!("Debug: {action}"), ToastKind::Info),
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn debug_call_stack(&mut self) {
        let Some(session) = &mut self.dap_session else {
            self.toast("No live debug session", ToastKind::Info);
            return;
        };
        let _ = session.request_stack();
        let frames = session.stack().to_vec();
        if frames.is_empty() {
            self.toast("Call stack requested — reopen in a moment", ToastKind::Info);
            return;
        }
        let rows = frames
            .iter()
            .map(|f| {
                (
                    format!(
                        "{}  {}:{}",
                        f.name,
                        f.path.as_deref().unwrap_or("?"),
                        f.line + 1
                    ),
                    "Enter jumps + loads variables".into(),
                    format!("{}\t{}\t{}", f.path.as_deref().unwrap_or(""), f.line, f.id),
                )
            })
            .collect();
        self.open_list(ListKind::DebugStack, rows);
    }

    fn debug_variables(&mut self) {
        let Some(session) = &mut self.dap_session else {
            self.toast("No live debug session", ToastKind::Info);
            return;
        };
        if let Some(frame) = session.stack().first().cloned() {
            let _ = session.request_variables(frame.id);
        }
        let vars = session.variables().to_vec();
        if vars.is_empty() {
            self.toast("Variables requested — reopen in a moment", ToastKind::Info);
            return;
        }
        let rows = vars
            .iter()
            .map(|v| {
                (
                    format!("{} = {}", v.name, v.value),
                    v.ty.clone(),
                    format!("{}\t{}", v.name, v.variables_reference),
                )
            })
            .collect();
        self.open_list(ListKind::DebugVars, rows);
    }

    pub(crate) fn debug_evaluate_expr(&mut self, expr: &str) {
        let Some(session) = &mut self.dap_session else {
            self.toast("No live debug session", ToastKind::Info);
            return;
        };
        match session.evaluate(expr.trim()) {
            Ok(()) => self.toast(
                format!(
                    "Evaluating `{}` — result in Debug: Session Output",
                    expr.trim()
                ),
                ToastKind::Info,
            ),
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn debug_output(&mut self) {
        let Some(session) = &self.dap_session else {
            self.toast("No live debug session", ToastKind::Info);
            return;
        };
        let mut rows = vec![(
            format!("🐞 Debug session — {:?}", session.state()),
            String::new(),
            String::new(),
        )];
        if let Some(v) = session.last_evaluation() {
            rows.push((format!("= {v}"), "last evaluation".into(), String::new()));
        }
        for line in session.output_log() {
            rows.push((line.clone(), String::new(), String::new()));
        }
        self.open_list(ListKind::Info, rows);
    }

    // ---- UE-285: diff hunks ----

    fn scm_diff_hunks(&mut self) {
        let Some(rel) = self.rel_current_file() else {
            self.toast("Open a saved file first", ToastKind::Info);
            return;
        };
        let root = self.explorer.root.clone();
        let mut rows = Vec::new();
        for staged in [false, true] {
            if let Ok(fd) = crate::core::diff_hunks::file_diff(&root, &rel, staged) {
                for (i, h) in fd.hunks.iter().enumerate() {
                    rows.push((
                        format!(
                            "{} {} (+{} −{})",
                            if staged { "● staged" } else { "○ unstaged" },
                            h.label(),
                            h.added(),
                            h.removed()
                        ),
                        format!(
                            "Enter {} this hunk",
                            if staged { "unstages" } else { "stages" }
                        ),
                        format!("{}\t{}\t{}", if staged { 1 } else { 0 }, rel, i),
                    ));
                    for line in h.preview(6).lines() {
                        rows.push((format!("    {line}"), String::new(), String::new()));
                    }
                }
            }
        }
        if rows.is_empty() {
            self.toast(format!("No diff hunks for {rel}"), ToastKind::Info);
            return;
        }
        self.open_list(ListKind::Hunks, rows);
    }

    // ---- UE-286: merge conflicts ----

    fn scm_conflicts(&mut self) {
        let root = self.explorer.root.clone();
        let mut files = crate::core::diff_hunks::conflicted_files(&root).unwrap_or_default();
        if files.is_empty()
            && let Some(rel) = self.rel_current_file()
        {
            files.push(rel);
        }
        let mut rows = Vec::new();
        for rel in &files {
            let Ok(text) = std::fs::read_to_string(root.join(rel)) else {
                continue;
            };
            for (i, c) in crate::core::diff_hunks::parse_conflicts(&text)
                .iter()
                .enumerate()
            {
                rows.push((
                    format!(
                        "⚔ {rel}:{} — {} vs {} ({} vs {} lines)",
                        c.start_line + 1,
                        c.ours_label,
                        c.theirs_label,
                        c.ours.len(),
                        c.theirs.len()
                    ),
                    "Enter chooses a resolution".into(),
                    format!("{rel}\t{i}"),
                ));
            }
        }
        if rows.is_empty() {
            self.toast("No merge conflicts found", ToastKind::Info);
            return;
        }
        self.open_list(ListKind::Conflicts, rows);
    }

    fn conflict_resolution_list(&mut self, rel: &str, index: usize) {
        self.conflict_target = Some((rel.to_string(), index));
        let rows = [
            ("Accept Ours", "ours"),
            ("Accept Theirs", "theirs"),
            ("Accept Both (ours then theirs)", "both"),
            ("Accept Base (diff3)", "base"),
        ]
        .iter()
        .map(|(label, key)| (label.to_string(), String::new(), key.to_string()))
        .collect();
        self.open_list(ListKind::ConflictResolve, rows);
    }

    // ---- UE-287/292: index, references, rename ----

    fn index_refresh(&mut self) {
        let files = self.cached_project_files(20_000).to_vec();
        let root = self.explorer.root.clone();
        if self.workspace_index.is_none() {
            self.workspace_index = Some(crate::core::workspace_index::WorkspaceIndex::build(
                &root, &files,
            ));
            if let Some(ix) = &self.workspace_index {
                self.toast(ix.summary(), ToastKind::Success);
            }
            return;
        }
        let refreshed = self.workspace_index.as_mut().map(|ix| {
            let report = ix.refresh_incremental(&root, &files);
            format!("{} — {}", report.summary(), ix.summary())
        });
        if let Some(message) = refreshed {
            self.toast(message, ToastKind::Success);
        }
    }

    fn indexed_references(&mut self) {
        let Some(word) = self.symbol_under_caret() else {
            self.toast("Put the cursor on a name first", ToastKind::Info);
            return;
        };
        self.ensure_workspace_index();
        let root = self.explorer.root.clone();
        let Some(ix) = &self.workspace_index else {
            return;
        };
        let refs = ix.references(&root, &word.text, 2000);
        if refs.is_empty() {
            self.toast(
                format!("No indexed references to {}", word.text),
                ToastKind::Info,
            );
            return;
        }
        let rows = refs
            .iter()
            .map(|r| {
                (
                    format!(
                        "{} {}:{}:{}  {}",
                        if r.is_definition { "◆ def" } else { "· ref" },
                        r.path,
                        r.line + 1,
                        r.col + 1,
                        r.text
                    ),
                    String::new(),
                    format!("{}\t{}", r.path, r.line),
                )
            })
            .collect();
        self.open_list(ListKind::References, rows);
    }

    pub(crate) fn workspace_rename_preview(&mut self, old: &str, new: &str) {
        self.ensure_workspace_index();
        let root = self.explorer.root.clone();
        let Some(ix) = &self.workspace_index else {
            return;
        };
        match crate::core::workspace_index::plan_rename(ix, &root, old, new.trim()) {
            Ok(plans) if plans.is_empty() => self.toast(
                format!("No occurrences of {old} in indexed files"),
                ToastKind::Info,
            ),
            Ok(plans) => {
                let total: usize = plans.iter().map(|p| p.occurrences).sum();
                let mut rows = vec![(
                    format!(
                        "✎ Rename {old} → {} : {total} occurrence(s) in {} file(s) — Enter here applies",
                        new.trim(),
                        plans.len()
                    ),
                    "Nothing written yet".into(),
                    "apply".into(),
                )];
                for plan in &plans {
                    rows.push((
                        format!("{} — {} occurrence(s)", plan.path, plan.occurrences),
                        String::new(),
                        String::new(),
                    ));
                    for (line, preview) in &plan.previews {
                        rows.push((
                            format!("    {}:{}  {preview}", plan.path, line + 1),
                            String::new(),
                            String::new(),
                        ));
                    }
                }
                self.rename_plan = Some((old.to_string(), new.trim().to_string(), plans));
                self.open_list(ListKind::RenamePlan, rows);
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    // ---- UE-288: structured tests ----

    fn workspace_framework(&self) -> &'static str {
        let root = &self.explorer.root;
        if root.join("Cargo.toml").exists() {
            "cargo"
        } else if root.join("go.mod").exists() {
            "go"
        } else if root.join("package.json").exists() {
            "jest"
        } else {
            "pytest"
        }
    }

    fn test_run_structured(&mut self) {
        let framework = self.workspace_framework();
        self.test_framework = framework.to_string();
        let argv = match framework {
            "cargo" => vec!["cargo".into(), "test".into()],
            "go" => vec!["go".into(), "test".into(), "./...".into(), "-v".into()],
            "jest" => vec!["npx".into(), "jest".into(), "--verbose".into()],
            _ => vec!["python3".into(), "-m".into(), "pytest".into(), "-v".into()],
        };
        self.run_argv_in_terminal(&argv);
        self.toast(
            "Tests running — Test: Results Status parses per-test results",
            ToastKind::Info,
        );
    }

    fn refresh_test_results(&mut self) -> bool {
        let Some(t) = self.terminals.last() else {
            return false;
        };
        let text = t.lines.join("\n");
        let framework = if self.test_framework.is_empty() {
            self.workspace_framework().to_string()
        } else {
            self.test_framework.clone()
        };
        let results = crate::core::test_explorer::parse_results(&framework, &text);
        if results.is_empty() {
            return false;
        }
        self.test_results = results;
        true
    }

    fn test_status_list(&mut self) {
        if !self.refresh_test_results() && self.test_results.is_empty() {
            self.toast(
                "No structured test results yet — run tests first",
                ToastKind::Info,
            );
            return;
        }
        let passed = self
            .test_results
            .iter()
            .filter(|r| r.status == crate::core::test_explorer::TestStatus::Passed)
            .count();
        let failed = self
            .test_results
            .iter()
            .filter(|r| r.status == crate::core::test_explorer::TestStatus::Failed)
            .count();
        let mut rows = vec![(
            format!(
                "🧪 {passed} passed, {failed} failed ({} total)",
                self.test_results.len()
            ),
            "Enter on a failure copies its detail".into(),
            String::new(),
        )];
        for r in &self.test_results {
            rows.push((
                format!("{} {}", r.status.glyph(), r.name),
                r.detail.clone(),
                r.name.clone(),
            ));
        }
        self.open_list(ListKind::TestStatus, rows);
    }

    fn test_rerun_failed(&mut self) {
        self.refresh_test_results();
        let framework = if self.test_framework.is_empty() {
            self.workspace_framework().to_string()
        } else {
            self.test_framework.clone()
        };
        let argv = crate::core::test_explorer::rerun_failed_argv(&framework, &self.test_results);
        if argv.is_empty() {
            self.toast("No failed tests to rerun", ToastKind::Info);
            return;
        }
        self.run_argv_in_terminal(&argv);
    }

    // ---- UE-289: tasks ----

    fn all_tasks(&self) -> Vec<crate::core::tasks::Task> {
        let root = &self.explorer.root;
        let mut tasks = crate::core::tasks::discover_all(root);
        for builtin in crate::core::tasks::builtin_tasks(root) {
            if !tasks.iter().any(|t| t.label == builtin.label) {
                tasks.push(builtin);
            }
        }
        tasks
    }

    fn task_run_list(&mut self) {
        if self.workspace_restricted() {
            self.toast(
                "Workspace is restricted — trust it before running tasks",
                ToastKind::Error,
            );
            return;
        }
        let tasks = self.all_tasks();
        if tasks.is_empty() {
            self.toast(
                "No tasks found (tasks.json or project markers)",
                ToastKind::Info,
            );
            return;
        }
        let rows = tasks
            .iter()
            .map(|t| {
                (
                    format!("⚙ {}", t.label),
                    format!("{} — {}", t.group, t.display()),
                    t.label.clone(),
                )
            })
            .collect();
        self.task_cache = tasks;
        self.open_list(ListKind::Tasks, rows);
    }

    fn run_task_label(&mut self, label: &str) {
        let root = self.explorer.root.clone();
        match crate::core::tasks::resolve_order(&self.task_cache, label) {
            Ok(order) => {
                let lines: Vec<String> = order
                    .iter()
                    .map(|t| crate::core::tasks::shell_line(t, &root))
                    .collect();
                // UE-347: output channel records every task run.
                self.task_output_push(format!("▶ task '{label}'"));
                for line in &lines {
                    self.task_output_push(format!("$ {line}"));
                }
                self.run_shell_line(&lines.join(" && "));
                if let Some(t) = order.last() {
                    self.last_task_matcher = t.problem_matcher.clone();
                }
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn run_shell_line(&mut self, line: &str) {
        if self.terminals.is_empty() {
            self.new_terminal();
        }
        if let Some(t) = self.terminals.last_mut() {
            t.input = line.to_string();
            t.input_cursor = t.input.len();
            t.submit_input();
        }
        self.focus = Focus::Terminal;
    }

    fn task_problems_list(&mut self) {
        let Some(t) = self.terminals.last() else {
            self.toast("Run a task in the terminal first", ToastKind::Info);
            return;
        };
        let text = t.lines.join("\n");
        let matcher = if self.last_task_matcher.is_empty() {
            "$rustc".to_string()
        } else {
            self.last_task_matcher.clone()
        };
        let problems = crate::core::tasks::match_problems(&matcher, &text);
        if problems.is_empty() {
            self.toast("No problems parsed from terminal output", ToastKind::Info);
            return;
        }
        let rows = problems
            .iter()
            .map(|p| {
                (
                    format!("{} {}", if p.is_error() { "✗" } else { "⚠" }, p.label()),
                    p.severity.clone(),
                    format!("{}\t{}", p.path, p.line.saturating_sub(1)),
                )
            })
            .collect();
        self.open_list(ListKind::Problems, rows);
    }

    // ---- UE-290: HTTP client ----

    fn http_requests(&mut self) -> Vec<crate::core::http_client::HttpRequest> {
        let Some(e) = self.editor() else {
            return Vec::new();
        };
        let text = e.doc.rope.to_string();
        crate::core::http_client::parse_http_file(&text)
    }

    fn http_run_list(&mut self, copy_curl: bool) {
        let requests = self.http_requests();
        if requests.is_empty() {
            self.toast("Open a .http file with requests first", ToastKind::Info);
            return;
        }
        let rows = requests
            .iter()
            .enumerate()
            .map(|(i, r)| {
                (
                    format!("🌐 {}", r.display_name()),
                    if copy_curl {
                        "Enter copies curl command".into()
                    } else {
                        "Enter executes".into()
                    },
                    i.to_string(),
                )
            })
            .collect();
        self.http_cache = requests;
        self.open_list(
            if copy_curl {
                ListKind::HttpCurl
            } else {
                ListKind::HttpRequests
            },
            rows,
        );
    }

    fn http_execute(&mut self, index: usize) {
        let Some(raw_req) = self.http_cache.get(index).cloned() else {
            return;
        };
        // UE-337: selected environment actually substitutes now.
        let req = match self.http_env_resolver() {
            Some(resolver) => {
                let (resolved, missing) =
                    crate::core::http_client::apply_environment(&raw_req, &resolver);
                if !missing.is_empty() {
                    self.toast(
                        format!(
                            "HTTP env '{}' missing: {}",
                            self.http_env_name,
                            missing.join(", ")
                        ),
                        ToastKind::Error,
                    );
                }
                resolved
            }
            None => raw_req,
        };
        self.toast(format!("🌐 {} …", req.display_name()), ToastKind::Info);
        match crate::core::http_client::execute(&req) {
            Ok(resp) => {
                // UE-317: record into response history for assertions/diff.
                self.http_history.push(crate::core::http_env::Response {
                    name: req.name.clone(),
                    method: req.method.clone(),
                    url: req.url.clone(),
                    status: resp.status,
                    status_text: resp.status_text.clone(),
                    headers: resp.headers.clone(),
                    body: resp.body.clone(),
                    elapsed_ms: resp.elapsed_ms as u64,
                    timestamp_ms: now_ms(),
                });
                let mut rows = vec![(resp.summary(), req.display_name(), String::new())];
                for line in resp.render().lines().take(300) {
                    rows.push((line.to_string(), String::new(), String::new()));
                }
                self.open_list(ListKind::Info, rows);
            }
            Err(e) => self.toast(format!("HTTP request failed: {e}"), ToastKind::Error),
        }
    }

    // ---- UE-291/295: data table SQL / export / profile / pivot ----

    pub(crate) fn data_table_query_sql(&mut self, sql: &str) {
        if self.data_table.is_none() && !self.load_data_table() {
            return;
        }
        let Some(table) = &self.data_table else {
            return;
        };
        match crate::core::table_query::query(table, sql.trim()) {
            Ok(result) => {
                let (rows_n, cols_n) = result.shape();
                let mut rows = vec![(
                    format!("▦ Query result — {rows_n} row(s) × {cols_n} column(s)"),
                    sql.trim().to_string(),
                    String::new(),
                )];
                for line in result.render(200).lines() {
                    rows.push((line.to_string(), String::new(), String::new()));
                }
                self.data_table = Some(result);
                self.open_list(ListKind::Info, rows);
            }
            Err(e) => self.toast(format!("SQL error: {e}"), ToastKind::Error),
        }
    }

    fn data_table_export_list(&mut self) {
        if self.data_table.is_none() && !self.load_data_table() {
            return;
        }
        let rows = ["csv", "tsv", "json", "markdown", "html"]
            .iter()
            .map(|f| {
                (
                    format!("Export as {}", f.to_uppercase()),
                    "Enter copies to clipboard".into(),
                    f.to_string(),
                )
            })
            .collect();
        self.open_list(ListKind::DataExport, rows);
    }

    fn data_table_profile(&mut self) {
        if self.data_table.is_none() && !self.load_data_table() {
            return;
        }
        let Some(table) = &self.data_table else {
            return;
        };
        let rows = crate::core::table_query::profile(table)
            .iter()
            .map(|p| (p.summary(), p.inferred_type.clone(), String::new()))
            .collect();
        self.open_list(ListKind::Info, rows);
    }

    pub(crate) fn data_table_pivot_spec(&mut self, spec: &str) {
        if self.data_table.is_none() && !self.load_data_table() {
            return;
        }
        let parts: Vec<&str> = spec.split(',').map(str::trim).collect();
        if parts.len() < 2 {
            self.toast(
                "Pivot spec: rowColumn, colColumn[, valueColumn]",
                ToastKind::Error,
            );
            return;
        }
        let Some(table) = &self.data_table else {
            return;
        };
        match crate::core::table_query::pivot(table, parts[0], parts[1], parts.get(2).copied()) {
            Ok(result) => {
                let mut rows = vec![(
                    format!("▦ Pivot {} × {}", parts[0], parts[1]),
                    String::new(),
                    String::new(),
                )];
                for line in result.render(200).lines() {
                    rows.push((line.to_string(), String::new(), String::new()));
                }
                self.data_table = Some(result);
                self.open_list(ListKind::Info, rows);
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    // ---- UE-293: keybinding recorder ----

    pub(crate) fn keybinding_record_bind(&mut self, keys: &str, command_id: &str) {
        let command_id = command_id.trim();
        if crate::core::registry::by_id(command_id).is_none() {
            self.toast(
                format!("Unknown command id `{command_id}`"),
                ToastKind::Error,
            );
            return;
        }
        let path = self.keybindings_path();
        let existing = std::fs::read_to_string(&path).unwrap_or_default();
        let updated = crate::core::keybindings::upsert_binding_text(&existing, keys, command_id);
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match std::fs::write(&path, updated) {
            Ok(()) => {
                self.keybindings_reload(false);
                self.toast(format!("Bound {keys} → {command_id}"), ToastKind::Success);
            }
            Err(e) => self.toast(format!("Cannot write keybindings: {e}"), ToastKind::Error),
        }
    }

    // ---- UE-294: macro repeat / edit / import / export ----

    pub(crate) fn macro_repeat_n(&mut self, input: &str) {
        let Ok(n) = input.trim().parse::<usize>() else {
            self.toast("Enter a repeat count", ToastKind::Error);
            return;
        };
        let steps = crate::core::macros::repeat_plan(&self.macro_last, n);
        if steps.is_empty() {
            self.toast("Record a macro first", ToastKind::Info);
            return;
        }
        self.play_macro(&steps);
    }

    fn macro_edit_list(&mut self) {
        if self.macro_store.macros.is_empty() {
            self.toast("No named macros to edit", ToastKind::Info);
            return;
        }
        let rows = self
            .macro_store
            .macros
            .iter()
            .map(|m| {
                (
                    format!("✎ {}", m.name),
                    format!("{} step(s)", m.steps.len()),
                    m.name.clone(),
                )
            })
            .collect();
        self.open_list(ListKind::MacroEdit, rows);
    }

    fn macro_steps_list(&mut self, name: &str) {
        self.macro_edit_name = Some(name.to_string());
        let Some(m) = self.macro_store.get(name) else {
            return;
        };
        let mut rows = vec![(
            format!("✎ {name} — Enter deletes a step"),
            String::new(),
            String::new(),
        )];
        for (i, line) in m.step_lines().into_iter().enumerate() {
            rows.push((line, "Enter deletes".into(), i.to_string()));
        }
        self.open_list(ListKind::MacroSteps, rows);
    }

    fn macro_export_list(&mut self) {
        if self.macro_store.macros.is_empty() {
            self.toast("No named macros to export", ToastKind::Info);
            return;
        }
        let rows = self
            .macro_store
            .names()
            .into_iter()
            .map(|n| (format!("⇪ {n}"), "Enter copies JSON".into(), n))
            .collect();
        self.open_list(ListKind::MacroExport, rows);
    }

    fn macro_import_clipboard(&mut self) {
        let text = self.clipboard.get();
        match self.macro_store.import_json(&text) {
            Ok(name) => {
                let path = crate::config::config_dir().join("macros.txt");
                match self.macro_store.save(&path) {
                    Ok(()) => self.toast(format!("Macro `{name}` imported"), ToastKind::Success),
                    Err(e) => self.toast(
                        format!("Macro imported in memory but save failed: {e}"),
                        ToastKind::Error,
                    ),
                }
            }
            Err(e) => self.toast(format!("Macro import failed: {e}"), ToastKind::Error),
        }
    }

    // ---- UE-296: perf graph / startup ----

    fn perf_graph(&mut self) {
        let lines = self.perf.graph_report(30, 40, 16.7);
        if lines.is_empty() {
            self.toast("No performance samples yet", ToastKind::Info);
            return;
        }
        let mut rows = vec![(
            "⏱ Command frame graph (last samples, budget 16.7ms)".into(),
            String::new(),
            String::new(),
        )];
        rows.extend(lines.into_iter().map(|l| (l, String::new(), String::new())));
        self.open_list(ListKind::Info, rows);
    }

    fn perf_startup(&mut self) {
        let mut rows = vec![(
            format!(
                "🚀 Startup trace — {:.1}ms total",
                self.startup_trace.total_ms()
            ),
            String::new(),
            String::new(),
        )];
        rows.extend(
            self.startup_trace
                .report()
                .into_iter()
                .map(|l| (l, String::new(), String::new())),
        );
        self.open_list(ListKind::Info, rows);
    }

    // ---- UE-297: fold to level ----

    pub(crate) fn fold_to_level(&mut self, input: &str) {
        let Ok(level) = input.trim().parse::<usize>() else {
            self.toast("Enter a fold level (1 = top level only)", ToastKind::Error);
            return;
        };
        let lines = self.doc_lines();
        let ranges = crate::core::folding::fold_ranges(&lines);
        // Depth of a header = number of other ranges containing it.
        let headers: Vec<usize> = ranges
            .iter()
            .filter(|(h, _)| {
                let depth = ranges.iter().filter(|(oh, oe)| oh < h && h <= oe).count() + 1;
                depth >= level.max(1)
            })
            .map(|(h, _)| *h)
            .collect();
        if let Some(state) = self.fold_state_mut() {
            state.unfold_all();
            for h in &headers {
                if !state.is_folded(*h) {
                    state.toggle(*h);
                }
            }
            self.toast(
                format!("Folded {} region(s) at level {level}+", headers.len()),
                ToastKind::Success,
            );
        }
    }

    // ---- UE-298/299: theme lab + accessibility ----

    fn theme_tokens(&self) -> Vec<(String, (u8, u8, u8))> {
        let p = &self.theme.palette;
        let raw: Vec<(&str, ratatui::style::Color)> = vec![
            ("editor.background", p.bg),
            ("editor.foreground", p.fg),
            ("editorLineNumber.foreground", p.gutter_fg),
            ("editorLineNumber.activeForeground", p.gutter_fg_active),
            ("editor.lineHighlightBackground", p.line_highlight),
            ("editor.selectionBackground", p.selection),
            ("sideBar.background", p.sidebar_bg),
            ("sideBar.foreground", p.sidebar_fg),
            ("sideBar.dimForeground", p.sidebar_dim),
            ("titleBar.background", p.titlebar_bg),
            ("tab.activeBackground", p.tab_active_bg),
            ("tab.activeForeground", p.tab_active_fg),
            ("tab.inactiveForeground", p.tab_inactive_fg),
            ("accent", p.accent),
            ("accentForeground", p.accent_fg),
            ("statusBar.background", p.status_bg),
            ("statusBar.foreground", p.status_fg),
            ("editorWidget.border", p.border),
            ("editorWidget.background", p.popup_bg),
            ("editorWidget.foreground", p.popup_fg),
            ("errorForeground", p.error),
            ("warningForeground", p.warning),
            ("successForeground", p.success),
        ];
        raw.into_iter()
            .map(|(name, c)| (name.to_string(), theme::rgb(c)))
            .collect()
    }

    fn theme_audit(&mut self) {
        let tokens = self.theme_tokens();
        let bg = theme::rgb(self.theme.palette.bg);
        let audits = crate::core::theme_lab::audit_tokens(&tokens, bg);
        let mut rows = vec![(
            format!(
                "🎨 {} — {}",
                self.theme.name,
                crate::core::theme_lab::audit_summary(&audits)
            ),
            "Worst contrast first; Enter copies a suggested fix".into(),
            String::new(),
        )];
        for a in &audits {
            let fix = crate::core::theme_lab::suggest_fix(a.fg, a.bg, 4.5);
            rows.push((
                a.line(),
                format!("fix → {}", crate::core::theme_lab::to_hex(fix)),
                crate::core::theme_lab::to_hex(fix),
            ));
        }
        self.open_list(ListKind::ThemeFix, rows);
    }

    fn theme_harmonies(&mut self) {
        let accent = theme::rgb(self.theme.palette.accent);
        let mut rows = vec![(
            format!(
                "🎨 Harmonies of accent {}",
                crate::core::theme_lab::to_hex(accent)
            ),
            "Enter copies hex".into(),
            String::new(),
        )];
        for (name, c) in crate::core::theme_lab::harmonies(accent) {
            let hex = crate::core::theme_lab::to_hex(c);
            rows.push((format!("{name}  {hex}"), String::new(), hex));
        }
        self.open_list(ListKind::ThemeFix, rows);
    }

    fn theme_export(&mut self) {
        let tokens = self.theme_tokens();
        let json = crate::core::theme_lab::export_theme_json(&self.theme.name, &tokens);
        let css = crate::core::theme_lab::export_css_variables(&tokens);
        self.clipboard.set(json, false);
        let rows = vec![
            (
                format!(
                    "🎨 {} exported as VS Code theme JSON (copied)",
                    self.theme.name
                ),
                String::new(),
                String::new(),
            ),
            (
                "CSS variables below — Enter copies CSS".into(),
                String::new(),
                css.clone(),
            ),
        ];
        self.open_list(ListKind::ThemeCss, rows);
        let _ = css;
    }

    fn a11y_audit(&mut self) {
        let tokens = self.theme_tokens();
        let bg = theme::rgb(self.theme.palette.bg);
        let audits = crate::core::theme_lab::audit_tokens(&tokens, bg);
        let p = &self.theme.palette;
        let pairs: Vec<(&str, (u8, u8, u8), (u8, u8, u8))> = vec![
            (
                "error vs success",
                theme::rgb(p.error),
                theme::rgb(p.success),
            ),
            (
                "error vs warning",
                theme::rgb(p.error),
                theme::rgb(p.warning),
            ),
            (
                "diff added vs deleted",
                theme::rgb(p.diff_added),
                theme::rgb(p.diff_deleted),
            ),
            ("accent vs error", theme::rgb(p.accent), theme::rgb(p.error)),
        ];
        let mut rows = vec![(
            format!(
                "♿ Accessibility — {}",
                crate::core::theme_lab::audit_summary(&audits)
            ),
            String::new(),
            String::new(),
        )];
        for a in audits.iter().filter(|a| a.fails_aa()) {
            rows.push((
                format!("✗ {}", a.line()),
                "fails WCAG AA".into(),
                String::new(),
            ));
        }
        for kind in ["protanopia", "deuteranopia", "tritanopia", "achromatopsia"] {
            for (label, a, b) in &pairs {
                let d = crate::core::theme_lab::distinguishable(*a, *b, kind);
                rows.push((
                    format!(
                        "{} {label} under {kind}: {:.0}% distinguishable",
                        if d < 0.15 { "⚠" } else { "✓" },
                        d * 100.0
                    ),
                    String::new(),
                    String::new(),
                ));
            }
        }
        self.open_list(ListKind::Info, rows);
    }

    // ---- UE-300: profiles + workspace trust ----

    fn profiles_path(&self) -> PathBuf {
        crate::config::config_dir().join("profiles.txt")
    }

    fn trust_path(&self) -> PathBuf {
        crate::config::config_dir().join("workspace-trust.txt")
    }

    pub fn workspace_restricted(&self) -> bool {
        self.trust_store.decision(&self.explorer.root) == crate::core::profiles::Trust::Restricted
    }

    fn capture_profile_settings(&self) -> Vec<(String, String)> {
        let e = &self.preferences.editor;
        vec![
            ("theme".into(), self.theme.name.clone()),
            ("minimap".into(), e.minimap.to_string()),
            ("whitespace".into(), e.whitespace.to_string()),
            ("indent_guides".into(), e.indent_guides.to_string()),
            ("line_numbers".into(), e.line_numbers.to_string()),
            ("word_wrap".into(), self.word_wrap().to_string()),
            ("sticky_scroll".into(), e.sticky_scroll.to_string()),
            ("ai_menus".into(), e.ai_menus.to_string()),
            ("ai_menu_cap".into(), e.ai_menu_cap.to_string()),
            ("zoom".into(), format!("{:.2}", self.zoom)),
            ("reduced_motion".into(), self.reduced_motion.to_string()),
            (
                "cursor_line_highlight".into(),
                self.cursor_line_highlight.to_string(),
            ),
            (
                "relative_line_numbers".into(),
                self.relative_line_numbers.to_string(),
            ),
        ]
    }

    pub(crate) fn profile_save_named(&mut self, name: &str) {
        let settings = self.capture_profile_settings();
        match self.profile_store.upsert(name.trim(), settings) {
            Ok(()) => {
                let _ = self.profile_store.set_active(name.trim());
                match self.profile_store.save(&self.profiles_path()) {
                    Ok(()) => self.toast(
                        format!("Profile `{}` saved and active", name.trim()),
                        ToastKind::Success,
                    ),
                    Err(e) => self.toast(e, ToastKind::Error),
                }
            }
            Err(e) => self.toast(e, ToastKind::Error),
        }
    }

    fn profile_list(&mut self) {
        let mut rows = Vec::new();
        for name in self.profile_store.names() {
            let active = name == self.profile_store.active;
            let count = self.profile_store.get(&name).map(|p| p.len()).unwrap_or(0);
            rows.push((
                format!("{} {name}", if active { "●" } else { "○" }),
                format!("{count} setting(s) — Enter applies"),
                name,
            ));
        }
        if rows.is_empty() {
            rows.push(("No profiles yet".into(), String::new(), String::new()));
        }
        self.open_list(ListKind::Profiles, rows);
    }

    fn profile_apply(&mut self, name: &str) {
        let Some(profile) = self.profile_store.get(name).cloned() else {
            return;
        };
        let get = |k: &str| profile.get(k).map(str::to_string);
        let bool_of = |k: &str| get(k).and_then(|v| v.parse::<bool>().ok());
        if let Some(theme_name) = get("theme")
            && !theme_name.is_empty()
        {
            self.set_theme(&theme_name);
        }
        if let Some(v) = bool_of("minimap") {
            self.settings.minimap = v;
            self.preferences.editor.minimap = v;
        }
        if let Some(v) = bool_of("whitespace") {
            self.settings.whitespace = v;
            self.preferences.editor.whitespace = v;
        }
        if let Some(v) = bool_of("indent_guides") {
            self.settings.indent_guides = v;
            self.preferences.editor.indent_guides = v;
        }
        if let Some(v) = bool_of("line_numbers") {
            self.settings.line_numbers = v;
            self.preferences.editor.line_numbers = v;
        }
        if let Some(v) = bool_of("word_wrap") {
            self.settings.word_wrap = Some(v);
        }
        if let Some(v) = bool_of("sticky_scroll") {
            self.preferences.editor.sticky_scroll = v;
        }
        if let Some(v) = bool_of("ai_menus") {
            self.preferences.editor.ai_menus = v;
        }
        if let Some(v) = get("ai_menu_cap").and_then(|v| v.parse::<u16>().ok()) {
            self.preferences.editor.ai_menu_cap = v;
        }
        if let Some(v) = get("zoom").and_then(|v| v.parse::<f32>().ok()) {
            self.zoom = v.clamp(0.5, 3.0);
        }
        if let Some(v) = bool_of("reduced_motion") {
            self.reduced_motion = v;
        }
        if let Some(v) = bool_of("cursor_line_highlight") {
            self.cursor_line_highlight = v;
        }
        if let Some(v) = bool_of("relative_line_numbers") {
            self.relative_line_numbers = v;
        }
        let _ = self.profile_store.set_active(name);
        let saved = self.profile_store.save(&self.profiles_path());
        self.persist_editor_preferences();
        match saved {
            Ok(()) => self.toast(format!("Profile `{name}` applied"), ToastKind::Success),
            Err(e) => self.toast(
                format!("Profile `{name}` applied but save failed: {e}"),
                ToastKind::Error,
            ),
        }
    }

    fn trust_set(&mut self, trust: crate::core::profiles::Trust) {
        let root = self.explorer.root.clone();
        self.trust_store.set(&root, trust);
        if let Err(e) = self.trust_store.save(&self.trust_path()) {
            self.toast(
                format!("Trust set in memory but save failed: {e}"),
                ToastKind::Error,
            );
            return;
        }
        self.toast(
            format!(
                "Workspace {}: {}",
                match trust {
                    crate::core::profiles::Trust::Trusted => "trusted",
                    crate::core::profiles::Trust::Restricted => "restricted",
                    crate::core::profiles::Trust::Unknown => "trust cleared",
                },
                root.display()
            ),
            ToastKind::Success,
        );
    }

    // ---- UE-283/284 support: split layout persistence + focus prev ----

    fn split_focus_prev(&mut self) {
        let cur = self.split_layout.active_group;
        self.split_group_editors.retain(|(g, _)| *g != cur);
        self.split_group_editors.push((cur, self.active));
        let group = self.split_layout.focus_prev();
        self.split_activate_group_editor();
        self.toast(format!("Editor group #{group} focused"), ToastKind::Info);
    }

    fn split_layout_path(&self) -> PathBuf {
        crate::config::config_dir().join("split-layout.txt")
    }

    fn split_layout_save(&mut self) {
        let text = format!(
            "{}\n{}",
            self.split_layout.serialize(),
            self.split_group_editors
                .iter()
                .map(|(g, i)| format!("{g}:{i}"))
                .collect::<Vec<_>>()
                .join(",")
        );
        match std::fs::write(self.split_layout_path(), text) {
            Ok(()) => self.toast(self.split_summary(), ToastKind::Success),
            Err(e) => self.toast(format!("Cannot save split layout: {e}"), ToastKind::Error),
        }
    }

    fn split_layout_restore(&mut self) {
        let Ok(text) = std::fs::read_to_string(self.split_layout_path()) else {
            self.toast("No saved split layout", ToastKind::Info);
            return;
        };
        let mut lines = text.lines();
        let Some(serialized) = lines.next() else {
            return;
        };
        match crate::core::splits::SplitLayout::deserialize(serialized) {
            Ok(layout) => {
                self.split_layout = layout;
                if let Some(map) = lines.next() {
                    self.split_group_editors = map
                        .split(',')
                        .filter_map(|pair| {
                            let (g, i) = pair.split_once(':')?;
                            Some((g.parse().ok()?, i.parse().ok()?))
                        })
                        .collect();
                }
                self.split_activate_group_editor();
                self.toast(self.split_summary(), ToastKind::Success);
            }
            Err(e) => self.toast(
                format!("Saved split layout is invalid: {e}"),
                ToastKind::Error,
            ),
        }
    }

    /// UE-283: focus the editor group whose pane contains (x, y) in the
    /// last painted split rects. Returns true when focus changed.
    pub fn split_focus_at(&mut self, x: u16, y: u16) -> bool {
        let hit = self
            .split_pane_rects
            .iter()
            .find(|(_, r)| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height)
            .map(|(g, _)| *g);
        let Some(group) = hit else { return false };
        if group == self.split_layout.active_group {
            return false;
        }
        let cur = self.split_layout.active_group;
        self.split_group_editors.retain(|(g, _)| *g != cur);
        self.split_group_editors.push((cur, self.active));
        if self.split_layout.focus_group(group) {
            self.split_activate_group_editor();
            true
        } else {
            false
        }
    }
}

