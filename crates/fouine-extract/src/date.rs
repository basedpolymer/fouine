//! La date inscrite DANS un document, telle que chaque format l'écrit.

/// Secondes epoch du jour civil à midi UTC : l'heure et le fuseau ne disent rien d'utile, et
/// midi garde le même jour partout. Avant 1900 ou dans le futur, c'est une horloge fausse.
pub fn parse(raw: &str) -> Option<f64> {
    parse_at(raw, today())
}

/// La même, depuis un instant.
pub fn from_epoch(seconds: i64) -> Option<f64> { noon(seconds.div_euclid(86_400), today()) }

fn today() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64 / 86_400) }

fn parse_at(raw: &str, today: i64) -> Option<f64> {
    let text = raw.trim();
    let (y, m, d) = rfc5322(text).or_else(|| compact(text)).or_else(|| separated(text))?;
    let last = match m { 2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29, 2 => 28, 4 | 6 | 9 | 11 => 30, 1..=12 => 31, _ => return None };
    if !(1..=last).contains(&d) { return None; }
    noon(days_from_civil(y, m, d), today)
}

fn noon(day: i64, today: i64) -> Option<f64> {
    (day > days_from_civil(1900, 1, 1) && day <= today + 1).then(|| (day * 86_400 + 43_200) as f64)
}

fn number(s: &str) -> Option<i64> { if s.bytes().all(|b| b.is_ascii_digit()) { s.parse().ok() } else { None } }

/// `2024-03-05T…`, `2024:03:05 …` (Exif), `2024-03`, `2024`.
fn separated(text: &str) -> Option<(i64, i64, i64)> {
    let head = text.split(['T', 't', ' ']).next()?;
    let fields: Vec<&str> = head.split(if head.contains('-') { '-' } else { ':' }).collect();
    if fields[0].len() != 4 || fields.len() > 3 || fields[1..].iter().any(|f| f.len() != 2) { return None; }
    let get = |i: usize| fields.get(i).map_or(Some(1), |f| number(f));
    Some((get(0)?, get(1)?, get(2)?))
}

/// PDF : `D:20240305…`.
fn compact(text: &str) -> Option<(i64, i64, i64)> {
    let body = text.strip_prefix("D:").or_else(|| text.strip_prefix("d:")).unwrap_or(text);
    let head = body.get(..8).filter(|h| h.is_ascii())?;
    Some((number(&head[..4])?, number(&head[4..6])?, number(&head[6..])?))
}

/// Courriel : `Tue, 5 Mar 2024 10:00:00 +0100`.
fn rfc5322(text: &str) -> Option<(i64, i64, i64)> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let mut fields = text.split_once(',').map_or(text, |(_, r)| r).split_whitespace();
    let (d, m, y) = (fields.next()?, fields.next()?.to_lowercase(), fields.next()?);
    if d.len() > 2 || !(2..=4).contains(&y.len()) { return None; }
    let year = match number(y)? { n if y.len() == 2 && n < 50 => 2000 + n, n if y.len() < 4 => 1900 + n, n => n };
    Some((year, MONTHS.iter().position(|x| *x == m)? as i64 + 1, number(d)?))
}

/// Algorithme de Howard Hinnant.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// L'inverse : (année, mois, jour).
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, doy - (153 * mp + 2) / 5 + 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn toutes_les_ecritures() {
        let noon = Some(1_709_640_000.0); // 2024-03-05 12:00 UTC
        for s in ["2024-03-05", "2024-03-05T23:59:00Z", "2024:03:05 08:00:00", "D:20240305101112+01'00'", "Tue, 5 Mar 2024 10:00:00 +0100", "5 Mar 24 10:00"] {
            assert_eq!(parse_at(s, 20_000), noon, "{s}");
        }
        assert_eq!(parse_at("2024", 20_000), parse_at("2024-01-01", 20_000));
    }
    #[test]
    fn aller_et_retour() {
        for day in (-800_000..800_000).step_by(37) { let (y, m, d) = civil_from_days(day); assert_eq!(days_from_civil(y, m, d), day); }
    }

    // `DocumentDateTests.swift`, mêmes chaînes ; « maintenant » : 2027-01-15.
    const NOW: i64 = 1_800_000_000 / 86_400;
    fn civil(raw: &str) -> Option<String> {
        let (y, m, d) = civil_from_days((parse_at(raw, NOW)? as i64).div_euclid(86_400));
        Some(format!("{y:04}-{m:02}-{d:02}"))
    }
    fn same(cases: &[(&str, &str)]) { for (raw, day) in cases { assert_eq!(civil(raw).as_deref(), Some(*day), "{raw}"); } }
    fn refused(cases: &[&str]) { for raw in cases { assert_eq!(parse_at(raw, NOW), None, "{raw}"); } }

    #[test]
    fn iso_8601_dans_ses_quatre_largeurs() {
        same(&[("2003-04-12", "2003-04-12"), ("2003-04-12T10:30:00Z", "2003-04-12"), ("2003-04-12T23:59:59+02:00", "2003-04-12"),
               ("2003-04", "2003-04-01"), ("2003", "2003-01-01")]);
    }
    #[test]
    fn date_de_creation_pdf() { same(&[("D:20030412103000+02'00'", "2003-04-12"), ("D:20030412", "2003-04-12"), ("20030412103000", "2003-04-12")]); }
    #[test]
    fn en_tete_de_courriel() {
        same(&[("Sat, 12 Apr 2003 10:30:00 +0200", "2003-04-12"), ("12 Apr 2003 10:30:00 -0700", "2003-04-12"), ("Mon, 3 Jan 94 09:00:00 +0000", "1994-01-03")]);
    }
    #[test]
    fn exif() { same(&[("2003:04:12 10:30:00", "2003-04-12")]); }
    #[test]
    fn un_jour_avant_le_mois_est_ambigu() { refused(&["12/04/2003", "04/12/2003", "12.04.2003", "12 avril 2003"]); }
    #[test]
    fn les_bornes_ecartent_le_remplissage() {
        refused(&["D:19000101000000", "1899-12-31", "1900-01-01", "2099-01-01", "2027-01-17"]);
        same(&[("1900-01-02", "1900-01-02"), ("2027-01-16", "2027-01-16")]);
    }
    #[test]
    fn chaines_mal_formees() {
        refused(&["", "   ", "unknown", "D:", "0000-00-00", "2003-13-01", "2003-02-30", "2003-04-1", "203-04-12", "٢٠٠٣-٠٤-١٢"]);
    }
    #[test]
    fn midi_utc() {
        let seconds = parse_at("2003-04-12", NOW).unwrap() as i64;
        assert_eq!(seconds % 86_400, 43_200);
        let day = |s: i64| civil_from_days(s.div_euclid(86_400));
        assert_eq!(day(seconds).0, 2003);
        assert_eq!((day(seconds + 43_199).2, day(seconds - 43_199).2), (12, 12));
    }
    #[test]
    fn bissextiles_et_siecles() {
        same(&[("2000-02-29", "2000-02-29")]);
        refused(&["1900-02-29", "2003-02-29"]);
    }
    #[test]
    fn jour_d_un_instant() { assert_eq!(from_epoch(1_050_148_800), parse("2003-04-12")); }

    #[test]
    fn refuse_les_dates_impossibles() {
        for s in ["", "1900-01-01", "0001-01-01", "2024-02-30", "2023-02-29", "2099-01-01", "hier", "2024-3-5", "é2024030", "202é0305"] {
            assert_eq!(parse_at(s, 20_000), None, "{s}");
        }
    }
}
