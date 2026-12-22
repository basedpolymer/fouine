//! La recherche : le champ, ses filtres, la liste, ce qu'elle retient, les noms d'ailleurs.
use crate::etat::{Etat, Panneau};
use crate::export::{self, Format};
use crate::memoire::{Memoire, Session};
use crate::moteur::{Ailleurs, Carnet, Contenu, Dehors, Doc, Moteur, Nouvelle, Ouvre, mots_tapes};
use crate::resultats::{Demande, Filtre, Genre, Groupe, PLAFOND_TRI, PREMIERE, Parcours, Portee, Reponse, TRANCHE, Touche, Tranche, Tri, reference};
use fouine_core::{FuzzyMode, Passage, SearchQuery};
use rune::{FileDialogOptions, Key, KeyEvent, TextEdit, Tx};
use std::cell::Cell;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq)]
pub enum Colonne { Resultats, Carnet }

/// Ce qui s'écrit sous un passage du carnet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Champ { Note, Sujet }
pub struct Redaction { pub passage: i64, pub champ: Champ, pub texte: TextEdit }

/// Les passages montrés : tous, ceux d'un sujet, ceux qui n'en ont pas.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Sujet { #[default] Tous, Sans, Un(String) }
impl Sujet {
    fn garde(&self, p: &Passage) -> bool { match self { Self::Tous => true, Self::Sans => p.topic.is_none(), Self::Un(t) => p.topic.as_ref() == Some(t) } }
}

/// Au plus autant de pages dépliées sous un document, avant qu'on les demande toutes.
pub const DEPLIEES: usize = 6;

/// Les pages trouvées du document choisi, sous sa ligne. Le choix les déplie, pas la frappe : la liste
/// ne bouge pas pendant qu'on tape.
pub struct Deplie {
    pub doc: i64, pub pages: Vec<Touche>, pub tout: bool,
    /// La première montrée : la fenêtre ne glisse que si la page lue en sort.
    debut: Cell<usize>,
}

/// Une ligne de la liste.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Rang { Document(usize), Page(usize), Suite }

pub struct Recherche {
    pub deplie: Option<Deplie>,
    pub saisie: TextEdit, tape: String, pub filtres: Vec<Filtre>, pub reponse: Reponse,
    pub colonne: Colonne, pub copies: HashSet<i64>, pub passages: Vec<Passage>,
    pub sujet: Sujet, pub redige: Option<Redaction>,
    /// Les fichiers que leur nom fait trouver hors des documents lus, et s'ils sont dépliés.
    pub ailleurs: Vec<Ailleurs>, pub ailleurs_deplie: bool,
    /// Dernière recherche relancée parce que l'index grandissait.
    rafraichi: f64,
    /// Numéro de la recherche en cours : la réponse d'une recherche dépassée ne remplace rien.
    pub(crate) generation: u64,
    pub tri: Tri, pub portee: Portee, pub fautes: FuzzyMode, pub memoire: Memoire,
    /// Le nom sous lequel enregistrer la recherche, tant que la case est ouverte.
    pub nom: Option<TextEdit>,
    /// La recherche enregistrée qu'on renomme, s'il ne s'agit pas d'en enregistrer une.
    renommee: Option<String>,
    /// Les mots de l'index qui commencent comme le dernier mot tapé.
    pub suggestions: Vec<String>,
    /// La page qu'on lisait au dernier lancement, à rouvrir quand ses résultats arrivent.
    pub(crate) reprise: Option<(i64, u32)>,
    /// La requête validée : seule elle est retenue pour le lancement suivant.
    validee: Option<String>,
    /// L'écran d'un index qui ne s'ouvre pas.
    pub panne: crate::ouverture::Panne,
    /// Sans mots, tous les documents : leur ordre, et seulement les illisibles.
    pub parcours: Parcours, pub illisibles: bool,
    /// Chercher aussi dans l'autre langue (le réglage), et la recherche pour laquelle on n'en a pas voulu.
    pub deux_langues: bool, pub sans_autre: Option<String>,
    /// Le document demandé, avant même qu'il arrive : les flèches et le focus partent de lui.
    pub vise: Option<i64>,
}

