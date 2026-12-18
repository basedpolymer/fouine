//! `DeepLinkTests.swift` : la grammaire du lien `fouine://`. L'aller-retour sur un chemin hostile
//! est ce qui compte : une citation collée dans un mémoire doit rouvrir la bonne page.
use super::*;
use crate::deeplink::{DeepLink, Target};
use std::path::Path;

fn open(target: Target, page: Option<u32>, query: Option<&str>, time: Option<u32>) -> DeepLink {
    DeepLink::Open { target, page, query: query.map(Into::into), time }
}
fn path(p: &str) -> Target { Target::Path(p.into()) }
fn page_link(p: &str, page: Option<u32>, query: Option<&str>, time: Option<u32>) -> String {
    open(path(p), page, query, time).to_string()
}

#[test]
fn a_hostile_path_survives_the_round_trip() {
    let p = "/Volumes/Disque Éxterne/Cours & TD/100% #2 c+d/rapport %.pdf";
    let url = page_link(p, Some(87), Some("electrolyse"), None);
    assert_eq!(DeepLink::parse(&url), Some(open(path(p), Some(87), Some("electrolyse"), None)));
    // Relisible tel quel par un autre programme : rien d'autre que de l'ASCII sûr.
    assert!(url.bytes().all(|b| b.is_ascii_graphic()), "{url}");
}

#[test]
fn the_query_text_survives_the_round_trip() {
    let q = "\"énergie libre\" & entropie";
    assert_eq!(DeepLink::parse(&page_link("/a/b.pdf", Some(3), Some(q), None)), Some(open(path("/a/b.pdf"), Some(3), Some(q), None)));
}

#[test]
fn a_page_is_optional() {
    let url = page_link("/a/b.pdf", None, None, None);
    assert!(!url.contains("page="));
    assert_eq!(DeepLink::parse(&url), Some(open(path("/a/b.pdf"), None, None, None)));
}

#[test]
fn the_document_form_survives_the_round_trip() {
    let url = DeepLink::open(None, 1329, Some(87)).to_string();
    assert_eq!(url, "fouine://open?doc=1329&page=87");
    assert_eq!(DeepLink::parse(&url), Some(open(Target::Doc(1329), Some(87), None, None)));
}

#[test]
fn a_moment_survives_the_round_trip() {
    let url = page_link("/a/cours.m4a", Some(2), None, Some(760));
    assert!(url.ends_with("&t=760"), "{url}");
    assert_eq!(DeepLink::parse(&url), Some(open(path("/a/cours.m4a"), Some(2), None, Some(760))));
}

#[test]
fn a_moment_is_optional() {
    let url = page_link("/a/b.pdf", Some(3), None, None);
    assert!(!url.contains("t="));
    assert_eq!(DeepLink::parse(&url), Some(open(path("/a/b.pdf"), Some(3), None, None)));
    // Le début d'un enregistrement s'écrit : « t=0 » veut dire quelque chose.
    assert!(page_link("/a/c.mp3", Some(1), None, Some(0)).contains("t=0"));
}

#[test]
fn an_unreadable_moment_is_ignored_but_keeps_the_link() {
    for raw in ["abc", "-30", "12.5", ""] {
        assert_eq!(DeepLink::parse(&format!("fouine://open?path=/a/b.mp3&page=1&t={raw}")),
                   Some(open(path("/a/b.mp3"), Some(1), None, None)), "t={raw}");
    }
}

#[test]
fn a_search_link_survives_the_round_trip() {
    let url = DeepLink::Search { query: "polymère réticulé".into() }.to_string();
    assert_eq!(DeepLink::parse(&url), Some(DeepLink::Search { query: "polymère réticulé".into() }));
}

#[test]
fn a_foreign_scheme_is_refused() {
    assert_eq!(DeepLink::parse("https://open?path=/a&page=1"), None);
    assert_eq!(DeepLink::parse("file:///a/b.pdf"), None);
}

#[test]
fn an_unknown_host_is_refused() { assert_eq!(DeepLink::parse("fouine://index?path=/a"), None); }

#[test]
fn page_zero_is_refused() {
    assert_eq!(DeepLink::parse("fouine://open?path=/a/b.pdf&page=0"), None);
    assert_eq!(DeepLink::parse("fouine://open?path=/a/b.pdf&page=-3"), None);
}

#[test]
fn a_non_integer_document_is_refused() {
    assert_eq!(DeepLink::parse("fouine://open?doc=abc&page=1"), None);
    assert_eq!(DeepLink::parse("fouine://open?doc=1.5"), None);
}

#[test]
fn a_relative_path_is_refused() { assert_eq!(DeepLink::parse("fouine://open?path=Users/moi/a.pdf"), None); }

#[test]
fn an_open_link_without_a_target_is_refused() { assert_eq!(DeepLink::parse("fouine://open?page=4"), None); }

#[test]
fn a_search_without_text_is_refused() {
    assert_eq!(DeepLink::parse("fouine://search"), None);
    assert_eq!(DeepLink::parse("fouine://search?q=%20%20"), None);
}

#[test]
fn the_absolute_path_wins_when_it_is_known() {
    let url = DeepLink::open(Some(Path::new("/Users/moi/cours.pdf")), 12, Some(4)).to_string();
    assert_eq!(DeepLink::parse(&url), Some(open(path("/Users/moi/cours.pdf"), Some(4), None, None)));
}

#[test]
fn the_document_form_is_the_fallback() {
    // Volume démonté : un lien qui vaut sur cette machine plutôt que pas de lien.
    assert_eq!(DeepLink::parse(&DeepLink::open(None, 12, Some(4)).to_string()), Some(open(Target::Doc(12), Some(4), None, None)));
}

#[test]
fn a_relative_path_is_treated_as_unknown() {
    let url = DeepLink::open(Some(Path::new("Users/moi/cours.pdf")), 12, Some(4)).to_string();
    assert_eq!(DeepLink::parse(&url), Some(open(Target::Doc(12), Some(4), None, None)));
}

/// Le trajet inverse sur un vrai volume : le document est enregistré comme le fait le parcours
/// (volume + chemin relatif), puis retrouvé par son seul chemin absolu.
#[test]
fn a_document_is_found_back_from_its_absolute_path() {
    let db = db();
    let file = db.dir.path().join("cours & TD/100% #2.pdf");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "essai").unwrap();
    let r = crate::volumes::resolve(&file).unwrap();
    let id = db.upsert_doc(&DocRecord { vol_uuid: r.volume.uuid.clone(), rel_path: r.rel_path.clone(), ext: "pdf".into(),
                                        top_folder: "Essai".into(), size: 5, ..testing::record("x.pdf") }).unwrap();
    assert_eq!(db.doc_id_for_path(&file).unwrap(), Some(id));
    let url = DeepLink::open(Some(&file), id, Some(3)).to_string();
    let Some(DeepLink::Open { target: Target::Path(p), .. }) = DeepLink::parse(&url) else { panic!("le lien devait porter le chemin : {url}") };
    assert_eq!(db.doc_id_for_path(Path::new(&p)).unwrap(), Some(id));
}

#[test]
fn an_unknown_absolute_path_resolves_to_nothing() {
    let db = db();
    assert_eq!(db.doc_id_for_path(&db.dir.path().join("absent.pdf")).unwrap(), None);
}
