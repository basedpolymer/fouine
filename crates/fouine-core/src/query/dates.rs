//! Les bornes de date d'une recherche, dans le fuseau de la machine.
use jiff::civil::Date;
use jiff::tz::TimeZone;

fn start(d: Date, tz: &TimeZone) -> Option<f64> {
    d.to_zoned(tz.clone()).ok().map(|z| z.timestamp().as_second() as f64)
}

/// Minuit du jour écrit `AAAA-MM-JJ`.
pub fn start_of_day(text: &str) -> Option<f64> { start_of_day_in(text, &TimeZone::system()) }

pub(crate) fn start_of_day_in(text: &str, tz: &TimeZone) -> Option<f64> {
    let b = text.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' { return None }
    start(Date::strptime("%Y-%m-%d", text).ok()?, tz)
}

/// Le premier janvier de l'année en cours, ou d'il y a `years_back` ans.
pub fn start_of_year(years_back: i16) -> Option<f64> {
    start_of_year_in(jiff::Zoned::now().date(), years_back, &TimeZone::system())
}

pub(crate) fn start_of_year_in(today: Date, years_back: i16, tz: &TimeZone) -> Option<f64> {
    start(Date::new(today.year() - years_back, 1, 1).ok()?, tz)
}

/// Jour civil (UTC) d'un instant en base, `AAAA-MM-JJ`.
pub fn day(epoch: f64) -> String {
    jiff::Timestamp::from_second(epoch.floor() as i64).map(|t| t.strftime("%Y-%m-%d").to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn jours() {
        for s in ["2026-02-30", "2026-1-02", "20260102", "2026-13-01", "", "2026-01-0x"] { assert_eq!(start_of_day(s), None, "{s}"); }
        let t = start_of_day("2026-03-01").unwrap() - start_of_day("2026-02-28").unwrap();
        assert_eq!(t, 86_400.0);
        assert_eq!((day(43_200.0), day(-43_200.0)), ("1970-01-01".into(), "1969-12-31".into()));
        assert!(start_of_year(1) < start_of_year(0));
    }
}
