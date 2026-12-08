use grammar::{
    api::{CheckOptions, CheckResponse, Client, Match, Replacement},
    fixes::{self, Decision},
    offsets,
};
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
    time::{Duration, Instant},
};

const TEXT: &str = "😀 Ths is a tset. He go to school yesterday.";
const FIXTURE: &str = include_str!("fixtures/check_emoji.json");

fn fixture() -> CheckResponse {
    serde_json::from_str(FIXTURE).unwrap()
}

fn server(status: &str, body: &str) -> (String, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v2", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let handle = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "client did not connect");
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) => panic!("{e}"),
            }
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        loop {
            let mut chunk = [0; 1024];
            let read = stream.read(&mut chunk).unwrap();
            assert_ne!(read, 0, "request ended prematurely");
            request.extend_from_slice(&chunk[..read]);
            if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..end]);
                let length = headers
                    .lines()
                    .find_map(|line| {
                        let (key, value) = line.split_once(':')?;
                        key.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if request.len() >= end + 4 + length {
                    break;
                }
            }
        }
        stream.write_all(response.as_bytes()).unwrap();
        String::from_utf8(request).unwrap()
    });
    (base, handle)
}

#[test]
fn decodes_real_response_with_unknown_fields() {
    let response = fixture();
    assert_eq!(response.matches.len(), 3);
    assert_eq!(response.language.code, "en-US");
    assert!(!response.warnings.unwrap().incomplete_results);
}

#[test]
fn posts_encoded_form_and_omits_unset_options() {
    let (base, request) = server("200 OK", FIXTURE);
    let client = Client::new(format!("{base}///"));
    assert_eq!(client.base(), base);
    assert_eq!(
        client
            .check(
                "😀 Ths & é",
                &CheckOptions {
                    language: "auto".into(),
                    ..Default::default()
                }
            )
            .unwrap()
            .matches
            .len(),
        3
    );
    let request = request.join().unwrap();
    assert!(request.starts_with("POST /v2/check HTTP/1.1\r\n"));
    assert!(
        request
            .to_ascii_lowercase()
            .contains("content-type: application/x-www-form-urlencoded\r\n")
    );
    let body = request.split_once("\r\n\r\n").unwrap().1;
    assert!(body.contains("language=auto"));
    assert!(body.contains("text=%F0%9F%98%80+Ths+%26+%C3%A9"));
    assert!(!body.contains("level="));
    assert!(!body.contains("motherTongue="));
    assert!(!body.contains("disabledRules="));
}

#[test]
fn sends_optional_fields_only_when_nonempty() {
    for value in ["", "picky"] {
        let (base, request) = server("200 OK", FIXTURE);
        Client::new(base)
            .check(
                TEXT,
                &CheckOptions {
                    language: "auto".into(),
                    level: Some(value.into()),
                    mother_tongue: Some(value.into()),
                    disabled_rules: if value.is_empty() {
                        vec![String::new()]
                    } else {
                        vec!["RULE_A".into(), "RULE_B".into()]
                    },
                },
            )
            .unwrap();
        let request = request.join().unwrap();
        let body = request.split_once("\r\n\r\n").unwrap().1;
        if value.is_empty() {
            assert!(!body.contains("level="));
            assert!(!body.contains("motherTongue="));
            assert!(!body.contains("disabledRules="));
        } else {
            assert!(body.contains("level=picky"));
            assert!(body.contains("motherTongue=picky"));
            assert!(body.contains("disabledRules=RULE_A%2CRULE_B"));
        }
    }
}

#[test]
fn check_error_includes_status_and_body() {
    let (base, request) = server("500 Internal Server Error", "server failed");
    let error = Client::new(base)
        .check(TEXT, &CheckOptions::default())
        .unwrap_err()
        .to_string();
    request.join().unwrap();
    assert!(error.contains("500"));
    assert!(error.contains("server failed"));
}

#[test]
fn gets_languages() {
    let (base, request) = server(
        "200 OK",
        r#"[{"name":"English","code":"en","longCode":"en-US","extra":true}]"#,
    );
    let languages = Client::new(base).languages().unwrap();
    assert_eq!(languages[0].long_code, "en-US");
    assert!(
        request
            .join()
            .unwrap()
            .starts_with("GET /v2/languages HTTP/1.1\r\n")
    );
}

