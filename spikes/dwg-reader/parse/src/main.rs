use std::collections::BTreeMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::Instant;

fn kind(e: &acadrust::EntityType) -> String {
    let s = format!("{:?}", e);
    s.split(|c: char| c == '(' || c == ' ' || c == '{').next().unwrap_or("?").to_string()
}

fn main() {
    let mut census: BTreeMap<String, usize> = BTreeMap::new();
    let (mut ok, mut err, mut panicked) = (0, 0, 0);
    for path in std::env::args().skip(1) {
        let is_dwg = path.to_lowercase().ends_with(".dwg");
        let t = Instant::now();
        let r = catch_unwind(AssertUnwindSafe(|| {
            if is_dwg {
                acadrust::DwgReader::from_file(&path).and_then(|mut r| r.read())
            } else {
                acadrust::DxfReader::from_file(&path).and_then(|r| r.read())
            }
        }));
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let short = path.rsplit("files/").next().unwrap_or(&path);
        match r {
            Ok(Ok(doc)) => {
                ok += 1;
                let mut n = 0;
                let mut local: BTreeMap<String, usize> = BTreeMap::new();
                for e in doc.entities() {
                    n += 1;
                    *local.entry(kind(e)).or_default() += 1;
                }
                for (k, v) in &local { *census.entry(k.clone()).or_default() += v; }
                let blocks = doc.block_records.iter().count();
                println!("OK   {ms:8.1} ms  {n:6} ents {blocks:4} blocks  {short}");
            }
            Ok(Err(e)) => { err += 1; println!("ERR  {ms:8.1} ms  {short}: {}", e.to_string().chars().take(120).collect::<String>()); }
            Err(_) => { panicked += 1; println!("PANIC {ms:8.1} ms  {short}"); }
        }
    }
    println!("\nok {ok}  err {err}  panic {panicked}");
    println!("entity census (model space top level):");
    let mut v: Vec<_> = census.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    for (k, n) in v { println!("  {n:7}  {k}"); }
}
