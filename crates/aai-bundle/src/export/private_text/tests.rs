use super::*;

fn names() -> Names {
    let mut n = Names::default();
    n.company("Acme Foods Ltd");
    n.company("Żabka Testowa Sp. z o.o.");
    n.person("Mark Nowak");
    n.person("Tomasz Zieliński");
    n.project("Falcon");
    n.word("web.fetch");
    n.word("fs.read");
    n.longest_first();
    n
}

fn run(text: &str) -> Cleaned {
    clean(text, &names())
}

fn pieces(list: &[Piece], kind: PieceKind) -> Vec<&str> {
    list.iter()
        .filter(|p| p.kind == kind)
        .map(|p| p.text.as_str())
        .collect()
}

/// `Use <piece> today.` must become `Use <notice> today.` and the piece must
/// be listed for the owner as it was written.
fn goes(kind: PieceKind, examples: &[&str]) {
    for e in examples {
        let c = run(&format!("Use {e} today."));
        assert_eq!(c.text, format!("Use {} today.", notice(kind)), "{e}");
        assert_eq!(pieces(&c.removed, kind), vec![*e], "{e}");
        assert_eq!(c.removed.len(), 1, "{e}: {:?}", c.removed);
    }
}

#[test]
fn hosts_go_with_and_without_a_path() {
    goes(
        PieceKind::Address,
        &[
            "orders.acme.pl/admin",
            "orders.acme.pl",
            "acme.pl",
            "ACME.COM",
            "acme-foods.co.uk",
            "acme.shop",
            "acme.pl:8443",
            "acme.pl:8443/login",
            "acme.pl/find?customer=Nowak&page=2",
            "acme.pl?ref=7",
            "shop.acme.rs",
            "acme.rs/admin",
            "żabka-testowa.pl",
            "пример.рф",
            "xn--e1afmkfd.xn--p1ai",
            "acme.unknownending/admin",
            "https://orders.acme.pl/x?t=1",
            "www.acme.pl",
            "ftp://files.acme.pl",
            "acme.pl-u",
            "docs/acme.pl",
            "Panel:crm.acme.pl",
            "host+acme.pl",
        ],
    );
}

#[test]
fn names_inside_a_network_go() {
    goes(
        PieceKind::Address,
        &[
            "crm.acme.local",
            "crm.acme.local/clients",
            "db01.internal",
            "printer.lan",
            "nas.home",
            "dc1.corp",
            "localhost",
            "localhost:3000",
            "srv-acme:8080",
            "intranet/admin",
        ],
    );
}

#[test]
fn ip_addresses_go() {
    goes(
        PieceKind::Address,
        &[
            "10.0.0.5",
            "10.0.0.5:8080",
            "10.0.0.5/admin",
            "10.0.0.0/24",
            "192.168.1.10-192.168.1.20",
            "010.000.000.005",
            "192.168.1",
            "10.0.0.x",
            "2001:db8::1",
            "fe80::1ff:fe23:4567:890a",
            "fe80::1%eth0",
            "2001:db8::/32",
            "[2001:db8::1]:8080",
            "::1",
            "::ffff:10.0.0.5",
            "2001:0db8:85a3:0000:0000:8a2e:0370:7334",
        ],
    );
    let c = run("Server (10.0.0.5), printer 10.0.0.6; gateway=10.0.0.1. Then fe80::1.");
    assert_eq!(
        c.text,
        "Server ([link removed]), printer [link removed]; gateway=[link removed]. Then [link removed]."
    );
}

#[test]
fn mail_addresses_go() {
    goes(
        PieceKind::Email,
        &[
            "orders@acme.pl",
            "jan.nowicki+shop@mail.acme.co.uk",
            "jan@acme",
            "jan@10.0.0.5",
            "mailto:orders@acme.pl",
            "zamówienia@żabka.pl",
        ],
    );
    let c = run("Mail <orders@acme.pl>, \"a@acme.pl\" or (b@acme.pl).");
    assert_eq!(
        c.text,
        "Mail <[e-mail removed]>, \"[e-mail removed]\" or ([e-mail removed])."
    );
}

