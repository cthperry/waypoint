//! 量測開啟大型資料夾的成本：列舉、序列化成 JSON、傳給介面的資料量。
//! 執行：cargo run --release -p perry-core --example list_bench -- [項目數] [輸出 JSON 檔]
use perry_core::listing;
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1);
    let count: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(100_000);
    let out = args.next();
    let tmp = tempfile::tempdir().expect("建立暫存資料夾");
    let dir = tmp.path().join("Big");
    std::fs::create_dir(&dir).unwrap();
    for i in 1..=count {
        std::fs::write(dir.join(format!("file{i:06}.txt")), b"").unwrap();
    }

    breakdown(&dir);
    for round in 1..=3 {
        let t = Instant::now();
        let listing = listing::list(&dir, false).unwrap();
        let list_ms = t.elapsed().as_secs_f64() * 1000.0;
        let count = listing.entries.len();
        let t = Instant::now();
        let rows = serde_json::to_string(&listing).unwrap();
        let rows_ms = t.elapsed().as_secs_f64() * 1000.0;
        let t = Instant::now();
        let converted = listing::CompactListing::from(listing);
        let convert_ms = t.elapsed().as_secs_f64() * 1000.0;
        let t = Instant::now();
        let compact = serde_json::to_string(&converted).unwrap();
        let compact_ms = t.elapsed().as_secs_f64() * 1000.0;
        drop(converted);
        let mb = |s: &str| s.len() as f64 / 1_048_576.0;
        println!(
            "第 {round} 次：{count} 個項目，列舉＋排序 {list_ms:.1} ms；逐列 JSON {rows_ms:.1} ms {:.2} MB；轉換 {convert_ms:.1} ms＋精簡 JSON {compact_ms:.1} ms {:.2} MB",
            mb(&rows),
            mb(&compact)
        );
        if round == 3 {
            if let Some(path) = &out {
                std::fs::write(format!("{path}.rows.json"), &rows).unwrap();
                std::fs::write(format!("{path}.compact.json"), &compact).unwrap();
            }
        }
    }
}

#[allow(dead_code)]
fn breakdown(dir: &std::path::Path) {
    let t = Instant::now();
    let mut names = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let e = e.unwrap();
        let _m = e.metadata().unwrap();
        names.push(e.file_name().to_string_lossy().into_owned());
    }
    println!("  read_dir＋metadata {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
    let t = Instant::now();
    let mut copy = names.clone();
    copy.sort_by(|a, b| perry_core::natural::compare(a, b));
    println!("  舊的自然排序（每次比較都拆字元） {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
    let t = Instant::now();
    let mut keyed: Vec<_> = names.iter().map(|n| perry_core::natural::Key::new(n)).collect();
    keyed.sort_unstable();
    println!("  預先算排序鍵（單執行緒） {:.1} ms", t.elapsed().as_secs_f64() * 1000.0);
}