impl Recherche {
    fn nue(memoire: Memoire, depart: &str) -> Self {
        Self {
            deplie: None, saisie: TextEdit::new(depart), tape: depart.into(), filtres: vec![], reponse: Reponse::default(), colonne: Colonne::Resultats,
            copies: HashSet::new(), passages: vec![], sujet: Sujet::Tous, redige: None, ailleurs: vec![], ailleurs_deplie: false, rafraichi: 0., generation: 1,
            tri: memoire.tri.as_deref().map(Tri::de_cle).unwrap_or_default(),
            fautes: match memoire.fautes.as_deref() { Some("off") => FuzzyMode::Off, Some("on") => FuzzyMode::On, _ => FuzzyMode::Auto },
            portee: Portee::Tout, nom: None, renommee: None, suggestions: vec![], reprise: None, validee: None, memoire, panne: Default::default(), parcours: Parcours::default(), illisibles: false, vise: None,
            deux_langues: crate::reglages::Preferences::lues().deux_langues, sans_autre: None,
        }
    }
    /// Celle d'une seconde fenêtre : les mots d'une recherche déjà faite. Rien ne se cherche ni ne se retient.
    pub fn a_cote(tape: &str, requete: Option<Arc<SearchQuery>>, groupe: Option<Groupe>) -> Self {
        let mut r = Self::nue(Memoire::default(), tape);
        r.reponse.requete = requete;
        r.reponse.groupes.extend(groupe);
        r
    }
    pub fn new(moteur: &Moteur, depart: &str) -> Self {
        let mut r = Self::nue(Memoire::lue(), depart);
        // Reprendre où on en était : la dernière recherche validée, ses filtres, sa page.
        if depart.trim().is_empty() && let Some(s) = r.memoire.session.clone().filter(|s| !s.texte.trim().is_empty()) {
            r.saisie = TextEdit::new(&s.texte);
            r.tape = s.texte.clone();
            r.filtres = s.filtres.iter().filter_map(|(g, v)| Some((Genre::de_cle(g)?, v.clone()))).collect();
            r.reprise = s.doc.zip(s.page);
            r.validee = Some(s.texte);
        }
        r.saisie.focused = true;
        moteur.cherche(r.demande(0, PREMIERE, false));
        moteur.noms(&r.tape);
        moteur.carnet(Carnet::Relis);
        r
    }
    fn demande(&self, depart: usize, limite: usize, suite: bool) -> Demande {
        Demande { texte: self.tape.clone(), filtres: self.filtres.clone(), portee: self.portee.ids(), fautes: self.fautes, depart, limite, generation: self.generation, suite,
                  parcours: self.parcours, illisibles: self.illisibles,
                  deux_langues: self.deux_langues && !self.une_langue() }
    }
    /// Les sujets du carnet et leur nombre de passages, dans l'ordre alphabétique.
    pub fn sujets(&self) -> Vec<(String, i64)> {
        let mut v: Vec<(String, i64)> = vec![];
        for t in self.passages.iter().filter_map(|p| p.topic.as_ref()) {
            match v.iter_mut().find(|x| x.0 == *t) { Some(x) => x.1 += 1, None => v.push((t.clone(), 1)) }
        }
        v.sort_by_cached_key(|x| fouine_core::text::fold(&x.0));
        v
    }
    /// Ce que montre le carnet, et ce qu'il exporte.
    pub fn passages_vus(&self) -> Vec<Passage> { self.passages.iter().filter(|p| self.sujet.garde(p)).cloned().collect() }
    /// L'autre langue est éteinte pour cette recherche-ci.
    pub fn une_langue(&self) -> bool { self.sans_autre.as_deref() == Some(self.tape.trim()) }
    /// Le texte de la dernière recherche faite.
    pub fn faite(&self) -> &str { &self.tape }
}

/// L'élément qui prend le focus pour ce document : avec des copies identiques, la ligne est dans un cadre.
pub fn cle_ligne(g: &Groupe) -> String { if g.copies.is_empty() { format!("g{}", g.doc) } else { format!("g{}-doc", g.doc) } }

/// La ligne d'une page dépliée.
pub fn cle_page(doc: i64, page: u32) -> String { format!("h{doc}-{page}") }

/// Le document de la ligne de liste qui a le focus.
fn ligne(focus: Option<&str>) -> Option<i64> { focus?.strip_prefix('g')?.trim_end_matches("-doc").parse().ok() }

impl Etat {
    pub fn relance(&mut self) {
        let r = &mut self.rech;
        r.tape = r.saisie.text.to_string();
        r.colonne = Colonne::Resultats;
        r.generation += 1;
        self.moteur.cherche(r.demande(0, PREMIERE, false));
        // Les filtres ne disent rien d'un fichier qui n'a pas été lu.
        self.moteur.noms(if r.filtres.is_empty() { &r.tape } else { "" });
        let dernier = r.tape.rsplit(' ').next().unwrap_or("");
        r.suggestions = self.moteur.suggestions(dernier).into_iter().filter(|m| !r.tape.split_whitespace().any(|t| t == m)).collect();
    }
    pub fn saisie_changee(&mut self) { if self.reg.prefs.frappe && *self.rech.saisie.text != *self.rech.tape { self.relance(); } }
    pub fn remplace(&mut self, texte: &str) { self.rech.saisie = TextEdit::new(texte); self.rech.saisie.focused = true; self.relance(); }

    // Les filtres

