//! The place-name index built from a GeoNames dump (ADR 0022): every populated place of the
//! `cities1000` file with its first-level division (state, province) and country, laid out in
//! one-degree grid cells so the nearest place to a point is found by looking at a few cells.
//!
//! It is built once, when the component is installed (or by a test from a tiny fixture), into one
//! file, `places.idx` (about 6 MB for the whole world), and read into memory on first use. Nothing
//! here ever touches the network.
//!
//! Layout (little-endian): `SIFTPLC1`, countries (`u32` n; per country 2-byte ISO code, `u16`
//! length, name), first-level divisions (`u32` n; per division `u16` country, `u16` length, name),
//! places (`u32` n; then `i32` latitudes and longitudes in 1e-5 degrees, `u32` populations, `u16`
//! countries, `u16` divisions (`u16::MAX`: none), `u8` 1 for a section of a town (GeoNames `PPLX`:
//! Baixa in Lisbon, Bondi Beach in Sydney) else 0, `u32` name offsets (n + 1) and the names, each
//! "name" or "name\u{1f}ascii name"), then `u32` cell starts (64 801: places are sorted by cell).

use anyhow::{Context, Result, bail, ensure};
use std::collections::HashMap;
use std::path::Path;

const MAGIC: &[u8; 8] = b"SIFTPLC1";
const CELLS: usize = 180 * 360;
const NO_ADMIN: u16 = u16::MAX;
/// The index file's name inside the component folder.
pub const FILE: &str = "places.idx";

/// One place of the index, found near a point or by name.
#[derive(Debug, Clone, PartialEq, serde::Serialize, specta::Type, schemars::JsonSchema)]
pub struct Place {
    /// The town: "Lisbon", "Sydney".
    pub name: String,
    /// The part of town, when the point is in one GeoNames names ("Baixa", "Bondi Beach"): IPTC
    /// Sublocation.
    pub sublocation: Option<String>,
    /// The first-level division ("New South Wales"), when GeoNames names one.
    pub state: Option<String>,
    pub country: String,
    /// ISO 3166-1 alpha-2 ("AU").
    pub country_code: String,
    pub lat: f64,
    pub lon: f64,
    pub population: u32,
    /// How far the point asked about is from it, km (0 for a lookup by name).
    pub km: f64,
}

impl Place {
    /// "Bondi Beach, Sydney, New South Wales, Australia" (a part equal to the one before it is left out).
    pub fn label(&self) -> String {
        let mut parts: Vec<&str> = self.sublocation.as_deref().into_iter().collect();
        if parts.last().is_none_or(|l| !l.eq_ignore_ascii_case(&self.name)) {
            parts.push(&self.name);
        }
        for p in [self.state.as_deref(), Some(self.country.as_str())].into_iter().flatten() {
            if !p.is_empty() && parts.last().is_none_or(|l| !l.eq_ignore_ascii_case(p)) {
                parts.push(p);
            }
        }
        parts.join(", ")
    }
}

/// The index, in memory.
#[derive(Debug, Default)]
pub struct Gazetteer {
    countries: Vec<(String, String)>,
    admins: Vec<(u16, String)>,
    lat: Vec<i32>,
    lon: Vec<i32>,
    pop: Vec<u32>,
    country: Vec<u16>,
    admin: Vec<u16>,
    section: Vec<u8>,
    name_off: Vec<u32>,
    names: String,
    cells: Vec<u32>,
}

fn cell_of(lat: f64, lon: f64) -> usize {
    let row = ((lat + 90.0).floor() as i64).clamp(0, 179) as usize;
    let col = ((lon + 180.0).floor() as i64).rem_euclid(360) as usize;
    row * 360 + col
}

/// Great-circle distance in km.
pub fn distance_km(a: [f64; 2], b: [f64; 2]) -> f64 {
    let (la1, la2) = (a[0].to_radians(), b[0].to_radians());
    let (dla, dlo) = ((b[0] - a[0]).to_radians(), (b[1] - a[1]).to_radians());
    let h = (dla / 2.0).sin().powi(2) + la1.cos() * la2.cos() * (dlo / 2.0).sin().powi(2);
    2.0 * 6371.0 * h.sqrt().min(1.0).asin()
}

