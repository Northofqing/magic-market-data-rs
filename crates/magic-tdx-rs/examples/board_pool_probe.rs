//! Board-file transport probe: compares the retired per-chunk reconnect path
//! (provider timeout per op, per-chunk failover) with the production path
//! (single-connection hash-stable snapshot, whole-file failover, bounded
//! per-op timeout). Evidence: docs/evidence/2026-10-19-tdx-board-single-connection/.
use magic_tdx_rs::protocol::constants::{BLOCK_FG, BLOCK_GN, PRIMARY_SERVERS};
use magic_tdx_rs::TdxBlockClient;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let servers: Vec<(String, u16)> = PRIMARY_SERVERS
        .iter()
        .map(|(_, ip, port)| ((*ip).to_string(), *port))
        .collect();

    // Old production wiring: 60 s per-op timeout, per-chunk reconnect+failover.
    let old = TdxBlockClient::with_servers(&servers, 60.0)?;
    for index in 0..3 {
        let started = Instant::now();
        let records = old.get_block_list(BLOCK_FG)?;
        println!(
            "old_fg_{}_ms={} records={}",
            index,
            started.elapsed().as_millis(),
            records.len()
        );
    }
    for index in 0..3 {
        let started = Instant::now();
        let records = old.get_block_list(BLOCK_GN)?;
        println!(
            "old_gn_{}_ms={} records={}",
            index,
            started.elapsed().as_millis(),
            records.len()
        );
    }

    // New wiring: 5 s per-op timeout, single-connection snapshot, whole-file failover.
    let new = TdxBlockClient::with_servers(&servers, 5.0)?;
    for index in 0..3 {
        let started = Instant::now();
        let snapshot = new.get_block_snapshot(BLOCK_FG)?;
        println!(
            "new_fg_{}_ms={} records={} hash={}",
            index,
            started.elapsed().as_millis(),
            snapshot.records.len(),
            &snapshot.hash[..8]
        );
    }
    for index in 0..3 {
        let started = Instant::now();
        let snapshot = new.get_block_snapshot(BLOCK_GN)?;
        println!(
            "new_gn_{}_ms={} records={} hash={}",
            index,
            started.elapsed().as_millis(),
            snapshot.records.len(),
            &snapshot.hash[..8]
        );
    }
    Ok(())
}