    pub fn filtre(&mut self, f: Filtre, tx: &mut Tx) {
        let r = &mut self.rech;
        let etait = r.filtres.contains(&f);
        // Une seule fenêtre de dates à la fois.
        r.filtres.retain(|x| *x != f && !(f.0 == Genre::Depuis && x.0 == Genre::Depuis));
        if !etait { r.filtres.push(f.clone()); }
        if f.0.affichage() { self.regroupe(); } else { self.relance(); }
        self.focus_recherche(tx);
    }
    pub fn sans_filtre(&mut self, f: &Filtre, tx: &mut Tx) {
        self.rech.filtres.retain(|x| x != f);
        if f.0.affichage() { self.regroupe(); } else { self.relance(); }
        self.focus_recherche(tx);
    }
    pub fn sans_filtres(&mut self) {
        self.rech.filtres.clear();
        self.rech.portee = Portee::Tout;
        self.relance();
    }
    pub fn regroupe(&mut self) { let r = &mut self.rech; r.reponse.regroupe(&r.filtres, r.tri); }

    pub fn trie(&mut self, t: Tri) {
        self.rech.tri = t;
        self.rech.memoire.tri = (t != Tri::Pertinence).then(|| t.cle().into());
        self.retient_memoire();
        self.regroupe();
        self.charge_pour_trier();
    }
    pub fn fautes(&mut self, m: FuzzyMode) {
        self.rech.fautes = m;
        self.rech.memoire.fautes = Some(match m { FuzzyMode::Off => "off", FuzzyMode::Auto => "auto", FuzzyMode::On => "on" }.into());
        self.retient_memoire();
        self.relance();
    }

    /// L'autre langue pour cette recherche : éteinte, puis rallumée. D'autres mots la rallument.
    pub fn autre_langue(&mut self, tx: &mut Tx) {
        let r = &mut self.rech;
        r.sans_autre = if r.une_langue() { None } else { Some(r.tape.trim().to_owned()) };
        self.relance();
        self.focus_recherche(tx);
    }
    pub fn regle_deux_langues(&mut self, tx: &mut Tx) {
        self.change(|p| p.deux_langues ^= true, tx);
        (self.rech.deux_langues, self.rech.sans_autre) = (self.reg.prefs.deux_langues, None);
        self.relance();
    }

    // Les pages d'un document

    /// Déplie les pages trouvées de ce document, dès qu'elles arrivent.
    pub fn deplie(&mut self, doc: i64) {
        let r = &mut self.rech;
        let Some(faite) = r.reponse.requete.clone().filter(|_| !r.reponse.vide) else { r.deplie = None; return };
        if r.deplie.as_ref().is_some_and(|d| d.doc == doc) { return }
        r.deplie = Some(Deplie { doc, pages: vec![], tout: matches!(r.portee, Portee::Document(..)), debut: Cell::new(0) });
        self.moteur.pages(doc, faite, r.reponse.termes.clone());
    }
    fn recoit_pages(&mut self, doc: i64, faite: &Arc<fouine_core::SearchQuery>, pages: Vec<Touche>) {
        let r = &mut self.rech;
        // Celles d'une recherche dépassée ne se montrent pas.
        if !r.reponse.requete.as_ref().is_some_and(|q| Arc::ptr_eq(q, faite)) { return }
        if let Some(d) = r.deplie.as_mut().filter(|d| d.doc == doc) { d.pages = pages; }
    }
    /// Où se déplient les pages (le rang du document), et lesquelles.
    pub fn depliees(&self) -> Option<(usize, Range<usize>)> {
        let d = self.rech.deplie.as_ref()?;
        let i = self.rech.reponse.groupes.iter().position(|g| g.doc == d.doc)?;
        let n = d.pages.len();
        if n == 0 { return None }
        // Une seule page : la ligne du document la montre déjà.
        if n == 1 && !d.tout { return Some((i, 0..0)) }
        if d.tout || n <= DEPLIEES { return Some((i, 0..n)) }
        let mut a = d.debut.get().min(n - DEPLIEES);
        if self.lect.doc.as_ref().is_some_and(|x| x.id == d.doc) {
            let ici = d.pages.partition_point(|h| h.page < self.lect.page).min(n - 1);
            a = a.clamp((ici + 1).saturating_sub(DEPLIEES), ici).min(n - DEPLIEES);
        }
        d.debut.set(a);
        Some((i, a..a + DEPLIEES))
    }
    /// Ce que dessine la ligne `i` de la liste, et combien il y en a.
    pub fn a_la_ligne(&self, i: usize) -> Rang {
        match self.depliees() {
            Some((d, r)) if i > d => match i - d - 1 { k if k < r.len() => Rang::Page(r.start + k), k if k == r.len() => Rang::Suite, k => Rang::Document(d + k - r.len()) },
            _ => Rang::Document(i),
        }
    }
    pub fn rangs(&self) -> usize { self.rech.reponse.groupes.len() + self.depliees().map_or(0, |(_, r)| r.len() + 1) }
    pub fn toutes_les_pages(&mut self, tout: bool) { if let Some(d) = &mut self.rech.deplie { d.tout = tout; } }
    /// La ligne de la page lue reste à l'écran quand on va de passage en passage.
    fn suit_page(&mut self, tx: &mut Tx) {
        let Some(d) = self.lect.doc.as_ref().map(|d| d.id) else { return };
        self.deplie(d);
        if self.rech.deplie.as_ref().is_some_and(|x| x.pages.iter().any(|h| h.page == self.lect.page)) { tx.scroll_into_view(cle_page(d, self.lect.page)); }
    }
    pub fn va_page(&mut self, doc: i64, page: u32, tx: &mut Tx) {
        self.valide();
        if self.lect.doc.as_ref().is_some_and(|d| d.id == doc) { self.quitte(true); self.va(page, tx); } else { self.choisit(doc, Some(page)); }
    }