#[test]
fn paths_go_with_the_rest_of_a_name_with_spaces() {
    goes(
        PieceKind::Path,
        &[
            r"D:\Clients\Contract Jan Kowalski 2026.docx",
            r"D:\Clients\umowa dla jan kowalski 2026.docx",
            r"C:\Users\Ada Smith\My Documents\price list.xlsx",
            r"\\nas01\Share Docs\Jan Kowalski\notes 1.txt",
            r"\\nas01\share",
            "D:/Clients/Contract Jan Kowalski 2026.docx",
            "/home/ada/Contract Jan Kowalski.pdf",
            "/Users/Ada Smith/work",
            "~/Clients/Jan Kowalski.pdf",
            r"%USERPROFILE%\Desktop\Jan Kowalski.pdf",
            r"%LOCALAPPDATA%\Acme\x.db",
            r"..\Clients\Jan.docx",
            r"shared\Jan Kowalski.docx",
            r"file:///c:/Clients/Jan Kowalski.docx",
            r"\\?\D:\Clients\Jan Kowalski.docx",
            r"D:\Clients\Jan Kowalski",
            r"D:\Clients\Kowalski & Syn",
        ],
    );
    // Quoted: exactly up to the closing quote, also over an apostrophe.
    for q in [("\"", "\""), ("'", "'"), ("`", "`"), ("“", "”"), ("(", ")")] {
        let c = run(&format!(
            "Open {}D:\\Clients\\O'Brien and sons{} first.",
            q.0, q.1
        ));
        assert_eq!(
            c.text,
            format!("Open {}[local path removed]{} first.", q.0, q.1)
        );
    }
    let c = run("From C:\\a b\\x.docx to \\\\nas\\c d\\y.docx, then stop.");
    assert_eq!(
        c.text,
        "From [local path removed] to [local path removed], then stop."
    );
}

#[test]
fn words_after_a_path_without_a_clear_end_are_shown() {
    let c = run(r"Save it in D:\my clients every day.");
    assert_eq!(c.text, "Save it in [local path removed] clients every day.");
    assert_eq!(pieces(&c.kept, PieceKind::Path), vec!["clients every day."]);
}

#[test]
fn names_go_as_whole_words_only() {
    let c = run(
        "ACME FOODS LTD and Acme Foods' site; ask Mark or mark nowak, then mark it done. Falcon, not falconry. żabka testowa.",
    );
    assert_eq!(
        c.text,
        "[company] and [company]' site; ask [name] or [name], then mark it done. [project], not falconry. [company]."
    );
    assert_eq!(
        pieces(&c.removed, PieceKind::Company),
        vec!["ACME FOODS LTD", "żabka testowa", "Acme Foods"]
    );
}

#[test]
fn ids_numbers_and_keys_go_and_a_key_is_never_repeated() {
    let c = run(
        "Task 6f9619ff-8b86-4d01-b42d-00cf4fc964ff. Call +48 601-234-567. Key x9Fq2LmZ7pR4tW8yK3vB, \
         card 00:1A:2B:3C:4D:5E, token ghp_abcdefghijklmnopqrstuvwxyz0123456789",
    );
    for gone in ["6f9619ff", "601", "x9Fq2", "1A:2B", "ghp_"] {
        assert!(!c.text.contains(gone), "{gone}: {}", c.text);
    }
    assert_eq!(pieces(&c.removed, PieceKind::Secret), vec![""]);
    assert_eq!(
        pieces(&c.removed, PieceKind::Number),
        vec!["+48 601-234-567"]
    );
}

#[test]
fn what_stays_but_may_be_private_is_shown() {
    for (kind, piece) in [
        (PieceKind::Company, "Acme"),
        (PieceKind::Company, "Żabka"),
        (PieceKind::Person, "Tomaszowi"),
        (PieceKind::Person, "Zielińskiego"),
        (PieceKind::FileName, "Nowicki.docx"),
        (PieceKind::FileName, "prices.xlsx"),
        (PieceKind::Address, "acme.warehouse"),
        (PieceKind::Email, "@acmefoods"),
        (PieceKind::Code, "SRV-ACME-01"),
        (PieceKind::Code, "INV-2026-17"),
        (PieceKind::Number, "60123456"),
    ] {
        let c = run(&format!("Use {piece} today."));
        assert_eq!(c.text, format!("Use {piece} today."));
        assert_eq!(pieces(&c.kept, kind), vec![piece], "{:?}", c.kept);
    }
}