/// Lower case with the common Latin accents taken off ("São Paulo" → "sao paulo"), for names typed
/// without them.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        let f = match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'č' => 'c',
            'ď' | 'đ' => 'd',
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
            'ğ' => 'g',
            'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'ı' => 'i',
            'ł' | 'ľ' => 'l',
            'ñ' | 'ń' | 'ň' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
            'ř' => 'r',
            'ś' | 'š' | 'ş' | 'ș' => 's',
            'ť' | 'ţ' | 'ț' => 't',
            'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => 'u',
            'ý' | 'ÿ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            'ß' => {
                out.push_str("ss");
                continue;
            }
            c => c,
        };
        out.push(f);
    }
    out
}

impl Gazetteer {
    pub fn len(&self) -> usize {
        self.lat.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lat.is_empty()
    }

    fn names_of(&self, i: usize) -> (&str, Option<&str>) {
        let s = &self.names[self.name_off[i] as usize..self.name_off[i + 1] as usize];
        match s.split_once('\u{1f}') {
            Some((n, a)) => (n, Some(a)),
            None => (s, None),
        }
    }

    fn place(&self, i: usize, km: f64) -> Place {
        let (country_code, country) = self.countries.get(self.country[i] as usize).cloned().unwrap_or_default();
        let state = (self.admin[i] != NO_ADMIN).then(|| self.admins.get(self.admin[i] as usize).map(|a| a.1.clone())).flatten();
        Place {
            name: self.names_of(i).0.to_string(),
            sublocation: None,
            state,
            country,
            country_code,
            lat: self.lat[i] as f64 / 1e5,
            lon: self.lon[i] as f64 / 1e5,
            population: self.pop[i],
            km,
        }
    }

    /// The place nearest to `at` ([latitude, longitude]) within `max_km`, towns and parts of towns alike.
    pub fn nearest(&self, at: [f64; 2], max_km: f64) -> Option<Place> {
        self.nearest_where(at, max_km, &|_| true).map(|(d, i)| self.place(i, d))
    }

    /// Where `at` is, as Lightroom names it: the nearest town within `max_km` (a part of a town only
    /// when no town is that close), and the part of town it is in when one is nearer than the town
    /// and within 3 km (Baixa, Lisbon).
    pub fn locate(&self, at: [f64; 2], max_km: f64) -> Option<Place> {
        let town = self.nearest_where(at, max_km, &|i| self.section[i] == 0);
        let part = self.nearest_where(at, max_km.min(3.0), &|i| self.section[i] == 1);
        match (town, part) {
            (Some((d, i)), Some((pd, p))) if pd < d => {
                let mut pl = self.place(i, d);
                pl.sublocation = Some(self.names_of(p).0.to_string());
                Some(pl)
            }
            (Some((d, i)), _) => Some(self.place(i, d)),
            (None, _) => self.nearest(at, max_km),
        }
    }

    fn nearest_where(&self, at: [f64; 2], max_km: f64, keep: &dyn Fn(usize) -> bool) -> Option<(f64, usize)> {
        if self.cells.len() != CELLS + 1 || !at[0].is_finite() || !at[1].is_finite() {
            return None;
        }
        // Every cell a place within `max_km` could be in: rows by latitude, columns widened by the
        // latitude's shrinking degrees of longitude (all of them near a pole).
        let rows = (max_km / 111.0).ceil() as i64 + 1;
        let lat_hi = (at[0].abs() + rows as f64).min(90.0);
        let cos = lat_hi.to_radians().cos();
        let cols = if cos < 0.02 { 180 } else { ((max_km / (111.0 * cos)).ceil() as i64 + 1).min(180) };
        let (r0, c0) = ((at[0] + 90.0).floor() as i64, (at[1] + 180.0).floor() as i64);
        let mut best: Option<(f64, usize)> = None;
        for r in (r0 - rows).max(0)..=(r0 + rows).min(179) {
            for dc in -cols..=cols {
                if cols == 180 && dc == 180 {
                    continue; // -180 and +180 are the same column
                }
                let cell = r as usize * 360 + (c0 + dc).rem_euclid(360) as usize;
                for i in self.cells[cell] as usize..self.cells[cell + 1] as usize {
                    if !keep(i) {
                        continue;
                    }
                    let d = distance_km(at, [self.lat[i] as f64 / 1e5, self.lon[i] as f64 / 1e5]);
                    if d <= max_km && best.is_none_or(|(b, _)| d < b) {
                        best = Some((d, i));
                    }
                }
            }
        }
        best
    }