    // La portée

    /// Chercher dans ce document : les mots restent, choisis, prêts à être remplacés.
    pub fn dans_document(&mut self, id: i64, nom: String, tx: &mut Tx) {
        self.rech.portee = Portee::Document(id, nom);
        self.rech.saisie.anchor = 0;
        self.relance();
        self.focus_recherche(tx);
    }
    /// Maj Ctrl F : dans le document ouvert, puis de nouveau partout.
    pub fn bascule_portee(&mut self, tx: &mut Tx) {
        if matches!(self.rech.portee, Portee::Document(..)) { self.sans_portee(); return self.focus_recherche(tx) }
        if let Some((id, nom)) = self.lect.doc.as_ref().map(|d| (d.id, d.titre.clone())) { self.dans_document(id, nom, tx); }
    }
    pub fn dans_resultats(&mut self, tx: &mut Tx) {
        let ids: Vec<i64> = self.rech.reponse.groupes.iter().map(|g| g.doc).collect();
        if ids.is_empty() { return }
        self.rech.portee = Portee::Resultats(ids);
        self.relance();
        self.focus_recherche(tx);
    }
    pub fn sans_portee(&mut self) { self.rech.portee = Portee::Tout; self.relance(); }

    // Les tranches

    /// La suite de la liste, quand elle se montre ou qu'on la demande.
    /// Sans mots : l'ordre des documents, ou seulement ceux que Fouine n'a pas pu lire.
    pub fn parcourt(&mut self, p: Parcours, illisibles: bool) {
        (self.rech.parcours, self.rech.illisibles) = (p, illisibles);
        self.relance();
    }
    pub fn charge_plus(&mut self) {
        let r = &mut self.rech;
        if !r.reponse.plus() || r.reponse.en_route { return }
        r.reponse.en_route = true;
        self.moteur.cherche(r.demande(r.reponse.bruts, TRANCHE, false));
    }
    /// Trier par date les 200 premiers ne rend pas les 200 plus récents : tout se charge d'abord,
    /// jusqu'au plafond.
    fn charge_pour_trier(&mut self) {
        if self.rech.tri != Tri::Pertinence && !self.rech.reponse.vide && self.rech.reponse.bruts < PLAFOND_TRI { self.charge_plus(); }
    }
    pub fn trie_en_cours(&self) -> bool { self.rech.tri != Tri::Pertinence && self.rech.reponse.en_route }

