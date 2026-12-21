//! Repris de `AgentStateMachineTests`, `HealthBannerModelTests`, `IndexStatusTests`,
//! `IndexCountsRefreshTests` : ce qui y a un sens sous Linux.
use super::*;
use fouine_core::LockHolder;

fn qui(role: LockRole, pid: i32) -> LockHolder { LockHolder::parse(&format!("fouine-lock 1 pid={pid} role={}", role.name())).unwrap() }
fn tenu(role: LockRole, pid: i32) -> LockStatus { LockStatus::Held(qui(role, pid)) }
fn d(nom: &str, souci: Option<Souci>) -> (String, Option<Souci>) { (nom.into(), souci) }
const MOI: i32 = 4242;

fn entree<'a>(sante: &'a Sante, dossiers: &'a [(String, Option<Souci>)]) -> Entree<'a> {
    Entree { lu: true, dossiers, erreur_dossiers: false, passe: None, sante, auto: false, demon: None, a_lire: 0, scans: 0, sans_lecteur: false, derniere: None }
}
fn bien() -> Sante { sante(Automatique::Eteinte, &LockStatus::Free, &[d("Livres", None)], MOI) }
fn demon(phase: Phase, done: usize, total: usize, pass: Option<u64>) -> Status { Status { phase, done, total, pass, detail: "Cours.pdf".into(), ..Default::default() } }

// La mise à jour automatique

#[test]
fn un_service_allume_qui_ne_repond_pas() {
    // Allumé il y a 30 s : il démarre ; il y a 6 min, ou on ne sait quand : il se tait.
    assert_eq!(automatique(Service::Active, false, Some(30.)), Automatique::Demarre);
    assert_eq!(automatique(Service::Active, false, Some(360.)), Automatique::Muette);
    assert_eq!(automatique(Service::Active, false, None), Automatique::Muette);
}
#[test]
fn ce_qui_repond_marche_et_ce_qui_est_eteint_l_est() {
    assert_eq!(automatique(Service::Active, true, None), Automatique::Marche);
    // Un démon lancé à la main, sans service.
    assert_eq!(automatique(Service::Absent, true, None), Automatique::Marche);
    assert_eq!(automatique(Service::Desactive, false, Some(10.)), Automatique::Eteinte);
    assert_eq!(automatique(Service::Absent, false, None), Automatique::Eteinte);
    assert_eq!(automatique(Service::Inconnu, false, None), Automatique::Inconnue);
}

// La santé

#[test]
fn tout_va_bien_sans_bouton() {
    let s = sante(Automatique::Marche, &LockStatus::Free, &[d("Livres", None)], MOI);
    assert!(s.tout_va_bien());
    assert!(s.a_montrer().is_empty());
    assert_eq!(s.pire(), Gravite::Vert);
}
#[test]
fn un_index_qui_s_ecrit_est_une_activite_normale() {
    let s = sante(Automatique::Marche, &tenu(LockRole::Cli, 1), &[d("Livres", None)], MOI);
    assert_eq!((s.index.gravite, s.index.geste), (Gravite::Vert, None));
    assert_eq!(s.index.message, Message::IndexEcrit { par: LockRole::Cli, moi: false });
    // Sa propre écriture se reconnaît au pid, pas au rôle : une seconde fenêtre aurait le même rôle.
    assert_eq!(sante(Automatique::Marche, &tenu(LockRole::App, MOI), &[], MOI).index.message, Message::IndexEcrit { par: LockRole::App, moi: true });
    assert_eq!(sante(Automatique::Marche, &tenu(LockRole::App, 7), &[], MOI).index.message, Message::IndexEcrit { par: LockRole::App, moi: false });
    // Un verrou abandonné par un mort se reprend tout seul : vert, sans « Réessayer ».
    let mort = LockStatus::Stale(qui(LockRole::Cli, 9));
    assert_eq!(sante(Automatique::Marche, &mort, &[], MOI).index, Ligne { gravite: Gravite::Vert, message: Message::IndexLibre, geste: None });
}
#[test]
fn les_etats_du_service() {
    let a = |x| sante(x, &LockStatus::Free, &[], MOI).auto;
    assert_eq!(a(Automatique::Muette), Ligne { gravite: Gravite::Orange, message: Message::AutoMuette, geste: Some(Geste::Relancer) });
    // Éteinte, c'est un choix : vert.
    assert_eq!(a(Automatique::Eteinte).gravite, Gravite::Vert);
    assert_eq!((a(Automatique::Inconnue).gravite, a(Automatique::Inconnue).geste), (Gravite::Vert, None));
}
#[test]
fn les_dossiers() {
    let r = |v: &[(String, Option<Souci>)]| sante(Automatique::Marche, &LockStatus::Free, v, MOI).dossiers;
    assert_eq!(r(&[]), Ligne { gravite: Gravite::Vert, message: Message::AucunDossier, geste: Some(Geste::AjouterDossier) });
    assert_eq!(r(&[d("A", None), d("Clé", Some(Souci::Debranche))]).message, Message::Debranche("Clé".into()));
    // Le disque débranché passe devant : le brancher règle souvent le reste.
    assert_eq!(r(&[d("A", Some(Souci::Illisible)), d("B", Some(Souci::Debranche))]).message, Message::Debranche("B".into()));
    assert_eq!(r(&[d("A", Some(Souci::Illisible)), d("B", Some(Souci::Introuvable))]).message, Message::Introuvable("B".into()));
    assert_eq!(r(&[d("A", Some(Souci::Illisible))]).geste, Some(Geste::Reverifier));
}
#[test]
fn aucune_situation_n_est_rouge() {
    for a in [Automatique::Eteinte, Automatique::Demarre, Automatique::Marche, Automatique::Muette, Automatique::Inconnue] {
        for v in [vec![], vec![d("A", Some(Souci::Debranche))], vec![d("A", Some(Souci::Illisible))]] {
            assert!(sante(a, &tenu(LockRole::Cli, 1), &v, MOI).pire() <= Gravite::Orange);
        }
    }
}
#[test]
fn une_ligne_verte_qui_propose_un_geste_se_montre_seule() {
    let s = sante(Automatique::Marche, &LockStatus::Free, &[], MOI);
    assert!(!s.tout_va_bien());
    assert_eq!(s.a_montrer().len(), 1);
    assert_eq!(s.a_montrer()[0].message, Message::AucunDossier);
    // Orange : les trois lignes restent.
    assert_eq!(sante(Automatique::Muette, &LockStatus::Free, &[d("A", None)], MOI).a_montrer().len(), 3);
}