    /// The most populous place called `name` (any case, with or without accents), or the most
    /// populous whose country or division has that name ("Portugal"), as its biggest place.
    pub fn find(&self, name: &str) -> Option<Place> {
        let want = fold(name.trim());
        if want.is_empty() {
            return None;
        }
        let best = (0..self.len())
            .filter(|&i| {
                let (n, a) = self.names_of(i);
                fold(n) == want || a.is_some_and(|a| fold(a) == want)
            })
            .max_by_key(|&i| self.pop[i]);
        best.map(|i| self.place(i, 0.0))
    }

    /// The country called `name` ("Portugal", any case), as its ISO code and name.
    pub fn country(&self, name: &str) -> Option<(String, String)> {
        let want = fold(name.trim());
        self.countries.iter().find(|(code, n)| fold(n) == want || (want.len() == 2 && code.eq_ignore_ascii_case(&want))).cloned()
    }

    // ---------- the file ----------

    pub fn load(path: &Path) -> Result<Gazetteer> {
        let b = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        Self::from_bytes(&b).with_context(|| format!("{} is damaged; reinstall Place names", path.display()))
    }

    pub fn from_bytes(b: &[u8]) -> Result<Gazetteer> {
        let mut r = Reader { b, at: 0 };
        ensure!(r.take(8)? == MAGIC, "not a place-name index");
        let mut g = Gazetteer::default();
        for _ in 0..r.u32()? {
            let code = String::from_utf8_lossy(r.take(2)?).into_owned();
            let n = r.u16()? as usize;
            g.countries.push((code, String::from_utf8(r.take(n)?.to_vec())?));
        }
        for _ in 0..r.u32()? {
            let c = r.u16()?;
            let n = r.u16()? as usize;
            g.admins.push((c, String::from_utf8(r.take(n)?.to_vec())?));
        }
        let n = r.u32()? as usize;
        ensure!(n <= 10_000_000, "too many places");
        g.lat = (0..n).map(|_| r.i32()).collect::<Result<_>>()?;
        g.lon = (0..n).map(|_| r.i32()).collect::<Result<_>>()?;
        g.pop = (0..n).map(|_| r.u32()).collect::<Result<_>>()?;
        g.country = (0..n).map(|_| r.u16()).collect::<Result<_>>()?;
        g.admin = (0..n).map(|_| r.u16()).collect::<Result<_>>()?;
        g.section = r.take(n)?.to_vec();
        g.name_off = (0..=n).map(|_| r.u32()).collect::<Result<_>>()?;
        let len = *g.name_off.last().unwrap_or(&0) as usize;
        g.names = String::from_utf8(r.take(len)?.to_vec())?;
        g.cells = (0..=CELLS).map(|_| r.u32()).collect::<Result<_>>()?;
        // Every offset must point inside its table, in order: a damaged file never panics a lookup.
        ensure!(g.name_off.windows(2).all(|w| w[0] <= w[1]), "names out of order");
        ensure!(g.name_off.iter().all(|&o| g.names.is_char_boundary(o as usize)), "names cut mid-character");
        ensure!(g.cells.windows(2).all(|w| w[0] <= w[1]) && g.cells.last().is_some_and(|&c| c as usize == n), "cells out of order");
        ensure!(g.country.iter().all(|&c| (c as usize) < g.countries.len()), "a place without its country");
        ensure!(g.admin.iter().all(|&a| a == NO_ADMIN || (a as usize) < g.admins.len()), "a place without its division");
        Ok(g)
    }

    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        let mut b = MAGIC.to_vec();
        let str16 = |b: &mut Vec<u8>, s: &str| {
            let s = &s.as_bytes()[..s.len().min(u16::MAX as usize)];
            b.extend((s.len() as u16).to_le_bytes());
            b.extend(s);
        };
        b.extend((self.countries.len() as u32).to_le_bytes());
        for (code, name) in &self.countries {
            let mut c = [b' '; 2];
            for (d, s) in c.iter_mut().zip(code.bytes()) {
                *d = s;
            }
            b.extend(c);
            str16(&mut b, name);
        }
        b.extend((self.admins.len() as u32).to_le_bytes());
        for (c, name) in &self.admins {
            b.extend(c.to_le_bytes());
            str16(&mut b, name);
        }
        b.extend((self.lat.len() as u32).to_le_bytes());
        self.lat.iter().for_each(|v| b.extend(v.to_le_bytes()));
        self.lon.iter().for_each(|v| b.extend(v.to_le_bytes()));
        self.pop.iter().for_each(|v| b.extend(v.to_le_bytes()));
        self.country.iter().for_each(|v| b.extend(v.to_le_bytes()));
        self.admin.iter().for_each(|v| b.extend(v.to_le_bytes()));
        b.extend(&self.section);
        self.name_off.iter().for_each(|v| b.extend(v.to_le_bytes()));
        b.extend(self.names.as_bytes());
        self.cells.iter().for_each(|v| b.extend(v.to_le_bytes()));
        b
    }

    /// Build the index from GeoNames' tab-separated files: a cities file (`cities1000.txt`),
    /// `admin1CodesASCII.txt` and `countryInfo.txt`. Rows that don't parse are skipped; a file
    /// that yields no place at all is refused (a damaged or wrong download).
    pub fn from_geonames(cities: &str, admin1: &str, countries: &str) -> Result<Gazetteer> {
        let mut g = Gazetteer::default();
        let mut country_ix: HashMap<String, u16> = HashMap::new();
        for line in countries.lines().filter(|l| !l.starts_with('#')) {
            let f: Vec<&str> = line.split('\t').collect();
            if let (Some(code), Some(name)) = (f.first(), f.get(4))
                && code.len() == 2
                && !name.is_empty()
                && g.countries.len() < u16::MAX as usize
            {
                country_ix.insert(code.to_string(), g.countries.len() as u16);
                g.countries.push((code.to_string(), name.to_string()));
            }
        }
        ensure!(!g.countries.is_empty(), "countryInfo.txt names no country");
        let mut admin_ix: HashMap<String, u16> = HashMap::new();
        for line in admin1.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            let (Some(key), Some(name)) = (f.first(), f.get(1)) else { continue };
            let Some((cc, _)) = key.split_once('.') else { continue };
            if let Some(&c) = country_ix.get(cc)
                && !name.is_empty()
                && g.admins.len() < (NO_ADMIN - 1) as usize
            {
                admin_ix.insert(key.to_string(), g.admins.len() as u16);
                g.admins.push((c, name.to_string()));
            }
        }
        struct Row {
            lat: i32,
            lon: i32,
            pop: u32,
            country: u16,
            admin: u16,
            section: bool,
            names: String,
        }
        let mut rows: Vec<Row> = Vec::new();
        for line in cities.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            if f.len() < 15 {
                continue;
            }
            let (Ok(lat), Ok(lon)) = (f[4].parse::<f64>(), f[5].parse::<f64>()) else { continue };
            let Some(&country) = country_ix.get(f[8]) else { continue };
            if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) || f[1].is_empty() || f[1].contains('\u{1f}') {
                continue;
            }
            let admin = admin_ix.get(&format!("{}.{}", f[8], f[10])).copied().unwrap_or(NO_ADMIN);
            let names = if f[2].is_empty() || f[2] == f[1] { f[1].to_string() } else { format!("{}\u{1f}{}", f[1], f[2]) };
            rows.push(Row {
                lat: (lat * 1e5).round() as i32,
                lon: (lon * 1e5).round() as i32,
                pop: f[14].parse().unwrap_or(0),
                country,
                admin,
                section: f[7].starts_with("PPLX"),
                names,
            });
        }
        if rows.is_empty() {
            bail!("the cities file has no places in it");
        }
        rows.sort_by(|a, b| {
            let (ca, cb) = (cell_of(a.lat as f64 / 1e5, a.lon as f64 / 1e5), cell_of(b.lat as f64 / 1e5, b.lon as f64 / 1e5));
            ca.cmp(&cb).then(b.pop.cmp(&a.pop))
        });
        g.cells = vec![0; CELLS + 1];
        for r in &rows {
            g.cells[cell_of(r.lat as f64 / 1e5, r.lon as f64 / 1e5) + 1] += 1;
        }
        for i in 1..=CELLS {
            g.cells[i] += g.cells[i - 1];
        }
        g.name_off.push(0);
        for r in rows {
            g.lat.push(r.lat);
            g.lon.push(r.lon);
            g.pop.push(r.pop);
            g.country.push(r.country);
            g.admin.push(r.admin);
            g.section.push(u8::from(r.section));
            g.names.push_str(&r.names);
            g.name_off.push(g.names.len() as u32);
        }
        Ok(g)
    }

    /// Write the index (atomically) to `path`.
    pub fn save(&self, path: &Path) -> Result<()> {
        crate::xmp::write_atomic(path, &self.to_bytes())
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.b.len()).context("the index ends early")?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16> {
        let s = self.take(2)?;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }
    fn u32(&mut self) -> Result<u32> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(self.u32()? as i32)
    }
}