    pub fn recoit(&mut self, n: Nouvelle, tx: &mut Tx) {
        tx.instant();
        if matches!(n, Nouvelle::Tranche(_)) { rune::marks::mark("fouine.resultats"); }
        match n {
            Nouvelle::Tranche(t) if t.generation != self.rech.generation => {}
            Nouvelle::Tranche(t) if t.depart > 0 => {
                self.rech.reponse.ajoute(t);
                self.regroupe();
                self.charge_pour_trier();
            }
            Nouvelle::Tranche(mut t) if t.suite => {
                self.garde_comptes(&mut t);
                // Une erreur passagère ne remplace pas une liste qu'on lit.
                if t.erreur.is_none() {
                    self.rech.reponse = Reponse::de(t);
                    self.regroupe();
                    // Ses pages sont peut-être plus nombreuses ; celles qu'on voit restent jusque-là.
                    if let Some((doc, faite)) = self.rech.deplie.as_ref().map(|d| d.doc).zip(self.rech.reponse.requete.clone()) { self.moteur.pages(doc, faite, self.rech.reponse.termes.clone()); }
                }
                // Ouvert avant d'être lu : son texte est peut-être arrivé.
                if let Some(Doc { id, contenu: Contenu::Texte { pages, .. }, .. }) = &self.lect.doc && pages.is_empty() { self.ouvre(*id, None); }
                if self.lect.doc.is_none() && let Some(g) = self.rech.reponse.groupes.first() { let id = g.doc; self.montre(id); }
            }
            Nouvelle::Tranche(mut t) => {
                self.garde_comptes(&mut t);
                self.rech.reponse = Reponse::de(t);
                // Une première tranche pleine : le moteur cherche déjà la suite.
                self.rech.reponse.en_route = self.rech.reponse.bruts == PREMIERE;
                self.regroupe();
                self.rech.deplie = None;
                if let Portee::Document(id, _) = self.rech.portee { self.deplie(id); }
                tx.scroll_to_instant("liste", 0., 0.);
                // Rien trouvé : la page d'une recherche passée, surlignée de ses mots, tromperait.
                let r = &self.rech.reponse;
                // Un lien suivi avant que cette réponse n'arrive : ce qu'il montre reste.
                let lien = self.lect.lien == Some(self.rech.generation);
                if r.erreur.is_none() && !r.vide && r.groupes.is_empty() && !lien { self.ferme_doc(); }
                let garde = lien || self.rech.reponse.erreur.is_some() || self.rech.reponse.vide && self.lect.doc.is_some();
                // Le champ vidé : la page reste, sans les mots d'une recherche qui n'est plus.
                if self.rech.reponse.vide { self.sans_mots(); }
                match self.rech.reprise.take().filter(|_| !lien) {
                    Some((doc, page)) if self.rech.reponse.groupes.iter().any(|g| g.doc == doc) => self.ouvre(doc, Some(page)),
                    _ => if !garde && let Some(g) = self.rech.reponse.groupes.first() { let id = g.doc; self.montre(id); },
                }
                self.charge_pour_trier();
            }
            Nouvelle::Comptes(c) => if c.generation == self.rech.generation { self.rech.reponse.comptes(c); self.regroupe(); },
            Nouvelle::Doc(d, page) => { self.pose_doc(*d, page, tx); self.retient_session(); }
            Nouvelle::Carnet(p) => {
                let r = &mut self.rech;
                r.passages = p;
                // Le dernier passage d'un sujet parti, le carnet ne reste pas vide.
                if !r.passages.iter().any(|p| r.sujet.garde(p)) { r.sujet = Sujet::Tous; }
                if r.redige.as_ref().is_some_and(|x| r.passages.iter().all(|p| p.id != x.passage)) { r.redige = None; }
            }
            Nouvelle::Erreur(e) => self.dire(e, tx),
            Nouvelle::Calque { doc, page, lignes } => self.calque(doc, page, &lignes, tx),
            Nouvelle::Figure { tour, cle, cote, faite } => if tour == self.lect.tour() { tx.instant(); self.lect.figures.borrow_mut().recoit(cle, cote, faite); },
            Nouvelle::Densite { doc, comptes } => if let Some(d) = self.lect.doc.as_mut().filter(|d| d.id == doc) { d.densite = comptes; },
            Nouvelle::Pages { doc, faite, pages } => self.recoit_pages(doc, &faite, pages),
            Nouvelle::Diagnostic(d) => { self.rech.panne.en_cours = false; self.rech.panne.diagnostic = Some(d) }
            Nouvelle::Ailleurs(mots, v) => if mots == self.rech.tape || v.is_empty() { self.rech.ailleurs = v },
        }
    }

    /// Les comptes par dossier arrivent après les pages : d'ici là, les précédents restent, et la rangée
    /// ne clignote pas à chaque lettre.
    fn garde_comptes(&self, t: &mut Tranche) {
        for (d, n) in &mut t.dossiers { if n.is_none() { *n = self.rech.reponse.dossiers.iter().find(|x| x.0 == *d).and_then(|x| x.1); } }
    }
    /// Un dossier à la fois, d'un clic ; le même clic le retire. Le panneau des filtres, lui, en cumule.
    pub fn seul_dossier(&mut self, d: Option<String>, tx: &mut Tx) {
        let r = &mut self.rech;
        let seul = d.as_ref().is_some_and(|d| { let mut v = r.filtres.iter().filter(|f| f.0 == Genre::Dossier); v.next().is_some_and(|f| f.1 == *d) && v.next().is_none() });
        r.filtres.retain(|f| f.0 != Genre::Dossier);
        if let Some(d) = d.filter(|_| !seul) { r.filtres.push((Genre::Dossier, d)); }
        self.relance();
        self.focus_recherche(tx);
    }

    /// L'index a grandi : ce qui vient d'être lu se cherche tout de suite, sans relancer à chaque document.
    pub fn index_grandit(&mut self, fini: bool, tx: &mut Tx) {
        let delai = if self.rech.reponse.groupes.is_empty() { 0.4 } else { 2. };
        if fini || tx.clock() - self.rech.rafraichi > delai {
            let r = &mut self.rech;
            r.rafraichi = tx.clock();
            r.generation += 1;
            // Autant de pages qu'en montre la liste : rien ne doit disparaître sous les yeux.
            self.moteur.cherche(r.demande(0, r.reponse.bruts.max(TRANCHE), true));
        }
    }
    /// La frappe va au champ de recherche.
    pub fn focus_recherche(&mut self, tx: &mut Tx) { self.rech.saisie.focused = true; tx.focus("q", false); }

