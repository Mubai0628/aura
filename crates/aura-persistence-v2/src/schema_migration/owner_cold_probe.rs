#![allow(clippy::unwrap_used)]

use super::*;
use std::time::Instant;

#[test]
#[ignore = "requires the separately authorized TEMP copy of the closed execution store"]
fn owner_copy_times_the_exact_migration_integrity_checks() {
    let db = std::fs::canonicalize(std::env::var_os("AURA_RETENTION3_COLD").expect("TEMP copy"))
        .unwrap();
    let temp = std::fs::canonicalize(std::env::temp_dir()).unwrap();
    let root = if temp.file_name().unwrap().to_string_lossy().starts_with("aura-tests-") {
        temp.parent().unwrap()
    } else {
        &temp
    };
    let within_temp = db.strip_prefix(root).expect("TEMP fixture");
    let mut parts = within_temp.iter();
    assert!(parts.next().unwrap().to_string_lossy().starts_with("aura-retention3-"));
    assert_eq!(parts.next().unwrap(), "cold-core");
    assert_eq!(parts.next().unwrap(), "aura-v2.db");
    assert!(parts.next().is_none());
    println!(
        "SQLite {} owner execution bytes {}",
        rusqlite::version(),
        db.metadata().unwrap().len()
    );
    for pass in ["cold", "warm"] {
        let start = Instant::now();
        let reader = aura_persistence_core::open_reader(&db).expect("read-only");
        let opening = start.elapsed();
        let start = Instant::now();
        assert!(database_is_intact(&reader).expect("integrity and foreign keys"));
        let elapsed = start.elapsed();
        println!(
            "{pass}: open_ms={:.3} integrity_and_fk_ms={:.3}",
            opening.as_secs_f64() * 1000.0,
            elapsed.as_secs_f64() * 1000.0
        );
    }
}

#[test]
#[ignore = "requires two independent temporary copies of the closed predecessor store"]
fn owner_copy_times_schema_check_and_commit_separately() {
    use std::{fs, io};

    let root = fs::canonicalize(std::env::var_os("AURA_RETENTION_DDL_FIXTURE").expect("TEMP root"))
        .expect("resolved fixture");
    let temp = fs::canonicalize(std::env::temp_dir()).expect("TEMP");
    let temp = if temp.file_name().unwrap().to_string_lossy().starts_with("aura-tests-") {
        temp.parent().expect("original TEMP")
    } else {
        &temp
    };
    assert_eq!(root.parent(), Some(temp));
    assert!(root.file_name().unwrap().to_string_lossy().starts_with("aura-retention3-"));
    for (pass, folder) in [("cold", "ddl-cold"), ("warm", "ddl-warm")] {
        let path = root.join(folder).join(crate::DATABASE);
        assert_eq!(path.canonicalize().expect("database copy"), path);
        let warm_ms = (pass == "warm").then(|| {
            let started = Instant::now();
            io::copy(&mut fs::File::open(&path).expect("warm copy"), &mut io::sink())
                .expect("read all copied pages");
            started.elapsed().as_millis()
        });
        let started = Instant::now();
        let planned = plan_migration(&path, Check::Whole)
            .expect("read-only migration planning")
            .expect("frozen predecessor");
        let check = started.elapsed();
        let started = Instant::now();
        commit_plan(&path, &planned).expect("write appended table declarations");
        let ddl = started.elapsed();
        assert!(!migration_pending(&path).expect("now current"));
        println!(
            "{pass}: warm_read_ms={warm_ms:?} read_check_ms={:.3} schema_commit_ms={:.3}",
            check.as_secs_f64() * 1000.0,
            ddl.as_secs_f64() * 1000.0
        );
    }
}