/// Build `places.idx` in `dir` from the GeoNames files downloaded there (`cities1000.zip` or a
/// cities `.txt`, `admin1CodesASCII.txt`, `countryInfo.txt`), then remove the downloads. Returns the
/// files kept.
pub fn build_in(dir: &Path) -> Result<Vec<String>> {
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).with_context(|| format!("reading {name}"));
    let zip = std::fs::read_dir(dir)?.flatten().map(|e| e.path()).find(|p| {
        let n = p.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        n.starts_with("cities") && n.ends_with(".zip")
    });
    let cities = match &zip {
        Some(z) => {
            let mut a = zip::ZipArchive::new(std::fs::File::open(z)?).context("the cities download isn't a zip")?;
            let mut s = None;
            for i in 0..a.len() {
                let mut f = a.by_index(i)?;
                let n = f.name()?.to_string();
                if n.starts_with("cities") && n.ends_with(".txt") {
                    let mut t = String::new();
                    std::io::Read::read_to_string(&mut f, &mut t)?;
                    s = Some(t);
                    break;
                }
            }
            s.context("no cities file in the zip")?
        }
        None => {
            let txt = std::fs::read_dir(dir)?
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .find(|n| n.starts_with("cities") && n.ends_with(".txt"))
                .context("no cities file downloaded")?;
            read(&txt)?
        }
    };
    let g = Gazetteer::from_geonames(&cities, &read("admin1CodesASCII.txt")?, &read("countryInfo.txt")?)?;
    g.save(&dir.join(FILE))?;
    std::fs::write(dir.join("ATTRIBUTION.txt"), super::ATTRIBUTION)?;
    for e in std::fs::read_dir(dir)?.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n != FILE && n != "ATTRIBUTION.txt" && n != "component.json" {
            let _ = std::fs::remove_file(e.path());
        }
    }
    Ok(vec![FILE.to_string(), "ATTRIBUTION.txt".to_string()])
}