    /// Le document que montrent la frappe ou les flèches : on ne fait qu'y passer.
    pub fn montre(&mut self, doc: i64) {
        self.quitte(false);
        // Sans mots, aucune page n'est trouvée : la dernière lue reprend.
        let page = self.rech.reponse.groupes.iter().find(|g| g.doc == doc && !self.rech.reponse.vide).map(|g| g.page);
        self.ouvre(doc, page);
    }
    pub fn ouvre(&mut self, doc: i64, page: Option<u32>) {
        self.rech.vise = Some(doc);
        // Un enregistrement s'ouvre à la seconde que sa ligne annonce.
        let r = &self.rech;
        self.lect.moment = page.and_then(|p| r.reponse.groupes.iter().find(|g| g.doc == doc && g.page == p).and_then(|g| g.temps)
            .or_else(|| r.deplie.iter().filter(|d| d.doc == doc).flat_map(|d| &d.pages).find(|h| h.page == p).and_then(|h| h.temps)).map(|t| (doc, p, t)));
        let distance = self.rech.reponse.groupes.iter().find(|g| g.doc == doc && Some(g.page) == page).map_or(0, |g| g.distance);
        self.moteur.ouvre(Ouvre { doc, page, requete: self.rech.reponse.requete.clone(), mots: mots_tapes(&self.rech.tape), texte: self.lect.sans_image.contains(&doc),
                                  tape: self.rech.tape.clone(), distance });
    }
    /// Une ligne cliquée. Seule la ligne choisie prend le focus, et celle-ci ne l'est pas encore : sans
    /// le lui donner, il se perdrait, et Entrée ne mènerait plus au passage suivant.
    pub fn clique(&mut self, doc: i64, page: u32, tx: &mut Tx) {
        if let Some(g) = self.rech.reponse.groupes.iter().find(|g| g.doc == doc) { tx.focus(cle_ligne(g), false); }
        self.choisit(doc, (!self.rech.reponse.vide).then_some(page));
    }
    /// Un document choisi dans la liste : la recherche a servi, elle est retenue.
    pub fn choisit(&mut self, doc: i64, page: Option<u32>) { self.valide(); self.quitte(true); self.deplie(doc); self.ouvre(doc, page); }
    /// Le document choisi : celui qu'on a demandé, sinon celui qui est ouvert.
    pub fn choisi(&self) -> Option<i64> { self.rech.vise.or(self.lect.doc.as_ref().map(|d| d.id)) }
    /// Le document voisin dans la liste.
    pub fn voisin(&mut self, pas: isize, tx: &mut Tx) {
        let g = &self.rech.reponse.groupes;
        let ici = self.choisi().and_then(|d| g.iter().position(|x| x.doc == d));
        let n = ici.map_or(0, |i| i.saturating_add_signed(pas).min(g.len().saturating_sub(1)));
        // Le focus suit le document s'il était dans la liste : le lecteur d'écran dit le nouveau.
        let suit = ligne(tx.focused()).is_some();
        if let Some(x) = g.get(n) {
            let id = x.doc;
            tx.scroll_into_view(format!("g{id}"));
            if suit { tx.focus(cle_ligne(x), true); }
            self.deplie(id);
            self.montre(id);
        }
    }

    // Ce que la recherche retient

    fn retient_memoire(&mut self) {
        // Ne pas pouvoir retenir n'empêche pas de chercher.
        let _ = self.rech.memoire.garde();
    }
    /// La requête a servi : elle entre dans l'historique et sera reprise au prochain lancement.
    pub fn valide(&mut self) {
        let t = self.rech.tape.trim().to_owned();
        if t.is_empty() || self.rech.validee.as_deref() == Some(&t) { return }
        self.rech.memoire.retient(&t);
        self.rech.validee = Some(t);
        self.retient_session();
    }
    fn retient_session(&mut self) {
        let r = &mut self.rech;
        if r.validee.as_deref() != Some(r.tape.trim()) { return }
        r.memoire.session = Some(Session {
            texte: r.tape.clone(), filtres: r.filtres.iter().map(|(g, v)| (g.cle().into(), v.clone())).collect(),
            doc: self.lect.doc.as_ref().map(|d| d.id), page: self.lect.doc.as_ref().map(|_| self.lect.page),
        });
        self.retient_memoire();
    }
    /// Le champ vidé : il n'y a plus rien à reprendre.
    pub fn oublie_session(&mut self) { self.rech.validee = None; self.rech.memoire.session = None; self.retient_memoire(); }
    pub fn lance(&mut self, requete: &str, tx: &mut Tx) {
        self.panneau = None;
        self.remplace(requete);
        self.valide();
        self.focus_recherche(tx);
    }
    pub fn efface_historique(&mut self) { self.rech.memoire.historique.clear(); self.retient_memoire(); }
    pub fn nomme(&mut self) {
        let mut e = TextEdit::new(self.rech.tape.trim());
        e.focused = true;
        (self.rech.nom, self.rech.renommee) = (Some(e), None);
    }
    pub fn renomme(&mut self, requete: String, nom: &str) {
        let mut e = TextEdit::new(nom);
        e.focused = true;
        (self.rech.nom, self.rech.renommee) = (Some(e), Some(requete));
    }
    pub fn enregistre(&mut self, tx: &mut Tx) {
        let Some(nom) = self.rech.nom.take() else { return };
        if let Some(q) = self.rech.renommee.take() {
            self.rech.memoire.renomme(&q, &nom.text);
            return self.retient_memoire();
        }
        let requete = self.rech.tape.clone();
        if requete.trim().is_empty() { return }
        self.rech.memoire.enregistre(&nom.text, &requete);
        self.retient_memoire();
        self.dire(t!("Search saved.").into(), tx);
    }
    pub fn oublie(&mut self, requete: &str) { self.rech.memoire.oublie(requete); self.retient_memoire(); }
    pub fn deplace(&mut self, de: usize, vers: usize) { self.rech.memoire.deplace(de, vers); self.retient_memoire(); }
    pub fn applique_suggestion(&mut self, mot: &str, tx: &mut Tx) {
        let t = self.rech.saisie.text.to_string();
        let debut = t.rfind(' ').map_or(0, |i| i + 1);
        self.remplace(&format!("{}{mot} ", &t[..debut]));
        self.rech.suggestions.clear();
        self.focus_recherche(tx);
    }

