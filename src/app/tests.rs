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
