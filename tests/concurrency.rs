// F4: ticket.json writes are atomic and locked.
//
// Before slice 0, 20 parallel `ticket add`s produced 19 tickets: each read
// the file, added one, and wrote the whole file back over the others.

mod common;

use common::Sandbox;
use std::collections::HashSet;

#[test]
fn parallel_adds_lose_nothing_and_never_reuse_an_id() {
    let sb = Sandbox::new();
    let uid = sb.create_project("PAR");
    let children: Vec<_> = (0..20)
        .map(|i| {
            sb.cmd(&["ticket", "add", "--session", &uid[..8], "--name", &format!("t{i}")])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for c in children {
        let out = c.wait_with_output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    let ids = sb.ids();
    assert_eq!(ids.len(), 20, "{ids:?}");
    assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 20, "duplicate ids: {ids:?}");
    assert_eq!(sb.tickets()["counter"], 21);
}

#[test]
fn a_reader_never_sees_a_half_written_file() {
    let sb = Sandbox::new();
    let uid = sb.create_project("ATM");
    let path = sb.ticket_json();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reader = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let mut reads = 0;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let s = std::fs::read_to_string(&path).unwrap();
                serde_json::from_str::<serde_json::Value>(&s).unwrap_or_else(|e| panic!("torn read ({e}): {s:?}"));
                reads += 1;
            }
            reads
        })
    };
    for i in 0..40 {
        sb.lore(&[
            "ticket",
            "add",
            "--session",
            &uid[..8],
            "--name",
            &format!("t{i}"),
            "--desc",
            &"x".repeat(4000),
        ]);
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(reader.join().unwrap() > 0);
    let leftovers: Vec<_> = std::fs::read_dir(sb.repo().join("lore/workspace"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .filter(|n| n.contains(".tmp.") || n.ends_with(".lock"))
        .collect();
    assert!(leftovers.is_empty(), "nothing extra in the repo: {leftovers:?}");
    assert!(
        sb.home().join(".lore/locks").exists(),
        "the lock lives under ~/.lore/locks"
    );
}
