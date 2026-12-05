//! The map and place names (stream MAP, ADR 0022). The fixture card has five photos with GPS, three
//! on Bondi Beach and two in Lisbon. Place names are installed from the tiny GeoNames fixture
//! (`shotseer::testkit::geonames`, never the real download); map tiles stay off in a test instance
//! (it never reaches the internet), so the map draws its bundled outline.

use super::*;

pub(super) async fn steps(mut c: &mut Ctx) {
    step!(c, map_shows_where_photos_were_taken);
    step!(c, map_cluster_selects_in_the_grid);
    step!(c, map_tags_places_and_keeps_them);
}

/// Install "Place names" into the run's components folder from the fixture dump.
fn install_place_names(c: &Ctx) {
    let dir = c.s.run().join("components").join(shotseer::places::COMPONENT);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (cities, admin1, countries) = shotseer::testkit::geonames();
    std::fs::write(dir.join("cities1000.txt"), cities).unwrap();
    std::fs::write(dir.join("admin1CodesASCII.txt"), admin1).unwrap();
    std::fs::write(dir.join("countryInfo.txt"), countries).unwrap();
    let files = shotseer::places::index::build_in(&dir).unwrap();
    let meta = json!({ "version": "GeoNames test", "detail": "fixture", "files": files });
    std::fs::write(dir.join("component.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
}

/// The Map in the sidebar: the photos with a location as clusters named after their place, on the
/// outline (no tiles in a test instance), with the credits shown.
async fn map_shows_where_photos_were_taken(c: &mut Ctx) {
    install_place_names(c);
    let s = &c.s;
    s.click("[data-map]").await;
    let count = s.wait_js("document.querySelector('#map-count')?.textContent", 30, Value::is_string).await;
    assert!(count.as_str().unwrap().contains("with a location"), "{count}");
    let places = s
        .wait_js("[...document.querySelectorAll('#map .cluster')].map(b => b.dataset.place).join('|')", 20, |v| {
            v.as_str().is_some_and(|t| t.contains("Lisbon") && t.contains("Bondi Beach"))
        })
        .await;
    assert!(places.as_str().unwrap().contains("Portugal"), "named with the country: {places}");
    assert_eq!(s.js("return document.querySelector('#map').dataset.tiles").await, json!("off"), "no tile server in a test instance");
    let credits = s.js("return document.querySelector('#map-credits').textContent").await;
    assert!(credits.as_str().unwrap().contains("Natural Earth") && credits.as_str().unwrap().contains("GeoNames"), "{credits}");
    assert!(
        s.js("return document.querySelector('#map .land').getAttribute('d').length").await.as_u64().unwrap() > 1000,
        "the outline is drawn"
    );
    // Zooming in keeps the clusters on screen around the same places.
    let z0: f64 = s.js("return document.querySelector('#map').dataset.zoom").await.as_str().unwrap().parse().unwrap();
    s.click("#map-zoom-in").await;
    s.wait_js("document.querySelector('#map').dataset.zoom", 5, |v| v.as_str().and_then(|z| z.parse::<f64>().ok()).is_some_and(|z| z > z0))
        .await;
    s.click("#map-fit").await;
    // The map passes axe in both themes (cluster buttons are named, 24 px and over).
    let bad = a11y::axe_both_themes(s, "map").await;
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    s.shot("90-map").await;
}

/// A cluster selects its photos in the grid below; a photo selected in the grid rings its cluster.
async fn map_cluster_selects_in_the_grid(c: &mut Ctx) {
    let s = &c.s;
    let lisbon = "[...document.querySelectorAll('#map .cluster')].find(b => (b.dataset.place || '').includes('Lisbon'))";
    let n = s.js(&format!("return Number({lisbon}.dataset.count)")).await.as_u64().unwrap();
    assert!(n >= 1, "Lisbon's photos: {n}");
    s.js(&format!("{lisbon}.id = 'lisbon-cluster'")).await;
    s.click("#lisbon-cluster").await;
    s.wait_js("document.querySelector('#map-scope')?.textContent", 15, |v| v.as_str().is_some_and(|t| t.contains("in this area"))).await;
    s.wait_js("document.querySelectorAll('#main .tile').length", 15, |v| v == &json!(n)).await;
    s.wait_js("document.querySelectorAll('#main .tile[aria-selected=true]').length", 5, |v| v == &json!(n)).await;
    assert_eq!(s.js("return document.querySelector('#lisbon-cluster').getAttribute('aria-pressed')").await, json!("true"));
    // Back to everything in view; selecting one photo rings the cluster it's in.
    s.click("#map-clear").await;
    s.wait_js("document.querySelector('#map-scope')?.textContent", 15, |v| v.as_str().is_some_and(|t| t.contains("in view"))).await;
    s.click("#main .tile").await;
    s.wait_js("document.querySelectorAll('#map .cluster.ringed').length", 5, |v| v == &json!(1)).await;
    s.shot("91-map-selection").await;
}

/// Tag places: Lisbon's photos get City / State / Country / Country Code in the library (and their
/// sidecars); asked again, the place they have is kept. The CLI's dry run agrees and writes nothing.
async fn map_tags_places_and_keeps_them(c: &mut Ctx) {
    let s = &c.s;
    let lisbon = "[...document.querySelectorAll('#map .cluster')].find(b => (b.dataset.place || '').includes('Lisbon'))";
    s.js(&format!("{lisbon}.id = 'lisbon-cluster'")).await;
    s.click("#lisbon-cluster").await;
    let n = s.js("return Number(document.querySelector('#lisbon-cluster').dataset.count)").await.as_u64().unwrap();
    s.wait_js("document.querySelectorAll('#main .tile[aria-selected=true]').length", 15, |v| v == &json!(n)).await;
    s.click("#map-tag").await;
    s.wait_js("document.querySelector('#toast')?.textContent", 15, |v| {
        v.as_str().is_some_and(|t| t.contains(&format!("Tagged {n} photo")))
    })
    .await;
    let iptc = std::fs::read_to_string(s.run().join("Photos").join(".shotseer").join("iptc.json")).unwrap_or_default();
    assert!(iptc.contains("\"Lisbon\"") && iptc.contains("\"Portugal\"") && iptc.contains("\"PT\""), "saved with the library: {iptc}");
    // Again: nothing replaced.
    s.click("#map-tag").await;
    s.wait_js("document.querySelector('#toast')?.textContent", 15, |v| v.as_str().is_some_and(|t| t.contains("kept the place they had")))
        .await;
    // The CLI says the same and writes nothing.
    let before = std::fs::read(s.run().join("Photos").join(".shotseer").join("iptc.json")).unwrap();
    let o = std::process::Command::new(s.route.cli())
        .args(["places", "tag", "--dry-run", "--json"])
        .arg(s.run().join("Photos"))
        .env("SHOTSEER_COMPONENTS", s.run().join("components"))
        .env("SHOTSEER_CONFIG", s.run().join("settings.json"))
        .output()
        .expect("shotseer places tag");
    let out = String::from_utf8_lossy(&o.stdout);
    let j: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out} {}", String::from_utf8_lossy(&o.stderr)));
    assert_eq!(j["dry_run"], json!(true));
    assert!(j["kept"].as_u64().unwrap() >= n, "{j}");
    assert_eq!(std::fs::read(s.run().join("Photos").join(".shotseer").join("iptc.json")).unwrap(), before, "a dry run writes nothing");
    s.shot("92-map-tagged").await;
}
