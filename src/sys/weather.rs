//! The weather, from Open-Meteo (https://open-meteo.com, CC BY 4.0): no account and no key. Asked only once the user has named a
//! place in Settings or in the search; it gets that place's name once, then its coordinates.

use super::web;
use crate::cli::json::J;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Place {
    pub name: String,
    pub country: String,
    /// Degrees north and east.
    pub at: (f64, f64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    /// Days since 1970 (see `when`).
    pub day: i64,
    pub code: u32,
    pub high: i32,
    pub low: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Weather {
    pub degrees: i32,
    pub code: u32,
    pub daylight: bool,
    /// Today first.
    pub days: Vec<Day>,
}

/// What the sky looks like, for a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sky {
    Clear,
    Partly,
    Cloud,
    Fog,
    Rain,
    Snow,
    Storm,
}

/// What a WMO weather code stands for. Pure.
pub fn sky(code: u32) -> (Sky, &'static str) {
    match code {
        0 => (Sky::Clear, "Clear"),
        1 => (Sky::Clear, "Mostly clear"),
        2 => (Sky::Partly, "Partly cloudy"),
        3 => (Sky::Cloud, "Cloudy"),
        45 | 48 => (Sky::Fog, "Fog"),
        51 | 53 | 55 => (Sky::Rain, "Drizzle"),
        56 | 57 | 66 | 67 => (Sky::Rain, "Freezing rain"),
        61 => (Sky::Rain, "Light rain"),
        63 => (Sky::Rain, "Rain"),
        65 => (Sky::Rain, "Heavy rain"),
        71 | 73 | 75 | 77 => (Sky::Snow, "Snow"),
        80..=82 => (Sky::Rain, "Showers"),
        85 | 86 => (Sky::Snow, "Snow showers"),
        95..=99 => (Sky::Storm, "Thunderstorm"),
        _ => (Sky::Cloud, "Cloudy"),
    }
}

const MOST: usize = 1 << 20;

fn ask(host: &str, path: &str) -> Result<J, String> {
    let b = web::get(host, path, MOST).map_err(|e| e.to_string())?;
    J::parse(&String::from_utf8_lossy(&b)).ok_or_else(|| "the answer was not understood".into())
}

/// The place a name stands for ("Berlin", "Paris, Texas").
pub fn find(name: &str) -> Result<Place, String> {
    // Only the town is looked for; what follows a comma picks among those with the name.
    let (town, hint) = name.split_once(',').map(|(a, b)| (a.trim(), b.trim().to_lowercase())).unwrap_or((name.trim(), String::new()));
    let j = ask("geocoding-api.open-meteo.com", &format!("/v1/search?name={}&count=10&language=en&format=json", web::escape(town)))?;
    places(&j).into_iter().find(|(_, more)| hint.is_empty() || more.contains(&hint)).map(|(p, _)| p).ok_or_else(|| format!("no place called “{name}” was found"))
}

/// The places in an answer, each with the words that tell it from others of its name. Pure.
fn places(j: &J) -> Vec<(Place, String)> {
    let list = j.get("results").map(J::list).unwrap_or(&[]);
    list.iter()
        .filter_map(|p| {
            let s = |k: &str| p.get(k).and_then(J::str).unwrap_or("").to_string();
            let at = (p.get("latitude")?.num()?, p.get("longitude")?.num()?);
            Some((Place { name: s("name"), country: s("country"), at }, format!("{} {} {}", s("country"), s("country_code"), s("admin1")).to_lowercase()))
        })
        .collect()
}

pub fn now(p: &Place, fahrenheit: bool) -> Result<Weather, String> {
    let path = format!(
        "/v1/forecast?latitude={:.4}&longitude={:.4}&current=temperature_2m,weather_code,is_day&daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=6{}",
        p.at.0,
        p.at.1,
        if fahrenheit { "&temperature_unit=fahrenheit" } else { "" }
    );
    read(&ask("api.open-meteo.com", &path)?).ok_or_else(|| "the answer was not understood".into())
}

/// Pure.
fn read(j: &J) -> Option<Weather> {
    let c = j.get("current")?;
    let d = j.get("daily")?;
    let col = |k: &str| d.get(k).map(J::list).unwrap_or(&[]);
    let (codes, highs, lows) = (col("weather_code"), col("temperature_2m_max"), col("temperature_2m_min"));
    let n = |v: &[J], i: usize| v.get(i).and_then(J::num);
    let days = col("time")
        .iter()
        .enumerate()
        .filter_map(|(i, t)| Some(Day { day: super::when::date(t.str()?)?, code: n(codes, i)? as u32, high: n(highs, i)?.round() as i32, low: n(lows, i)?.round() as i32 }))
        .collect();
    Some(Weather { degrees: c.get("temperature_2m")?.num()?.round() as i32, code: c.get("weather_code")?.num()? as u32, daylight: c.get("is_day").and_then(J::num) != Some(0.0), days })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_read() {
        let j = J::parse(r#"{"latitude":52.5,"current":{"time":"2026-12-26T10:00","interval":900,"temperature_2m":-0.6,"weather_code":71,"is_day":1},
            "daily":{"time":["2026-12-26","2026-12-27"],"weather_code":[71,3],"temperature_2m_max":[1.5,2.4],"temperature_2m_min":[-3.2,null]}}"#).unwrap();
        let w = read(&j).unwrap();
        assert_eq!((w.degrees, w.code, w.daylight), (-1, 71, true));
        assert_eq!(w.days.len(), 1, "a day without its numbers is left out");
        assert_eq!((w.days[0].high, w.days[0].low), (2, -3));
        assert_eq!(read(&J::parse(r#"{"error":true}"#).unwrap()), None);
    }

    #[test]
    fn places_of_one_name_are_told_apart() {
        let j = J::parse(r#"{"results":[{"name":"Paris","latitude":48.85,"longitude":2.35,"country":"France","country_code":"FR","admin1":"Île-de-France"},
            {"name":"Paris","latitude":33.66,"longitude":-95.55,"country":"United States","country_code":"US","admin1":"Texas"}]}"#).unwrap();
        let v = places(&j);
        assert_eq!(v.len(), 2);
        assert!(v[1].1.contains("texas") && v[0].0.country == "France");
        assert!(places(&J::parse("{}").unwrap()).is_empty());
    }

    #[test]
    fn every_code_has_words() {
        for c in [0, 1, 2, 3, 45, 48, 51, 53, 55, 56, 57, 61, 63, 65, 66, 67, 71, 73, 75, 77, 80, 81, 82, 85, 86, 95, 96, 97, 99, 1234] {
            assert!(!sky(c).1.is_empty());
        }
        assert_eq!(sky(99).0, Sky::Storm);
    }
}