// L'état de l'index

#[test]
fn rien_n_est_dit_avant_la_premiere_lecture() {
    let s = bien();
    let e = Entree { lu: false, ..entree(&s, &[]) };
    assert_eq!(statut(&e), Statut::Verification);
    assert_eq!(statut(&e).geste(), None);
}
#[test]
fn sans_dossier_on_propose_d_en_ajouter() {
    let s = bien();
    assert_eq!(statut(&entree(&s, &[])), Statut::AucunDossier);
    assert_eq!(statut(&entree(&s, &[])).geste(), Some(Geste::AjouterDossier));
}
#[test]
fn des_dossiers_illisibles_c_est_verification_pas_a_jour() {
    let (s, v) = (bien(), [d("Livres", None)]);
    assert_eq!(statut(&Entree { erreur_dossiers: true, ..entree(&s, &v) }), Statut::Verification);
    assert_eq!(statut(&Entree { erreur_dossiers: true, ..entree(&s, &[]) }), Statut::Verification);
}
#[test]
fn la_passe_de_l_application_passe_avant_tout_et_s_arrete() {
    let v = [d("Livres", Some(Souci::Debranche))];
    let s = sante(Automatique::Muette, &LockStatus::Free, &v, MOI);
    let a = Avancement { etape: Etape::Lecture, fait: 12, total: 40 };
    let st = statut(&Entree { passe: Some((a, false)), ..entree(&s, &v) });
    assert_eq!(st, Statut::Travail { activite: Activite::MiseAJour, progres: Some(Progres { fait: 12, total: 40 }), detail: None, arretable: true });
    assert_eq!(st.geste(), Some(Geste::Arreter));
    // L'arrêt demandé : plus de geste, la passe finit son document.
    assert_eq!(statut(&Entree { passe: Some((a, true)), ..entree(&s, &v) }).geste(), None);
}
#[test]
fn un_dossier_illisible_vient_avant_le_reste_avec_son_geste() {
    let v = [d("Livres", Some(Souci::Introuvable))];
    let s = sante(Automatique::Muette, &LockStatus::Free, &v, MOI);
    let st = statut(&entree(&s, &v));
    assert_eq!(st, Statut::Attention(Attention::Introuvable("Livres".into())));
    assert_eq!(st.geste(), Some(Geste::Reverifier));
    let s = sante(Automatique::Muette, &LockStatus::Free, &[d("A", None)], MOI);
    assert_eq!(statut(&entree(&s, &[d("A", None)])).geste(), Some(Geste::Relancer));
}
#[test]
fn les_phases_du_demon() {
    let (s, v) = (bien(), [d("Livres", None)]);
    let st = |x: &Status| statut(&Entree { demon: Some(x), auto: true, ..entree(&s, &v) });
    assert_eq!(st(&demon(Phase::Extract, 3, 10, Some(2))), Statut::Travail { activite: Activite::MiseAJour, progres: Some(Progres { fait: 3, total: 10 }), detail: Some("Cours.pdf".into()), arretable: true });
    // Ses passes automatiques ne s'arrêtent pas d'ici, et un parcours sans rien à lire ne se montre pas.
    assert_eq!(st(&demon(Phase::Extract, 3, 10, None)).geste(), None);
    assert!(matches!(st(&demon(Phase::Crawl, 0, 0, None)), Statut::Repos { auto: true, .. }));
    assert!(matches!(st(&demon(Phase::Waiting, 0, 0, None)), Statut::Travail { activite: Activite::Ailleurs, .. }));
    // Les scans qui attendent un ordinateur libre : l'état ordinaire d'une machine qui sert.
    let scans = Status { ocr_queue: 270, detail: "OCR waiting — the computer is in use".into(), ..demon(Phase::Waiting, 0, 0, None) };
    assert_eq!(titre(&st(&scans)), "Up to date — 270 scanned pages to read");
    assert!(matches!(st(&demon(Phase::Idle, 0, 0, None)), Statut::Repos { auto: true, .. }));
    // L'avancement ne dépasse jamais le total.
    assert_eq!(st(&demon(Phase::Extract, 12, 10, None)), Statut::Travail { activite: Activite::MiseAJour, progres: Some(Progres { fait: 10, total: 10 }), detail: Some("Cours.pdf".into()), arretable: false });
}
#[test]
fn le_compte_des_scans_le_plus_frais() {
    let (s, v) = (bien(), [d("Livres", None)]);
    let x = Status { ocr_queue: 40, ..demon(Phase::Idle, 0, 0, None) };
    assert_eq!(statut(&Entree { demon: Some(&x), scans: 12, ..entree(&s, &v) }), Statut::Repos { auto: true, a_lire: 0, scans: 40, derniere: None, lire: true });
}
#[test]
fn l_age_dit_est_celui_du_dernier_document() {
    let (s, v) = (bien(), [d("Livres", None)]);
    let x = demon(Phase::Idle, 0, 0, None);
    let st = statut(&Entree { demon: Some(&x), derniere: Some(1000.), ..entree(&s, &v) });
    assert_eq!(detail(&st, 1000. + 600.).as_deref(), Some(t!("Updated {age} ago", age = age(600.)).as_str()));
}
#[test]
fn a_la_main_on_propose_de_mettre_a_jour() {
    let (s, v) = (bien(), [d("Livres", None)]);
    let st = statut(&entree(&s, &v));
    assert_eq!(st, Statut::Repos { auto: false, a_lire: 0, scans: 0, derniere: None, lire: false });
    assert_eq!(st.geste(), Some(Geste::MettreAJour));
    assert_eq!(statut(&Entree { auto: true, ..entree(&s, &v) }).geste(), None);
}
#[test]
fn la_commande_qui_ecrit_travaille_sans_geste() {
    let v = [d("Livres", None)];
    let s = sante(Automatique::Eteinte, &tenu(LockRole::Cli, 1), &v, MOI);
    assert_eq!(statut(&entree(&s, &v)), Statut::Travail { activite: Activite::Ailleurs, progres: None, detail: None, arretable: false });
    // Sa propre écriture n'est pas celle d'un autre.
    let s = sante(Automatique::Eteinte, &tenu(LockRole::App, MOI), &v, MOI);
    assert!(matches!(statut(&entree(&s, &v)), Statut::Repos { .. }));
    // Le démon qui tient l'index sans dire ce qu'il fait : il travaille.
    let s = sante(Automatique::Inconnue, &tenu(LockRole::Daemon, 1), &v, MOI);
    assert!(matches!(statut(&entree(&s, &v)), Statut::Travail { activite: Activite::MiseAJour, .. }));
}
#[test]
fn trois_familles_d_icone() {
    assert_eq!(Statut::Verification.famille(), Famille::Calme);
    assert_eq!(Statut::Attention(Attention::AutoMuette).famille(), Famille::Attention);
    assert_eq!(Statut::Travail { activite: Activite::Ailleurs, progres: None, detail: None, arretable: false }.famille(), Famille::Travail);
}

