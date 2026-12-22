//! Un second document à côté du premier, dans sa propre fenêtre.
use crate::etat::Etat;
use rune::{Key, KeyEvent, Tx};

impl Etat {
    /// Montre ce document dans une seconde fenêtre, à cette page (`None` : la page trouvée, sinon la dernière lue).
    pub fn ouvre_fenetre(&mut self, doc: i64, page: Option<u32>, _tx: &mut Tx) { self.choisit(doc, page); }

    /// Les touches de la page, avant celles de la recherche.
    pub fn touche_page(&mut self, e: &KeyEvent, tx: &mut Tx) -> Option<bool> {
        match (&e.key, e.mods.cmd, e.mods.shift) {
            // Le document choisi dans la liste, ou celui qu'on lit : à la page qu'il montre.
            (Key::Enter, true, false) => {
                let doc = self.choisi()?;
                let page = self.lect.doc.as_ref().filter(|d| d.id == doc).map(|_| self.lect.page);
                self.ouvre_fenetre(doc, page, tx);
            }
            (Key::Command('C' | 'c'), _, true) => self.copie_reference(tx),
            _ => return None,
        }
        Some(true)
    }
}