#[test]
fn ordinary_job_text_is_left_alone() {
    for text in [
        "Review each change within 24 hours.\n- Keep 100% of tests passing (2024-2025).\n- Use the 3-step check, v1.2.3.",
        "Read and/or write, 24/7, e.g. in Node.js or ASP.NET; i.e. at 9:30 a.m. on 20.12.2026 or 2026-12-20.",
        "Use web.fetch and fs.read. Sprawdź m.in. ceny, itd. Ratio 3:1, 50 km/h, 3.5mm.",
        "Title: Baker; std::fs is Rust. Budget:2026.",
    ] {
        let c = run(text);
        assert_eq!(c.text, text);
        assert_eq!(c.removed, Vec::new());
    }
    for text in [
        "Review each change within 24 hours.\n- Use the 3-step check, v1.2.3 (2024-2025).",
        "Use web.fetch and fs.read in Node.js, e.g. on 20.12.2026.",
    ] {
        assert_eq!(run(text).kept, Vec::new(), "{text}");
    }
}

#[test]
fn odd_text_is_handled() {
    const PARTS: &[&str] = &[
        "", " ", "\n", "\\", "/", "//", ":", "::", "@", ".", "..", "%", "[", "]", "„", "”", "'",
        "—", "ż", "🦊", "C:\\", "\\\\", "acme.pl", "10.0.0.5", "a@b.pl", "::1", "x.docx", "Jan",
        "7", "+48", "?", "=", "~/",
    ];
    for a in PARTS {
        for b in PARTS {
            // No panic at any character boundary.
            run(&format!("{a}{b} then {b}{a}{b}. {a}"));
        }
    }
    for text in [
        "Zobacz acme.pl—sklep.acme.pl, a•acme.pl oraz **acme.pl**!",
        "Panel:crm.acme.local,10.0.0.5;jan@acme.pl|acme.com",
        "<a href='acme.pl/x'>acme.pl</a>",
    ] {
        let c = run(text);
        for gone in ["acme", "10.0"] {
            assert!(!c.text.contains(gone), "{gone}: {}", c.text);
        }
    }
}

#[test]
fn an_address_holding_a_secret_goes_out_whole() {
    let c = run(
        "Use acme.pl/find?customer=Nowak&token=ghp_0123456789abcdefABCDEF0123456789abcd today.",
    );
    assert_eq!(c.text, "Use [link removed] today.");
    assert_eq!(pieces(&c.removed, PieceKind::Secret), vec![""]);
    let address = pieces(&c.removed, PieceKind::Address);
    assert_eq!(address.len(), 1, "{:?}", c.removed);
    assert!(
        address[0].starts_with("acme.pl/find?customer=Nowak&"),
        "{address:?}"
    );
    assert!(address[0].ends_with(SECRET_REMOVED), "{address:?}");
    assert!(!address[0].contains("ghp_"), "{address:?}");
}

#[test]
fn a_secret_notice_is_never_cut_in_two() {
    for text in [
        "Key token=abc, ghp_0123456789abcdefABCDEF0123456789abcd here.",
        "See acme.pl?ghp_0123456789abcdefABCDEF0123456789abcd",
        "x\u{E000}y [secret removed] z",
    ] {
        let c = run(text);
        assert!(!c.text.contains('\u{E000}'), "{text}: {}", c.text);
        assert!(!c.text.contains("ghp_"), "{text}: {}", c.text);
        assert_eq!(
            c.text.matches("removed]").count(),
            c.text.matches('[').count(),
            "{text}: {}",
            c.text
        );
    }
}

#[test]
fn the_sentence_keeps_its_punctuation() {
    let c = run("See orders.acme.pl/admin, https://acme.pl/x. Or (acme.pl/y); fine.");
    assert_eq!(
        run("At [2001:db8::1]. Or 2001:db8::.").text,
        "At [link removed]. Or [link removed]."
    );
    assert_eq!(
        c.text,
        "See [link removed], [link removed]. Or ([link removed]); fine."
    );
    assert_eq!(
        pieces(&c.removed, PieceKind::Address),
        vec!["orders.acme.pl/admin", "https://acme.pl/x", "acme.pl/y"]
    );
}