// Les phrases

#[test]
fn les_phrases_parlent_a_tout_le_monde() {
    let statuts = [Statut::Verification, Statut::AucunDossier, Statut::Attention(Attention::Debranche("D".into())), Statut::Attention(Attention::Introuvable("D".into())),
        Statut::Attention(Attention::Illisible("D".into())), Statut::Attention(Attention::AutoMuette),
        Statut::Travail { activite: Activite::Ailleurs, progres: None, detail: None, arretable: false }, Statut::Repos { auto: true, a_lire: 0, scans: 3, derniere: None, lire: false },
        Statut::Repos { auto: false, a_lire: 0, scans: 0, derniere: Some(0.), lire: false }];
    for s in statuts {
        for p in std::iter::once(titre(&s)).chain(detail(&s, 100.)) {
            for mot in ["lock", "pid", "daemon", "socket", "queue", "agent"] { assert!(!p.to_lowercase().contains(mot), "« {mot} » dans « {p} »"); }
        }
    }
}
#[test]
fn l_age_sans_secondes() {
    assert_eq!(age(10.), t!("a moment"));
    assert_eq!(age(600.), t!("{min} min", min = 10));
    assert_eq!(age(7_200.), t!("{h} h", h = 2));
    assert_eq!(age(3. * 86_400.), tn!(3, "{n} day", "{n} days"));
}

