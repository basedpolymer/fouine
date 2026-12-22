use super::*;
use crate::query::explain::{self, Evidence, Explanation};
use crate::query::{FacetKey, parser};
use crate::store::testing;

fn both(input: &str) -> SearchQuery { SearchQuery { bilingual: true, ..parser::query(input).unwrap() } }
fn also(input: &str) -> Vec<(String, String)> {
    let q = both(input);
    q.prepared().also.as_ref().map(|a| a.translations()).unwrap_or_default().into_iter().map(|t| (t.typed, t.also.join(" / "))).collect()
}
fn fts(input: &str) -> String { both(input).prepared().also.as_ref().map(|a| a.fts.clone()).unwrap_or_default() }
fn pair(a: &str, b: &str) -> (String, String) { (a.into(), b.into()) }

#[test]
fn le_terme_le_plus_long_dans_les_deux_sens() {
    assert_eq!(also("transition vitreuse"), [pair("transition vitreuse", "glass transition")]);
    assert_eq!(also("Transitions vitreuses"), [pair("Transitions vitreuses", "glass transition")]);
    assert_eq!(also("glass transitions"), [pair("glass transitions", "transition vitreuse")]);
    assert_eq!(also("équation d'état de l’azote"), [pair("équation état", "equation of state"), pair("azote", "nitrogen")]);
    assert_eq!(also("electrolysis"), [pair("electrolysis", "électrolyse")]);
    assert_eq!(also("hydrolyses"), [pair("hydrolyses", "hydrolysis")]);
    // Un mot qui se dit pareil n'est pas une traduction, mais reste exigé.
    assert_eq!(also("gonflement hydrogels"), [pair("gonflement", "swelling")]);
    assert!(also("hydrogel").is_empty() && fts("gonflement hydrogels").contains("hydrogel"));
}

#[test]
fn ce_qui_n_a_pas_de_traduction_reste_exige_sauf_les_mots_outils() {
    assert_eq!(fts("rôle de l'hydrolyse du polyester"), "(\"role\" OR \"roles\") AND (\"hydrolysis\" OR \"hydrolyses\") AND (\"polyester\" OR \"polyesters\")");
    assert_eq!(fts("transition vitreuse"), "(\"glass transition\" OR \"glass transitions\")");
    assert_eq!(fts("equation of state"), "(\"equation d etat\" OR \"equations d etat\")");
}

#[test]
fn guillemets_prefixe_et_proximite_ne_se_traduisent_pas() {
    for q in ["\"transition vitreuse\"", "polymère*", "pres:5 azote polymère", "azote \"énergie libre\"", "nom:azote", "xyzzy", "azote spectro*"] {
        assert!(also(q).is_empty(), "{q}");
    }
    // Une exclusion et un filtre, eux, valent pour les deux moitiés.
    let q = both("azote -polymères ext:pdf");
    let half = q.prepared().other_half().unwrap();
    assert_eq!((half.negative.as_deref(), half.exts.len()), (Some("(\"polymères\" OR \"polymere\")"), 1));
    assert!(SearchQuery { bilingual: false, ..both("azote") }.prepared().also.is_none());
}

#[test]
fn les_deux_langues_se_classent_et_comptent_ensemble() {
    let db = testing::db();
    let fr = db.doc("cours.pdf", &["La transition vitreuse.", "La transition vitreuse des verres.", "Rien."]);
    let en = db.doc("book.pdf", &["The glass transition.", "Glass transitions of polymers.", "Nothing.", "Another glass transition."]);
    let q = both("transition vitreuse");
    let r = db.search(&q).unwrap();
    assert_eq!((r.total_pages, r.total_docs), (5, 2));
    let mut found: Vec<_> = r.hits.iter().map(|h| (h.doc_id, h.page, h.translated)).collect();
    found.sort_unstable();
    assert_eq!(found, [(fr, 1, false), (fr, 2, false), (en, 1, true), (en, 2, true), (en, 4, true)]);
    assert!(r.hits.iter().all(|h| h.snippet.contains('«')), "{:?}", r.hits);
    assert_eq!(r.translations, [Translation { typed: "transition vitreuse".into(), also: vec!["glass transition".into()] }]);
    // Les tranches se suivent sans trou ni doublon.
    let paged: Vec<_> = (0..5).flat_map(|offset| db.search(&SearchQuery { offset, limit: 1, ..q.clone() }).unwrap().hits).map(|h| (h.doc_id, h.page)).collect();
    assert_eq!(paged, r.hits.iter().map(|h| (h.doc_id, h.page)).collect::<Vec<_>>());
    // Facettes, comptes, carte du livre et surlignage : la requête rendue comme la requête tapée.
    let widened = r.widened.unwrap();
    for asked in [&q, &*widened] {
        assert_eq!(db.facets(asked, FacetKey::Ext).unwrap(), [("pdf".to_owned(), 5)]);
        assert_eq!(db.matched_page_counts(asked).unwrap()[&en], 3);
        assert_eq!(db.matched_pages(asked, en).unwrap(), [1, 2, 4]);
        assert_eq!(db.marked_forms(asked, en, &[1, 2]).unwrap(), ["glass transition", "glass transitions"]);
    }
    // Un filtre changé sur la requête rendue vaut pour les deux langues.
    assert_eq!(db.counts(&SearchQuery { exts: vec!["md".into()], ..*widened.clone() }, &[]).unwrap().1.len(), 0);
    let off = db.search(&SearchQuery { bilingual: false, ..*widened }).unwrap();
    assert_eq!((off.total_pages, off.translations.len(), off.widened.is_none()), (2, 0, true));
}

