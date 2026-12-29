//! A name people know for the spot where a photo was taken (task #263).
//!
//! **Nothing leaves the computer.** Photos gives an app the coordinates and no names, and Apple's
//! service for names wants to be sent the coordinates. So Blaze brings a list of its own: every
//! place in the world with 500 people or more, from [GeoNames](https://www.geonames.org) (CC BY
//! 4.0), 2.2 MB in the app. `scripts/build-places.py` makes it and describes the format.
//!
//! Each place has its time zone as well (task #270).

use std::sync::OnceLock;

static LIST: &[u8] = include_bytes!("../assets/places.bin");
static PLACES: OnceLock<Places> = OnceLock::new();

/// Read the list, unless that's done. Takes some 20 ms, so not on the main thread.
pub fn load() -> &'static Places {
    PLACES.get_or_init(|| {
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(LIST);
        Places::new(raw.expect("the list of places is part of the app"))
    })
}

/// The list, once someone has loaded it.
pub fn ready() -> Option<&'static Places> {
    PLACES.get()
}

pub struct Places {
    raw: Vec<u8>,
    places: usize,
    regions: usize,
    countries: usize,
    /// Where every 64th name starts.
    names: Vec<u32>,
}

const HEAD: usize = 16;
const STEP: usize = 64;
/// How far around the photo to look, in degrees of latitude: 78 km.
const AROUND: f64 = 0.7;
/// And for a time zone where nobody lives: 445 km.
const FAR_AROUND: f64 = 4.0;
/// Countries where people name the province or state rather than the country.
const BY_REGION: [&str; 3] = ["Canada", "United States", "Australia"];

struct Near {
    at: usize,
    km: f64,
    people: f64,
    part: bool,
}

fn closest(a: &&Near, b: &&Near) -> std::cmp::Ordering {
    a.km.total_cmp(&b.km)
}

impl Places {
    fn new(raw: Vec<u8>) -> Self {
        let head = |i: usize| u32::from_le_bytes(raw[i * 4..][..4].try_into().unwrap()) as usize;
        let (places, regions, countries) = (head(0), head(1), head(2));
        let mut all = Self {
            raw,
            places,
            regions,
            countries,
            names: Vec::new(),
        };
        let mut start = all.text();
        let bytes = all.raw[start..].split_inclusive(|&b| b == b'\n');
        for (i, name) in bytes.enumerate() {
            if i % STEP == 0 {
                all.names.push(start as u32);
            }
            start += name.len();
        }
        all
    }

    /// Where the names begin, after the nine bytes each place has and the one of each region.
    fn text(&self) -> usize {
        HEAD + 9 * self.places + self.regions
    }

    fn number(&self, start: usize, i: usize) -> u16 {
        let at = start + 2 * i;
        u16::from_le_bytes([self.raw[at], self.raw[at + 1]])
    }

    fn row(&self, i: usize) -> f64 {
        f64::from(self.number(HEAD, i)) / 65535.0 * 180.0 - 90.0
    }

    fn column(&self, i: usize) -> f64 {
        f64::from(self.number(HEAD + 2 * self.places, i)) / 65535.0 * 360.0 - 180.0
    }

    fn line(&self, i: usize) -> &str {
        let start = self.names[i / STEP] as usize;
        let mut names = self.raw[start..].split(|&b| b == b'\n');
        let name = names.nth(i % STEP).unwrap_or_default();
        std::str::from_utf8(name).unwrap_or_default()
    }

    /// The names of the region and the country a place is in.
    fn region(&self, place: usize) -> (&str, &str) {
        let region = usize::from(self.number(HEAD + 5 * self.places, place));
        let country = usize::from(self.raw[HEAD + 9 * self.places + region]);
        (
            self.line(self.places + region),
            self.line(self.places + self.regions + country),
        )
    }