// Le temps qui reste (le Swift : les quatre essais de l'estimateur, et les chiffres ronds)

#[test]
fn l_estimateur_veut_deux_points_et_un_vrai_progres() {
    let mut e = Estimateur::default();
    assert_eq!(e.reste(), None);
    e.observe("ocr", 10, 1_010, 0.);
    assert_eq!(e.reste(), None, "un seul point");
    e.observe("ocr", 10, 1_010, 50.);
    assert_eq!(e.reste(), None, "aucun progrès");
    e.observe("ocr", 110, 1_010, 100.);
    // 100 documents en 100 s : 900 restants, 900 s.
    assert!((e.reste().unwrap() - 900.).abs() < 1.);
}

#[test]
fn l_estimateur_repart_quand_l_etape_ou_le_total_change() {
    let mut e = Estimateur::default();
    e.observe("ocr", 0, 100, 0.);
    e.observe("ocr", 50, 100, 50.);
    assert!(e.reste().is_some());
    e.observe("lecture", 1, 20, 60.);
    assert_eq!(e.reste(), None, "nouvelle étape : le débit repart de zéro");
    e.observe("lecture", 3, 20, 80.);
    assert!(e.reste().is_some());
    e.observe("lecture", 3, 40, 90.);
    assert_eq!(e.reste(), None, "nouveau total : de même");
    e.observe("lecture", 9, 40, 100.);
    e.observe("lecture", 2, 40, 110.);
    assert_eq!(e.reste(), None, "un compte qui recule : une autre passe");
}

#[test]
fn l_estimateur_ignore_un_debit_absurde_et_glisse() {
    let mut e = Estimateur::default();
    e.observe("ocr", 0, 100_000, 0.);
    e.observe("ocr", 1, 100_000, 7_200.);
    assert_eq!(e.reste(), None, "un document en deux heures ne projette rien d'utile");
    let mut e = Estimateur::default();
    // Lent il y a longtemps, rapide depuis peu : la fenêtre de dix minutes ne garde que le récent.
    for (fait, quand) in [(0, 0.), (10, 1_000.), (20, 2_500.), (520, 3_000.)] { e.observe("ocr", fait, 10_000, quand); }
    assert!((e.reste().unwrap() - 9_480.).abs() < 1.);
}

#[test]
fn le_temps_qui_reste_en_chiffres_ronds() {
    assert_eq!(reste(30.), t!("less than two minutes left"));
    assert_eq!(reste(25. * 60.), t!("about {min} min left", min = 25));
    assert_eq!(reste(2.4 * 3_600.), t!("about {h} h left", h = 2));
    assert_eq!(reste(3. * 86_400.), tn!(3, "about {n} day left", "about {n} days left"));
}

// La place

#[test]
fn le_disque_ne_se_dit_que_quand_la_place_manque() {
    assert_eq!(Place::de(None, 1), Place::Rien);
    assert_eq!(Place::de(Some(50_000_000_000), 1), Place::Rien);
    assert_eq!(Place::de(Some(3_000_000_000), 7), Place::Peu { libre: 3_000_000_000, index: 7 });
    assert_eq!(Place::de(Some(500_000_000), 7), Place::Juste { libre: 500_000_000, index: 7 });
    assert!(Place::Rien.phrase().is_none() && Place::de(Some(500_000_000), 7).phrase().is_some());
}