#[test]
#[ignore = "requires a LanguageTool server: set LT_SERVER, default http://localhost:8081/v2"]
fn real_server() {
    let server =
        std::env::var("LT_SERVER").unwrap_or_else(|_| grammar::config::DEFAULT_SERVER.to_string());
    let response = Client::new(server)
        .check(
            TEXT,
            &CheckOptions {
                language: "auto".into(),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(response.language.code, "en-US");
    assert_eq!(
        response
            .matches
            .iter()
            .map(|m| (m.offset, m.length))
            .collect::<Vec<_>>(),
        [(3, 3), (12, 4), (21, 2)]
    );
}

#[test]
fn utf16_positions_and_clamping() {
    for (text, offset, expected) in [
        ("abc", 2, 2),
        ("éa", 1, 2),
        ("😀a", 1, 0),
        ("😀a", 2, 4),
        ("中文", 1, 3),
        ("é😀中", 4, 9),
        ("é😀中", usize::MAX, 9),
        ("", 1, 0),
    ] {
        assert_eq!(
            offsets::utf16_to_byte(text, offset),
            expected,
            "{text:?} at {offset}"
        );
    }
    assert_eq!(
        offsets::span("😀a", 1, 1),
        offsets::Span { start: 0, end: 4 }
    );
    assert_eq!(
        offsets::span("é😀中", 1, usize::MAX),
        offsets::Span { start: 2, end: 9 }
    );
}

#[test]
fn fixture_spans_slice_original_words() {
    for (m, word) in fixture().matches.iter().zip(["Ths", "tset", "go"]) {
        let span = offsets::span(TEXT, m.offset, m.length);
        assert_eq!(&TEXT[span.start..span.end], word);
    }
}

#[test]
fn row_and_column_count_newlines_and_characters() {
    for (byte, expected) in [
        (0, (0, 0)),
        (1, (0, 1)),
        (3, (0, 2)),
        (4, (1, 0)),
        (8, (1, 1)),
        (11, (1, 2)),
        (12, (2, 0)),
        (usize::MAX, (2, 1)),
        (6, (1, 0)),
    ] {
        assert_eq!(offsets::row_col("aé\n😀中\nz", byte), expected);
    }
}

#[test]
fn applies_fixture_replacements_in_original_coordinates() {
    let matches = fixture().matches;
    let decisions: Vec<_> = matches
        .iter()
        .zip(["This", "test", "goes"])
        .map(|(m, value)| {
            Decision::Accept(
                m.replacements
                    .iter()
                    .position(|r| r.value == value)
                    .unwrap(),
            )
        })
        .collect();
    assert_eq!(
        fixes::apply(TEXT, &matches, &decisions),
        "😀 This is a test. He goes to school yesterday."
    );
}

fn edit(offset: usize, length: usize, value: &str) -> Match {
    Match {
        offset,
        length,
        replacements: vec![Replacement {
            value: value.into(),
        }],
        rule: None,
        message: String::new(),
        short_message: None,
        sentence: String::new(),
    }
}

#[test]
fn overlapping_matches_choose_earliest_start_even_when_unsorted() {
    let matches = [edit(2, 3, "Y"), edit(0, 3, "X"), edit(3, 2, "Z")];
    assert_eq!(
        fixes::apply("abcdef", &matches, &[Decision::Accept(0); 3]),
        "XZf"
    );
}

#[test]
fn skipped_pending_ignored_and_invalid_replacements_leave_text_unchanged() {
    let matches = fixture().matches;
    for decision in [
        Decision::Skip,
        Decision::Pending,
        Decision::IgnoreRule,
        Decision::Accept(usize::MAX),
    ] {
        assert_eq!(fixes::apply(TEXT, &matches, &[decision; 3]), TEXT);
    }
}

#[test]
fn ignores_every_match_with_the_selected_rule() {
    let matches = fixture().matches;
    let mut decisions = [Decision::Accept(0); 3];
    fixes::ignore_rule(&matches, &mut decisions, 1);
    assert_eq!(
        decisions,
        [
            Decision::IgnoreRule,
            Decision::IgnoreRule,
            Decision::Accept(0)
        ]
    );
    fixes::ignore_rule(&matches, &mut decisions, usize::MAX);
    let matches = [edit(0, 1, "X")];
    let mut decisions = [Decision::Pending];
    fixes::ignore_rule(&matches, &mut decisions, 0);
    assert_eq!(decisions, [Decision::Pending]);
}
