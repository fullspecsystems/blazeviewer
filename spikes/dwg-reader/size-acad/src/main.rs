use acadrust::EntityType as E;
use rayon::prelude::*;
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let n: usize = args.par_iter().map(|a| std::fs::read(a).map(|b| b.len()).unwrap_or(0)).sum();
    println!("{n}");
    for path in std::env::args().skip(1) {
        let doc = if path.ends_with(".dwg") {
            acadrust::DwgReader::from_file(&path).and_then(|mut r| r.read())
        } else {
            acadrust::DxfReader::from_file(&path).and_then(|r| r.read())
        };
        if let Ok(doc) = doc {
            let mut c = [0usize; 8];
            for e in doc.entities() {
                match e {
                    E::Line(_) => c[0] += 1,
                    E::Arc(_) => c[1] += 1,
                    E::Circle(_) => c[2] += 1,
                    E::LwPolyline(_) => c[3] += 1,
                    E::Spline(_) => c[4] += 1,
                    E::Insert(_) => c[5] += 1,
                    E::MText(_) | E::Text(_) => c[6] += 1,
                    _ => c[7] += 1,
                }
            }
            println!("{c:?}");
        }
    }
}