    // Le carnet

    pub fn redige(&mut self, passage: i64, champ: Champ, tx: &mut Tx) {
        let Some(p) = self.rech.passages.iter().find(|p| p.id == passage) else { return };
        let mut texte = TextEdit::new(match champ { Champ::Note => &p.note, Champ::Sujet => &p.topic }.as_deref().unwrap_or(""));
        texte.focused = true;
        self.rech.saisie.focused = false;
        self.rech.redige = Some(Redaction { passage, champ, texte });
        tx.focus("redige", false);
        // En bas de la liste, le champ et ses boutons s'ouvriraient sous le bord.
        tx.scroll_into_view("redige-boutons");
    }
    /// Un texte vide enlève la note, ou le sujet.
    pub fn redige_fini(&mut self) {
        let Some(r) = self.rech.redige.take() else { return };
        let t = r.texte.text.trim().to_owned();
        self.moteur.carnet(match r.champ { Champ::Note => Carnet::Note(r.passage, t), Champ::Sujet => Carnet::Sujet(r.passage, t) });
    }

    // Exporter et citer

    pub fn exporte(&mut self, tx: &mut Tx) {
        if self.rech.reponse.groupes.is_empty() { return }
        let requete = self.rech.tape.trim().to_owned();
        let o = FileDialogOptions {
            title: t!("Export the loaded results").into(), confirm_label: Some(t!("Export").into()), file_name: Some(export::nom_propose(&requete, Format::Csv)),
            filters: Format::TOUS.iter().map(|f| (f.nom().into(), vec![f.extension().into()])).collect(), ..Default::default()
        };
        tx.save_file_with_filter(o, move |s: &mut Self, r, tx| match r {
            Ok(Some(choix)) => {
                let par_nom = choix.path.extension().and_then(|e| e.to_str()).and_then(|e| Format::TOUS.into_iter().find(|f| f.extension() == e.to_lowercase()));
                let format = par_nom.or_else(|| choix.filter_index.and_then(|i| Format::TOUS.get(i).copied())).unwrap_or(Format::Csv);
                let mut chemin = choix.path;
                if par_nom.is_none() { chemin.set_extension(format.extension()); }
                let lignes = s.rech.reponse.lignes();
                match std::fs::write(&chemin, export::donnees(&lignes, format, &requete)) {
                    Ok(()) => s.emporter(export::resume(lignes.len(), s.rech.reponse.pages, s.rech.reponse.bruts, s.rech.filtres.iter().any(|f| f.0.affichage())), tx),
                    Err(e) => s.dire(t!("The export could not be written: {error}", error = e), tx),
                }
            }
            Ok(None) => {}
            Err(e) => s.dire(t!("The file chooser does not open: {error}", error = e), tx),
        });
    }
    /// Une référence par page chargée, chacune suivie de son lien.
    pub fn references(&self) -> String {
        self.rech.reponse.lignes().iter().map(|l| reference(l.chemin.rsplit('/').next().unwrap_or(&l.chemin), &t!("page {page}", page = l.page), &l.lien)).collect::<Vec<_>>().join("\n")
    }

    // Les noms d'ailleurs

    /// Rien dans les pages : les noms se montrent d'eux-mêmes.
    pub fn rien_trouve(&self) -> bool { let r = &self.rech.reponse; r.requete.is_some() && r.groupes.is_empty() && r.noms.is_empty() }
    pub fn ouvre_ailleurs(&self, i: usize, dossier: bool) {
        if let Some(a) = self.rech.ailleurs.get(i) { self.moteur.dehors(Dehors { chemin: a.chemin.clone(), page: None, dossier, programme: false, temps: None }); }
    }

