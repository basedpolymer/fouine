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
    #[test]
    fn refuse_les_dates_impossibles() {
        for s in ["", "1900-01-01", "0001-01-01", "2024-02-30", "2023-02-29", "2099-01-01", "hier", "2024-3-5", "é2024030", "202é0305"] {
            assert_eq!(parse_at(s, 20_000), None, "{s}");
        }
    }
}