// Le recompte

#[test]
fn le_recompte_suit_le_travail() {
    let mut r = Recompte::default();
    // Au repos : rien.
    assert!(!r.faut_il(false, 0.));
    // Premier instant de travail : une lecture, puis au plus toutes les dix secondes.
    assert!(r.faut_il(true, 1.));
    assert!(!r.faut_il(true, 5.));
    assert!(r.faut_il(true, 11.));
    // La fin du travail : une lecture, puis plus rien.
    assert!(r.faut_il(false, 12.));
    assert!(!r.faut_il(false, 30.));
}

#[test]
fn a_la_main_les_scans_attendent_le_service_ou_la_commande() {
    // La passe de la fenêtre ne lit pas les scans : le dire, au lieu de promettre une lecture au repos.
    assert!(detail(&Statut::Repos { auto: false, a_lire: 0, scans: 3, derniere: None, lire: false }, 0.).is_some_and(|d| d.contains("fouine ocr")));
    assert!(detail(&Statut::Repos { auto: true, a_lire: 0, scans: 3, derniere: None, lire: false }, 0.).is_some_and(|d| !d.contains("fouine ocr")));
}

#[test]
fn des_documents_qui_attendent_ne_font_pas_un_index_a_jour() {
    // Une passe arrêtée en route, ou le service qui vient de s'allumer : l'index n'est pas « à jour ».
    let (s, v) = (bien(), [d("Livres", None)]);
    let manuel = statut(&Entree { a_lire: 10_000, scans: 51, ..entree(&s, &v) });
    assert_eq!(manuel, Statut::Repos { auto: false, a_lire: 10_000, scans: 51, derniere: None, lire: false });
    assert!(titre(&manuel).contains("10") && !titre(&manuel).contains("scanned"), "{}", titre(&manuel));
    assert_eq!(manuel.geste(), Some(Geste::MettreAJour), "le bouton pour les lire");
    let x = demon(Phase::Idle, 0, 0, None);
    let auto = statut(&Entree { demon: Some(&x), auto: true, a_lire: 3, ..entree(&s, &v) });
    assert!(!titre(&auto).contains("Up to date"), "{}", titre(&auto));
    assert!(detail(&auto, 0.).is_some());
    // Tout lu : de nouveau à jour.
    assert_eq!(titre(&statut(&Entree { demon: Some(&x), auto: true, ..entree(&s, &v) })), "Up to date");
}

/// Les scans qui attendent : le bouton seulement quand le service répond, que le modèle est là et que les documents
/// sont lus. Demandés, ils se montrent en pages et s'arrêtent ; lus d'eux-mêmes, ils se taisent.
#[test]
fn les_scans_se_lisent_quand_on_le_demande() {
    let (s, v) = (bien(), [d("Livres", None)]);
    let geste = |demon: Option<&Status>, sans_lecteur, a_lire| statut(&Entree { demon, sans_lecteur, a_lire, scans: 4, auto: demon.is_some(), ..entree(&s, &v) }).geste();
    let repos = demon(Phase::Idle, 0, 0, None);
    assert_eq!(geste(Some(&repos), false, 0), Some(Geste::LireScans));
    assert_eq!(geste(Some(&repos), true, 0), None, "sans modèle, rien à offrir ici");
    assert_eq!(geste(Some(&repos), false, 3), None, "les documents d'abord");
    assert_eq!(geste(None, false, 0), Some(Geste::MettreAJour), "sans service, personne ne les lit");
    let st = |x: Status| statut(&Entree { demon: Some(&x), scans: 4, ..entree(&s, &v) });
    let lit = Status { ocr_queue: 4, ..demon(Phase::Ocr, 1, 4, None) };
    assert!(matches!(st(lit.clone()), Statut::Repos { lire: true, .. }));
    let demande = st(Status { reading_now: true, ..lit });
    assert_eq!(demande, Statut::Travail { activite: Activite::Scans, progres: Some(Progres { fait: 1, total: 4 }), detail: Some("Cours.pdf".into()), arretable: true });
    assert_eq!(demande.geste(), Some(Geste::Arreter));
    let chaud = st(Status { reading_now: true, ocr_queue: 4, detail: "OCR waiting — thermal state serious (96 °C)".into(), ..demon(Phase::Waiting, 0, 0, None) });
    assert_eq!(detail(&chaud, 0.).as_deref(), Some(t!("Waiting for the computer to cool down.")));
}