    // Le clavier

    pub fn touche_recherche(&mut self, e: &KeyEvent, tx: &mut Tx) -> bool {
        // Dans un menu, les flèches vont d'une ligne à l'autre.
        if self.panneau.is_some() && matches!(e.key, Key::Up | Key::Down) {
            if e.key == Key::Up { tx.focus_previous_in("panneau", true) } else { tx.focus_next_in("panneau", true) }
            return true
        }
        let (r, l) = (&self.rech, &self.lect);
        match (&e.key, e.mods.cmd, e.mods.shift) {
            (Key::Command('d'), ..) => self.garde(tx),
            (Key::Command('b'), ..) => self.rech.colonne = if r.colonne == Colonne::Carnet { Colonne::Resultats } else { Colonne::Carnet },
            (Key::Command('f' | 'F'), _, true) => self.bascule_portee(tx),
            (Key::Command('f' | 'l' | 'k'), ..) => { self.rech.saisie.anchor = 0; self.focus_recherche(tx); }
            (Key::Command('g'), _, false) => self.occurrence(1, tx),
            (Key::Command('G' | 'g'), _, true) => self.occurrence(-1, tx),
            (Key::Command('i'), ..) => self.bascule(Panneau::Citer),
            (Key::Command('o'), ..) => self.ouvre_dehors(tx),
            (Key::Command('e'), ..) => self.exporte(tx),
            (Key::Command('=' | '+'), ..) => self.agrandit(Some(1.15), tx),
            (Key::Command('-'), ..) => self.agrandit(Some(1. / 1.15), tx),
            (Key::Command('0'), ..) => self.agrandit(None, tx),
            (Key::Up, false, false) if !e.mods.alt && r.colonne == Colonne::Resultats => self.voisin(-1, tx),
            (Key::Down, false, false) if !e.mods.alt && r.colonne == Colonne::Resultats => self.voisin(1, tx),
            (Key::Enter, false, _) if tx.focused() == Some("q") && self.rien_trouve() && !r.ailleurs.is_empty() => self.ouvre_ailleurs(0, false),
            // Sans recherche pendant la frappe, Entrée cherche ce qui est tapé ; ensuite, va au passage suivant.
            (Key::Enter, false, _) if tx.focused() == Some("q") && *r.saisie.text != *r.tape => self.relance(),
            (Key::Enter, false, s) if tx.focused() == Some("q") => { self.valide(); self.saute(if s { -1 } else { 1 }, tx); self.suit_page(tx) }
            // Après un clic le focus reste sur la ligne : Entrée y avance dans la page, comme le dit la barre
            // du bas, au lieu de rouvrir le même document. Sans mots cherchés, il n'y a pas de passage.
            (Key::Enter, false, s) if !r.reponse.vide && ligne(tx.focused()).is_some_and(|d| l.doc.as_ref().is_some_and(|o| o.id == d)) => { self.saute(if s { -1 } else { 1 }, tx); self.suit_page(tx) }
            (Key::Command('['), ..) => self.revient(false, tx),
            (Key::Command(']'), ..) => self.revient(true, tx),
            // Dans un champ, un Mac va d'un mot à l'autre avec ⌥← : ce qu'on écrit passe d'abord.
            (Key::Left | Key::Right, ..) if e.mods.alt && cfg!(target_os = "macos") && tx.text_focused() && !(tx.focused() == Some("q") && r.saisie.text.is_empty()) => return false,
            (Key::Left | Key::Right, ..) if e.mods.alt => self.revient(e.key == Key::Right, tx),
            (Key::PageDown, false, _) => self.feuillette(1, tx),
            (Key::PageUp, false, _) => self.feuillette(-1, tx),
            // Après un clic sur un dossier, le focus est sur lui et non dans le champ.
            (Key::Backspace, false, _) if tx.focused().is_some_and(|f| f == "q" || f.starts_with("d-")) && r.saisie.text.is_empty() && (!r.filtres.is_empty() || r.portee != Portee::Tout) => {
                if self.rech.filtres.pop().is_none() { self.rech.portee = Portee::Tout; }
                self.relance();
            }
            (Key::Escape, ..) => {
                // Le champ déjà vide : Échap retire aussi les filtres.
                let filtres = r.saisie.text.is_empty() && (!r.filtres.is_empty() || r.portee != Portee::Tout);
                if self.rech.nom.take().is_some() || self.rech.redige.take().is_some() { return true }
                if self.panneau.take().is_some() {
                    if let Some(c) = self.cible.take() { tx.return_focus(c.ligne, true); }
                    return true
                }
                if filtres {
                    (self.rech.filtres, self.rech.portee) = (vec![], Portee::Tout);
                    self.relance();
                } else { self.oublie_session(); self.remplace(""); }
                tx.focus("q", false);
            }
            _ => return false,
        }
        true
    }
}
