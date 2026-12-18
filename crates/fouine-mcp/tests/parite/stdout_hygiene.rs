//! StdoutHygieneTests.swift : rien d'autre que le protocole n'atteint la sortie standard. Éprouvé
//! dans un processus à part, sur sa vraie sortie standard.
use fouine_mcp::wire::{guard_stdout, send};

#[test]
fn a_stray_print_never_reaches_the_mcp_stream() {
    if std::env::var_os("FOUINE_MCP_GUARD_CHILD").is_some() {
        let mut out = guard_stdout().unwrap();
        send(&mut out, r#"{"jsonrpc":"2.0","id":1,"result":{}}"#);
        println!("bruit — un print oublié");
        print!("bruit sans fin de ligne");
        // Une écriture brute sur le descripteur 1, comme une bibliothèque C le ferait.
        rustix::io::write(std::io::stdout(), b"bruit par le descripteur 1\n").unwrap();
        std::io::Write::flush(&mut std::io::stdout()).unwrap();
        send(&mut out, r#"{"jsonrpc":"2.0","id":2,"result":{}}"#);
        std::process::exit(0);
    }
    let o = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "stdout_hygiene::a_stray_print_never_reaches_the_mcp_stream", "--nocapture", "--test-threads", "1"])
        .env("FOUINE_MCP_GUARD_CHILD", "1").output().unwrap();
    let text = String::from_utf8(o.stdout).unwrap();
    assert!(o.status.success(), "{text}");
    assert!(!text.contains("bruit"), "du bruit a atteint le flux : {text}");
    // Ce que libtest écrit avant la garde (« running 1 test », le nom de l'essai) précède le JSON.
    let lines: Vec<serde_json::Value> = text.lines().filter_map(|l| l.find('{').map(|i| serde_json::from_str(&l[i..]).expect("du JSON"))).collect();
    assert_eq!(lines.iter().map(|l| l["id"].as_i64()).collect::<Vec<_>>(), [Some(1), Some(2)], "deux réponses, rien d'autre");
}

#[test]
fn the_guard_hands_back_a_separate_descriptor() {
    if std::env::var_os("FOUINE_MCP_GUARD_CHILD2").is_some() {
        use std::os::fd::AsRawFd;
        let out = guard_stdout().unwrap();
        assert_ne!(out.as_raw_fd(), 1);
        std::process::exit(0);
    }
    let o = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "stdout_hygiene::the_guard_hands_back_a_separate_descriptor", "--test-threads", "1"])
        .env("FOUINE_MCP_GUARD_CHILD2", "1").output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}