/// La langue tapée n'a pas de priorité : la page qui en traite passe devant celle qui la cite.
#[test]
fn la_meilleure_page_vient_d_abord_dans_les_deux_langues() {
    let db = testing::db();
    let filler = "on note la valeur dans le tableau et on passe a la suite du travail avec les autres".repeat(4);
    db.doc("cours.pdf", &[&format!("{filler} transition vitreuse {filler}")]);
    let en = db.doc("book.pdf", &["The glass transition\nThe glass transition of a polymer is the temperature at which it stops being a glass and is soft."]);
    assert_eq!(db.search(&both("transition vitreuse")).unwrap().hits[0].doc_id, en);
}

#[test]
fn une_page_dans_les_deux_langues_ne_vient_qu_une_fois() {
    let db = testing::db();
    let id = db.doc("resume.pdf", &["Résumé : la cristallisation. Abstract: crystallization.", "Crystallisation of ice."]);
    let r = db.search(&both("cristallisation")).unwrap();
    let mut found: Vec<_> = r.hits.iter().map(|h| (h.doc_id, h.page, h.translated)).collect();
    found.sort_unstable();
    assert_eq!(found, [(id, 1, false), (id, 2, true)]);
    assert_eq!(r.total_pages, 2);
}

#[test]
fn peu_de_pages_les_deux_langues_se_relachent() {
    let db = testing::db();
    let id = db.doc("book.pdf", &["Hydrolysis of polyester fibres: the role of ageing.", "Nitrogen."]);
    let r = db.search(&both("rôle de l'eau dans l'hydrolyse du polyester")).unwrap();
    assert_eq!(r.hits.iter().map(|h| (h.doc_id, h.page)).collect::<Vec<_>>(), [(id, 1)]);
    assert!(r.quorum && r.widened.unwrap().also.is_some());
}

