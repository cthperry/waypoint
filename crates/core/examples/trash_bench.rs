//! 量測移到資源回收筒：逐項呼叫與分批呼叫。
//! 執行：cargo run --release -p perry-core --example trash_bench -- [項目數]
//! Linux 上請把 XDG_DATA_HOME 指到暫存資料夾，以免塞滿自己的回收筒。
use perry_core::delete::{trash_batched, RecycleBin, SystemBin};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn make(dir: &std::path::Path, n: usize) -> Vec<String> {
    std::fs::create_dir_all(dir).unwrap();
    (0..n)
        .map(|i| {
            let p = dir.join(format!("f{i:05}.txt"));
            std::fs::write(&p, b"x").unwrap();
            p.to_string_lossy().into_owned()
        })
        .collect()
}

fn main() {
    let n: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(2000);
    let tmp = tempfile::tempdir().unwrap();

    let items = make(&tmp.path().join("one"), n);
    let t = Instant::now();
    for p in &items {
        SystemBin.trash(&[std::path::PathBuf::from(p)]).unwrap();
    }
    println!("逐項呼叫 {n} 個：{:.0} ms", t.elapsed().as_secs_f64() * 1000.0);

    let items = make(&tmp.path().join("batch"), n);
    let t = Instant::now();
    let out = trash_batched(&items, &SystemBin, |_| {}, &AtomicBool::new(false));
    println!("分批（每批 {} 個）{} 個：{:.0} ms", perry_core::delete::batch_size(n), out.trashed.len(), t.elapsed().as_secs_f64() * 1000.0);
}