    fn near(&self, lat: f64, lon: f64, around: f64) -> Vec<Near> {
        // Some cameras write zeros when they don't know.
        if !(lat.abs() <= 90.0 && lon.abs() <= 180.0 && (lat, lon) != (0.0, 0.0)) {
            return Vec::new();
        }
        let narrower = lat.to_radians().cos().max(0.05);
        let start = self.first_from(lat - around);
        let mut near = Vec::new();
        for at in start..self.places {
            let up = self.row(at) - lat;
            if up > around {
                break;
            }
            let across = (self.column(at) - lon + 540.0).rem_euclid(360.0) - 180.0;
            if across.abs() * narrower > around {
                continue;
            }
            let size = self.raw[HEAD + 4 * self.places + at];
            near.push(Near {
                at,
                km: (across * narrower).hypot(up) * 111.2,
                people: match size & 127 {
                    0 => 0.0,
                    size => (f64::from(size) / 7.0).exp(),
                },
                part: size & 128 != 0,
            });
        }
        near
    }

    /// The first place at `lat` or north of it.
    fn first_from(&self, lat: f64) -> usize {
        let (mut from, mut to) = (0, self.places);
        while from < to {
            let mid = (from + to) / 2;
            if self.row(mid) < lat {
                from = mid + 1;
            } else {
                to = mid;
            }
        }
        from
    }

    /// The time zone of the nearest place, such as `Europe/Rome`. Right beside a border that can be the
    /// other side's: of 20,000 towns, the nearest other town had another clock for 0.4% (2026-12-23).
    /// `None` at sea and in the Antarctic.
    ///
    /// Only ever a name. What the clock there says on some day is for the system to know: Alberta and
    /// British Columbia gave up changing theirs in 2026.
    pub fn zone(&self, lat: f64, lon: f64) -> Option<&str> {
        let nearest = |around| {
            self.near(lat, lon, around)
                .iter()
                .min_by(closest)
                .map(|n| n.at)
        };
        let place = nearest(AROUND).or_else(|| nearest(FAR_AROUND))?;
        let zone = usize::from(self.number(HEAD + 7 * self.places, place));
        Some(self.line(self.places + self.regions + self.countries + zone))
    }

    /// The town and the country, for a folder's name: Vancouver also in Coal Harbour. No town far from any.
    pub fn town(&self, lat: f64, lon: f64) -> Option<(Option<&str>, &str)> {
        let near = self.near(lat, lon, AROUND);
        let nearest = near.iter().min_by(closest)?;
        let place = town_of(&near).or((nearest.km <= 20.0).then_some(nearest));
        let country = self.region(place.unwrap_or(nearest).at).1;
        Some((place.map(|p| self.line(p.at)), country))
    }

    /// "Coal Harbour, Vancouver" in a large town, "Banff, Alberta" or "Venice, Italy" elsewhere,
    /// "Møre og Romsdal, Norway" far from any place, and nothing at sea.
    pub fn name(&self, lat: f64, lon: f64) -> Option<String> {
        let near = self.near(lat, lon, AROUND);
        let nearest = near.iter().min_by(closest)?;
        let town = town_of(&near);
        let part = near.iter().filter(|n| n.part && n.km <= 2.5);
        if let (Some(town), Some(part)) =
            (town.filter(|t| t.people >= 50_000.0), part.min_by(closest))
        {
            return Some(both(self.line(part.at), self.line(town.at)));
        }
        let place = town.unwrap_or(nearest);
        let (region, country) = self.region(place.at);
        if town.is_none() && nearest.km > 20.0 {
            return Some(both(region, country));
        }
        let wide = match BY_REGION.contains(&country) && !region.is_empty() {
            true => region,
            false => country,
        };
        Some(both(self.line(place.at), wide))
    }
}

/// The town that somebody there would say they're in.
fn town_of(near: &[Near]) -> Option<&Near> {
    // A large town reaches further than a small one, and right beside a small one it doesn't.
    let reaches = |n: &&Near| n.km <= 2.0 + (0.015 * n.people.sqrt()).min(25.0);
    let pull = |n: &Near| n.km / n.people.powf(0.4);
    let towns = near
        .iter()
        .filter(|n| !n.part && n.people > 0.0 && reaches(n));
    towns.min_by(|a, b| pull(a).total_cmp(&pull(b)))
}

