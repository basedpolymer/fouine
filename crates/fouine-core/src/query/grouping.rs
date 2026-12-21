//! Les pages d'un même document réunies.
use super::Hit;

#[derive(Debug, Clone, PartialEq)]
pub struct DocGroup {
    pub doc_id: i64,
    pub path: String,
    pub score: f64,
    pub first_page: u32,
    /// Par numéro de page.
    pub hits: Vec<Hit>,
}

/// La meilleure page fait le document, l'étendue l'aide un peu : deux pages excellentes
/// battent cinq pages moyennes.
pub fn group(hits: &[Hit]) -> Vec<DocGroup> {
    let mut out: Vec<DocGroup> = Vec::new();
    for h in hits {
        match out.iter_mut().find(|g| g.doc_id == h.doc_id) {
            Some(g) => g.hits.push(h.clone()),
            None => out.push(DocGroup { doc_id: h.doc_id, path: h.path.clone(), score: 0.0, first_page: 0, hits: vec![h.clone()] }),
        }
    }
    for g in &mut out {
        let best = g.hits.iter().map(|h| h.score).fold(f64::INFINITY, f64::min);
        g.score = best * (1.0 + 0.15 * (1.0 + g.hits.len() as f64).log2());
        g.hits.sort_by_key(|h| h.page);
        g.first_page = g.hits[0].page;
    }
    out.sort_by(|a, b| if (a.score - b.score).abs() > 1e-9 { a.score.total_cmp(&b.score) } else { a.doc_id.cmp(&b.doc_id) });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hit(doc_id: i64, page: u32, score: f64) -> Hit {
        Hit { doc_id, path: String::new(), page, score, snippet: String::new(), source: crate::PageSource::Native, translated: false,
              fuzzy_distance: 0, table_of_contents: false }
    }
    #[test]
    fn la_note_excellente_bat_le_traite_moyen() {
        let mut hits: Vec<_> = (1..=5).map(|p| hit(2, p * 100, -5.0)).collect();
        hits.extend([hit(1, 2, -10.0), hit(1, 1, -10.0)]);
        let g = group(&hits);
        assert_eq!((g[0].doc_id, g[0].first_page, g[0].hits[1].page), (1, 1, 2));
        assert!((g[1].score - -5.0 * (1.0 + 0.15 * 6f64.log2())).abs() < 1e-9);
    }
    #[test]
    fn a_egalite_l_identifiant_tranche() {
        let ids: Vec<_> = group(&[hit(20, 1, -5.0), hit(10, 1, -5.0)]).iter().map(|g| g.doc_id).collect();
        assert_eq!(ids, [10, 20]);
    }
}
