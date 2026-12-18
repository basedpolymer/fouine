//! ToolsListTests.swift : les quatre outils s'annoncent en lecture seule.
use crate::support::*;

#[test]
fn the_four_tools_all_announce_themselves_as_read_only() {
    let b = Bench::new(Fixture::default());
    let mut s = b.server();
    ask(&mut s, r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}}"#);
    let tools = ask(&mut s, r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#)["result"]["tools"].clone();
    assert_eq!(tools.as_array().unwrap().len(), 4);
    for t in tools.as_array().unwrap() {
        let a = &t["annotations"];
        assert!(a["readOnlyHint"] == true && a["destructiveHint"] == false && a["idempotentHint"] == true && a["openWorldHint"] == false, "{t}");
        assert_eq!(a["title"], t["title"], "le titre annoté est celui de l'outil");
    }
}