/// "Monaco", not "Monaco, Monaco".
fn both(narrow: &str, wide: &str) -> String {
    if narrow.is_empty() || narrow == wide {
        return wide.into();
    }
    format!("{narrow}, {wide}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// For a folder: never a part of a town, and the country beside it.
    #[test]
    fn a_town_and_its_country() {
        let places = load();
        for (lat, lon, town, country) in [
            (49.3017, -123.1417, Some("Vancouver"), "Canada"),
            (48.8584, 2.2945, Some("Paris"), "France"),
            (51.3217, -116.1860, Some("Lake Louise"), "Canada"),
        ] {
            assert_eq!(places.town(lat, lon), Some((town, country)), "{town:?}");
        }
        assert_eq!(places.town(0.0, 0.0), None);
        assert_eq!(places.town(40.0, -40.0), None, "at sea");
    }

    #[test]
    fn well_known_sights_get_the_name_people_use() {
        let places = load();
        for (lat, lon, name) in [
            (49.3017, -123.1417, "Coal Harbour, Vancouver"),
            (49.2844, -123.1089, "Gastown, Vancouver"),
            (49.2262, -122.9996, "Metrotown, Burnaby"),
            (41.8893, 12.4696, "Trastevere, Rome"),
            (52.5163, 13.3777, "Tiergarten, Berlin"),
            (48.8584, 2.2945, "Passy, Paris"),
            (53.5180, -113.4970, "Strathcona, Edmonton"),
            // Beside a large town, but not a part of it.
            (53.5413, -113.2958, "Sherwood Park, Alberta"),
            (53.6305, -113.6256, "St. Albert, Alberta"),
            (48.8049, 2.1204, "Versailles, France"),
            (51.3217, -116.1860, "Lake Louise, Alberta"),
            (45.4341, 12.3388, "Venice, Italy"),
            (34.0083, -118.4988, "Santa Monica, California"),
            (-25.3444, 131.0369, "Yulara, Northern Territory"),
            (43.7384, 7.4246, "Monaco"),
            // Nothing for 24 km.
            (62.1015, 7.0941, "Møre og Romsdal, Norway"),
        ] {
            assert_eq!(places.name(lat, lon).as_deref(), Some(name));
        }
    }

    #[test]
    fn places_know_their_time_zone() {
        let places = load();
        for (lat, lon, zone) in [
            (41.8893, 12.4696, "Europe/Rome"),
            (49.3017, -123.1417, "America/Vancouver"),
            (51.3217, -116.1860, "America/Edmonton"),
            (47.6205, -122.3493, "America/Los_Angeles"),
            (53.2783, -110.0050, "America/Edmonton"), // Saskatchewan's side keeps Alberta's time.
            (36.0544, -112.1401, "America/Phoenix"),
            (-28.0167, 153.4000, "Australia/Brisbane"),
            (-28.1833, 153.5500, "Australia/Sydney"),
            (27.7172, 85.3240, "Asia/Kathmandu"),
            // 150 km from anyone, in the Sahara.
            (22.5000, 1.0000, "Africa/Algiers"),
        ] {
            assert_eq!(places.zone(lat, lon), Some(zone), "{lat} {lon}");
        }
    }

    #[test]
    fn nowhere_has_no_name() {
        let places = load();
        for (lat, lon) in [
            (30.0, -40.0),
            (0.0, 0.0),
            (-180.0, -180.0),
            (f64::NAN, 5.0),
            (5.0, f64::INFINITY),
        ] {
            assert_eq!(places.name(lat, lon), None, "{lat} {lon}");
            assert_eq!(places.zone(lat, lon), None, "{lat} {lon}");
        }
    }

    #[test]
    fn any_spot_on_earth_is_fine() {
        let places = load();
        for lat in -90..=90 {
            for lon in (-180..=180).step_by(7) {
                places.name(lat.into(), lon.into());
            }
        }
        // The same island from both sides of the date line.
        let (west, east) = (places.name(-16.8, -179.999), places.name(-16.8, 179.999));
        assert!(west.is_some() && west == east, "{west:?} {east:?}");
    }

    /// The names are asked for while someone browses.
    #[test]
    #[ignore = "a measurement: cargo test --release -p blaze-app-core places -- --ignored --nocapture"]
    fn how_long_it_takes() {
        let t = std::time::Instant::now();
        let places = load();
        println!("reading the list: {:?}", t.elapsed());
        for (lat, lon) in [
            (49.3017, -123.1417),
            (51.5081, -0.0759),
            (35.6595, 139.7005),
        ] {
            let t = std::time::Instant::now();
            for _ in 0..1000 {
                std::hint::black_box(places.name(lat, lon));
            }
            println!("{:?}: {:?} each", places.name(lat, lon), t.elapsed() / 1000);
        }
    }
}
