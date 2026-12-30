use super::*;

pub(super) const LOGO: &str = "        ⢀⣠⡴⠞⠛⠳⢦⣄⡀
    ⢀⣠⡴⠞⠋⠁     ⠈⠙⠳⢦⣄⡀
  ⣴⣞⡋⠁          ⢀⣠⡴⠞⣿
  ⣿⡈⠙⠳⢦⣄⡀   ⢀⣠⡴⠞⠋⢁⣠⡴⠟
  ⠈⠙⢳⣦⣄⡈⠙⠳⣶⠞⠋⢁⣠⡴⠞⠻⢧⣄⡀
  ⣴⣞⡋⠁⠈⠙⠳⢦⣿⡴⠞⠋⠁ ⢀⣠⡴⠞⣿  Butter Stacks
  ⣿⡈⠙⠳⢦⣄⡀   ⢀⣠⡴⠞⠋⢁⣠⡴⠟
  ⠈⠙⢳⣦⣄⡈⠙⠳⣶⠞⠋⢁⣠⡴⠞⠻⢧⣄⡀
  ⣴⣞⡋⠁⠈⠙⠳⢦⣿⡴⠞⠋⠁ ⢀⣠⡴⠞⣿
  ⣿⡈⠙⠳⢦⣄⡀   ⢀⣠⡴⠞⠋⢁⣠⡴⠟
  ⠈⠙⠳⢦⣄⡈⠙⠳⣶⠞⠋⢁⣠⡴⠞⠋⠁
      ⠈⠙⠳⢦⣿⡴⠞⠋⠁

";

pub(super) fn colored_logo() -> String {
    let (top, bottom) = LOGO.trim_end().split_once("  Butter Stacks\n").unwrap();
    format!("\x1b[33m{top}\x1b[0m  \x1b[1mButter Stacks\x1b[0m\n\x1b[33m{bottom}\x1b[0m\n\n")
}

pub(super) fn check_rgb_index(text: &str) -> &str {
    let (logo, body) = text.split_once("\n\n").unwrap();
    assert!(body.starts_with("Usage: bs <COMMAND>"));
    assert!(logo.lines().all(|line| line.ends_with("\x1b[0m")));
    assert!(logo.contains("\x1b[0m  \x1b[1mButter Stacks\x1b[0m"));
    let mut glyphs = strip_color(logo);
    for style in [
        "\x1b[38;2;255;213;79m",
        "\x1b[38;2;255;230;138m",
        "\x1b[48;2;255;230;138m",
    ] {
        assert!(glyphs.contains(style));
        glyphs = glyphs.replace(style, "");
    }
    assert_eq!(
        glyphs,
        "         ▄▄███▄▄
     ▄▄███████████▄▄
  ▄████████████████▀▀
  ██▀▀█████████▀▀████
  ▀▀████▀▀█▀▀████▀▀▄
  ▄█▄▄▀▀██ ██▀▀▄▄██▀▀  Butter Stacks
  ██▀▀██▄▄▄▄▄██▀▀████
  ▀▀████▀▀█▀▀████▀▀▄
  ▄█▄▄▀▀██ ██▀▀▄▄██▀▀
  ██▀▀██▄▄▄▄▄██▀▀████
  ▀▀████▀▀█▀▀████▀▀
      ▀▀██ ██▀▀"
    );
    body
}

pub(super) fn check_index(bytes: &[u8]) {
    let text = strip_color(std::str::from_utf8(bytes).unwrap());
    assert!(text.starts_with(&format!("{LOGO}Usage: bs <COMMAND>")));
    assert_eq!(text.matches(LOGO).count(), 1);
}

#[test]
fn prefixes_only_visible_explicit_init() {
    for quiet in [false, true] {
        let f = Fixture::new();
        f.create_checkout(&f.root.join("repo"));
        let mut args = vec!["--no-color", "init", "trunk"];
        if quiet {
            args.push("-q");
        }

        let text = f.terminal(Terminal::Stdout(80), &args, true);

        if quiet {
            assert!(text.is_empty());
        } else {
            assert_eq!(
                text,
                format!("{LOGO}Initialized tracked stacks with local trunk `trunk`.\n")
            );
        }
    }
}