#[test]
fn le_pourquoi_dit_la_traduction() {
    let q = both("transition vitreuse polyester").prepared().into_owned();
    let say = |page: &str, translated| explain::explain_in(&q, &explain::words_of("transition vitreuse polyester"), page, 0, Evidence::WholePage, translated);
    let found = |missing: &[&str]| Some(Explanation::Translated {
        terms: vec![Translation { typed: "transition vitreuse".into(), also: vec!["glass transition".into()] }], missing: missing.iter().map(|m| m.to_string()).collect() });
    assert_eq!(say("Glass transitions of polyester.", None), found(&[]));
    assert_eq!(say("The glass transition.", None), found(&["polyester"]));
    assert!(matches!(say("La transition vitreuse du polyester (glass transition).", None), Some(Explanation::Exact { .. })));
    assert_eq!(found(&["polyester"]).unwrap().json(false).to_string(),
               r#"{"kind":"translated","typed":"transition vitreuse","found":"glass transition","terms_missing":["polyester"]}"#);
}

#[test]
fn un_accent_tape_est_du_francais() {
    assert!(also("adhésion").is_empty(), "{:?}", also("adhésion"));
    assert_eq!(also("adhesion"), [pair("adhesion", "adhérence")]);
    assert_eq!(also("Poincaré conjecture"), [pair("Poincaré conjecture", "conjecture de Poincaré")]);
    assert_eq!(also("adhésion des polymères"), [pair("polymères", "polymer")]);
}

#[test]
fn le_vocabulaire_des_polymeres_et_des_materiaux() {
    for (typed, wanted) in [("module élastique", "elastic modulus"), ("module de perte", "loss modulus"), ("recuit", "annealing"), ("trempe", "quenching"),
                            ("indice de polydispersité", "polydispersity index"), ("strain", "déformation"), ("rupture fragile", "brittle fracture"), ("loyer", "rent"),
                            ("prise de muscle", "muscle gain"), ("équilibre acide-base", "acid-base equilibrium"), ("masse molaire en nombre", "number-average molar mass")] {
        let got = also(typed);
        assert!(got.len() == 1 && got[0].1.split(" / ").any(|x| x == wanted), "{typed} {got:?}");
    }
    // Une « strain » de bactérie n'est pas une déformation : le français ne la cherche pas.
    assert!(also("déformation").is_empty(), "{:?}", also("déformation"));
}

/// Soixante termes et ce qu'ils doivent chercher dans l'autre langue.
const PAIRS: &str = "transition vitreuse=glass transition;azote=nitrogen;polymère=polymer;cristallisation=crystallization;\
enthalpie de fusion=enthalpy of fusion;masse molaire=molar mass;poids moléculaire=molecular weight;module de Young=Young's modulus;\
tension superficielle=surface tension;réticulation=crosslinking;séparation de phase=phase separation;densité=density;\
chromatographie en phase gazeuse=gas chromatography;résonance magnétique nucléaire=nuclear magnetic resonance;\
diffraction des rayons X=X-ray diffraction;acide aminé=amino acid;acide gras=fatty acid;fibre alimentaire=dietary fiber;\
perte de poids=weight loss;muscle squelettique=skeletal muscle;tension artérielle=blood pressure;énergie d'activation=activation energy;\
transfert de chaleur=heat transfer;mécanique des fluides=fluid mechanics;viscosité=viscosity;gonflement=swelling;caoutchouc=rubber;\
acier=steel;verre=glass;eau=water;chaleur=heat;hydrolyse=hydrolysis;fluage=creep;tensioactif=surfactant;entropie=entropy;\
énergie libre=free energy;liaison hydrogène=hydrogen bond;champ magnétique=magnetic field;degré de polymérisation=degree of polymerization;\
rayon de giration=radius of gyration;marche aléatoire=random walk;équation différentielle=differential equation;valeur propre=eigenvalue;\
espace vectoriel=vector space;écart-type=standard deviation;loi normale=normal distribution;mouvement brownien=Brownian motion;\
glass transition=transition vitreuse;amino acid=acide aminé;crosslinking=réticulation;swelling=gonflement;light scattering=diffusion de la lumière;\
neutron scattering=diffusion des neutrons;melting point=point de fusion;block copolymer=copolymère à blocs;heat transfer=transfert de chaleur;\
machine learning=apprentissage automatique;climate change=changement climatique;boiling=ébullition;partial differential equation=équation aux dérivées partielles";

/// Quarante pièges : mots courants, faux amis, mots à deux sens. Se taire vaut mieux que se tromper.
const TRAPS: &str = "pain;son;but;or;main;coin;four;court;rate;chair;lead;plomb;lie;fin;pour;mine;tour;sale;port;date;\
actuellement;éventuellement;librairie;location;sensible;déception;figure;page;table;state;order;field;power;yield;spring;well;can;\
par exemple;en effet;at least";

#[test]
fn soixante_termes_et_quarante_pieges() {
    let (pairs, traps): (Vec<_>, Vec<_>) = (PAIRS.split(';').map(|l| l.split_once('=').unwrap()).collect(), TRAPS.split(';').collect());
    assert_eq!((pairs.len(), traps.len()), (60, 40));
    let wrong: Vec<_> = pairs.iter().filter(|(typed, wanted)| {
        !matches!(&also(typed)[..], [(t, a)] if t.split_whitespace().next() == typed.split_whitespace().next() && a.split(" / ").any(|x| x == *wanted))
    }).map(|(t, _)| (*t, also(t))).collect();
    assert!(wrong.is_empty(), "{wrong:?}");
    let caught: Vec<_> = traps.iter().filter(|t| !also(t).is_empty()).map(|t| (*t, also(t))).collect();
    assert!(caught.is_empty(), "{caught:?}");
}

/// « de » et « dans » ne noircissent pas la page ; seuls, ils se cherchent et se montrent.
#[test]
fn les_mots_de_liaison_ne_se_surlignent_pas() {
    let db = testing::db();
    let d = db.doc("a.pdf", &["Le role de l'eau dans l'hydrolyse. La vitamine D de synthese."]);
    let forms = |typed: &str| { let mut f = db.marked_forms(&parser::query(typed).unwrap(), d, &[1]).unwrap(); f.sort(); f };
    assert_eq!(forms("rôle de l'eau dans l'hydrolyse"), ["eau", "hydrolyse", "role"]);
    assert_eq!(forms("vitamine D"), ["d", "vitamine"]);
    assert_eq!(forms("dans"), ["dans"]);
}

/// Dix pages dans l'autre langue ne font pas taire ce que le quorum trouve dans la langue tapée.
#[test]
fn l_autre_langue_n_eteint_pas_le_quorum_de_la_langue_tapee() {
    let db = testing::db();
    let fr = db.doc("cours.pdf", &["hydrolyse du polyester", "polyester et vieillissement", "hydrolyse et vieillissement"]);
    db.doc("book.pdf", &["hydrolysis of polyester, ageing"; 12]);
    let q = |bilingual| SearchQuery { bilingual, ..parser::query("hydrolyse polyester vieillissement").unwrap() };
    let pages = |r: &crate::SearchResults| r.hits.iter().filter(|h| h.doc_id == fr).count();
    assert_eq!(pages(&db.search(&q(false)).unwrap()), 3);
    let both = db.search(&q(true)).unwrap();
    assert_eq!((pages(&both), both.total_pages, both.quorum), (3, 15, true));
    let mut paged: Vec<_> = (0..5).flat_map(|n| db.search(&SearchQuery { offset: n * 3, limit: 3, ..q(true) }).unwrap().hits).map(|h| (h.doc_id, h.page)).collect();
    paged.sort_unstable();
    paged.dedup();
    assert_eq!(paged.len(), 15);
}
