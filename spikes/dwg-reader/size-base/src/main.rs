use rayon::prelude::*;
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let n: usize = args.par_iter().map(|a| std::fs::read(a).map(|b| b.len()).unwrap_or(0)).sum();
    println!("{n}");
}