#[test]
fn prefixes_both_indexes_only_on_wide_enough_terminals() {
    let f = harness::setup();
    for args in [&["help"][..], &["help", "--all"], &["-h", "all"]] {
        let (colored, plain) = f.assert_color_parity(Terminal::Stdout(36), args, true);

        assert!(colored.starts_with("\x1b[33m"));
        assert!(!plain.contains('\x1b'));
        check_index(plain.as_bytes());
        assert!(
            f.terminal(Terminal::Stdout(35), args, true)
                .starts_with("Usage:")
        );
        assert!(
            f.terminal_output(Terminal::Stderr, args)
                .stdout
                .starts_with(b"Usage:")
        );
    }
    let topic = f.terminal(Terminal::Stdout(80), &["init", "--help"], true);
    assert!(topic.starts_with("Usage: bs init"));
}

#[test]
fn formats_available_guides_like_help_at_the_logo_threshold() {
    let f = harness::setup();
    let args = &["guide", "--list"];
    let body = "Usage: bs guide [<topic>]\n\nAvailable guides\n  intro\n    Build a stack and revise an\n    earlier layer.\n  fixup\n    Use Git fixups and autosquash to\n    revise an earlier layer.\n\nDefault: intro (bundled). fixup\nrequires bs-education beside bs.\nSee bs help guide for setup.\n";

    let (colored, plain) = f.assert_color_parity(Terminal::Stdout(36), args, true);
    let narrow = f.terminal(
        Terminal::Stdout(35),
        &["guide", "--list", "--no-color"],
        true,
    );

    assert_eq!(plain, format!("{LOGO}{body}"));
    assert_eq!(
        narrow,
        body.replace("autosquash to\n    revise", "autosquash\n    to revise")
    );
    assert_eq!(
        colored,
        format!(
            "{}{}",
            colored_logo(),
            body.replace("Available guides", "\x1b[1mAvailable guides\x1b[0m")
        )
    );
}

#[test]
fn uses_rgb_only_when_advertised_and_enabled() {
    let f = harness::setup();
    let run = |term: &str, color: &str, no_color: &str, args: &[&str]| {
        let out = f
            .terminal_command(Some(Terminal::Stdout(80)))
            .env("TERM", term)
            .env("COLORTERM", color)
            .env("NO_COLOR", no_color)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let plain = f.terminal(Terminal::Stdout(80), &["help", "--no-color"], true);
    let body = plain.strip_prefix(LOGO).unwrap();

    for (term, color) in [
        ("xterm", "truecolor"),
        ("xterm", "24bit"),
        ("xterm-direct", ""),
    ] {
        let rgb = run(term, color, "", &["help"]);

        assert_eq!(strip_color(check_rgb_index(&rgb)), body);
    }
    assert_eq!(run("xterm", "truecolor", "1", &["help"]), plain);
    assert_eq!(run("dumb", "truecolor", "", &["help"]), plain);
    assert_eq!(
        run("xterm", "truecolor", "", &["help", "--no-color"]),
        plain
    );
}

#[test]
fn prefixes_practice_launches_and_returns_on_wide_terminals() {
    for args in [&["guide"][..], &["guide", "intro"]] {
        let f = harness::setup();
        let plain_args = [args, &["--no-color"]].concat();

        let created = f.terminal(Terminal::Stdout(80), &plain_args, true);
        let (returned, plain) = f.assert_color_parity(Terminal::Stdout(80), args, true);
        let narrow = f.terminal(Terminal::Stdout(35), args, true);
        let redirected = f.terminal_output(Terminal::Stderr, args);

        for text in [created, plain] {
            assert!(text.starts_with(&format!("{LOGO}Hello, world!")));
            assert_eq!(text.matches(LOGO).count(), 1);
        }
        assert!(returned.starts_with(&colored_logo()));
        assert!(narrow.starts_with("Hello, world!"));
        assert!(redirected.stdout.starts_with(b"Hello, world!"));
    }
}
